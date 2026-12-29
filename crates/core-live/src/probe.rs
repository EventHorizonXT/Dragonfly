//! Concurrent IPTV stream availability & latency prober (`HEAD` with `Range` fallback).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use core_model::ProbeResult;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, HOST, RANGE, USER_AGENT};
use reqwest::StatusCode;
use tokio::task::JoinSet;
use tracing::debug;

/// Spec default concurrency for `probe_channels`.
pub const DEFAULT_PROBE_CONCURRENCY: usize = 16;
/// Spec default per-URL timeout for `probe_channels`.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Probes a list of stream URLs concurrently via HTTP `HEAD` (falling back to
/// `GET` with `Range: bytes=0-1023` when `HEAD` is rejected), then returns results
/// sorted with reachable streams first ordered by ascending latency.
pub async fn probe_channels(
    urls: &[String],
    concurrency: usize,
    timeout: Duration,
) -> Vec<ProbeResult> {
    probe_channels_with_headers(urls, &HashMap::new(), concurrency, timeout).await
}

/// Probes stream URLs concurrently while honoring channel-specific HTTP headers,
/// global `hosts` overrides, relaxed TLS fallback, and HTML error page rejection.
pub async fn probe_channels_with_headers(
    urls: &[String],
    headers: &HashMap<String, String>,
    concurrency: usize,
    timeout: Duration,
) -> Vec<ProbeResult> {
    let any_loopback = urls.iter().any(|u| is_loopback_url(u));
    let header_map = build_header_map(headers);
    let ua = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("okhttp/3.15");

    let build_client = |insecure: bool| {
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(core_network::redirect_policy(6, !header_map.is_empty()))
            .user_agent(ua);
        if any_loopback {
            builder = builder.no_proxy();
        }
        if insecure {
            builder = builder.danger_accept_invalid_certs(true);
        }
        builder.build()
    };

    let client = match build_client(false) {
        Ok(c) => c,
        Err(_) => {
            return urls
                .iter()
                .map(|url| ProbeResult {
                    url: url.clone(),
                    reachable: false,
                    latency_ms: None,
                    status_code: None,
                    error: Some("HTTP client init error".into()),
                })
                .collect();
        }
    };
    let insecure_client = build_client(true).ok();

    probe_channels_internal(
        &client,
        insecure_client.as_ref(),
        &header_map,
        urls,
        concurrency,
        timeout,
    )
    .await
}

/// Same as [`probe_channels`], using a caller-supplied `reqwest::Client`.
pub async fn probe_channels_with_client(
    client: &reqwest::Client,
    urls: &[String],
    concurrency: usize,
    timeout: Duration,
) -> Vec<ProbeResult> {
    probe_channels_internal(client, None, &HeaderMap::new(), urls, concurrency, timeout).await
}

async fn probe_channels_internal(
    client: &reqwest::Client,
    insecure_client: Option<&reqwest::Client>,
    headers: &HeaderMap,
    urls: &[String],
    concurrency: usize,
    timeout: Duration,
) -> Vec<ProbeResult> {
    if urls.is_empty() {
        return Vec::new();
    }

    // Bound queued async tasks as well as active requests even for very large playlists.
    // Dropping the caller's future drops the JoinSet and aborts the active probes.
    let limit = concurrency.clamp(1, 64);
    let mut join_set = JoinSet::new();
    let mut indexed_results = Vec::with_capacity(urls.len());
    for (idx, url) in urls.iter().cloned().enumerate() {
        if join_set.len() >= limit {
            if let Some(Ok(item)) = join_set.join_next().await {
                indexed_results.push(item);
            }
        }
        let client = client.clone();
        let insecure = insecure_client.cloned();
        let headers = headers.clone();
        join_set.spawn(async move {
            let result = probe_single(&client, insecure.as_ref(), &headers, &url, timeout).await;
            (idx, result)
        });
    }

    while let Some(joined) = join_set.join_next().await {
        if let Ok(item) = joined {
            indexed_results.push(item);
        }
    }

    // Sort reachable first by latency ascending, then unreachable by original index.
    indexed_results.sort_by(|(idx_a, a), (idx_b, b)| match (a.reachable, b.reachable) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a
            .latency_ms
            .unwrap_or(u64::MAX)
            .cmp(&b.latency_ms.unwrap_or(u64::MAX))
            .then_with(|| idx_a.cmp(idx_b)),
        (false, false) => idx_a.cmp(idx_b),
    });

    indexed_results.into_iter().map(|(_, r)| r).collect()
}

