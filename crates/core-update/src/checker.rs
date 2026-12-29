//! Release metadata checking across Dragonfly's 3 selectable download routes.
//!
//! - `gh_proxy_com`: `gh-proxy.com` -> `ghproxy.net` -> `GitHub`
//! - `gh_proxy_net`: `ghproxy.net` -> `gh-proxy.com` -> `GitHub`
//! - `github_direct`: STRICT `GitHub` only (never contacts any third-party proxy/mirror)

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::Utc;
use core_model::{AppError, UpdateAsset, UpdateCheckResult, UpdateDownloadRoute, UpdatePlatform};
use serde::Deserialize;
use tracing::{debug, warn};

use crate::routes::{
    extract_tag_from_redirect_location, match_platform_asset, parse_sha256sums,
    validate_safe_asset_name, UpdateServiceConfig,
};
use crate::version::DragonflyVersion;

const MAX_RELEASE_API_BYTES: usize = 2 * 1024 * 1024;
const MAX_SHA256SUMS_BYTES: usize = 256 * 1024;

#[derive(Debug, Deserialize)]
struct GitHubReleaseApiResponse {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubReleaseAssetApi>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAssetApi {
    name: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug)]
struct RawReleaseMetadata {
    tag_name: String,
    version: DragonflyVersion,
    release_notes: String,
    published_at: Option<String>,
    html_url: String,
    assets: Vec<UpdateAsset>,
}

#[derive(Debug)]
enum ApiFetchError {
    RateLimited(String),
    Other(String),
}

impl ApiFetchError {
    fn into_message(self) -> String {
        match self {
            Self::RateLimited(m) | Self::Other(m) => m,
        }
    }
}

