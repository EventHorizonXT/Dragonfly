//! Update endpoints, allowlist security checks, HTTP client construction,
//! `SHA256SUMS.txt` parsing, magic-byte validation, and Dragonfly asset matching.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Component, Path};
use std::time::Duration;

use core_model::{AppError, UpdateAsset, UpdateDownloadRoute, UpdatePlatform};
use reqwest::redirect::Policy;
use url::Url;

use crate::version::DragonflyVersion;

pub const DEFAULT_REPO_OWNER: &str = "EventHorizonXT";
pub const DEFAULT_REPO_NAME: &str = "Dragonfly";
pub const DEFAULT_GITHUB_WEB_BASE: &str = "https://github.com";
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
pub const DEFAULT_GH_PROXY_COM_BASE: &str = "https://gh-proxy.com";
pub const DEFAULT_GH_PROXY_NET_BASE: &str = "https://ghproxy.net";
pub const DEFAULT_USER_AGENT: &str = "Dragonfly-Updater/1.0";

/// Runtime configuration for update checking and installer downloading.
///
/// Production code uses [`UpdateServiceConfig::default()`], which strictly enforces HTTPS
/// and the `EventHorizonXT/Dragonfly` GitHub allowlist. Tests may override base URLs and
/// timeouts to exercise every failure mode deterministically against local TCP mock servers.
#[derive(Debug, Clone)]
pub struct UpdateServiceConfig {
    pub repo_owner: String,
    pub repo_name: String,
    pub github_web_base: String,
    pub github_api_base: String,
    pub gh_proxy_com_base: String,
    pub gh_proxy_net_base: String,
    /// Enforces HTTPS on canonical URLs and redirect targets (`true` in production).
    pub require_https: bool,
    /// Disables environment/system HTTP proxies (useful for localhost integration tests).
    pub no_proxy: bool,
    pub connect_timeout: Duration,
    pub header_timeout: Duration,
    pub stall_timeout: Duration,
    pub metadata_timeout: Duration,
    pub enrich_timeout: Duration,
    pub user_agent: String,
}

impl Default for UpdateServiceConfig {
    fn default() -> Self {
        Self {
            repo_owner: DEFAULT_REPO_OWNER.to_string(),
            repo_name: DEFAULT_REPO_NAME.to_string(),
            github_web_base: DEFAULT_GITHUB_WEB_BASE.to_string(),
            github_api_base: DEFAULT_GITHUB_API_BASE.to_string(),
            gh_proxy_com_base: DEFAULT_GH_PROXY_COM_BASE.to_string(),
            gh_proxy_net_base: DEFAULT_GH_PROXY_NET_BASE.to_string(),
            require_https: true,
            no_proxy: false,
            connect_timeout: Duration::from_secs(10),
            header_timeout: Duration::from_secs(15),
            stall_timeout: Duration::from_secs(15),
            metadata_timeout: Duration::from_secs(12),
            enrich_timeout: Duration::from_secs(4),
            user_agent: DEFAULT_USER_AGENT.to_string(),
        }
    }
}

impl UpdateServiceConfig {
    /// Canonical GitHub REST API URL for the latest release.
    pub fn api_latest_release_url(&self) -> String {
        format!(
            "{}/repos/{}/{}/releases/latest",
            self.github_api_base.trim_end_matches('/'),
            self.repo_owner,
            self.repo_name
        )
    }

    /// Canonical GitHub web URL for the latest release redirect.
    pub fn web_latest_release_url(&self) -> String {
        format!(
            "{}/{}/{}/releases/latest",
            self.github_web_base.trim_end_matches('/'),
            self.repo_owner,
            self.repo_name
        )
    }

    /// Canonical GitHub HTML URL for a specific release tag.
    pub fn release_tag_html_url(&self, tag: &str) -> String {
        format!(
            "{}/{}/{}/releases/tag/{}",
            self.github_web_base.trim_end_matches('/'),
            self.repo_owner,
            self.repo_name,
            tag
        )
    }

    /// Canonical GitHub release asset download URL after validating `asset_name`.
    pub fn release_asset_download_url(
        &self,
        tag: &str,
        asset_name: &str,
    ) -> Result<String, AppError> {
        let safe_name = validate_safe_asset_name(asset_name)?;
        let url = format!(
            "{}/{}/{}/releases/download/{}/{}",
            self.github_web_base.trim_end_matches('/'),
            self.repo_owner,
            self.repo_name,
            tag,
            safe_name
        );
        self.validate_canonical_github_url(&url)?;
        Ok(url)
    }

