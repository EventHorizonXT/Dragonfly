//! Lightweight external subtitle cue parser (SRT, WebVTT, ASS/SSA), archive extractor
//! (GZIP / ZIP), timing-offset resolver, and in-app online subtitle search engine.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::time::Duration;

use core_model::{AppError, OnlineSubtitleResult};
use flate2::read::{DeflateDecoder, GzDecoder};
use regex::Regex;
use serde_json::Value;

const MAX_SUBTITLE_BYTES: usize = 8 * 1024 * 1024; // 8 MiB safety cap
const MAX_ONLINE_SEARCH_BODY_BYTES: usize = 2 * 1024 * 1024; // 2 MiB search / detail cap
const OPENSUBTITLES_UA: &str = "VLSub 0.11.1";
const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// A single timed subtitle cue ready for real-time overlay rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Strictly unpacks GZIP / ZIP archives with explicit overflow rejection (H13) and decodes UTF-8,
/// UTF-16LE/BE, or GB18030 without silent truncation into partial cues.
pub fn decode_subtitle_bytes_checked(bytes: &[u8]) -> Result<String, AppError> {
    if bytes.len() > MAX_SUBTITLE_BYTES {
        return Err(AppError::ConfigParse(format!(
            "字幕文件超过 {} MiB 安全上限",
            MAX_SUBTITLE_BYTES / (1024 * 1024)
        )));
    }
    let unpacked = unpack_subtitle_archive_checked(bytes)?;
    let data = unpacked.as_slice();
    if let Some(rest) = data.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(rest).into_owned());
    }
    if let Some(rest) = data.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(rest);
        return Ok(cow.into_owned());
    }
    if let Some(rest) = data.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(rest);
        return Ok(cow.into_owned());
    }
    if let Ok(utf8) = std::str::from_utf8(data) {
        return Ok(utf8.to_owned());
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(data);
    Ok(cow.into_owned())
}

/// Transparently unpacks GZIP (`.gz`) or ZIP (`.zip`, picking the best Chinese/ASS/SRT/VTT entry)
/// and decodes raw subtitle bytes supporting UTF-8 (with/without BOM), UTF-16LE/BE BOM,
/// and Chinese legacy GBK / GB2312 / GB18030 encodings without mojibake.
pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    decode_subtitle_bytes_checked(bytes).unwrap_or_default()
}

fn unpack_subtitle_archive_checked(bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    if bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B {
        let mut out = Vec::new();
        let mut dec = GzDecoder::new(bytes).take((MAX_SUBTITLE_BYTES + 1) as u64);
        if dec.read_to_end(&mut out).is_ok() {
            if out.len() > MAX_SUBTITLE_BYTES {
                return Err(AppError::ConfigParse(format!(
                    "GZIP 字幕解压后超过 {} MiB 安全上限",
                    MAX_SUBTITLE_BYTES / (1024 * 1024)
                )));
            }
            if !out.is_empty() {
                return Ok(out);
            }
        }
    }
    if bytes.len() >= 30
        && bytes[0] == b'P'
        && bytes[1] == b'K'
        && bytes[2] == 0x03
        && bytes[3] == 0x04
    {
        if let Some(extracted) = extract_best_subtitle_from_zip_checked(bytes)? {
            return Ok(extracted);
        }
    }
    Ok(bytes.to_vec())
}

