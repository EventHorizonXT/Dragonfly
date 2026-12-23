//! Asynchronous HTTP & local-file fetcher for single-repo, multi-repo, and DC subscriptions.

use std::path::{Path, PathBuf};
use std::time::Duration;

use core_model::{AppError, RepoConfig, RepoIndexEntry};
use reqwest::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use tracing::{debug, warn};

use crate::filter::ConfigFilterOptions;
use crate::parser::{parse_subscription_bytes_with_key, ParsedPayload, ParsedSubscription};

/// TVBox / FongMi compatible User-Agent expected by mainstream subscription hosts.
pub const DEFAULT_USER_AGENT: &str = "okhttp/3.15";
const FALLBACK_USER_AGENTS: [&str; 4] = [
    "okhttp/3.12.11",
    "okhttp/5.0.0-alpha.14",
    "okhttp/4.12.0",
    "Mozilla/5.0 (Linux; Android 11) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
];

/// Fetches and parses remote HTTP(S), local file, or inline JSON TVBox / CatVod subscriptions.
#[derive(Clone)]
pub struct ConfigFetcher {
    client: reqwest::Client,
    insecure_client: Option<reqwest::Client>,
    local_client: reqwest::Client,
    custom_client: bool,
}

impl ConfigFetcher {
    /// Creates a new `ConfigFetcher` with the specified request timeout.
    pub fn new(timeout: Duration) -> Result<Self, AppError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|e| AppError::Network(format!("Failed to initialize HTTP client: {e}")))?;
        let insecure_client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .danger_accept_invalid_certs(true)
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .ok();
        let local_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|e| {
                AppError::Network(format!("Failed to initialize local HTTP client: {e}"))
            })?;
        Ok(Self {
            client,
            insecure_client,
            local_client,
            custom_client: false,
        })
    }

    /// Creates a `ConfigFetcher` using a custom `reqwest::Client`.
    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            local_client: client.clone(),
            insecure_client: None,
            client,
            custom_client: true,
        }
    }

    fn client_for(&self, url: &str) -> &reqwest::Client {
        if is_loopback_url(url) {
            &self.local_client
        } else {
            &self.client
        }
    }

    /// Fetches a subscription URL, local file path (`file://`, `/...`, `~/...`, `C:\...`),
    /// or pasted inline JSON config and parses it into either a single repository
    /// or a multi-repo / DC index.
    pub async fn fetch_subscription(
        &self,
        raw_input: &str,
        repo_name: Option<&str>,
        filter_options: &ConfigFilterOptions,
    ) -> Result<ParsedPayload, AppError> {
        let trimmed = strip_surrounding_quotes(raw_input.trim());
        if trimmed.is_empty() {
            return Err(AppError::ConfigParse(
                "订阅地址或配置文件路径不能为空".into(),
            ));
        }

        // 1. Pasted inline raw JSON / JSON5 config text or inline M3U / TXT live playlist
        if trimmed.starts_with('{')
            || trimmed.starts_with("/*")
            || trimmed.starts_with("//")
            || trimmed.starts_with("#EXTM3U")
            || trimmed.contains("#genre#")
        {
            return parse_subscription_bytes_with_key(
                trimmed.as_bytes(),
                Some("application/json"),
                "inline://custom-config.json",
                repo_name.or(Some("粘贴的配置")),
                filter_options,
                None,
            );
        }

        // 2. Local filesystem path (`file://...`, `/path/to/cfg.json`, `~/...`, `C:\...`)
        let (target_spec, aes_key) = split_optional_aes_key(trimmed);
        if let Some(local_path) = resolve_local_config_path(target_spec) {
            return read_local_subscription(
                &local_path,
                repo_name,
                filter_options,
                aes_key.as_deref(),
            );
        }

        // 3. Remote HTTP(S) subscription URL (auto-normalizing missing `http://` scheme)
        let normalized_url = normalize_http_url(target_spec)?;
        debug!(target: "core_config", url = %normalized_url, "Fetching subscription config");

        let first_attempt = self
            .fetch_and_parse_once(
                self.client_for(&normalized_url),
                &normalized_url,
                DEFAULT_USER_AGENT,
                repo_name,
                filter_options,
                aes_key.as_deref(),
            )
            .await;

        match first_attempt {
            Ok(parsed) => Ok(parsed),
            Err(first_err) => {
                if self.custom_client {
                    return Err(first_err);
                }

                // Retry with relaxed TLS if the first error looks like a TLS/cert failure
                // on a non-loopback community mirror.
                if !is_loopback_url(&normalized_url) && is_tls_error(&first_err) {
                    if let Some(ref insecure) = self.insecure_client {
                        warn!(
                            target: "core_config",
                            url = %normalized_url,
                            "TLS handshake failed; retrying subscription fetch with relaxed cert check"
                        );
                        if let Ok(parsed) = self
                            .fetch_and_parse_once(
                                insecure,
                                &normalized_url,
                                DEFAULT_USER_AGENT,
                                repo_name,
                                filter_options,
                                aes_key.as_deref(),
                            )
                            .await
                        {
                            return Ok(parsed);
                        }
                    }
                }

                // If server rejected UA (HTTP 403/406) or served HTML/unparseable decoy body,
                // retry with fallback TVBox / mobile browser UAs.
                if should_retry_with_fallback_ua(&first_err) && !is_loopback_url(&normalized_url) {
                    for ua in FALLBACK_USER_AGENTS {
                        debug!(target: "core_config", url = %normalized_url, ua = %ua, "Retrying subscription with fallback UA");
                        if let Ok(parsed) = self
                            .fetch_and_parse_once(
                                self.client_for(&normalized_url),
                                &normalized_url,
                                ua,
                                repo_name,
                                filter_options,
                                aes_key.as_deref(),
                            )
                            .await
                        {
                            return Ok(parsed);
                        }
                    }
                }

                Err(first_err)
            }
        }
    }

    async fn fetch_and_parse_once(
        &self,
        client: &reqwest::Client,
        url: &str,
        user_agent: &str,
        repo_name: Option<&str>,
        filter_options: &ConfigFilterOptions,
        aes_key: Option<&str>,
    ) -> Result<ParsedPayload, AppError> {
        let resp = client
            .get(url)
            .header(USER_AGENT, user_agent)
            .header(ACCEPT, "*/*")
            .send()
            .await
            .map_err(|e| {
                warn!(target: "core_config", url = %url, error = %e, "Failed to fetch subscription");
                AppError::Network(format!("Request to {url} failed: {e}"))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Network(format!(
                "Subscription HTTP error {status} for {url}"
            )));
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        let bytes = resp.bytes().await.map_err(|e| {
            AppError::Network(format!("Failed to read subscription body from {url}: {e}"))
        })?;

        parse_subscription_bytes_with_key(
            &bytes,
            content_type.as_deref(),
            url,
            repo_name,
            filter_options,
            aes_key,
        )
    }

    /// Fetches a concrete sub-repository selected from a multi-repo index.
    pub async fn fetch_sub_repo(
        &self,
        entry: &RepoIndexEntry,
        filter_options: &ConfigFilterOptions,
    ) -> Result<(String, RepoConfig), AppError> {
        let parsed = self
            .fetch_subscription(&entry.url, Some(&entry.name), filter_options)
            .await?;

        match parsed.subscription {
            ParsedSubscription::SingleRepo(repo) => Ok((parsed.decoded_json, repo)),
            ParsedSubscription::MultiRepo { .. } => Err(AppError::ConfigParse(format!(
                "Sub-repository '{}' ({}) resolved to a nested multi-repo index",
                entry.name, entry.url
            ))),
        }
    }
}