    /// Canonical GitHub URL for a release's `SHA256SUMS.txt`.
    pub fn release_sha256sums_url(&self, tag: &str) -> String {
        format!(
            "{}/{}/{}/releases/download/{}/SHA256SUMS.txt",
            self.github_web_base.trim_end_matches('/'),
            self.repo_owner,
            self.repo_name,
            tag
        )
    }

    /// Validates that `raw_url` is a canonical official GitHub URL belonging strictly to
    /// `{repo_owner}/{repo_name}` (either web or API host) and uses HTTPS when required.
    pub fn validate_canonical_github_url(&self, raw_url: &str) -> Result<Url, AppError> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| AppError::ConfigParse(format!("Invalid update URL '{raw_url}': {e}")))?;

        let scheme = parsed.scheme();
        if self.require_https {
            if scheme != "https" {
                return Err(AppError::ConfigParse(format!(
                    "Update URL must use HTTPS: '{raw_url}'"
                )));
            }
        } else if scheme != "https" && scheme != "http" {
            return Err(AppError::ConfigParse(format!(
                "Unsupported update URL scheme '{scheme}'"
            )));
        }

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(AppError::ConfigParse(
                "Update URL must not contain credentials".into(),
            ));
        }

        if parsed
            .path_segments()
            .map(|mut segs| segs.any(|s| s == "." || s == ".."))
            .unwrap_or(false)
        {
            return Err(AppError::ConfigParse(
                "Update URL must not contain relative path traversal segments".into(),
            ));
        }

        let web_base = Url::parse(&self.github_web_base)
            .map_err(|e| AppError::ConfigParse(format!("Invalid github_web_base config: {e}")))?;
        let api_base = Url::parse(&self.github_api_base)
            .map_err(|e| AppError::ConfigParse(format!("Invalid github_api_base config: {e}")))?;

        let path_lower = parsed.path().to_ascii_lowercase();
        let web_prefix = format!(
            "/{}/{}/",
            self.repo_owner.to_ascii_lowercase(),
            self.repo_name.to_ascii_lowercase()
        );
        let api_prefix = format!(
            "/repos/{}/{}/",
            self.repo_owner.to_ascii_lowercase(),
            self.repo_name.to_ascii_lowercase()
        );

        let same_web_origin = same_host_and_port(&parsed, &web_base);
        let same_api_origin = same_host_and_port(&parsed, &api_base);

        if (same_web_origin && path_lower.starts_with(&web_prefix))
            || (same_api_origin && path_lower.starts_with(&api_prefix))
        {
            return Ok(parsed);
        }

        Err(AppError::ConfigParse(format!(
            "Update URL '{raw_url}' is outside the allowed repository ({}/{})",
            self.repo_owner, self.repo_name
        )))
    }

    /// Rewrites a validated canonical GitHub URL for `route`.
    pub fn build_route_url(
        &self,
        route: UpdateDownloadRoute,
        canonical_url: &str,
    ) -> Result<String, AppError> {
        let validated = self.validate_canonical_github_url(canonical_url)?;
        let canonical = validated.as_str();
        match route {
            UpdateDownloadRoute::GithubDirect => Ok(canonical.to_string()),
            UpdateDownloadRoute::GhProxyCom => Ok(format!(
                "{}/{}",
                self.gh_proxy_com_base.trim_end_matches('/'),
                canonical
            )),
            UpdateDownloadRoute::GhProxyNet => Ok(format!(
                "{}/{}",
                self.gh_proxy_net_base.trim_end_matches('/'),
                canonical
            )),
        }
    }

    /// Builds a hardened `reqwest::Client` for `route`.
    ///
    /// - Enforces `connect_timeout` (no global body timeout so large downloads don't abort).
    /// - When `route == UpdateDownloadRoute::GithubDirect` and `require_https` is true, restricts
    ///   redirect targets to official HTTPS GitHub / GitHub CDN hosts (`github.com`,
    ///   `api.github.com`, `*.github.com`, `*.githubusercontent.com`, plus configured GitHub
    ///   base origins) and rejects any non-HTTPS or third-party host.
    /// - Explicitly blocks redirects to any configured proxy mirror host (`gh-proxy.com`,
    ///   `ghproxy.net`) on `GithubDirect`.
    /// - When `require_https` is true, blocks HTTPS -> HTTP downgrade redirects on all routes.
    pub fn build_http_client(
        &self,
        route: UpdateDownloadRoute,
        follow_redirects: bool,
        disable_compression: bool,
    ) -> Result<reqwest::Client, AppError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(self.connect_timeout)
            .user_agent(&self.user_agent);

        if self.no_proxy {
            builder = builder.no_proxy();
        }
        if disable_compression {
            builder = builder.no_gzip().no_deflate().no_brotli();
        }

        if follow_redirects {
            let require_https = self.require_https;
            let strict_direct = route == UpdateDownloadRoute::GithubDirect;
            let blocked_hosts = if strict_direct {
                collect_proxy_hosts(&self.gh_proxy_com_base, &self.gh_proxy_net_base)
            } else {
                Vec::new()
            };
            let allowed_direct_origins = if strict_direct {
                collect_origin_hosts(&self.github_web_base, &self.github_api_base)
            } else {
                Vec::new()
            };

            let policy = Policy::custom(move |attempt| {
                if attempt.previous().len() >= 10 {
                    return attempt.error("too many redirects");
                }
                let next_url = attempt.url();
                if require_https && next_url.scheme() != "https" {
                    return attempt.error("refusing non-HTTPS redirect during update");
                }
                if strict_direct {
                    if let Err(reason) = validate_strict_direct_redirect(
                        next_url,
                        require_https,
                        &allowed_direct_origins,
                        &blocked_hosts,
                    ) {
                        return attempt.error(reason);
                    }
                }
                attempt.follow()
            });
            builder = builder.redirect(policy);
        } else {
            builder = builder.redirect(Policy::none());
        }

        builder
            .build()
            .map_err(|e| AppError::Network(format!("Failed to build update HTTP client: {e}")))
    }

    /// Evaluates whether `redirect_url` is permitted under `github_direct` strict redirect rules.
    pub fn is_allowed_strict_direct_redirect(&self, redirect_url: &Url) -> bool {
        let blocked = collect_proxy_hosts(&self.gh_proxy_com_base, &self.gh_proxy_net_base);
        let allowed = collect_origin_hosts(&self.github_web_base, &self.github_api_base);
        validate_strict_direct_redirect(redirect_url, self.require_https, &allowed, &blocked)
            .is_ok()
    }
}