/// Minimal, zip-bomb-safe ZIP reader (Stored + Deflate) choosing the highest-ranked subtitle file.
fn extract_best_subtitle_from_zip_checked(zip: &[u8]) -> Result<Option<Vec<u8>>, AppError> {
    // Locate End of Central Directory (EOCD) signature 0x06054b50 from the tail.
    let min_eocd = zip.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut i = zip.len().saturating_sub(22);
    loop {
        if zip.get(i..i + 4) == Some(&[0x50, 0x4B, 0x05, 0x06]) {
            eocd_pos = Some(i);
            break;
        }
        if i <= min_eocd || i == 0 {
            break;
        }
        i -= 1;
    }
    let Some(eocd) = eocd_pos else {
        return Ok(None);
    };
    let Some(cd_size) = zip
        .get(eocd + 12..eocd + 16)
        .and_then(|s| s.try_into().ok())
        .map(|b| u32::from_le_bytes(b) as usize)
    else {
        return Ok(None);
    };
    let Some(cd_off) = zip
        .get(eocd + 16..eocd + 20)
        .and_then(|s| s.try_into().ok())
        .map(|b| u32::from_le_bytes(b) as usize)
    else {
        return Ok(None);
    };
    let Some(cd_end) = cd_off.checked_add(cd_size).map(|end| end.min(zip.len())) else {
        return Ok(None);
    };

    let mut best_score: i32 = i32::MIN;
    let mut best_entry: Option<(u16, usize, usize)> = None; // (method, local_off, comp_size)
    let mut pos = cd_off;
    while pos + 46 <= cd_end {
        if zip.get(pos..pos + 4) != Some(&[0x50, 0x4B, 0x01, 0x02]) {
            break;
        }
        let method = u16::from_le_bytes([zip[pos + 10], zip[pos + 11]]);
        let comp_size =
            u32::from_le_bytes([zip[pos + 20], zip[pos + 21], zip[pos + 22], zip[pos + 23]])
                as usize;
        let name_len = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([zip[pos + 30], zip[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([zip[pos + 32], zip[pos + 33]]) as usize;
        let local_off =
            u32::from_le_bytes([zip[pos + 42], zip[pos + 43], zip[pos + 44], zip[pos + 45]])
                as usize;
        let name_end = pos + 46 + name_len;
        if name_end > cd_end {
            break;
        }
        let name = String::from_utf8_lossy(&zip[pos + 46..name_end]);
        let score = score_zip_subtitle_name(&name);
        if score > 0 && (method == 0 || method == 8) && score > best_score {
            best_score = score;
            best_entry = Some((method, local_off, comp_size));
        }
        pos = name_end + extra_len + comment_len;
    }

    let Some((method, local_off, comp_size)) = best_entry else {
        return Ok(None);
    };
    if zip.get(local_off..local_off + 4) != Some(&[0x50, 0x4B, 0x03, 0x04]) {
        return Ok(None);
    }
    let Some(l_name_len) = zip
        .get(local_off + 26..local_off + 28)
        .and_then(|s| s.try_into().ok())
        .map(|b| u16::from_le_bytes(b) as usize)
    else {
        return Ok(None);
    };
    let Some(l_extra_len) = zip
        .get(local_off + 28..local_off + 30)
        .and_then(|s| s.try_into().ok())
        .map(|b| u16::from_le_bytes(b) as usize)
    else {
        return Ok(None);
    };
    let Some(data_start) = local_off
        .checked_add(30)
        .and_then(|v| v.checked_add(l_name_len))
        .and_then(|v| v.checked_add(l_extra_len))
    else {
        return Ok(None);
    };
    let Some(data_end) = data_start.checked_add(comp_size).map(|v| v.min(zip.len())) else {
        return Ok(None);
    };
    let Some(payload) = zip.get(data_start..data_end) else {
        return Ok(None);
    };
    if method == 0 {
        if payload.len() > MAX_SUBTITLE_BYTES {
            return Err(AppError::ConfigParse(format!(
                "ZIP 内字幕超过 {} MiB 安全上限",
                MAX_SUBTITLE_BYTES / (1024 * 1024)
            )));
        }
        return Ok(Some(payload.to_vec()));
    }
    let mut out = Vec::new();
    let mut dec = DeflateDecoder::new(payload).take((MAX_SUBTITLE_BYTES + 1) as u64);
    if dec.read_to_end(&mut out).is_err() {
        return Ok(None);
    }
    if out.len() > MAX_SUBTITLE_BYTES {
        return Err(AppError::ConfigParse(format!(
            "ZIP 字幕解压后超过 {} MiB 安全上限",
            MAX_SUBTITLE_BYTES / (1024 * 1024)
        )));
    }
    Ok((!out.is_empty()).then_some(out))
}

fn score_zip_subtitle_name(name: &str) -> i32 {
    let low = name.to_ascii_lowercase();
    if low.starts_with("__macosx/") || low.ends_with('/') {
        return 0;
    }
    let base = if low.ends_with(".ass") || low.ends_with(".ssa") {
        40
    } else if low.ends_with(".srt") {
        35
    } else if low.ends_with(".vtt") {
        30
    } else {
        return 0;
    };
    let mut bonus = 0;
    if low.contains("chs")
        || low.contains("简体")
        || low.contains("简中")
        || low.contains("sc")
        || low.contains("zh-cn")
    {
        bonus += 30;
    } else if low.contains("双语")
        || low.contains("中英")
        || low.contains("zh")
        || low.contains("chi")
    {
        bonus += 22;
    } else if low.contains("cht") || low.contains("繁") || low.contains("zh-tw") {
        bonus += 15;
    }
    base + bonus
}

async fn read_http_bytes_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, AppError> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(AppError::ConfigParse(format!(
                "{label} 超过 {} MiB 安全上限",
                max_bytes / (1024 * 1024)
            )));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Network(format!("读取{label}失败: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::ConfigParse(format!(
                "{label} 超过 {} MiB 安全上限",
                max_bytes / (1024 * 1024)
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn read_local_subtitle_bounded(path: &str, max_bytes: usize) -> Result<Vec<u8>, AppError> {
    let meta =
        std::fs::metadata(path).map_err(|e| AppError::Storage(format!("读取本地字幕失败: {e}")))?;
    if meta.len() > max_bytes as u64 {
        return Err(AppError::ConfigParse(format!(
            "本地字幕文件超过 {} MiB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| AppError::Storage(format!("读取本地字幕失败: {e}")))?;
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| AppError::Storage(format!("读取本地字幕失败: {e}")))?;
    if buf.len() > max_bytes {
        return Err(AppError::ConfigParse(format!(
            "本地字幕文件超过 {} MiB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(buf)
}

/// Loads a subtitle file from a local path or HTTP(S) URL (with optional headers)
/// and returns properly decoded UTF-8 text (UTF-8 / UTF-16 / GB18030 / GBK / GZIP / ZIP).
pub async fn fetch_subtitle_text(
    url_or_path: &str,
    headers: &HashMap<String, String>,
) -> Result<String, AppError> {
    fetch_subtitle_text_with_origin(url_or_path, headers, None).await
}

/// Loads a subtitle while carrying stream headers only when the subtitle URL has the same
/// HTTP origin as the stream that supplied them. This is required for WebDAV Basic auth and
/// cookies because a subtitle URL is independently supplied by a remote directory listing.
pub async fn fetch_subtitle_text_with_origin(
    url_or_path: &str,
    headers: &HashMap<String, String>,
    stream_url: Option<&str>,
) -> Result<String, AppError> {
    fetch_subtitle_impl(url_or_path, headers, stream_url, false).await
}

/// User-entered URLs never inherit provider credentials or opt into legacy TLS.
pub async fn fetch_subtitle_text_strict_tls(raw: &str) -> Result<String, AppError> {
    let url =
        url::Url::parse(raw.trim()).map_err(|_| AppError::ConfigParse("字幕链接无效".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(AppError::ConfigParse(
            "请输入不含账号密码的 HTTP 或 HTTPS 字幕链接".into(),
        ));
    }
    fetch_subtitle_impl(url.as_str(), &HashMap::new(), None, true).await
}

async fn fetch_subtitle_impl(
    url_or_path: &str,
    headers: &HashMap<String, String>,
    stream_url: Option<&str>,
    strict_tls: bool,
) -> Result<String, AppError> {
    let trimmed = url_or_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("字幕地址为空".to_string()));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let target = url::Url::parse(trimmed)
            .map_err(|e| AppError::ConfigParse(format!("字幕地址无效: {e}")))?;
        let source = stream_url.and_then(|raw| url::Url::parse(raw.trim()).ok());
        let same_origin = source
            .as_ref()
            .is_some_and(|source| source.origin() == target.origin());
        let mut filtered_headers = HashMap::new();
        for (k, v) in headers {
            let key = k.trim();
            let value = v.trim();
            if key.is_empty() || value.is_empty() || key.eq_ignore_ascii_case("x-bridge-pin") {
                continue;
            }
            // When no stream origin was supplied, retain only ordinary presentation headers.
            // When the origin differs, retain User-Agent only. Authorization, cookies,
            // Referer, Origin and provider-specific X-* headers never cross origins.
            let sensitive = is_subtitle_credential_header(key);
            if (sensitive || stream_url.is_some())
                && !same_origin
                && !key.eq_ignore_ascii_case("user-agent")
            {
                continue;
            }
            filtered_headers.insert(key.to_string(), value.to_string());
        }
        let has_credentials = filtered_headers
            .keys()
            .any(|key| is_subtitle_credential_header(key));
        let allowed_origin = target.origin();
        let redirect_policy = if strict_tls {
            reqwest::redirect::Policy::custom(|attempt| {
                let to = attempt.url();
                if attempt.previous().len() >= 10
                    || !matches!(to.scheme(), "http" | "https")
                    || !to.username().is_empty()
                    || to.password().is_some()
                    || (to.scheme() == "http"
                        && attempt.previous().iter().any(|u| u.scheme() == "https"))
                {
                    attempt.error("blocked unsafe subtitle redirect")
                } else {
                    attempt.follow()
                }
            })
        } else if has_credentials {
            reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("too many subtitle redirects")
                } else if attempt.url().origin() == allowed_origin {
                    attempt.follow()
                } else {
                    attempt.error("blocked cross-origin subtitle redirect")
                }
            })
        } else {
            reqwest::redirect::Policy::limited(10)
        };
        let secure_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .referer(!strict_tls)
            .redirect(redirect_policy)
            .build()
            .map_err(|e| AppError::Network(format!("字幕 HTTP 客户端初始化失败: {e}")))?;
        let insecure_client = if strict_tls || has_credentials || !target.username().is_empty() {
            None
        } else {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::limited(10))
                .danger_accept_invalid_certs(true)
                .build()
                .ok()
        };
        let build_request = |client: &reqwest::Client| {
            let mut req = client.get(target.clone());
            for (key, value) in &filtered_headers {
                req = req.header(key, value);
            }
            req
        };
        let mut has_ua = false;
        for key in filtered_headers.keys() {
            if key.eq_ignore_ascii_case("user-agent") {
                has_ua = true;
                break;
            }
        }
        let request_with_ua = |client: &reqwest::Client| {
            let mut req = build_request(client);
            if !has_ua {
                let ua = if trimmed.contains("opensubtitles.org") {
                    OPENSUBTITLES_UA
                } else {
                    BROWSER_UA
                };
                req = req.header("User-Agent", ua);
            }
            req
        };
        let resp = match request_with_ua(&secure_client).send().await {
            Ok(resp) => resp,
            Err(err) if strict_tls && is_subtitle_tls_error(&err) => {
                return Err(AppError::Network(
                    "字幕服务器 TLS 证书验证失败，请检查链接或证书".into(),
                ));
            }
            Err(err) if insecure_client.is_some() && is_subtitle_tls_error(&err) => {
                let insecure = insecure_client.as_ref().expect("checked above");
                let request = request_with_ua(insecure)
                    .build()
                    .map_err(|e| AppError::Network(format!("字幕请求构造失败: {e}")))?;
                insecure.execute(request).await.map_err(|e| {
                    AppError::Network(format!("字幕下载请求失败 [{}]", subtitle_error_kind(&e)))
                })?
            }
            Err(err) => {
                return Err(AppError::Network(format!(
                    "字幕下载请求失败 [{}]",
                    subtitle_error_kind(&err)
                )));
            }
        };
        if !resp.status().is_success() {
            return Err(AppError::Network(format!(
                "字幕下载失败（HTTP {}）",
                resp.status().as_u16()
            )));
        }
        let bytes = read_http_bytes_bounded(resp, MAX_SUBTITLE_BYTES, "字幕响应").await?;
        return decode_subtitle_bytes_checked(&bytes);
    }
    let path = if let Some(rest) = trimmed.strip_prefix("file://") {
        rest.to_string()
    } else if let Some((scheme, _)) = trimmed.split_once("://") {
        return Err(AppError::ConfigParse(format!(
            "不支持的字幕地址协议：{scheme}://"
        )));
    } else {
        trimmed.to_string()
    };
    let bytes =
        tokio::task::spawn_blocking(move || read_local_subtitle_bounded(&path, MAX_SUBTITLE_BYTES))
            .await
            .map_err(|e| AppError::Storage(format!("字幕读取任务中止: {e}")))??;
    decode_subtitle_bytes_checked(&bytes)
}

fn is_subtitle_credential_header(key: &str) -> bool {
    key.eq_ignore_ascii_case("authorization")
        || key.eq_ignore_ascii_case("proxy-authorization")
        || key.eq_ignore_ascii_case("cookie")
        || key.eq_ignore_ascii_case("referer")
        || key.eq_ignore_ascii_case("origin")
        || key.to_ascii_lowercase().starts_with("x-auth-")
        || key.to_ascii_lowercase().contains("token")
        || key.to_ascii_lowercase().contains("cookie")
}

fn is_subtitle_tls_error(err: &reqwest::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(source) = current {
        let message = source.to_string().to_ascii_lowercase();
        if ["tls", "ssl", "certificate", "handshake", "unknown issuer"]
            .iter()
            .any(|needle| message.contains(needle))
        {
            return true;
        }
        current = source.source();
    }
    false
}

fn subtitle_error_kind(err: &reqwest::Error) -> &'static str {
    if err.is_timeout() {
        "timeout"
    } else if is_subtitle_tls_error(err) {
        "tls"
    } else if err.is_connect() {
        "connection"
    } else if err.is_body() {
        "body"
    } else {
        "request"
    }
}

/// Parses SRT, WebVTT, or ASS/SSA subtitle text into time-sorted cues.
pub fn parse_subtitle_cues(raw: &str) -> Vec<SubtitleCue> {
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let is_ass = cleaned.lines().any(|line| {
        let t = line.trim();
        t.eq_ignore_ascii_case("[Events]") || t.starts_with("Dialogue:")
    });
    let mut cues = if is_ass {
        parse_ass_cues(cleaned)
    } else {
        parse_srt_or_vtt_cues(cleaned)
    };
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    cues
}

/// Returns the active subtitle text at `pos_ms` (joins overlapping dialogue cues with `\n`).
pub fn active_subtitle_at(cues: &[SubtitleCue], pos_ms: u64) -> Option<String> {
    active_subtitle_at_with_offset(cues, pos_ms, 0)
}

/// R5-HIG-07: Single active subtitle cue with its own duration and elapsed progress (`0.0..=1.0`),
/// preventing a long multi-line cue from starving a shorter overlapping cue during pagination.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveSubtitleCue {
    pub text: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub progress: f32,
}

/// R5-HIG-07: Returns ALL active subtitle cues at `pos_ms - offset_ms` with their own independent
/// start time, duration, and progress (`0.0..=1.0`) — never truncating before duration-priority selection!
pub fn active_subtitle_cues_with_offset(
    cues: &[SubtitleCue],
    pos_ms: u64,
    offset_ms: i64,
) -> Vec<ActiveSubtitleCue> {
    if cues.is_empty() {
        return Vec::new();
    }
    let effective = pos_ms as i64 - offset_ms;
    if effective < 0 {
        return Vec::new();
    }
    let query_ms = effective as u64;
    let mut active = Vec::new();
    for c in cues {
        if c.start_ms > query_ms {
            break;
        }
        if query_ms >= c.start_ms && query_ms <= c.end_ms && !c.text.is_empty() {
            let span = c.end_ms.saturating_sub(c.start_ms);
            let progress = if span == 0 {
                0.0
            } else {
                ((query_ms.saturating_sub(c.start_ms)) as f32 / span as f32).clamp(0.0, 1.0)
            };
            active.push(ActiveSubtitleCue {
                text: c.text.clone(),
                start_ms: c.start_ms,
                duration_ms: span,
                progress,
            });
        }
    }
    active
}

/// R5-HIG-07: Returns active subtitle cues with unblocked visibility-window rescaling: if a cue
/// was completely starved at its start (`count >= max_lines`) by shorter, higher-priority cues
/// whose overlap with it was too brief (`< 1200ms`) to rotate slots safely across 250ms/2x ticks,
/// shifts that cue's effective start to the end of those brief saturating cues so Page 1 starts
/// cleanly once capacity frees up!
pub fn active_subtitle_cues_with_unblocked_window(
    cues: &[SubtitleCue],
    pos_ms: u64,
    offset_ms: i64,
    max_lines: usize,
) -> Vec<ActiveSubtitleCue> {
    let mut active = active_subtitle_cues_with_offset(cues, pos_ms, offset_ms);
    if active.is_empty() {
        return active;
    }
    let effective = pos_ms as i64 - offset_ms;
    if effective < 0 {
        return active;
    }
    let query_ms = effective as u64;
    let cap = max_lines.max(1);
    const MIN_SHARED_ROTATION_MS: u64 = 1_200;

    for a in &mut active {
        let a_end = a.start_ms.saturating_add(a.duration_ms);
        // Find shorter cues that overlapped `a.start_ms`, already ended by `query_ms`, and had
        // too brief an overlap with `a` to rotate slots safely (causing `a` to be starved).
        let mut saturating_ends: Vec<u64> = cues
            .iter()
            .filter(|o| {
                !o.text.is_empty()
                    && o.start_ms <= a.start_ms
                    && o.end_ms > a.start_ms
                    && o.end_ms <= query_ms
                    && o.end_ms < a_end
                    && o.end_ms.saturating_sub(o.start_ms) < a.duration_ms
                    && o.end_ms.saturating_sub(a.start_ms) < MIN_SHARED_ROTATION_MS
            })
            .map(|o| o.end_ms)
            .collect();
        if saturating_ends.len() >= cap {
            saturating_ends.sort_unstable();
            // The instant the `(len - cap + 1)`-th saturating cue ends, at least 1 line opens up!
            let free_start = saturating_ends[saturating_ends.len() - cap];
            if free_start > a.start_ms && free_start < a_end {
                let new_span = a_end.saturating_sub(free_start);
                a.start_ms = free_start;
                a.duration_ms = new_span;
                a.progress = if new_span == 0 {
                    0.0
                } else {
                    (query_ms.saturating_sub(free_start) as f32 / new_span as f32).clamp(0.0, 1.0)
                };
            }
        }
    }
    active
}

/// Returns `(joined_text, progress_0_to_1)` for active cues at `pos_ms - offset_ms`.
/// `progress_0_to_1` tracks elapsed fraction across the active cue group so multi-line cues
/// exceeding a compact stage height can paginate over time without truncating trailing lines (HIG-25).
pub fn active_subtitle_cue_with_offset(
    cues: &[SubtitleCue],
    pos_ms: u64,
    offset_ms: i64,
) -> Option<(String, f32)> {
    let active = active_subtitle_cues_with_offset(cues, pos_ms, offset_ms);
    if active.is_empty() {
        return None;
    }
    let joined = active
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let progress = active.first().map(|c| c.progress).unwrap_or(0.0);
    Some((joined, progress))
}

/// Returns the active subtitle text at `pos_ms` shifted by `offset_ms`
/// (`offset_ms > 0` delays subtitle display; `offset_ms < 0` shows subtitle earlier).
pub fn active_subtitle_at_with_offset(
    cues: &[SubtitleCue],
    pos_ms: u64,
    offset_ms: i64,
) -> Option<String> {
    active_subtitle_cue_with_offset(cues, pos_ms, offset_ms).map(|(text, _)| text)
}

// -----------------------------------------------------------------------------
// In-App Online Subtitle Search (OpenSubtitles REST + SubtitleCat)
// -----------------------------------------------------------------------------

/// Cleans a media title & optional episode name into a concise online subtitle search keyword.
pub fn clean_subtitle_search_query(title: &str, episode_name: Option<&str>) -> String {
    let mut base = title
        .replace(['《', '》', '【', '】', '[', ']'], " ")
        .trim()
        .to_string();
    // Strip common quality/release suffixes in Chinese netdisk titles
    for noise in [
        "4K",
        "2160P",
        "2160p",
        "1080P",
        "1080p",
        "720P",
        "720p",
        "HDR",
        "DV",
        "REMUX",
        "Remux",
        "高码",
        "原盘",
        "国语",
        "粤语",
        "中字",
        "蓝光",
        "全集",
        "更新至",
        "完结",
    ] {
        base = base.replace(noise, " ");
    }
    let base_clean: String = base.split_whitespace().collect::<Vec<_>>().join(" ");
    let ep_num = episode_name.and_then(extract_episode_number);
    match ep_num {
        Some(n) if !base_clean.is_empty() => format!("{base_clean} E{n:02}"),
        _ => base_clean,
    }
}

fn extract_episode_number(ep: &str) -> Option<u32> {
    let re = Regex::new(r"(?i)(?:第\s*0*(\d{1,3})\s*[集话話]|(?:ep?|s\d+e)\s*0*(\d{1,3}))").ok()?;
    let caps = re.captures(ep)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .filter(|&n| n > 0)
}

/// Searches public online subtitle providers concurrently (OpenSubtitles REST + SubtitleCat),
/// deduplicates results, and ranks Chinese Simplified/Traditional/Bilingual tracks first.
pub async fn search_online_subtitles(query: &str) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("请输入要搜索的影片名或关键词".into()));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(9))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| AppError::Network(e.to_string()))?;

    let (os_chi, os_zht, os_all, subcat) = tokio::join!(
        search_opensubtitles(&client, trimmed, Some("chi")),
        search_opensubtitles(&client, trimmed, Some("zht")),
        search_opensubtitles(&client, trimmed, None),
        search_subtitlecat(&client, trimmed),
    );

    let mut combined = Vec::new();
    let mut seen = HashSet::new();
    let mut succeeded_providers = 0usize;
    let mut provider_errors = Vec::new();
    for (label, res) in [
        ("OpenSubtitles(简)", os_chi),
        ("OpenSubtitles(繁)", os_zht),
        ("SubtitleCat", subcat),
        ("OpenSubtitles(全)", os_all),
    ] {
        match res {
            Ok(items) => {
                succeeded_providers += 1;
                for item in items {
                    let key = format!("{}::{}", item.source, item.download_url);
                    if seen.insert(key) {
                        combined.push(item);
                    }
                }
            }
            Err(err) => {
                provider_errors.push(format!("{label}: {err}"));
            }
        }
    }

    // M11: Do NOT collapse all-provider failure into an empty "no matches" result!
    if succeeded_providers == 0 {
        let summary = if provider_errors.is_empty() {
            "在线字幕服务暂时不可用".to_string()
        } else {
            provider_errors.join("；")
        };
        return Err(AppError::Network(format!(
            "在线字幕检索失败（所有来源不可用）：{summary}"
        )));
    }

    combined.sort_by(|a, b| {
        language_rank(&b.language)
            .cmp(&language_rank(&a.language))
            .then_with(|| b.downloads.cmp(&a.downloads))
    });
    combined.truncate(40);
    Ok(combined)
}

/// Resolves a search result into a direct downloadable `.srt/.ass/.vtt/.gz` URL.
/// For OpenSubtitles hits the URL is already direct; for SubtitleCat hits this fetches
/// the detail page and picks the best `zh-CN` > `zh-TW` > `en` > first `.srt` file.
pub async fn resolve_online_subtitle_url(
    result: &OnlineSubtitleResult,
) -> Result<String, AppError> {
    if !result.needs_detail_resolve {
        return Ok(result.download_url.clone());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| AppError::Network(e.to_string()))?;
    let resp = client
        .get(&result.download_url)
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .map_err(|e| AppError::Network(format!("获取字幕详情页失败: {e}")))?;
    if !resp.status().is_success() {
        return Err(AppError::Network(format!(
            "字幕详情页响应 HTTP {}",
            resp.status().as_u16()
        )));
    }
    let raw = read_http_bytes_bounded(resp, MAX_ONLINE_SEARCH_BODY_BYTES, "字幕详情页").await?;
    let html = String::from_utf8_lossy(&raw);
    parse_subtitlecat_detail_href(&html).ok_or_else(|| {
        AppError::ConfigParse("未在 SubtitleCat 详情页找到可下载的 .srt 字幕链接".into())
    })
}

async fn search_opensubtitles(
    client: &reqwest::Client,
    query: &str,
    lang: Option<&str>,
) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    let enc: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let url = match lang {
        Some(l) => format!("https://rest.opensubtitles.org/search/query-{enc}/sublanguageid-{l}"),
        None => format!("https://rest.opensubtitles.org/search/query-{enc}"),
    };
    let resp = client
        .get(&url)
        .header("User-Agent", OPENSUBTITLES_UA)
        .header("X-User-Agent", OPENSUBTITLES_UA)
        .send()
        .await
        .map_err(|e| AppError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(AppError::Network(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let raw =
        read_http_bytes_bounded(resp, MAX_ONLINE_SEARCH_BODY_BYTES, "OpenSubtitles 响应").await?;
    let text = String::from_utf8_lossy(&raw);
    parse_opensubtitles_json_strict(&text)
}

/// Strict OpenSubtitles JSON parser rejecting malformed HTTP 200 error/HTML pages instead of
/// collapsing provider failures into an empty "no matches" response (M11).
pub fn parse_opensubtitles_json_strict(raw: &str) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    let val = serde_json::from_str::<Value>(raw)
        .map_err(|e| AppError::ConfigParse(format!("OpenSubtitles 返回非有效 JSON: {e}")))?;
    let Value::Array(arr) = val else {
        return Err(AppError::ConfigParse(
            "OpenSubtitles 返回非数组 JSON（可能被限流或拦截）".into(),
        ));
    };
    if arr.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for item in arr {
        let dl = item
            .get("SubDownloadLink")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if dl.is_empty() {
            continue;
        }
        let title = item
            .get("SubFileName")
            .or_else(|| item.get("MovieReleaseName"))
            .or_else(|| item.get("MovieName"))
            .and_then(Value::as_str)
            .unwrap_or("在线字幕")
            .trim()
            .to_string();
        let lang_code = item
            .get("SubLanguageID")
            .and_then(Value::as_str)
            .unwrap_or("");
        let lang_name = item
            .get("LanguageName")
            .and_then(Value::as_str)
            .unwrap_or("");
        let language = friendly_online_lang(lang_code, lang_name);
        let format = item
            .get("SubFormat")
            .and_then(Value::as_str)
            .unwrap_or("srt")
            .to_ascii_uppercase();
        let downloads = item
            .get("SubDownloadsCnt")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
            .unwrap_or(0);
        let id = item
            .get("IDSubtitleFile")
            .and_then(Value::as_str)
            .unwrap_or(dl)
            .to_string();
        out.push(OnlineSubtitleResult {
            id: format!("os:{id}"),
            title,
            language,
            format,
            download_url: dl.to_string(),
            source: "OpenSubtitles".to_string(),
            downloads,
            needs_detail_resolve: false,
        });
    }
    // M11: Non-empty array with ZERO recognizable subtitle records (e.g. `[{"error":"rate limited"}]`)
    // is a provider error payload, NOT a valid empty search result!
    if out.is_empty() {
        return Err(AppError::ConfigParse(
            "OpenSubtitles 返回非有效字幕条目（可能被限流或返回错误对象）".into(),
        ));
    }
    Ok(out)
}

pub fn parse_opensubtitles_json(raw: &str) -> Vec<OnlineSubtitleResult> {
    parse_opensubtitles_json_strict(raw).unwrap_or_default()
}

async fn search_subtitlecat(
    client: &reqwest::Client,
    query: &str,
) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    let enc: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let url = format!("https://www.subtitlecat.com/index.php?search={enc}");
    let resp = client
        .get(&url)
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .map_err(|e| AppError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(AppError::Network(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let raw =
        read_http_bytes_bounded(resp, MAX_ONLINE_SEARCH_BODY_BYTES, "SubtitleCat 响应").await?;
    let html = String::from_utf8_lossy(&raw);
    parse_subtitlecat_search_html_strict_for_query(&html, Some(query))
}

static SUBCAT_REGEX_COMPILATIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn compile_cached_regex(pat: &str) -> Regex {
    SUBCAT_REGEX_COMPILATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Regex::new(pat).expect("valid static SubtitleCat regex")
}

static SUBCAT_SCRIPT_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<script\b[^>]*>.*?</script>"));
static SUBCAT_STYLE_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<style\b[^>]*>.*?</style>"));
static SUBCAT_HTML_TAG_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"<[^>]+>"));
static SUBCAT_INLINE_TAG_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r"(?i)</?(?:a|abbr|b|bdi|bdo|big|cite|code|data|del|dfn|em|font|i|ins|kbd|mark|q|s|samp|small|span|strike|strong|sub|sup|time|tt|u|var|wbr)\b[^>]*>",
    )
});
static SUBCAT_HTML_ENTITY_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r"(?i)&(?:#([0-9]{1,7})|#[xX]([0-9a-fA-F]{1,6})|(amp|lt|gt|quot|apos|nbsp|ensp|emsp|thinsp|tab|newline|ndash|mdash|ldquo|rdquo|lsquo|rsquo));",
    )
});
static SUBCAT_STANDALONE_NO_RESULTS_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(
    || {
        compile_cached_regex(
            r"(?:^|[^0-9a-z])(?:no\s+subtitles(?:\s+found)?|no\s+results(?:\s+found)?|nothing\s+found|0\s+results)(?:$|[^0-9a-z])",
        )
    },
);
static SUBCAT_ZERO_ECHO_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r#"(?i)\b((?:no\s+subtitles(?:\s+found)?|no\s+results(?:\s+found)?|0\s+results|nothing\s+found))\s+for(?:\s*[:\-]\s*|\s+)(?:"[^"\n]{1,120}"|'[^'\n]{1,120}'|[^,.;!:|\n]{1,80})"#,
    )
});
static SUBCAT_QUERY_ECHO_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r#"(?i)\b(?:search\s+results?\s+for|results?\s+for|subtitles?\s+for|showing\s+results?\s+for|searched\s+for)(?:\s*[:\-]\s*|\s+)(?:"[^"\n]{1,120}"|'[^'\n]{1,120}'|[^,.;!:|\n]{1,80})"#,
    )
});
static SUBCAT_ZERO_QUOTED_ECHO_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r#"(?i)\b((?:no\s+subtitles(?:\s+found)?|no\s+results(?:\s+found)?|0\s+results|nothing\s+found))\s+for(?:\s*[:\-]\s*|\s+)(?:"[^"\n]{1,120}"|'[^'\n]{1,120}')"#,
    )
});
static SUBCAT_QUERY_QUOTED_ECHO_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r#"(?i)\b(?:search\s+results?\s+for|results?\s+for|subtitles?\s+for|showing\s+results?\s+for|searched\s+for)(?:\s*[:\-]\s*|\s+)(?:"[^"\n]{1,120}"|'[^'\n]{1,120}')"#,
    )
});
static SUBCAT_ZERO_LEAD_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r"(?i)\b((?:no\s+subtitles(?:\s+found)?|no\s+results(?:\s+found)?|0\s+results|nothing\s+found))\s+for(?:\s*[:\-]\s*|\s+)",
    )
});
static SUBCAT_QUERY_LEAD_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r"(?i)\b(?:search\s+results?\s+for|results?\s+for|subtitles?\s+for|showing\s+results?\s+for|searched\s+for)(?:\s*[:\-]\s*|\s+)",
    )
});
static SUBCAT_INPUT_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<input\b[^>]*>"));
static SUBCAT_INPUT_IS_SEARCH_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(r#"(?i)\b(?:name|id)\s*=\s*(?:"search"|'search'|search(?:\s|/|>|$))"#)
});
static SUBCAT_INPUT_VALUE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(r#"(?i)\bvalue\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
});
static SUBCAT_HEADING_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(r"(?is)<(?:title|h[1-3])\b[^>]*>(.*?)</(?:title|h[1-3])>")
});
static SUBCAT_BLOCK_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r"(?is)</?(?:p|div|li|tr|td|th|section|article|header|footer|aside|main|nav|blockquote|pre|ul|ol|dl|dt|dd|h[1-6]|form|fieldset|table|br|hr)\b[^>]*>",
    )
});
static SUBCAT_TABLE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(
        r#"(?is)<table\b[^>]*class\s*=\s*["'][^"']*\bsub-table\b[^"']*["'][^>]*>(.*?)</table>"#,
    )
});
static SUBCAT_THEAD_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<thead\b[^>]*>.*?</thead>"));
static SUBCAT_CAPTION_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<caption\b[^>]*>.*?</caption>"));
static SUBCAT_TR_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<tr\b[^>]*>(.*?)</tr>"));
static SUBCAT_TD_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| compile_cached_regex(r"(?is)<td\b[^>]*>(.*?)</td>"));
static SUBCAT_ROW_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    compile_cached_regex(r#"href="(subs/[^"]+\.html)"[^>]*>([^<]+)</a>"#)
});