async fn probe_single(
    client: &reqwest::Client,
    insecure_client: Option<&reqwest::Client>,
    headers: &HeaderMap,
    original_url: &str,
    timeout: Duration,
) -> ProbeResult {
    let (target_url, host_override) = core_model::hosts::resolve_host_override(original_url);
    let mut req_headers = headers.clone();
    if let Some(host) = host_override {
        if !req_headers.contains_key(HOST) {
            if let Ok(val) = HeaderValue::from_str(&host) {
                req_headers.insert(HOST, val);
            }
        }
    }

    let insecure_client = insecure_client
        .filter(|_| req_headers.is_empty() && core_network::anonymous_url(&target_url));
    let started = Instant::now();
    let head_res = tokio::time::timeout(
        timeout,
        client.head(&target_url).headers(req_headers.clone()).send(),
    )
    .await;

    let head_res = match head_res {
        Ok(Err(ref err))
            if core_network::error_kind(err) == "tls" && !is_loopback_url(&target_url) =>
        {
            if let Some(ic) = insecure_client {
                tokio::time::timeout(
                    timeout.saturating_sub(started.elapsed()),
                    ic.head(&target_url).headers(req_headers.clone()).send(),
                )
                .await
            } else {
                head_res
            }
        }
        other => other,
    };

    match head_res {
        Ok(Ok(resp)) => {
            let status = resp.status();
            if status.is_success() {
                if is_html_content_type(resp.headers()) {
                    return ProbeResult {
                        url: original_url.to_string(),
                        reachable: false,
                        latency_ms: None,
                        status_code: Some(status.as_u16()),
                        error: Some("HTML error page instead of media stream".into()),
                    };
                }
                let latency_ms = started.elapsed().as_millis() as u64;
                debug!(target: "core_live", latency_ms, "HEAD probe succeeded");
                return ProbeResult {
                    url: original_url.to_string(),
                    reachable: true,
                    latency_ms: Some(latency_ms),
                    status_code: Some(status.as_u16()),
                    error: None,
                };
            }

            // Fallback to Range GET when origin rejects HEAD (common on IPTV servers),
            // sharing the per-URL timeout budget.
            if matches!(
                status,
                StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_IMPLEMENTED
                    | StatusCode::FORBIDDEN
                    | StatusCode::BAD_REQUEST
            ) {
                return probe_range_get(
                    client,
                    insecure_client,
                    &req_headers,
                    original_url,
                    &target_url,
                    started,
                    timeout,
                )
                .await;
            }

            ProbeResult {
                url: original_url.to_string(),
                reachable: false,
                latency_ms: None,
                status_code: Some(status.as_u16()),
                error: Some(format!("HTTP {status}")),
            }
        }
        Ok(Err(err)) => {
            // Some IPTV servers abruptly close HEAD connections; use remaining time for Range GET.
            let head_error = format_probe_error("HEAD request", &err);
            let fallback = probe_range_get(
                client,
                insecure_client,
                &req_headers,
                original_url,
                &target_url,
                started,
                timeout,
            )
            .await;
            if fallback.reachable {
                return fallback;
            }
            let fallback_error = fallback
                .error
                .unwrap_or_else(|| "Range GET fallback failed without a diagnostic".into());
            ProbeResult {
                url: original_url.to_string(),
                reachable: false,
                latency_ms: None,
                status_code: fallback.status_code,
                error: Some(format!("{head_error}; {fallback_error}")),
            }
        }
        Err(_) => ProbeResult {
            url: original_url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(format!(
                "HEAD request [timeout]: timed out after {}ms",
                timeout.as_millis()
            )),
        },
    }
}