fn validate_strict_direct_redirect(
    next_url: &Url,
    require_https: bool,
    allowed_origins: &[(String, Option<u16>)],
    blocked_hosts: &[(String, Option<u16>)],
) -> Result<(), &'static str> {
    if require_https && next_url.scheme() != "https" {
        return Err("refusing non-HTTPS redirect on github_direct route");
    }
    let Some(host) = next_url.host_str() else {
        return Err("refusing redirect without host on github_direct route");
    };
    let host_lower = host.to_ascii_lowercase();
    let port = next_url.port_or_known_default();

    for (blocked_host, blocked_port) in blocked_hosts {
        let host_matches =
            host_lower == *blocked_host || host_lower.ends_with(&format!(".{blocked_host}"));
        let port_matches = match blocked_port {
            Some(bp) => port == Some(*bp),
            None => true,
        };
        if host_matches && port_matches {
            return Err("refusing redirect to third-party proxy on github_direct route");
        }
    }

    if require_https {
        let is_official_github = host_lower == "github.com"
            || host_lower == "api.github.com"
            || host_lower.ends_with(".github.com")
            || host_lower == "githubusercontent.com"
            || host_lower.ends_with(".githubusercontent.com");
        let is_configured_origin = allowed_origins
            .iter()
            .any(|(ah, ap)| host_lower == *ah && ap.is_none_or(|expected| port == Some(expected)));
        if !is_official_github && !is_configured_origin {
            return Err("refusing redirect outside official GitHub hosts on github_direct route");
        }
    }

    Ok(())
}

fn same_host_and_port(a: &Url, b: &Url) -> bool {
    let host_a = a.host_str().map(|h| h.to_ascii_lowercase());
    let host_b = b.host_str().map(|h| h.to_ascii_lowercase());
    host_a.is_some() && host_a == host_b && a.port_or_known_default() == b.port_or_known_default()
}