/// Strips `<script>...</script>` and `<style>...</style>` blocks before scanning page prose so
/// third-party CDN URLs (e.g. `cdnjs.cloudflare.com`) never trigger false challenge rejections (R5-03).
fn strip_script_and_style_blocks(html: &str) -> String {
    let no_script = SUBCAT_SCRIPT_RE.replace_all(html, " ");
    SUBCAT_STYLE_RE.replace_all(&no_script, " ").into_owned()
}

fn is_html_whitespace(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{00A0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
        )
}

fn collapse_html_whitespace(s: &str) -> String {
    s.split(is_html_whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Strips HTML tags ONLY (never stripping ASS `{...}` braces so JSON error payloads like
/// `<td>{"error":"maintenance"}</td>` remain visible and are rejected cleanly, M11). Inline
/// phrasing tags (`<strong>`, `<em>`, `<span>`, etc.) are removed without inserting spurious spaces
/// so `"<strong>Access Denied (2015)</strong>"` and `Search temporarily <span>un</span>available`
/// preserve exact visible browser text (R5-03 + M11), then HTML entities (including `&nbsp;` and
/// numeric whitespace references) are decoded and whitespace is collapsed.
fn strip_html_tags_only(html: &str) -> String {
    let no_inline = SUBCAT_INLINE_TAG_RE.replace_all(html, "");
    let stripped = SUBCAT_HTML_TAG_RE.replace_all(&no_inline, " ");
    let decoded = html_unescape_basic(&stripped);
    collapse_html_whitespace(&decoded)
}

/// Normalizes a candidate search query (collapsing whitespace and lowercasing) for exact echo
/// validation. Returns `None` when blank.
fn normalize_subcat_query(raw: &str) -> Option<String> {
    let decoded = html_unescape_basic(raw);
    let collapsed = collapse_html_whitespace(&decoded).to_ascii_lowercase();
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

/// Resolves the confirmed query for SubtitleCat echo stripping: the caller-supplied submitted
/// query takes strict precedence (preventing page markup from spoofing an echo), falling back to
/// `<input name="search" value="...">` ONLY when the 1-arg parser is invoked without a query.
fn resolve_effective_subcat_query(
    submitted_query: Option<&str>,
    outside_table: &str,
) -> Option<String> {
    if let Some(q) = submitted_query.and_then(normalize_subcat_query) {
        return Some(q);
    }
    for m in SUBCAT_INPUT_RE.find_iter(outside_table) {
        let tag = m.as_str();
        if !SUBCAT_INPUT_IS_SEARCH_RE.is_match(tag) {
            continue;
        }
        if let Some(caps) = SUBCAT_INPUT_VALUE_RE.captures(tag) {
            if let Some(val) = caps.get(1).or_else(|| caps.get(2)).map(|v| v.as_str()) {
                if let Some(q) = normalize_subcat_query(val) {
                    return Some(q);
                }
            }
        }
    }
    None
}

/// Returns true ONLY for genuine standalone zero/no-results phrases (so positive counts such as
/// `"10 results"` or `"20 results"` NEVER match `"0 results"`, M11).
fn has_standalone_no_results_phrase(text_low: &str) -> bool {
    SUBCAT_STANDALONE_NO_RESULTS_RE.is_match(text_low)
}

fn has_confirmed_query_end_boundary(after: &str) -> bool {
    if after.is_empty() {
        return true;
    }
    let Some(first) = after.chars().next() else {
        return true;
    };
    if matches!(
        first,
        ':' | ';' | ',' | '.' | '!' | '?' | '|' | ')' | ']' | '"' | '\''
    ) {
        return true;
    }
    after.starts_with(" - ")
        || after.starts_with(" – ")
        || after.starts_with(" — ")
        || after.starts_with(" | ")
        || after.starts_with(" on subtitlecat")
        || after.starts_with(" at subtitlecat")
        || after == " subtitles"
        || after == " subtitle"
        || after.starts_with(" subtitles ")
        || after.starts_with(" subtitle ")
}

fn match_confirmed_query_prefix(tail: &str, query_low: &str) -> Option<usize> {
    if query_low.is_empty() {
        return None;
    }
    for qch in ['"', '\''] {
        if let Some(after_open) = tail.strip_prefix(qch) {
            let leading_spaces = after_open.bytes().take_while(|&b| b == b' ').count();
            let trimmed_start = &after_open[leading_spaces..];
            if let Some(after_query) = trimmed_start.strip_prefix(query_low) {
                let trailing_spaces = after_query.bytes().take_while(|&b| b == b' ').count();
                let after_spaces = &after_query[trailing_spaces..];
                if after_spaces.starts_with(qch) {
                    return Some(1 + leading_spaces + query_low.len() + trailing_spaces + 1);
                }
            }
        }
    }
    if let Some(after_query) = tail.strip_prefix(query_low) {
        if has_confirmed_query_end_boundary(after_query) {
            return Some(query_low.len());
        }
    }
    None
}

fn strip_confirmed_lead_in(
    line_low: &str,
    lead_re: &Regex,
    query_low: &str,
    keep_group1: bool,
) -> String {
    let mut out = String::with_capacity(line_low.len());
    let mut cursor = 0;
    while cursor < line_low.len() {
        let Some(caps) = lead_re.captures_at(line_low, cursor) else {
            out.push_str(&line_low[cursor..]);
            break;
        };
        let m = caps.get(0).unwrap();
        let abs_start = m.start();
        let abs_end = m.end();
        let tail = &line_low[abs_end..];
        if let Some(consumed_tail) = match_confirmed_query_prefix(tail, query_low) {
            out.push_str(&line_low[cursor..abs_start]);
            if keep_group1 {
                if let Some(g1) = caps.get(1) {
                    out.push_str(g1.as_str());
                }
            } else {
                out.push(' ');
            }
            cursor = abs_end + consumed_tail;
        } else {
            out.push_str(&line_low[cursor..abs_end]);
            cursor = abs_end;
        }
    }
    out
}

fn strip_confirmed_query_echoes_on_line(line_low: &str, query_low: &str) -> String {
    let step1 = strip_confirmed_lead_in(line_low, &SUBCAT_ZERO_LEAD_RE, query_low, true);
    strip_confirmed_lead_in(&step1, &SUBCAT_QUERY_LEAD_RE, query_low, false)
}

fn strip_outer_matching_quotes(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].trim()
    } else {
        t
    }
}

/// Removes ONLY a confirmed search query segment from a recognized branded SubtitleCat heading
/// (e.g. `SubtitleCat - Access Denied (2015)` or `Access Denied (2015) - SubtitleCat`), preserving
/// any residual status text (e.g. `SubtitleCat - Access Denied (2015) - Service unavailable`) and
/// NEVER modifying standalone non-branded denial headings (M11 + R5-03).
fn strip_branded_title_query(heading_low: &str, query_low: &str) -> String {
    if query_low.is_empty() {
        return heading_low.to_string();
    }
    let h = heading_low.trim();
    for brand in ["subtitlecat.com", "subtitlecat"] {
        if let Some(after_brand) = h.strip_prefix(brand) {
            for sep in [" - ", " – ", " — ", " | ", ": ", "|"] {
                if let Some(rest_raw) = after_brand.strip_prefix(sep) {
                    let rest = rest_raw.trim();
                    if strip_outer_matching_quotes(rest) == query_low {
                        return brand.to_string();
                    }
                    if let Some(after_search) = rest.strip_prefix("search") {
                        for sub_sep in [": ", " - ", " – ", " — ", " | "] {
                            if let Some(sub_rest_raw) = after_search.strip_prefix(sub_sep) {
                                let sub_rest = sub_rest_raw.trim();
                                if strip_outer_matching_quotes(sub_rest) == query_low {
                                    return brand.to_string();
                                }
                                if let Some(consumed) =
                                    match_confirmed_query_prefix(sub_rest, query_low)
                                {
                                    let tail = sub_rest[consumed..].trim();
                                    return if tail.is_empty() {
                                        brand.to_string()
                                    } else {
                                        format!("{brand} {tail}")
                                    };
                                }
                            }
                        }
                    }
                    if let Some(consumed) = match_confirmed_query_prefix(rest, query_low) {
                        let tail = rest[consumed..].trim();
                        return if tail.is_empty() {
                            brand.to_string()
                        } else {
                            format!("{brand} {tail}")
                        };
                    }
                }
            }
        }
    }
    for brand in ["subtitlecat.com", "subtitlecat"] {
        if let Some(before_brand) = h.strip_suffix(brand) {
            for sep in [" - ", " – ", " — ", " | ", ": ", "|"] {
                if let Some(head_raw) = before_brand.strip_suffix(sep) {
                    let head = head_raw.trim();
                    if strip_outer_matching_quotes(head) == query_low {
                        return brand.to_string();
                    }
                    if let Some(consumed) = match_confirmed_query_prefix(head, query_low) {
                        let tail = head[consumed..].trim();
                        return if tail.is_empty() {
                            brand.to_string()
                        } else {
                            format!("{tail} {brand}")
                        };
                    }
                    for mid_sep in [" - ", " – ", " — ", " | ", ": "] {
                        if let Some((prefix, last)) = head.rsplit_once(mid_sep) {
                            if strip_outer_matching_quotes(last) == query_low {
                                return format!("{} {brand}", prefix.trim());
                            }
                        }
                    }
                }
            }
        }
    }
    heading_low.to_string()
}

/// Validates standalone headings (`<title>`, `<h1>`..`<h3>`) against the canonical 15-phrase
/// outage predicate (M11 + R5-03):
/// - NEVER blindly exempts headings starting with `search` (so `<h1>Search temporarily unavailable</h1>`
///   rejects reliably).
/// - Strips ONLY a confirmed query echo within a recognized `... for` search/zero-result clause or
///   a recognized branded `SubtitleCat` title, then checks ALL residual status text.
/// - Preserves standalone denial rejection (e.g. `<h1>Access Denied</h1>` rejects even when the
///   user searched for `"Access Denied"`).
fn contains_error_heading_phrase(heading_low: &str, effective_query_low: Option<&str>) -> bool {
    let trimmed = heading_low.trim();
    let cleaned = if let Some(q) = effective_query_low {
        let after_echo = strip_confirmed_query_echoes_on_line(trimmed, q);
        strip_branded_title_query(&after_echo, q)
    } else {
        let step1 = SUBCAT_ZERO_QUOTED_ECHO_RE.replace_all(trimmed, "$1");
        SUBCAT_QUERY_QUOTED_ECHO_RE
            .replace_all(&step1, " ")
            .into_owned()
    };
    let cleaned_collapsed = collapse_html_whitespace(&cleaned).to_ascii_lowercase();
    contains_error_status_phrase(&cleaned_collapsed)
        || cleaned_collapsed.starts_with("502 ")
        || cleaned_collapsed.starts_with("503 ")
        || cleaned_collapsed.starts_with("403 ")
}

/// Strips recognized search-query echo tails within a SINGLE normalized structural block using
/// confirmed query matching when available (or cached static fallback regexes when called via the
/// 1-arg parser without an `<input>` value, R5-03 + M11 + R9-01).
fn strip_query_echoes_on_line(line_low: &str, effective_query_low: Option<&str>) -> String {
    if let Some(q) = effective_query_low {
        return strip_confirmed_query_echoes_on_line(line_low, q);
    }
    let step1 = SUBCAT_ZERO_ECHO_RE.replace_all(line_low, "$1");
    SUBCAT_QUERY_ECHO_RE.replace_all(&step1, " ").into_owned()
}

/// Unified block-aware HTML cleaner used on BOTH outside-table prose AND raw `<td>` cells
/// (R5-03 + M11 + R9-01):
/// 1. Normalizes ordinary HTML source whitespace (`\r`, `\n`, `\t`) to spaces FIRST so source
///    line wrapping (`<p>0 results for\n"Access Denied"</p>` and `<p>Service\nunavailable</p>`)
///    produces identical visible text to spaces.
/// 2. Converts ONLY structural HTML block boundaries (`<p>`, `<div>`, `<br>`, `<li>`, etc.) to `\n`
///    and strips inline phrasing tags (`<strong>`, `<em>`, `<span>`, etc.) without inserting spaces
///    so `"<strong>Access Denied (2015)</strong>"` and `<span>un</span>available` keep exact visible text.
/// 3. Decodes HTML entities (including `&nbsp;` and decimal/hex whitespace entities), normalizes
///    Unicode spaces to ASCII space, skips blank blocks first, and applies cached static regexes.
fn clean_html_blocks_for_error_scan(
    raw_html: &str,
    strip_headings: bool,
    effective_query_low: Option<&str>,
) -> String {
    let mut s = raw_html.replace(['\r', '\n', '\t'], " ");
    s = SUBCAT_INPUT_RE.replace_all(&s, "\n").into_owned();
    if strip_headings {
        s = SUBCAT_HEADING_RE.replace_all(&s, "\n").into_owned();
    }
    s = SUBCAT_BLOCK_RE.replace_all(&s, "\n").into_owned();
    s = SUBCAT_INLINE_TAG_RE.replace_all(&s, "").into_owned();
    s = SUBCAT_HTML_TAG_RE.replace_all(&s, " ").into_owned();
    let mut blocks = Vec::new();
    for raw_block in s.split('\n') {
        let normalized_low =
            collapse_html_whitespace(&html_unescape_basic(raw_block)).to_ascii_lowercase();
        if normalized_low.is_empty() {
            continue;
        }
        let cleaned = strip_query_echoes_on_line(&normalized_low, effective_query_low);
        let collapsed = collapse_html_whitespace(&cleaned);
        if !collapsed.is_empty() {
            blocks.push(collapsed);
        }
    }
    blocks.join("\n")
}

const SUBCAT_ERROR_PHRASES: &[&str] = &[
    "access denied",
    "just a moment",
    "attention required",
    "temporarily unavailable",
    "service unavailable",
    "502 bad gateway",
    "503 service",
    "403 forbidden",
    "rate limit",
    "too many requests",
    "error 503",
    "error 502",
    "error 403",
    "under maintenance",
    "maintenance mode",
];

/// Evaluates the full canonical outage/error phrase set after collapsing residual whitespace
/// left by block-aware echo removal (shared identically by outside prose AND status cells, M11).
fn contains_error_status_phrase(cleaned_blocks_low: &str) -> bool {
    let collapsed = cleaned_blocks_low
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    SUBCAT_ERROR_PHRASES.iter().any(|p| collapsed.contains(p))
}

/// Strict SubtitleCat HTML parser (M11 + R5-03 + R9-01):
/// 1. Strips `<script>`/`<style>` and scopes challenge/error detection strictly to Cloudflare/WAF
///    challenge elements and non-search error headings (`<title>`, `<h1>`..`<h3>`) outside `sub-table`.
/// 2. Extracts links strictly from `<tr>...<td>` data rows inside `<table class="...sub-table...">`.
/// 3. Uses one unified block-aware cleaner (`clean_html_blocks_for_error_scan`, cached via `LazyLock`)
///    on BOTH outside-table prose AND raw `<td>` status cells — normalizing ordinary HTML source
///    whitespace (LF/CRLF/tabs) before splitting solely on structural HTML block tags (`<p>`, `<br>`, etc.).
pub fn parse_subtitlecat_search_html_strict(
    html: &str,
) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    parse_subtitlecat_search_html_strict_for_query(html, None)
}

pub fn parse_subtitlecat_search_html_strict_for_query(
    html: &str,
    submitted_query: Option<&str>,
) -> Result<Vec<OnlineSubtitleResult>, AppError> {
    let visible = strip_script_and_style_blocks(html);
    let table_inner_opt = SUBCAT_TABLE_RE
        .captures(&visible)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    // Scope challenge / error detection strictly to markup OUTSIDE `sub-table`.
    let outside_table = if table_inner_opt.is_some() {
        SUBCAT_TABLE_RE.replace_all(&visible, " ").into_owned()
    } else {
        visible.clone()
    };
    let outside_low = outside_table.to_ascii_lowercase();
    let effective_query_low = resolve_effective_subcat_query(submitted_query, &outside_table);

    let has_challenge_element = outside_low.contains("cf-browser-verification")
        || outside_low.contains("id=\"cf-wrapper\"")
        || outside_low.contains("id='cf-wrapper'")
        || outside_low.contains("challenge-platform")
        || outside_low.contains("class=\"cf-error")
        || outside_low.contains("class='cf-error");
    if has_challenge_element {
        return Err(AppError::ConfigParse(
            "SubtitleCat 返回错误或拦截页面".into(),
        ));
    }

    for cap in SUBCAT_HEADING_RE.captures_iter(&outside_table) {
        if let Some(inner) = cap.get(1).map(|m| m.as_str()) {
            let heading_low = strip_html_tags_only(inner).to_ascii_lowercase();
            if contains_error_heading_phrase(&heading_low, effective_query_low.as_deref()) {
                return Err(AppError::ConfigParse(
                    "SubtitleCat 返回错误或拦截页面".into(),
                ));
            }
        }
    }

    if let Some(table_inner) = table_inner_opt.as_deref() {
        // Strip `<thead>...</thead>` and `<caption>...</caption>` before scanning data rows.
        let no_thead = SUBCAT_THEAD_RE.replace_all(table_inner, " ");
        let data_section = SUBCAT_CAPTION_RE.replace_all(&no_thead, " ");

        let mut td_fragments = Vec::new();
        let mut td_plain_texts = Vec::new();
        for tr_cap in SUBCAT_TR_RE.captures_iter(&data_section) {
            if let Some(tr_inner) = tr_cap.get(1).map(|m| m.as_str()) {
                for td_cap in SUBCAT_TD_RE.captures_iter(tr_inner) {
                    if let Some(td_inner) = td_cap.get(1).map(|m| m.as_str()) {
                        td_fragments.push(td_inner.to_string());
                        let txt = strip_html_tags_only(td_inner);
                        if !txt.is_empty() {
                            td_plain_texts.push(txt);
                        }
                    }
                }
            }
        }

        // Extract links strictly from recognized `<tr>...<td>` result cells.
        let joined_tds = td_fragments.join("\n");
        let items = parse_subtitlecat_search_html(&joined_tds);
        if !items.is_empty() {
            return Ok(items);
        }

        // M11 + R5-03: Before accepting an empty `sub-table`, verify no standalone error status
        // prose appears outside the table (block-aware & source-whitespace-normalized).
        let cleaned_outside_low =
            clean_html_blocks_for_error_scan(&outside_table, true, effective_query_low.as_deref());
        if contains_error_status_phrase(&cleaned_outside_low) {
            return Err(AppError::ConfigParse(
                "SubtitleCat 返回错误或服务不可用页面".into(),
            ));
        }

        // Empty `sub-table`: accept when there are NO non-empty `<td>` data cells (empty `<tbody>`
        // or header-only `<th>` table), OR when the raw `<td>` cells carry a standalone no-results
        // message without ANY recognized outage/error phrase (reusing the FULL canonical predicate
        // `contains_error_status_phrase` alongside cell-specific checks, M11!).
        if td_plain_texts.is_empty() {
            return Ok(Vec::new());
        }
        let raw_cell_low = td_plain_texts.join(" ").to_ascii_lowercase();
        let has_explicit_cell_no_results = has_standalone_no_results_phrase(&raw_cell_low);
        let cleaned_cell_low = td_fragments
            .iter()
            .map(|raw_td| {
                clean_html_blocks_for_error_scan(raw_td, false, effective_query_low.as_deref())
            })
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let cell_looks_broken = contains_error_status_phrase(&cleaned_cell_low)
            || cleaned_cell_low.contains("maintenance")
            || cleaned_cell_low.contains("unavailable")
            || cleaned_cell_low.contains("error")
            || cleaned_cell_low.contains("denied")
            || cleaned_cell_low.contains('{')
            || cleaned_cell_low.contains('}');
        if has_explicit_cell_no_results && !cell_looks_broken {
            return Ok(Vec::new());
        }
        return Err(AppError::ConfigParse(
            "SubtitleCat 结果表格包含非字幕内容（可能处于维护或异常状态）".into(),
        ));
    }

    // No `sub-table` present: NEVER accept stray links or generic tables; allow empty ONLY with
    // explicit SubtitleCat search page + standalone no-results message and NO outside error body
    // (using the exact same block-aware, source-whitespace-normalized cleaner!).
    let has_html_doc = outside_low.contains("<html")
        || outside_low.contains("<!doctype html")
        || outside_low.contains("<form");
    let has_search_form = outside_low.contains("index.php?search")
        || outside_low.contains("name=\"search\"")
        || outside_low.contains("name='search'")
        || outside_low.contains("id=\"search\"");
    let cleaned_outside_low =
        clean_html_blocks_for_error_scan(&outside_table, true, effective_query_low.as_deref());
    let has_outside_error_body = contains_error_status_phrase(&cleaned_outside_low);
    let without_inputs = SUBCAT_INPUT_RE.replace_all(&outside_table, " ");
    let raw_outside_text_low = strip_html_tags_only(&without_inputs).to_ascii_lowercase();
    if has_html_doc
        && outside_low.contains("subtitlecat")
        && has_search_form
        && !has_outside_error_body
        && has_standalone_no_results_phrase(&raw_outside_text_low)
    {
        return Ok(Vec::new());
    }
    Err(AppError::ConfigParse(
        "SubtitleCat 返回非预期页面（缺少有效检索结果容器）".into(),
    ))
}

pub fn parse_subtitlecat_search_html(html: &str) -> Vec<OnlineSubtitleResult> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for caps in SUBCAT_ROW_RE.captures_iter(html) {
        let rel = caps.get(1).map(|m| m.as_str()).unwrap_or("").trim();
        let title = html_unescape_basic(caps.get(2).map(|m| m.as_str()).unwrap_or("").trim());
        if rel.is_empty() || title.is_empty() || !seen.insert(rel.to_string()) {
            continue;
        }
        let detail_url = format!(
            "https://www.subtitlecat.com/{}",
            rel.trim_start_matches('/')
        );
        out.push(OnlineSubtitleResult {
            id: format!("sc:{rel}"),
            title,
            language: "简体中文 / 多语".to_string(),
            format: "SRT".to_string(),
            download_url: detail_url,
            source: "SubtitleCat".to_string(),
            downloads: 0,
            needs_detail_resolve: true,
        });
        if out.len() >= 18 {
            break;
        }
    }
    out
}