fn read_local_subscription(
    path: &Path,
    repo_name: Option<&str>,
    filter_options: &ConfigFilterOptions,
    aes_key: Option<&str>,
) -> Result<ParsedPayload, AppError> {
    let bytes = std::fs::read(path).map_err(|e| {
        AppError::ConfigParse(format!("读取本地配置文件 '{}' 失败: {e}", path.display()))
    })?;
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let source_url = url::Url::from_file_path(&abs)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| format!("file://{}", abs.display()));
    let inferred_name = abs
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    parse_subscription_bytes_with_key(
        &bytes,
        None,
        &source_url,
        repo_name.or(inferred_name),
        filter_options,
        aes_key,
    )
}

fn strip_surrounding_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].trim()
    } else {
        s
    }
}

/// Splits optional TVBox `;aes_key` suffix appended to a URL or local path
/// (ignoring `;` inside query strings or `md5;` spider patterns).
fn split_optional_aes_key(input: &str) -> (&str, Option<String>) {
    if let Some((before, after)) = input.rsplit_once(';') {
        let key = after.trim();
        let before_t = before.trim();
        if !before_t.is_empty()
            && !key.is_empty()
            && !key.contains('/')
            && !key.contains('?')
            && !before_t.contains('?')
            && !key.contains('=')
        {
            return (before_t, Some(key.to_string()));
        }
    }
    (input, None)
}

fn resolve_local_config_path(input: &str) -> Option<PathBuf> {
    if let Some(rest) = input.strip_prefix("file://") {
        if let Ok(parsed) = url::Url::parse(input) {
            if let Ok(path) = parsed.to_file_path() {
                return Some(path);
            }
        }
        let decoded = rest.replace("%20", " ");
        return Some(PathBuf::from(decoded));
    }
    if let Some(rest) = input.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return Some(PathBuf::from(home).join(rest));
        }
    }
    if input.starts_with('/') || input.starts_with("./") || input.starts_with("../") {
        return Some(PathBuf::from(input));
    }
    // Windows drive letter paths: `C:\...` or `C:/...`
    let bytes = input.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return Some(PathBuf::from(input));
    }
    // Direct existing relative file path without `./`
    if !input.contains("://") && Path::new(input).is_file() {
        return Some(PathBuf::from(input));
    }
    None
}

fn normalize_http_url(input: &str) -> Result<String, AppError> {
    let trimmed = input.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        url::Url::parse(trimmed)
            .map(|u| u.to_string())
            .map_err(|e| AppError::ConfigParse(format!("无效的订阅 URL '{trimmed}': {e}")))
    } else if trimmed.contains("://") {
        Err(AppError::ConfigParse(format!(
            "不支持的订阅协议 '{trimmed}'（仅支持 http://、https:// 或本地 file:// 配置文件）"
        )))
    } else {
        let candidate = format!("http://{trimmed}");
        url::Url::parse(&candidate)
            .map(|u| u.to_string())
            .map_err(|e| AppError::ConfigParse(format!("无效的订阅地址 '{trimmed}': {e}")))
    }
}

fn is_tls_error(err: &AppError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("tls")
        || msg.contains("ssl")
        || msg.contains("cert")
        || msg.contains("handshake")
        || msg.contains("invalidpeer")
}

fn should_retry_with_fallback_ua(err: &AppError) -> bool {
    match err {
        AppError::ConfigParse(_) => true,
        AppError::Network(msg) => {
            msg.contains("403") || msg.contains("406") || msg.contains("412") || msg.contains("503")
        }
        _ => false,
    }
}

fn is_loopback_url(raw: &str) -> bool {
    url::Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1")
}