fn collect_origin_hosts(web_base: &str, api_base: &str) -> Vec<(String, Option<u16>)> {
    let mut origins = Vec::new();
    for base in [web_base, api_base] {
        if let Ok(url) = Url::parse(base) {
            if let Some(host) = url.host_str() {
                let entry = (host.to_ascii_lowercase(), url.port_or_known_default());
                if !origins.contains(&entry) {
                    origins.push(entry);
                }
            }
        }
    }
    origins
}

fn collect_proxy_hosts(proxy_com_base: &str, proxy_net_base: &str) -> Vec<(String, Option<u16>)> {
    let mut hosts = vec![
        ("gh-proxy.com".to_string(), None),
        ("ghproxy.net".to_string(), None),
    ];
    for base in [proxy_com_base, proxy_net_base] {
        if let Ok(url) = Url::parse(base) {
            if let Some(host) = url.host_str() {
                let h = host.to_ascii_lowercase();
                if h != "gh-proxy.com" && h != "ghproxy.net" {
                    hosts.push((h, url.port_or_known_default()));
                }
            }
        }
    }
    hosts
}

/// Validates that `name` is a single safe basename with no path traversal or special characters.
pub fn validate_safe_asset_name(name: &str) -> Result<&str, AppError> {
    if name.is_empty() || name == "." || name == ".." || name.starts_with('.') {
        return Err(AppError::ConfigParse(format!(
            "Unsafe release asset filename '{name}'"
        )));
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains(':')
        || name.contains('?')
        || name.contains('#')
        || name.contains("..")
        || name.chars().any(|c| c.is_control())
    {
        return Err(AppError::ConfigParse(format!(
            "Unsafe release asset filename '{name}'"
        )));
    }
    let path = Path::new(name);
    let mut comps = path.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(os)), None) if os == OsStr::new(name) => Ok(name),
        _ => Err(AppError::ConfigParse(format!(
            "Unsafe release asset filename '{name}'"
        ))),
    }
}

/// Normalizes and validates a 64-char hexadecimal SHA-256 string.
pub fn normalize_sha256_hex(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::ConfigParse(format!(
            "Invalid SHA-256 hex digest '{trimmed}'"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Parses a `SHA256SUMS.txt` manifest into a `filename -> lowercase_sha256` map.
///
/// Rejects HTML error pages and files containing zero valid SHA-256 records.
pub fn parse_sha256sums(body: &str) -> Result<BTreeMap<String, String>, AppError> {
    let clean = body.strip_prefix('\u{FEFF}').unwrap_or(body);
    if looks_like_html_bytes(clean.as_bytes()) {
        return Err(AppError::ConfigParse(
            "SHA256SUMS.txt response appears to be HTML instead of checksums".into(),
        ));
    }

    let mut map = BTreeMap::new();
    for raw_line in clean.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash_part, rest)) = split_first_whitespace(line) else {
            continue;
        };
        let Ok(hash) = normalize_sha256_hex(hash_part) else {
            continue;
        };
        let mut filename = rest.trim_start();
        if let Some(stripped) = filename.strip_prefix('*') {
            filename = stripped;
        }
        if let Some(stripped) = filename.strip_prefix("./") {
            filename = stripped;
        }
        let filename = filename.trim();
        if let Ok(safe) = validate_safe_asset_name(filename) {
            map.insert(safe.to_string(), hash);
        }
    }

    if map.is_empty() {
        return Err(AppError::ConfigParse(
            "SHA256SUMS.txt contained no valid checksum entries".into(),
        ));
    }
    Ok(map)
}

fn split_first_whitespace(s: &str) -> Option<(&str, &str)> {
    let idx = s.find(char::is_whitespace)?;
    Some((&s[..idx], &s[idx..]))
}

/// Extracts and validates the Dragonfly CalVer release tag from a `releases/latest` 3xx
/// `Location` header (handles direct GitHub, `ghproxy.net` `/https://github.com/...`, and
/// proxy-prefixed redirect URLs).
pub fn extract_tag_from_redirect_location(
    location: &str,
    owner: &str,
    repo: &str,
) -> Result<String, AppError> {
    let stripped = location
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');

    let marker = format!(
        "/{}/{}/releases/tag/",
        owner.to_ascii_lowercase(),
        repo.to_ascii_lowercase()
    );
    let lowered = stripped.to_ascii_lowercase();
    let idx = lowered.find(&marker).ok_or_else(|| {
        AppError::ConfigParse(format!(
            "Redirect location '{location}' does not contain '{marker}'"
        ))
    })?;
    let tag = &stripped[idx + marker.len()..];
    if tag.is_empty() || tag.contains('/') {
        return Err(AppError::ConfigParse(format!(
            "Malformed release tag segment in redirect location '{location}'"
        )));
    }
    // Validate strict Dragonfly CalVer syntax
    DragonflyVersion::parse(tag, None)?;
    Ok(tag.to_string())
}