pub fn parse_subtitlecat_detail_href(html: &str) -> Option<String> {
    for target_id in ["download_zh-CN", "download_zh-TW", "download_en"] {
        let pat = format!(
            r#"id="{}"[^>]*href="([^"]+\.srt)"|href="([^"]+\.srt)"[^>]*id="{}""#,
            regex::escape(target_id),
            regex::escape(target_id)
        );
        if let Ok(re) = Regex::new(&pat) {
            if let Some(caps) = re.captures(html) {
                if let Some(m) = caps.get(1).or_else(|| caps.get(2)) {
                    return Some(build_subtitlecat_abs_url(m.as_str()));
                }
            }
        }
    }
    let fallback_re = Regex::new(r#"href="(/subs/[^"]+\.srt)""#).ok()?;
    let caps = fallback_re.captures(html)?;
    Some(build_subtitlecat_abs_url(caps.get(1)?.as_str()))
}

fn build_subtitlecat_abs_url(href: &str) -> String {
    let raw = html_unescape_basic(href.trim());
    let path = if raw.starts_with("http://") || raw.starts_with("https://") {
        return raw.replace(' ', "%20");
    } else if raw.starts_with('/') {
        raw
    } else {
        format!("/{raw}")
    };
    let encoded_path: String = path
        .split('/')
        .map(|seg| {
            let mut s = String::new();
            for b in seg.as_bytes() {
                if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~' | b'%') {
                    s.push(*b as char);
                } else {
                    use std::fmt::Write;
                    let _ = write!(s, "%{b:02X}");
                }
            }
            s
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("https://www.subtitlecat.com{encoded_path}")
}

fn friendly_online_lang(code: &str, name: &str) -> String {
    let c = code.trim().to_ascii_lowercase();
    match c.as_str() {
        "chi" | "chs" | "zh-cn" | "zho" => "简体中文".to_string(),
        "zht" | "cht" | "zh-tw" => "繁体中文".to_string(),
        "zhe" => "中英双语".to_string(),
        "eng" | "en" => "English".to_string(),
        "jpn" | "ja" => "日本語".to_string(),
        "kor" | "ko" => "한국어".to_string(),
        _ => {
            if !name.trim().is_empty() {
                name.trim().to_string()
            } else if !c.is_empty() {
                c
            } else {
                "多语".to_string()
            }
        }
    }
}

fn language_rank(lang: &str) -> u8 {
    if lang.contains("简体") || lang.contains("双语") {
        5
    } else if lang.contains("繁体") || lang.contains("中文") {
        4
    } else if lang.contains("English") || lang.eq_ignore_ascii_case("en") {
        3
    } else {
        1
    }
}

fn html_unescape_basic(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for caps in SUBCAT_HTML_ENTITY_RE.captures_iter(s) {
        let m = caps.get(0).unwrap();
        out.push_str(&s[last..m.start()]);
        if let Some(dec) = caps.get(1) {
            if let Ok(cp) = dec.as_str().parse::<u32>() {
                push_decoded_codepoint(&mut out, cp, m.as_str());
            } else {
                out.push_str(m.as_str());
            }
        } else if let Some(hex) = caps.get(2) {
            if let Ok(cp) = u32::from_str_radix(hex.as_str(), 16) {
                push_decoded_codepoint(&mut out, cp, m.as_str());
            } else {
                out.push_str(m.as_str());
            }
        } else if let Some(named) = caps.get(3) {
            match named.as_str().to_ascii_lowercase().as_str() {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" | "ldquo" | "rdquo" => out.push('"'),
                "apos" | "lsquo" | "rsquo" => out.push('\''),
                "nbsp" | "ensp" | "emsp" | "thinsp" | "tab" | "newline" => out.push(' '),
                "ndash" => out.push('\u{2013}'),
                "mdash" => out.push('\u{2014}'),
                _ => out.push_str(m.as_str()),
            }
        } else {
            out.push_str(m.as_str());
        }
        last = m.end();
    }
    out.push_str(&s[last..]);
    out
}

fn push_decoded_codepoint(out: &mut String, cp: u32, raw_entity: &str) {
    if let Some(ch) = char::from_u32(cp) {
        if is_html_whitespace(ch) {
            out.push(' ');
        } else if matches!(ch, '\u{201C}' | '\u{201D}') {
            out.push('"');
        } else if matches!(ch, '\u{2018}' | '\u{2019}') {
            out.push('\'');
        } else if cp >= 0x20 && cp != 0x7F {
            out.push(ch);
        } else {
            out.push_str(raw_entity);
        }
    } else {
        out.push_str(raw_entity);
    }
}

// -----------------------------------------------------------------------------
// SRT / WebVTT / ASS Parsers
// -----------------------------------------------------------------------------

fn parse_srt_or_vtt_cues(raw: &str) -> Vec<SubtitleCue> {
    let mut out = Vec::new();
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut block: Vec<&str> = Vec::new();
    for line in normalized.lines().chain(std::iter::once("")) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !block.is_empty() {
                parse_srt_vtt_block(&block, &mut out);
                block.clear();
            }
        } else {
            block.push(trimmed);
        }
    }
    out
}

