//! Concurrent IPTV stream availability & latency prober (`HEAD` with `Range` fallback).

use std::sync::Arc;
use std::time::{Duration, Instant};

use core_model::ProbeResult;
use reqwest::header::RANGE;
use reqwest::StatusCode;
use tokio::sync::Semaphore;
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
    let any_loopback = urls.iter().any(|u| {
        let lower = u.to_ascii_lowercase();
        lower.contains("://127.0.0.1")
            || lower.contains("://localhost")
            || lower.contains("://[::1]")
    });
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .user_agent("OmniBox/0.1 (LiveProber)");
    if any_loopback {
        builder = builder.no_proxy();
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => {
            return urls
                .iter()
                .map(|url| ProbeResult {
                    url: url.clone(),
                    reachable: false,
                    latency_ms: None,
                    status_code: None,
                    error: Some(format!("HTTP client init error: {e}")),
                })
                .collect();
        }
    };

    probe_channels_with_client(&client, urls, concurrency, timeout).await
}

/// Same as [`probe_channels`], using a caller-supplied `reqwest::Client`.
pub async fn probe_channels_with_client(
    client: &reqwest::Client,
    urls: &[String],
    concurrency: usize,
    timeout: Duration,
) -> Vec<ProbeResult> {
    if urls.is_empty() {
        return Vec::new();
    }

    let semaphore = Arc::new(Semaphore::new(concurrency.max(1)));
    let mut join_set = JoinSet::new();

    for (idx, url) in urls.iter().cloned().enumerate() {
        let sem = Arc::clone(&semaphore);
        let client = client.clone();

        join_set.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return (
                    idx,
                    ProbeResult {
                        url,
                        reachable: false,
                        latency_ms: None,
                        status_code: None,
                        error: Some("Probe semaphore closed".into()),
                    },
                );
            };
            let result = probe_single(&client, &url, timeout).await;
            (idx, result)
        });
    }

    let mut indexed_results = Vec::with_capacity(urls.len());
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

async fn probe_single(client: &reqwest::Client, url: &str, timeout: Duration) -> ProbeResult {
    let started = Instant::now();

    let head_res = tokio::time::timeout(timeout, client.head(url).send()).await;
    match head_res {
        Ok(Ok(resp)) => {
            let status = resp.status();
            if status.is_success() {
                let latency_ms = started.elapsed().as_millis() as u64;
                debug!(target: "core_live", url = %url, latency_ms, "HEAD probe succeeded");
                return ProbeResult {
                    url: url.to_string(),
                    reachable: true,
                    latency_ms: Some(latency_ms),
                    status_code: Some(status.as_u16()),
                    error: None,
                };
            }

            // Fallback to Range GET when origin rejects HEAD (common on IPTV servers).
            if matches!(
                status,
                StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_IMPLEMENTED
                    | StatusCode::FORBIDDEN
                    | StatusCode::BAD_REQUEST
            ) {
                let remaining = timeout.saturating_sub(started.elapsed());
                if !remaining.is_zero() {
                    return probe_range_get(client, url, started, remaining).await;
                }
            }

            ProbeResult {
                url: url.to_string(),
                reachable: false,
                latency_ms: None,
                status_code: Some(status.as_u16()),
                error: Some(format!("HTTP {status}")),
            }
        }
        Ok(Err(err)) => {
            // Some IPTV servers abruptly close HEAD connections; try Range GET if time permits.
            let remaining = timeout.saturating_sub(started.elapsed());
            if !remaining.is_zero() {
                let fallback = probe_range_get(client, url, started, remaining).await;
                if fallback.reachable {
                    return fallback;
                }
            }
            ProbeResult {
                url: url.to_string(),
                reachable: false,
                latency_ms: None,
                status_code: None,
                error: Some(err.to_string()),
            }
        }
        Err(_) => ProbeResult {
            url: url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(format!("Timed out after {}ms", timeout.as_millis())),
        },
    }
}

async fn probe_range_get(
    client: &reqwest::Client,
    url: &str,
    started: Instant,
    remaining: Duration,
) -> ProbeResult {
    let req_fut = async {
        let mut resp = client.get(url).header(RANGE, "bytes=0-1023").send().await?;
        let status = resp.status();
        if status.is_success() {
            // Read only the first chunk so infinite live streams never block.
            let _ = resp.chunk().await;
        }
        Ok::<StatusCode, reqwest::Error>(status)
    };

    match tokio::time::timeout(remaining, req_fut).await {
        Ok(Ok(status)) if status.is_success() => {
            let latency_ms = started.elapsed().as_millis() as u64;
            debug!(target: "core_live", url = %url, latency_ms, "Range GET probe succeeded");
            ProbeResult {
                url: url.to_string(),
                reachable: true,
                latency_ms: Some(latency_ms),
                status_code: Some(status.as_u16()),
                error: None,
            }
        }
        Ok(Ok(status)) => ProbeResult {
            url: url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: Some(status.as_u16()),
            error: Some(format!("HTTP {status}")),
        },
        Ok(Err(err)) => ProbeResult {
            url: url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(err.to_string()),
        },
        Err(_) => ProbeResult {
            url: url.to_string(),
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some("Timed out during Range GET".into()),
        },
    }
}