/// Matches the appropriate release artifact for `platform` from a release's asset list.
pub fn match_platform_asset(
    platform: UpdatePlatform,
    assets: &[UpdateAsset],
) -> Option<UpdateAsset> {
    let lower_name = |a: &&UpdateAsset| a.name.to_ascii_lowercase();
    match platform {
        UpdatePlatform::MacosArm64 => assets
            .iter()
            .find(|a| lower_name(a).ends_with("-macos-arm64.dmg"))
            .cloned(),
        UpdatePlatform::WindowsX64Setup => assets
            .iter()
            .find(|a| {
                let n = lower_name(a);
                n.starts_with("dragonfly-setup-") && n.ends_with("-windows-x64.exe")
            })
            .cloned(),
        UpdatePlatform::WindowsX64Portable => assets
            .iter()
            .find(|a| {
                let n = lower_name(a);
                n.starts_with("dragonfly-portable-") && n.ends_with("-windows-x64.zip")
            })
            .cloned(),
        UpdatePlatform::IosUniversal => assets
            .iter()
            .find(|a| lower_name(a).ends_with("-ios-universal.ipa"))
            .cloned(),
        UpdatePlatform::AndroidMobile => assets
            .iter()
            .find(|a| {
                let n = lower_name(a);
                n.starts_with("dragonfly-mobile-") && n.ends_with(".apk")
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    let n = lower_name(a);
                    !n.starts_with("dragonfly-tv-") && n.ends_with("-android-arm64.apk")
                })
            })
            .cloned(),
        UpdatePlatform::AndroidTvUniversal => assets
            .iter()
            .find(|a| {
                let n = lower_name(a);
                n.starts_with("dragonfly-tv-") && n.ends_with(".apk")
            })
            .cloned(),
        UpdatePlatform::HarmonyOs => None,
        UpdatePlatform::LinuxX64 => assets
            .iter()
            .find(|a| {
                let n = lower_name(a);
                n.ends_with("-linux-x64.appimage")
                    || n.ends_with("-linux-x64.tar.gz")
                    || n.ends_with("-linux-x64.deb")
            })
            .cloned(),
    }
}

/// Returns `true` if the given `Content-Type` header indicates an HTML/XHTML page.
pub fn is_html_content_type(content_type: &str) -> bool {
    let ct = content_type.trim().to_ascii_lowercase();
    ct.starts_with("text/html") || ct.starts_with("application/xhtml")
}

/// Returns `true` if `head` starts with an HTML/XML document signature (after optional UTF-8 BOM
/// and leading ASCII whitespace).
pub fn looks_like_html_bytes(head: &[u8]) -> bool {
    let mut slice = head;
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        slice = &slice[3..];
    }
    while let Some(&b) = slice.first() {
        if b.is_ascii_whitespace() {
            slice = &slice[1..];
        } else {
            break;
        }
    }
    if slice.is_empty() {
        return false;
    }
    let prefix_len = slice.len().min(16);
    let prefix: Vec<u8> = slice[..prefix_len]
        .iter()
        .map(u8::to_ascii_lowercase)
        .collect();
    prefix.starts_with(b"<html")
        || prefix.starts_with(b"<!doc")
        || prefix.starts_with(b"<head")
        || prefix.starts_with(b"<?xml")
        || prefix.starts_with(b"<script")
        || prefix.starts_with(b"<body")
}