fn parse_srt_vtt_block(lines: &[&str], out: &mut Vec<SubtitleCue>) {
    let Some(&first) = lines.first() else {
        return;
    };
    if first.starts_with("WEBVTT") || first.starts_with("NOTE") || first.starts_with("STYLE") {
        return;
    }
    let time_idx = if first.contains("-->") { 0 } else { 1 };
    let Some(&time_line) = lines.get(time_idx) else {
        return;
    };
    let Some((start_ms, end_ms)) = parse_arrow_timespan(time_line) else {
        return;
    };
    let body: Vec<String> = lines[time_idx + 1..]
        .iter()
        .map(|l| strip_subtitle_markup(l))
        .filter(|s| !s.is_empty())
        .collect();
    if !body.is_empty() && end_ms > start_ms {
        out.push(SubtitleCue {
            start_ms,
            end_ms,
            text: body.join("\n"),
        });
    }
}

fn parse_ass_cues(raw: &str) -> Vec<SubtitleCue> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        // Standard ASS Dialogue: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
        let mut parts = rest.splitn(10, ',');
        let _layer = parts.next();
        let Some(start_str) = parts.next() else {
            continue;
        };
        let Some(end_str) = parts.next() else {
            continue;
        };
        let (Some(start_ms), Some(end_ms)) =
            (parse_timestamp_ms(start_str), parse_timestamp_ms(end_str))
        else {
            continue;
        };
        let Some(text_raw) = parts.nth(6) else {
            continue;
        };
        let text = strip_ass_tags(text_raw);
        if !text.is_empty() && end_ms > start_ms {
            out.push(SubtitleCue {
                start_ms,
                end_ms,
                text,
            });
        }
    }
    out
}