async fn probe_range_get(
    client: &reqwest::Client,
    insecure_client: Option<&reqwest::Client>,
    headers: &HeaderMap,
    original_url: &str,
    target_url: &str,
    started: Instant,
    timeout: Duration,
) -> ProbeResult {
    let run_with = |c: reqwest::Client| {
        let url = target_url.to_string();
        let hdrs = headers.clone();
        async move {
            let mut resp = c
                .get(&url)
                .headers(hdrs)
                .header(RANGE, "bytes=0-1023")
                .send()
                .await?;
            let status = resp.status();
            let is_html_ct = is_html_content_type(resp.headers());
            let mut first_chunk = None;
            if status.is_success() && !is_html_ct {
                // Read only the first chunk so infinite live streams never block.
                if let Ok(Some(bytes)) = resp.chunk().await {
                    first_chunk = Some(bytes);
                }
            }
            Ok::<(StatusCode, bool, Option<Vec<u8>>), reqwest::Error>((
                status,
                is_html_ct,
                first_chunk.map(|b| b.to_vec()),
            ))
        }
    };

    let attempt = tokio::time::timeout(
        timeout.saturating_sub(started.elapsed()),
        run_with(client.clone()),
    )
    .await;
    let attempt = match attempt {
        Ok(Err(ref err))
            if core_network::error_kind(err) == "tls" && !is_loopback_url(target_url) =>
        {
            if let Some(ic) = insecure_client {
                tokio::time::timeout(
                    timeout.saturating_sub(started.elapsed()),
                    run_with(ic.clone()),
                )
                .await
            } else {
                attempt
            }
        }
        other => other,
    };

    match attempt {
        Ok(Ok((status, is_html_ct, chunk))) if status.is_success() => {
            if is_html_ct || chunk.as_deref().is_some_and(looks_like_html_body) {
                return ProbeResult {
                    url: original_url.to_string(),
                    reachable: false,
                    latency_ms: None,
                    status_code: Some(status.as_u16()),
                    error: Some("HTML error page instead of media stream".into()),
                };
            }
            let latency_ms = started.elapsed().as_millis() as u64;
            debug!(target: "core_live", latency_ms, "Range GET probe succeeded");
            ProbeResult {
                url: original_url.to_string(),
                reachable: true,
                latency_ms: Some(latency_ms),
                status_code: Some(status.as_u16()),
                error: None,
            }
        }
        Ok(Ok((status, _, _))) => ProbeResult {
            url: original_url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: Some(status.as_u16()),
            error: Some(format!("HTTP {status}")),
        },
        Ok(Err(err)) => ProbeResult {
            url: original_url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(format_probe_error("Range GET request", &err)),
        },
        Err(_) => ProbeResult {
            url: original_url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(format!(
                "Range GET request [timeout]: timed out after {}ms",
                timeout.as_millis()
            )),
        },
    }
}

/// Stable FFI diagnostics. Raw transport causes can embed signed URLs and credentials.
fn format_probe_error(stage: &str, err: &reqwest::Error) -> String {
    let kind = core_network::error_kind(err);
    let description = match kind {
        "timeout" => "request timed out",
        "tls" => "TLS handshake failed",
        "dns" => "host resolution failed",
        "connection" => "connection failed",
        "body" => "response body failed",
        _ => "request failed",
    };
    format!("{stage} [{kind}]: {description}")
}

fn build_header_map(headers: &HashMap<String, String>) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.trim().as_bytes()),
            HeaderValue::from_str(v.trim()),
        ) {
            if name == USER_AGENT {
                map.insert(USER_AGENT, val);
            } else {
                map.insert(name, val);
            }
        }
    }
    map
}

fn is_html_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            let lower = s.to_ascii_lowercase();
            lower.contains("text/html") || lower.contains("application/xhtml+xml")
        })
        .unwrap_or(false)
}

fn looks_like_html_body(bytes: &[u8]) -> bool {
    let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]);
    let trimmed = sample.trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype html") || trimmed.starts_with("<html")
}

fn is_loopback_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("://127.0.0.1") || lower.contains("://localhost") || lower.contains("://[::1]")
}