/// Checks for a newer Dragonfly release using `selected_route` and its defined fallback chain.
pub async fn check_update(
    config: &UpdateServiceConfig,
    current_version_raw: &str,
    build_code: Option<u64>,
    platform: UpdatePlatform,
    selected_route: UpdateDownloadRoute,
    skipped_version: Option<&str>,
) -> Result<UpdateCheckResult, AppError> {
    let current_ver = DragonflyVersion::parse(current_version_raw, build_code)?;

    let mut errors: Vec<String> = Vec::new();
    let mut resolved: Option<(UpdateDownloadRoute, RawReleaseMetadata)> = None;

    for &route in selected_route.fallback_chain() {
        match fetch_release_via_route(config, route).await {
            Ok(meta) => {
                resolved = Some((route, meta));
                break;
            }
            Err(err) => {
                warn!(
                    target: "core_update",
                    route = route.as_str(),
                    error = %err,
                    "Update metadata check failed on route"
                );
                errors.push(format!("{}: {err}", route.short_name()));
            }
        }
    }

    let Some((resolved_route, mut meta)) = resolved else {
        return Err(AppError::Network(format!(
            "检查更新失败（已尝试线路：{}）",
            errors.join("；")
        )));
    };

    // Security gate (B02): NEVER trust a SHA-256 digest sourced solely from a third-party mirror.
    // Metadata/binary delivery may use mirrors for acceleration, but the expected SHA-256 trust
    // anchor MUST come independently from the official GitHub origin (`GithubDirect`).
    // If official origin is unreachable, returns 404, or omits the matched asset, `asset.sha256`
    // stays `None` and `can_direct_download` stays `false` (UI offers official Releases page only).
    if resolved_route.is_third_party_mirror() {
        for asset in &mut meta.assets {
            asset.sha256 = None;
        }
        match fetch_sha256sums(
            config,
            UpdateDownloadRoute::GithubDirect,
            &meta.tag_name,
            false,
        )
        .await
        {
            Ok(origin_sums) if !origin_sums.is_empty() => {
                if meta.assets.is_empty() {
                    for (name, sha256) in origin_sums {
                        if let Ok(canonical_url) =
                            config.release_asset_download_url(&meta.tag_name, &name)
                        {
                            meta.assets.push(UpdateAsset {
                                name,
                                download_url: canonical_url,
                                size: 0,
                                sha256: Some(sha256),
                            });
                        }
                    }
                } else {
                    for asset in &mut meta.assets {
                        asset.sha256 = origin_sums.get(&asset.name).cloned();
                    }
                }
            }
            Ok(_) => {
                debug!(
                    target: "core_update",
                    tag = %meta.tag_name,
                    "Official origin SHA256SUMS.txt absent or empty; direct download disabled (B02)"
                );
            }
            Err(err) => {
                warn!(
                    target: "core_update",
                    tag = %meta.tag_name,
                    error = %err,
                    "Official origin SHA256SUMS.txt unreachable; refusing mirror-only digest (B02)"
                );
            }
        }
    }

    let has_update = meta.version > current_ver;
    let is_skipped = is_version_skipped(skipped_version, meta.version, &meta.tag_name);
    let matched_asset = match_platform_asset(platform, &meta.assets);
    // Security gate (B02): direct in-app installer download & OS installer handoff require a
    // SHA-256 digest independently verified from the official GitHub origin.
    let has_trusted_sha256 = matched_asset
        .as_ref()
        .and_then(|a| a.sha256.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let can_direct_download =
        matched_asset.is_some() && platform.allows_direct_download() && has_trusted_sha256;
    // B02: Only populate a mirror-routed asset URL when official origin SHA-256 verification succeeded;
    // otherwise callers keep ONLY the official GitHub Releases page (`html_url`).
    let routed_download_url = if has_trusted_sha256 {
        matched_asset
            .as_ref()
            .and_then(|a| config.build_route_url(selected_route, &a.download_url).ok())
    } else {
        None
    };

    Ok(UpdateCheckResult {
        current_version: current_ver.to_string(),
        latest_version: meta.version.to_string(),
        latest_tag: meta.tag_name,
        has_update,
        is_skipped,
        release_notes: meta.release_notes,
        published_at: meta.published_at,
        html_url: meta.html_url,
        asset: matched_asset,
        routed_download_url,
        can_direct_download,
        selected_route,
        resolved_route,
        checked_at: Utc::now().timestamp(),
    })
}

async fn fetch_release_via_route(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
) -> Result<RawReleaseMetadata, String> {
    match route {
        UpdateDownloadRoute::GhProxyCom => match fetch_via_api_and_sums(config, route).await {
            Ok(meta) => Ok(meta),
            Err(ApiFetchError::RateLimited(msg)) => {
                debug!(
                    target: "core_update",
                    route = route.as_str(),
                    "API rate-limited ({msg}); falling back to redirect + SHA256SUMS on same route"
                );
                fetch_via_redirect_and_sums(config, route).await
            }
            Err(ApiFetchError::Other(msg)) => Err(msg),
        },
        UpdateDownloadRoute::GhProxyNet => {
            // ghproxy.net returns 403 on api.github.com; use 302 redirect + SHA256SUMS directly.
            // Never contact gh-proxy.com when ghproxy.net succeeds.
            fetch_via_redirect_and_sums(config, route).await
        }
        UpdateDownloadRoute::GithubDirect => {
            // STRICT: NEVER contacts gh-proxy.com or ghproxy.net.
            match fetch_via_api_and_sums(config, UpdateDownloadRoute::GithubDirect).await {
                Ok(meta) => Ok(meta),
                Err(api_err) => {
                    let api_msg = api_err.into_message();
                    debug!(
                        target: "core_update",
                        "Direct GitHub API check failed ({api_msg}); trying direct github.com redirect + SHA256SUMS"
                    );
                    fetch_via_redirect_and_sums(config, UpdateDownloadRoute::GithubDirect)
                        .await
                        .map_err(|redir_err| format!("API: {api_msg}; Redirect: {redir_err}"))
                }
            }
        }
    }
}

async fn fetch_api_json(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
    timeout: Duration,
) -> Result<GitHubReleaseApiResponse, ApiFetchError> {
    let client = config
        .build_http_client(route, true, false)
        .map_err(|e| ApiFetchError::Other(e.to_string()))?;
    let canonical = config.api_latest_release_url();
    let req_url = config
        .build_route_url(route, &canonical)
        .map_err(|e| ApiFetchError::Other(e.to_string()))?;

    let started = tokio::time::Instant::now();
    let resp = tokio::time::timeout(
        timeout,
        core_network::send_read(
            client
                .get(&req_url)
                .header("Accept", "application/vnd.github+json"),
        ),
    )
    .await
    .map_err(|_| ApiFetchError::Other("请求 GitHub API 超时".to_string()))?
    .map_err(|e| ApiFetchError::Other(format!("请求失败 [{}]", core_network::error_kind(&e))))?;

    let status = resp.status();
    if status.as_u16() == 403 || status.as_u16() == 429 {
        return Err(ApiFetchError::RateLimited(format!(
            "HTTP {}",
            status.as_u16()
        )));
    }
    if !status.is_success() {
        return Err(ApiFetchError::Other(format!("HTTP {}", status.as_u16())));
    }

    let body = read_response_text_bounded(
        resp,
        MAX_RELEASE_API_BYTES,
        timeout.saturating_sub(started.elapsed()),
        "GitHub API",
    )
    .await
    .map_err(ApiFetchError::Other)?;

    serde_json::from_str::<GitHubReleaseApiResponse>(&body)
        .map_err(|e| ApiFetchError::Other(format!("解析 Release JSON 失败: {e}")))
}

async fn fetch_via_api_and_sums(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
) -> Result<RawReleaseMetadata, ApiFetchError> {
    let api = fetch_api_json(config, route, config.metadata_timeout).await?;
    let tag_name = api.tag_name.trim().to_string();
    let version = DragonflyVersion::parse(&tag_name, None)
        .map_err(|e| ApiFetchError::Other(e.to_string()))?;

    let has_sums_asset = api
        .assets
        .iter()
        .any(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    // For third-party mirrors, still validate mirror SHA256SUMS.txt fetch bounds if present so
    // hostile/broken mirrors fall back, but NEVER trust mirror-sourced digests (B02).
    let sums = match fetch_sha256sums(config, route, &tag_name, has_sums_asset).await {
        Ok(map) => {
            if route.is_third_party_mirror() {
                BTreeMap::new()
            } else {
                map
            }
        }
        Err(msg) => return Err(ApiFetchError::Other(msg)),
    };

    let mut assets = Vec::new();
    for item in api.assets {
        if item.name.eq_ignore_ascii_case("SHA256SUMS.txt") {
            continue;
        }
        let Ok(safe_name) = validate_safe_asset_name(&item.name) else {
            continue;
        };
        let Ok(canonical_url) = config.release_asset_download_url(&tag_name, safe_name) else {
            continue;
        };
        let sha256 = sums.get(safe_name).cloned();
        assets.push(UpdateAsset {
            name: safe_name.to_string(),
            download_url: canonical_url,
            size: item.size,
            sha256,
        });
    }

    Ok(RawReleaseMetadata {
        html_url: config.release_tag_html_url(&tag_name),
        tag_name,
        version,
        release_notes: api.body.unwrap_or_default(),
        published_at: api.published_at,
        assets,
    })
}

async fn fetch_via_redirect_and_sums(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
) -> Result<RawReleaseMetadata, String> {
    let no_redir_client = config
        .build_http_client(route, false, false)
        .map_err(|e| e.to_string())?;
    let canonical_latest = config.web_latest_release_url();
    let req_url = config
        .build_route_url(route, &canonical_latest)
        .map_err(|e| e.to_string())?;

    let resp = tokio::time::timeout(
        config.metadata_timeout,
        core_network::send_read(no_redir_client.get(&req_url)),
    )
    .await
    .map_err(|_| "获取最新版本重定向超时".to_string())?
    .map_err(|e| format!("请求最新版本失败 [{}]", core_network::error_kind(&e)))?;

    if !resp.status().is_redirection() {
        return Err(format!(
            "预期 3xx 重定向，实际收到 HTTP {}",
            resp.status().as_u16()
        ));
    }

    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "重定向响应缺少 Location 头".to_string())?;

    let tag_name =
        extract_tag_from_redirect_location(location, &config.repo_owner, &config.repo_name)
            .map_err(|e| e.to_string())?;
    let version = DragonflyVersion::parse(&tag_name, None).map_err(|e| e.to_string())?;

    let sums = fetch_sha256sums(config, route, &tag_name, true).await?;

    let mut assets = Vec::new();
    for (name, sha256) in sums {
        let Ok(canonical_url) = config.release_asset_download_url(&tag_name, &name) else {
            continue;
        };
        assets.push(UpdateAsset {
            name,
            download_url: canonical_url,
            size: 0,
            // B02: Never trust a mirror-supplied digest; official origin verification populates it.
            sha256: if route.is_third_party_mirror() {
                None
            } else {
                Some(sha256)
            },
        });
    }

    Ok(RawReleaseMetadata {
        html_url: config.release_tag_html_url(&tag_name),
        tag_name,
        version,
        release_notes: String::new(),
        published_at: None,
        assets,
    })
}

async fn fetch_sha256sums(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
    tag_name: &str,
    required: bool,
) -> Result<BTreeMap<String, String>, String> {
    let client = config
        .build_http_client(route, true, false)
        .map_err(|e| e.to_string())?;
    let canonical = config.release_sha256sums_url(tag_name);
    let req_url = config
        .build_route_url(route, &canonical)
        .map_err(|e| e.to_string())?;

    let started = tokio::time::Instant::now();
    let resp = tokio::time::timeout(
        config.metadata_timeout,
        core_network::send_read(client.get(&req_url)),
    )
    .await
    .map_err(|_| "获取 SHA256SUMS.txt 超时".to_string())?
    .map_err(|e| {
        format!(
            "获取 SHA256SUMS.txt 失败 [{}]",
            core_network::error_kind(&e)
        )
    })?;

    let status = resp.status();
    if status.as_u16() == 404 && !required {
        return Ok(BTreeMap::new());
    }
    if !status.is_success() {
        return Err(format!("获取 SHA256SUMS.txt 返回 HTTP {}", status.as_u16()));
    }

    let body = read_response_text_bounded(
        resp,
        MAX_SHA256SUMS_BYTES,
        config.metadata_timeout.saturating_sub(started.elapsed()),
        "SHA256SUMS.txt",
    )
    .await?;

    parse_sha256sums(&body).map_err(|e| e.to_string())
}

async fn read_response_text_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
    timeout: Duration,
    label: &str,
) -> Result<String, String> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(format!(
                "{label} 响应体积过大（{cl} 字节，上限 {max_bytes} 字节）"
            ));
        }
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let initial_cap = resp
        .content_length()
        .map(|cl| (cl as usize).min(max_bytes))
        .unwrap_or(4096)
        .min(64 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);

    loop {
        let now = tokio::time::Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            return Err(format!("读取 {label} 响应超时"));
        };
        match tokio::time::timeout(remaining, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(format!("{label} 响应超出体积上限（{max_bytes} 字节）"));
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => break,
            Ok(Err(e)) => {
                return Err(format!(
                    "读取 {label} 响应失败 [{}]",
                    core_network::error_kind(&e)
                ))
            }
            Err(_) => return Err(format!("读取 {label} 响应超时")),
        }
    }

    String::from_utf8(buf).map_err(|e| format!("{label} 响应不是有效的 UTF-8: {e}"))
}

fn is_version_skipped(
    skipped_version: Option<&str>,
    latest_version: DragonflyVersion,
    latest_tag: &str,
) -> bool {
    let Some(raw) = skipped_version.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if raw.eq_ignore_ascii_case(latest_tag) || raw.eq_ignore_ascii_case(&latest_version.to_string())
    {
        return true;
    }
    DragonflyVersion::parse(raw, None)
        .map(|parsed| parsed == latest_version)
        .unwrap_or(false)
}