fn parse_arrow_timespan(line: &str) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start_ms = parse_timestamp_ms(left.trim())?;
    let end_token = right.split_whitespace().next()?;
    let end_ms = parse_timestamp_ms(end_token)?;
    Some((start_ms, end_ms))
}

fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let cleaned = raw.trim().replace(',', ".");
    let parts: Vec<&str> = cleaned.split(':').collect();
    let (h, m, sec_part) = match parts.as_slice() {
        [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, *s),
        [m, s] => (0u64, m.parse::<u64>().ok()?, *s),
        _ => return None,
    };
    let (s_str, frac_str) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let secs = s_str.parse::<u64>().ok()?;
    let frac_digits: String = frac_str
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let ms = match frac_digits.len() {
        0 => 0,
        1 => frac_digits.parse::<u64>().ok()? * 100,
        2 => frac_digits.parse::<u64>().ok()? * 10,
        _ => frac_digits[..3].parse::<u64>().ok()?,
    };
    Some(h * 3_600_000 + m * 60_000 + secs * 1_000 + ms)
}

fn strip_subtitle_markup(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '<' => {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '>') {
                    i += rel_end + 2;
                    continue;
                }
                out.push('<');
                i += 1;
            }
            '{' => {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '}') {
                    i += rel_end + 2;
                    continue;
                }
                out.push('{');
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out.trim().to_string()
}