/// Validates binary installer magic bytes against the expected file extension.
pub fn validate_magic_bytes(asset_name: &str, head: &[u8]) -> Result<(), String> {
    if head.is_empty() {
        return Err("安装包内容为空".into());
    }
    if looks_like_html_bytes(head) {
        return Err("文件内容为 HTML/XML 页面而非有效安装包".into());
    }

    let lower = asset_name.to_ascii_lowercase();
    if lower.ends_with(".apk") || lower.ends_with(".zip") || lower.ends_with(".ipa") {
        if head.len() < 4 || &head[..4] != b"PK\x03\x04" {
            return Err(format!(
                "安装包文件头校验失败：'{asset_name}' 缺少 ZIP/PK 魔数"
            ));
        }
    } else if lower.ends_with(".exe") && (head.len() < 2 || &head[..2] != b"MZ") {
        return Err(format!(
            "安装包文件头校验失败：'{asset_name}' 缺少 PE/MZ 魔数"
        ));
    }
    // `.dmg` and other binary types are verified as non-empty and non-HTML above.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_url_allowlist_and_proxy_rewriting() {
        let cfg = UpdateServiceConfig::default();

        let good_web = "https://github.com/EventHorizonXT/Dragonfly/releases/download/v26.12.25_fix1/Dragonfly-26.12.25_fix1-macos-arm64.dmg";
        let good_api = "https://api.github.com/repos/EventHorizonXT/Dragonfly/releases/latest";

        assert!(cfg.validate_canonical_github_url(good_web).is_ok());
        assert!(cfg.validate_canonical_github_url(good_api).is_ok());

        assert_eq!(
            cfg.build_route_url(UpdateDownloadRoute::GhProxyCom, good_web)
                .unwrap(),
            format!("https://gh-proxy.com/{good_web}")
        );
        assert_eq!(
            cfg.build_route_url(UpdateDownloadRoute::GhProxyNet, good_web)
                .unwrap(),
            format!("https://ghproxy.net/{good_web}")
        );
        assert_eq!(
            cfg.build_route_url(UpdateDownloadRoute::GithubDirect, good_web)
                .unwrap(),
            good_web
        );

        // Reject HTTP, wrong repo, wrong host, traversal, credentials
        for bad in [
            "http://github.com/EventHorizonXT/Dragonfly/releases/latest",
            "https://github.com/OtherUser/Dragonfly/releases/latest",
            "https://evil.example.com/EventHorizonXT/Dragonfly/releases/latest",
            "https://api.github.com/repos/OtherUser/Dragonfly/releases/latest",
            "https://user:pass@github.com/EventHorizonXT/Dragonfly/releases/latest",
            "https://github.com/EventHorizonXT/Dragonfly/../Other/releases/latest",
        ] {
            assert!(
                cfg.validate_canonical_github_url(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn safe_asset_name_rejects_path_traversal() {
        assert!(validate_safe_asset_name("Dragonfly-26.12.25_fix1-macos-arm64.dmg").is_ok());
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "../evil.dmg",
            "sub/file.apk",
            "sub\\file.exe",
            "file\0.apk",
            "C:evil.exe",
            "evil.apk?x=1",
        ] {
            assert!(
                validate_safe_asset_name(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn parse_sha256sums_and_match_all_six_dragonfly_assets() {
        let manifest = "\u{FEFF}\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Dragonfly-26.12.25_fix1-macos-arm64.dmg\r\n\
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *Dragonfly-Setup-26.12.25_fix1-windows-x64.exe\n\
cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  ./Dragonfly-Portable-26.12.25_fix1-windows-x64.zip\n\
dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd  Dragonfly-26.12.25_fix1-ios-universal.ipa\n\
eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee  Dragonfly-Mobile-26.12.25_fix1-android.apk\n\
FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF  Dragonfly-TV-26.12.25_fix1-android-universal.apk\n\
0000000000000000000000000000000000000000000000000000000000000000  ../evil-traversal.apk\n";

        let sums = parse_sha256sums(manifest).unwrap();
        assert_eq!(sums.len(), 6);
        assert!(!sums.contains_key("../evil-traversal.apk"));
        assert_eq!(
            sums.get("Dragonfly-TV-26.12.25_fix1-android-universal.apk")
                .map(String::as_str),
            Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff")
        );

        let assets: Vec<UpdateAsset> = sums
            .iter()
            .map(|(name, sha)| UpdateAsset {
                name: name.clone(),
                download_url: format!(
                    "https://github.com/EventHorizonXT/Dragonfly/releases/download/v26.12.25_fix1/{name}"
                ),
                size: 1024,
                sha256: Some(sha.clone()),
            })
            .collect();

        assert_eq!(
            match_platform_asset(UpdatePlatform::MacosArm64, &assets)
                .unwrap()
                .name,
            "Dragonfly-26.12.25_fix1-macos-arm64.dmg"
        );
        assert_eq!(
            match_platform_asset(UpdatePlatform::WindowsX64Setup, &assets)
                .unwrap()
                .name,
            "Dragonfly-Setup-26.12.25_fix1-windows-x64.exe"
        );
        assert_eq!(
            match_platform_asset(UpdatePlatform::WindowsX64Portable, &assets)
                .unwrap()
                .name,
            "Dragonfly-Portable-26.12.25_fix1-windows-x64.zip"
        );
        assert_eq!(
            match_platform_asset(UpdatePlatform::IosUniversal, &assets)
                .unwrap()
                .name,
            "Dragonfly-26.12.25_fix1-ios-universal.ipa"
        );
        assert_eq!(
            match_platform_asset(UpdatePlatform::AndroidMobile, &assets)
                .unwrap()
                .name,
            "Dragonfly-Mobile-26.12.25_fix1-android.apk"
        );
        assert_eq!(
            match_platform_asset(UpdatePlatform::AndroidTvUniversal, &assets)
                .unwrap()
                .name,
            "Dragonfly-TV-26.12.25_fix1-android-universal.apk"
        );
        assert!(match_platform_asset(UpdatePlatform::HarmonyOs, &assets).is_none());
        assert!(match_platform_asset(UpdatePlatform::LinuxX64, &assets).is_none());

        assert!(parse_sha256sums("<html><body>502 Bad Gateway</body></html>").is_err());
    }

    #[test]
    fn extract_redirect_tag_handles_direct_and_proxy_locations() {
        for loc in [
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1",
            "/https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1",
            "https://ghproxy.net/https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1/",
            "/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1?ref=latest",
        ] {
            assert_eq!(
                extract_tag_from_redirect_location(loc, "EventHorizonXT", "Dragonfly").unwrap(),
                "v26.12.25_fix1"
            );
        }
        assert!(extract_tag_from_redirect_location(
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/invalid-tag",
            "EventHorizonXT",
            "Dragonfly"
        )
        .is_err());
    }

    #[test]
    fn magic_bytes_validation() {
        assert!(validate_magic_bytes("app.apk", b"PK\x03\x04rest").is_ok());
        assert!(validate_magic_bytes("app.zip", b"PK\x03\x04rest").is_ok());
        assert!(validate_magic_bytes("app.ipa", b"PK\x03\x04rest").is_ok());
        assert!(validate_magic_bytes("app.apk", b"NOTAZIP").is_err());

        assert!(validate_magic_bytes("setup.exe", b"MZ\x90\x00").is_ok());
        assert!(validate_magic_bytes("setup.exe", b"PK\x03\x04").is_err());

        assert!(validate_magic_bytes("app.dmg", b"koly\x00\x01\x02").is_ok());
        assert!(validate_magic_bytes("app.dmg", b"  <!DOCTYPE html><html>").is_err());
        assert!(validate_magic_bytes("app.dmg", b"<?xml version=\"1.0\"?>").is_err());
        assert!(validate_magic_bytes("app.dmg", b"").is_err());
    }

    #[test]
    fn strict_direct_redirect_allowlists_official_github_hosts_only() {
        let cfg = UpdateServiceConfig::default();

        for allowed in [
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1",
            "https://api.github.com/repos/EventHorizonXT/Dragonfly/releases/latest",
            "https://codeload.github.com/EventHorizonXT/Dragonfly/zip/main",
            "https://objects.githubusercontent.com/github-production-release-asset/foo",
            "https://release-assets.githubusercontent.com/github-production-release-asset/foo",
        ] {
            let url = Url::parse(allowed).unwrap();
            assert!(
                cfg.is_allowed_strict_direct_redirect(&url),
                "expected '{allowed}' to be allowed on github_direct"
            );
        }

        for rejected in [
            "http://github.com/EventHorizonXT/Dragonfly/releases/latest",
            "http://objects.githubusercontent.com/foo",
            "https://gh-proxy.com/https://github.com/EventHorizonXT/Dragonfly/releases/latest",
            "https://ghproxy.net/https://github.com/EventHorizonXT/Dragonfly/releases/latest",
            "https://evil.example.com/Dragonfly.dmg",
            "https://notgithub.com/foo",
            "https://fakegithubusercontent.com/foo",
            "https://github.com.evil.com/foo",
        ] {
            let url = Url::parse(rejected).unwrap();
            assert!(
                !cfg.is_allowed_strict_direct_redirect(&url),
                "expected '{rejected}' to be rejected on github_direct"
            );
        }
    }
}