fn strip_ass_tags(raw: &str) -> String {
    let replaced = raw
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ");
    replaced
        .lines()
        .map(strip_subtitle_markup)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn parses_srt_vtt_and_ass_subtitles_and_resolves_cues() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\n<i>第一行字幕</i>\r\n第二行\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,000\r\n下一句\r\n";
        let cues = parse_subtitle_cues(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&cues, 2_000).as_deref(),
            Some("第一行字幕\n第二行")
        );
        assert_eq!(active_subtitle_at(&cues, 5_000), None);
        // With +1500ms delay offset, cue [1500..4250] displays at 3000..5750
        assert_eq!(
            active_subtitle_at_with_offset(&cues, 5_000, 1_500).as_deref(),
            Some("第一行字幕\n第二行")
        );
        assert_eq!(active_subtitle_at(&cues, 61_000).as_deref(), Some("下一句"));

        let vtt = "WEBVTT\n\n00:02.000 --> 00:05.500 align:center\n<c>Hello VTT</c>\n";
        let vc = parse_subtitle_cues(vtt);
        assert_eq!(vc.len(), 1);
        assert_eq!(active_subtitle_at(&vc, 3_000).as_deref(), Some("Hello VTT"));

        let ass = "[Events]\nDialogue: 0,0:00:10.50,0:00:14.00,Default,,0,0,0,,{\\an8\\fs22}中文特效\\NEnglish\n";
        let ac = parse_subtitle_cues(ass);
        assert_eq!(ac.len(), 1);
        assert_eq!(
            active_subtitle_at(&ac, 11_000).as_deref(),
            Some("中文特效\nEnglish")
        );
    }

    #[test]
    fn decodes_gzip_gb18030_and_utf16() {
        let sample = "1\n00:00:01,000 --> 00:00:03,000\n你好世界 x < 5 和 <3\n   \n2\n00:00:04,000 --> 00:00:06,000\nMovie Dialogue: Test\n";

        // GZIP wrapped SRT (as returned by OpenSubtitles `.gz` links)
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(sample.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        let gz_cues = parse_subtitle_cues(&decode_subtitle_bytes(&gz));
        assert_eq!(gz_cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&gz_cues, 2_000).as_deref(),
            Some("你好世界 x < 5 和 <3")
        );

        // GB18030 / GBK Chinese SRT decoding
        let (gbk_bytes, _, _) = encoding_rs::GB18030.encode(sample);
        let decoded_gbk = decode_subtitle_bytes(&gbk_bytes);
        let cues = parse_subtitle_cues(&decoded_gbk);
        assert_eq!(cues.len(), 2);
        assert_eq!(
            active_subtitle_at(&cues, 2_000).as_deref(),
            Some("你好世界 x < 5 和 <3")
        );

        // UTF-16LE BOM Chinese SRT decoding
        let mut utf16le = vec![0xFF, 0xFE];
        for unit in sample.encode_utf16() {
            utf16le.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded_u16 = decode_subtitle_bytes(&utf16le);
        let u16_cues = parse_subtitle_cues(&decoded_u16);
        assert_eq!(u16_cues.len(), 2);
    }

    #[test]
    fn parses_opensubtitles_and_subtitlecat_and_cleans_query() {
        assert_eq!(
            clean_subtitle_search_query("《三体》 4K HDR 国语中字", Some("第05集")),
            "三体 E05"
        );

        let os_json = r#"[{"IDSubtitleFile":"123","SubFileName":"Three.Body.S01E01.chs.srt","SubLanguageID":"chi","LanguageName":"Chinese (simplified)","SubFormat":"srt","SubDownloadLink":"https://dl.opensubtitles.org/file/123.gz","SubDownloadsCnt":"520"}]"#;
        let os_hits = parse_opensubtitles_json(os_json);
        assert_eq!(os_hits.len(), 1);
        assert_eq!(os_hits[0].language, "简体中文");
        assert_eq!(os_hits[0].downloads, 520);

        let sc_html = r#"<td><a href="subs/695/%E4%B8%89%E4%BD%93-EP-01.html">三体-EP-01</a></td>"#;
        let sc_hits = parse_subtitlecat_search_html(sc_html);
        assert_eq!(sc_hits.len(), 1);
        assert!(sc_hits[0].needs_detail_resolve);

        let sc_detail =
            r#"<a id="download_zh-CN" href="/subs/1412/三体 EP-01-zh-CN.srt">Download</a>"#;
        let resolved = parse_subtitlecat_detail_href(sc_detail).unwrap();
        assert!(resolved.starts_with("https://www.subtitlecat.com/subs/1412/"));
        assert!(resolved.ends_with(".srt"));
        assert!(!resolved.contains(' '));

        // M11: Genuine empty JSON array / genuine empty SubtitleCat HTML succeed,
        // while error arrays and plaintext / error HTTP 200 pages fail explicitly.
        assert!(parse_opensubtitles_json_strict("[]").unwrap().is_empty());
        assert!(parse_opensubtitles_json_strict(r#"[{"error":"rate limited"}]"#).is_err());
        assert!(parse_opensubtitles_json_strict("<html>503</html>").is_err());

        assert!(
            parse_subtitlecat_search_html_strict("SubtitleCat search temporarily unavailable")
                .is_err()
        );
        assert!(parse_subtitlecat_search_html_strict(
            "<!DOCTYPE html><html><body><h1>SubtitleCat</h1><p>Just a moment...</p></body></html>"
        )
        .is_err());
        // M11 Round 4 tricky fixtures: error page containing a stray subs link, and branded generic 503 table
        assert!(parse_subtitlecat_search_html_strict(
            r#"<html>SubtitleCat access denied <a href="subs/old.html">Popular</a></html>"#
        )
        .is_err());
        assert!(parse_subtitlecat_search_html_strict(
            r#"<html><body>SubtitleCat <table><tr><td>503</td></tr></table></body></html>"#
        )
        .is_err());
        // M11 Round 5 tricky fixtures: search input + stray link outside sub-table, stray link in thead,
        // and branded maintenance sub-table (even with external "0 results" prose)
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><form><input name="search"></form><a href="subs/old.html">Popular</a></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body>SubtitleCat <table class="sub-table"><tr><td>Maintenance</td></tr></table></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><p>0 results</p><table class="sub-table"><tbody><tr><td>Maintenance</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><table class="sub-table"><thead><tr><th><a href="subs/old.html">Popular</a></th></tr></thead><tbody><tr><td>Maintenance</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        // M11 Round 6 tricky fixtures: positive count ("10 results") MUST NOT match "0 results",
        // and JSON error cell `<td>{"error":"maintenance"}</td>` MUST NOT become blank!
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><table class="sub-table"><tbody><tr><td>10 results</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><form action="index.php"><input name="search"></form><p>SubtitleCat: 10 results</p></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><table class="sub-table"><tbody><tr><td>{"error":"maintenance"}</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        // R5-03 valid counterexamples: cdnjs.cloudflare.com + echoed search <input value="Access Denied (2015)">
        // + echoed search <title>/<h2> + numeric <td>503</td> inside valid sub-table MUST succeed!
        let valid_with_cdn_and_503 = parse_subtitlecat_search_html_strict(
            r#"<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title><script src="https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js"></script></head><body><form action="index.php"><input name="search" value="Access Denied (2015)"></form><h2>Search results for "Access Denied (2015)"</h2><table class="table sub-table"><tbody><tr><td><a href="subs/123/Access-Denied.html">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>"#,
        )
        .unwrap();
        assert_eq!(valid_with_cdn_and_503.len(), 1);
        assert_eq!(valid_with_cdn_and_503[0].title, "Access Denied (2015)");
        // Standalone error heading alongside a table MUST still reject:
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><head><title>Access Denied</title></head><body><h1>Access Denied</h1><table class="sub-table"><tbody><tr><td><a href="subs/old.html">Popular</a></td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><form action="index.php"><input name="search"></form><table class="sub-table"><thead><tr><th>Name</th></tr></thead><tbody></tbody></table><!-- SubtitleCat --></body></html>"#
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tr><th>Name</th><th>Downloads</th></tr></table></body></html>"#
            )
            .unwrap()
            .is_empty()
        );
        // M11 Round 7 & Round 8 fixtures: error paragraph alongside an empty sub-table (even right
        // after a preceding `<p>Search results for Dune</p>` block!) MUST fail!
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><p>Service unavailable</p><table class="sub-table"><tbody></tbody></table></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><p>Search results for Dune</p><p>Service unavailable</p><table class="sub-table"><tbody></tbody></table></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><p>Search results for Dune: Service unavailable</p><table class="sub-table"><tbody></tbody></table></html>"#
            )
            .is_err()
        );
        // R5-03 Round 7 & Round 8 opposite fixtures: echoed query in title/form/heading OR inside a
        // zero-result status cell MUST succeed as empty, while genuine denial cells still fail!
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title></head><body><form action="index.php"><input name="search" value="Access Denied (2015)"></form><h2>Search results for "Access Denied (2015)"</h2><p>0 results</p></body></html>"#
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>0 results for "Access Denied (2015)"</td></tr></tbody></table></body></html>"#
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>Access denied (0 results)</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>0 results for "Dune": Access denied</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        // M11 Round 9 fixtures: source-wrapped `<p>Service\nunavailable</p>` and cell `<br>` boundary
        // `<td>0 results for Dune<br>Access denied</td>` MUST both reject!
        for sep in ["\n", "\r\n"] {
            let wrapped_outage = format!(
                r#"<html><p>Service{sep}unavailable</p><table class="sub-table"><tbody></tbody></table></html>"#
            );
            assert!(parse_subtitlecat_search_html_strict(&wrapped_outage).is_err());
        }
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<html><body><table class="sub-table"><tbody><tr><td>0 results for Dune<br>Access denied</td></tr></tbody></table></body></html>"#
            )
            .is_err()
        );
        // R5-03 Round 9 fixtures: ordinary HTML whitespace (space, LF, CRLF) inside wrapped query echo
        // MUST behave identically and succeed as empty!
        for sep in [" ", "\n", "\r\n"] {
            let wrapped_valid_page = format!(
                r#"<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title></head><body><form action="index.php"><input name="search" value="Access Denied (2015)"></form><p>0 results for{sep}"Access Denied (2015)"</p></body></html>"#
            );
            assert!(parse_subtitlecat_search_html_strict(&wrapped_valid_page)
                .unwrap()
                .is_empty());
            let wrapped_valid_cell = format!(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>0 results for{sep}"Access Denied (2015)"</td></tr></tbody></table></body></html>"#
            );
            assert!(parse_subtitlecat_search_html_strict(&wrapped_valid_cell)
                .unwrap()
                .is_empty());
        }
        // M11 Round 10 & Round 11 full matrix: EVERY recognized outage phrase MUST reject in
        // paragraphs, status cells (`<br>{phrase}`), AND standalone headings (`title`, `h1`-`h3`),
        // while echoed search titles/headings & quoted zero-result cells still succeed cleanly!
        for phrase in SUBCAT_ERROR_PHRASES {
            let outside_outage = format!(
                r#"<html><p>{phrase}</p><table class="sub-table"><tbody></tbody></table></html>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&outside_outage).is_err(),
                "M11: outside outage phrase `{phrase}` must fail"
            );
            let cell_outage = format!(
                r#"<html><body><table class="sub-table"><tbody><tr><td>0 results for Dune<br>{phrase}</td></tr></tbody></table></body></html>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&cell_outage).is_err(),
                "M11: cell outage phrase `{phrase}` after zero count must fail"
            );
            let quoted_title_ok = format!(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>0 results for "{phrase}"</td></tr></tbody></table></body></html>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&quoted_title_ok)
                    .unwrap()
                    .is_empty(),
                "R5-03: quoted title echo `{phrase}` inside zero-result cell must succeed as empty"
            );
            for tag in ["title", "h1", "h2", "h3"] {
                let heading_outage = format!(
                    r#"<html><{tag}>{phrase}</{tag}><table class="sub-table"><tbody></tbody></table></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict(&heading_outage).is_err(),
                    "M11: standalone `<{tag}>{phrase}</{tag}>` outage heading must fail"
                );
                let echoed_heading_ok = format!(
                    r#"<!DOCTYPE html><html><{tag}>Search results for "{phrase}" - SubtitleCat</{tag}><body><form action="index.php"><input name="search" value="{phrase}"></form><p>0 results</p></body></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict(&echoed_heading_ok)
                        .unwrap()
                        .is_empty(),
                    "R5-03: echoed `<{tag}>Search results for \"{phrase}\"</{tag}>` must succeed as empty"
                );
                let zero_echo_heading_ok = format!(
                    r#"<!DOCTYPE html><html><body><{tag}>0 results for "{phrase}"</{tag}><table class="sub-table"><tbody></tbody></table></body></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict(&zero_echo_heading_ok)
                        .unwrap()
                        .is_empty(),
                    "R5-03: echoed `<{tag}>0 results for \"{phrase}\"</{tag}>` must succeed as empty"
                );
                // M11 Round 12: headings beginning with `Search ...` WITHOUT a confirmed `for`
                // query echo (e.g. `<h1>Search temporarily unavailable</h1>`) MUST fail!
                let search_prefixed_outage = format!(
                    r#"<html><{tag}>Search {phrase}</{tag}><table class="sub-table"><tbody></tbody></table></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict(&search_prefixed_outage).is_err(),
                    "M11: `<{tag}>Search {phrase}</{tag}>` outage heading must fail (no query)"
                );
                assert!(
                    parse_subtitlecat_search_html_strict_for_query(
                        &search_prefixed_outage,
                        Some(phrase),
                    )
                    .is_err(),
                    "M11: `<{tag}>Search {phrase}</{tag}>` outage heading must fail even when query matches phrase"
                );
                // M11 Round 12: residual status text after confirmed query echo MUST fail!
                let residual_outage = format!(
                    r#"<html><{tag}>Search results for Dune - {phrase}</{tag}><table class="sub-table"><tbody></tbody></table></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict_for_query(&residual_outage, Some("Dune"))
                        .is_err(),
                    "M11: `<{tag}>Search results for Dune - {phrase}</{tag}>` must fail"
                );
                // M11 Round 12: branded outage heading MUST fail when query does not match!
                let branded_outage = format!(
                    r#"<html><{tag}>SubtitleCat - {phrase}</{tag}><table class="sub-table"><tbody></tbody></table></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict(&branded_outage).is_err(),
                    "M11: unconfirmed `<{tag}>SubtitleCat - {phrase}</{tag}>` must fail"
                );
                assert!(
                    parse_subtitlecat_search_html_strict_for_query(&branded_outage, Some("Dune"))
                        .is_err(),
                    "M11: `<{tag}>SubtitleCat - {phrase}</{tag}>` for unrelated query Dune must fail"
                );
                // R5-03 Round 12: standalone denial heading MUST still reject even if submitted
                // query equals the phrase!
                let standalone_denial_with_row = format!(
                    r#"<html><{tag}>{phrase}</{tag}><body><table class="sub-table"><tbody><tr><td><a href="subs/1/Hit.html">Hit</a></td></tr></tbody></table></body></html>"#
                );
                assert!(
                    parse_subtitlecat_search_html_strict_for_query(
                        &standalone_denial_with_row,
                        Some(phrase),
                    )
                    .is_err(),
                    "R5-03: standalone `<{tag}>{phrase}</{tag}>` must reject even when query equals phrase"
                );
            }
            // R5-03 Round 12: branded title with confirmed query retains valid result row!
            let branded_hit_html = format!(
                r#"<!DOCTYPE html><html><head><title>SubtitleCat - {phrase}</title></head><body><form action="index.php"><input name="search" value="{phrase}"></form><table class="sub-table"><tbody><tr><td><a href="subs/123/Hit.html">{phrase}</a></td></tr></tbody></table></body></html>"#
            );
            let branded_hits =
                parse_subtitlecat_search_html_strict_for_query(&branded_hit_html, Some(phrase))
                    .unwrap();
            assert_eq!(branded_hits.len(), 1);
            assert_eq!(branded_hits[0].title, *phrase);
        }
        // Round 12 exact M11 + R5-03 regressions:
        // 1. `<h1>Search temporarily unavailable</h1>` MUST fail regardless of submitted query.
        let search_temp_unavail = r#"<h1>Search temporarily unavailable</h1><table class="sub-table"><tbody></tbody></table>"#;
        assert!(parse_subtitlecat_search_html_strict(search_temp_unavail).is_err());
        assert!(
            parse_subtitlecat_search_html_strict_for_query(search_temp_unavail, Some("Dune"))
                .is_err()
        );
        assert!(parse_subtitlecat_search_html_strict_for_query(
            search_temp_unavail,
            Some("Temporarily unavailable"),
        )
        .is_err());
        // 2. Existing one-hit fixture with `<title>SubtitleCat - Access Denied (2015)</title>`
        //    MUST retain its 1 hit (both 1-arg via `<input value>` and 2-arg with submitted query).
        let branded_access_denied_fixture = r#"<!DOCTYPE html><html><head><title>SubtitleCat - Access Denied (2015)</title><script src="https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js"></script></head><body><form action="index.php"><input name="search" value="Access Denied (2015)"></form><h2>Search results for "Access Denied (2015)"</h2><table class="table sub-table"><tbody><tr><td><a href="subs/123/Access-Denied.html">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>"#;
        let branded_1arg =
            parse_subtitlecat_search_html_strict(branded_access_denied_fixture).unwrap();
        assert_eq!(branded_1arg.len(), 1);
        assert_eq!(branded_1arg[0].title, "Access Denied (2015)");
        let branded_2arg = parse_subtitlecat_search_html_strict_for_query(
            branded_access_denied_fixture,
            Some("Access Denied (2015)"),
        )
        .unwrap();
        assert_eq!(branded_2arg.len(), 1);
        assert_eq!(branded_2arg[0].title, "Access Denied (2015)");
        // Suffix brand without `<input>` works when submitted query confirms it, and rejects unconfirmed:
        let branded_suffix_no_input = r#"<!DOCTYPE html><html><head><title>Access Denied (2015) - SubtitleCat</title></head><body><table class="sub-table"><tbody><tr><td><a href="subs/123/Access-Denied.html">Access Denied (2015)</a></td></tr></tbody></table></body></html>"#;
        let suffix_hits = parse_subtitlecat_search_html_strict_for_query(
            branded_suffix_no_input,
            Some("Access Denied (2015)"),
        )
        .unwrap();
        assert_eq!(suffix_hits.len(), 1);
        assert_eq!(suffix_hits[0].title, "Access Denied (2015)");
        assert!(parse_subtitlecat_search_html_strict(branded_suffix_no_input).is_err());
        // Residual outage text in branded title + short/prefix queries + spoofed `<input>` MUST fail:
        assert!(
            parse_subtitlecat_search_html_strict_for_query(
                r#"<html><head><title>SubtitleCat - Access Denied (2015) - Service unavailable</title></head><body><table class="sub-table"><tbody></tbody></table></body></html>"#,
                Some("Access Denied (2015)"),
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict_for_query(
                r#"<html><head><title>SubtitleCat - Service unavailable</title></head><body><table class="sub-table"><tbody></tbody></table></body></html>"#,
                Some("a"),
            )
            .is_err()
        );
        assert!(
            parse_subtitlecat_search_html_strict_for_query(
                r#"<html><head><title>SubtitleCat - Service unavailable</title></head><body><form><input name="search" value="Service unavailable"></form><table class="sub-table"><tbody></tbody></table></body></html>"#,
                Some("Dune"),
            )
            .is_err()
        );
        // Round 13 M11 + R5-03 + R13-01 regressions:
        // 1. HTML whitespace entities (`&nbsp;`, `&#160;`, `&#xA0;`, `&#x00a0;`, `&#32;`, `&ensp;`,
        //    raw UTF-8 `\u{00A0}`) and inline-tag split words (`<span>un</span>available`) MUST reject!
        for ws in [
            "&nbsp;", "&NBSP;", "&#160;", "&#xA0;", "&#x00a0;", "&#32;", "&ensp;", "\u{00A0}",
        ] {
            let nbsp_heading = format!(
                r#"<h1>Search temporarily{ws}unavailable</h1><table class="sub-table"><tbody></tbody></table>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&nbsp_heading).is_err(),
                "M11 Round 13: `{ws}` in outage heading must reject (no query)"
            );
            assert!(
                parse_subtitlecat_search_html_strict_for_query(&nbsp_heading, Some("Dune"))
                    .is_err(),
                "M11 Round 13: `{ws}` in outage heading must reject (with query)"
            );
            let nbsp_para = format!(
                r#"<html><p>Service{ws}unavailable</p><table class="sub-table"><tbody></tbody></table></html>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&nbsp_para).is_err(),
                "M11 Round 13: `{ws}` in outage paragraph must reject"
            );
            let nbsp_cell = format!(
                r#"<html><body><table class="sub-table"><tbody><tr><td>0 results for Dune<br>Too{ws}many requests</td></tr></tbody></table></body></html>"#
            );
            assert!(
                parse_subtitlecat_search_html_strict(&nbsp_cell).is_err(),
                "M11 Round 13: `{ws}` in outage status cell must reject"
            );
        }
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<h1>Search temporarily <span>un</span>available</h1><table class="sub-table"><tbody></tbody></table>"#
            )
            .is_err()
        );
        // 2. Existing one-hit fixture with inline markup inside quotes
        //    `<h2>Search results for "<strong>Access Denied (2015)</strong>"</h2>` MUST retain its
        //    1 hit in BOTH overloads (and still reject when followed by genuine outage text)!
        let inline_tag_hit_fixture = r#"<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title><script src="https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js"></script></head><body><form action="index.php"><input name="search" value="Access Denied (2015)"></form><h2>Search results for "<strong>Access Denied (2015)</strong>"</h2><table class="table sub-table"><tbody><tr><td><a href="subs/123/Access-Denied.html">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>"#;
        let inline_1arg = parse_subtitlecat_search_html_strict(inline_tag_hit_fixture).unwrap();
        assert_eq!(inline_1arg.len(), 1);
        assert_eq!(inline_1arg[0].title, "Access Denied (2015)");
        let inline_2arg = parse_subtitlecat_search_html_strict_for_query(
            inline_tag_hit_fixture,
            Some("Access Denied (2015)"),
        )
        .unwrap();
        assert_eq!(inline_2arg.len(), 1);
        assert_eq!(inline_2arg[0].title, "Access Denied (2015)");
        assert!(
            parse_subtitlecat_search_html_strict_for_query(
                r#"<!DOCTYPE html><html><body><h2>Search results for "<strong>Access Denied (2015)</strong>" - <em>Service unavailable</em></h2><table class="sub-table"><tbody></tbody></table></body></html>"#,
                Some("Access Denied (2015)"),
            )
            .is_err()
        );
        // 3. Dense single-block repetitive lead-in (10,000x `results for x; ` in one ~150 KB `<p>`
        //    block) MUST complete linearly with zero quadratic blowup and reject trailing outage!
        let mut dense_ok = String::with_capacity(160_000);
        dense_ok.push_str(r#"<!DOCTYPE html><html><body><p>"#);
        for _ in 0..10_000 {
            dense_ok.push_str("results for x; ");
        }
        let mut dense_err = dense_ok.clone();
        dense_ok.push_str(r#"</p><table class="sub-table"><tbody></tbody></table></body></html>"#);
        dense_err.push_str(
            r#"Service unavailable</p><table class="sub-table"><tbody></tbody></table></body></html>"#,
        );
        assert!(
            parse_subtitlecat_search_html_strict_for_query(&dense_ok, Some("x"))
                .unwrap()
                .is_empty()
        );
        assert!(parse_subtitlecat_search_html_strict_for_query(&dense_err, Some("x")).is_err());
        // R9-01: Multiline 1,000-block response (with BOTH blank & non-blank query-echo blocks)
        // MUST compile zero additional regexes once warmed (for both 1-arg and 2-arg paths)!
        let mut multiline = String::from(
            r#"<!DOCTYPE html><html><body><form action="index.php"><input name="search"></form>"#,
        );
        for _ in 0..500 {
            multiline.push_str("\n<div>   </div>\n<p>Search results for \"Dune\"</p>\n");
        }
        multiline.push_str(r#"<table class="sub-table"><tbody></tbody></table></body></html>"#);
        assert!(parse_subtitlecat_search_html_strict(&multiline)
            .unwrap()
            .is_empty());
        assert!(
            parse_subtitlecat_search_html_strict_for_query(&multiline, Some("Dune"))
                .unwrap()
                .is_empty()
        );
        let compilations_after_first =
            SUBCAT_REGEX_COMPILATIONS.load(std::sync::atomic::Ordering::Relaxed);
        assert!(parse_subtitlecat_search_html_strict(&multiline)
            .unwrap()
            .is_empty());
        assert!(
            parse_subtitlecat_search_html_strict_for_query(&multiline, Some("Dune"))
                .unwrap()
                .is_empty()
        );
        let compilations_after_second =
            SUBCAT_REGEX_COMPILATIONS.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            compilations_after_first, compilations_after_second,
            "R9-01: SubtitleCat parser regexes must be compiled once via LazyLock, not per call or per line"
        );
        assert!(
            parse_subtitlecat_search_html_strict(
                r#"<!DOCTYPE html><html><body><table class="sub-table"><tbody><tr><td>0 results</td></tr></tbody></table></body></html>"#
            )
            .unwrap()
            .is_empty()
        );
    }
}
