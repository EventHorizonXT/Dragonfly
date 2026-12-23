//! IPTV playlist parsers for standard `#EXTM3U`, TVBox `分组,#genre#` TXT,
//! and TVBox JSON live list formats.

use std::collections::HashMap;

use core_model::{AppError, LiveChannel, LiveGroup};

const DEFAULT_GROUP_NAME: &str = "未分组";

/// Parsed IPTV playlist containing grouped channels and optional EPG URLs
/// discovered from `#EXTM3U` headers or JSON metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlaylist {
    pub epg_urls: Vec<String>,
    pub groups: Vec<LiveGroup>,
}

/// Auto-detects JSON, `#EXTM3U`, or TVBox TXT format and parses the playlist.
pub fn parse_playlist(content: &str) -> Result<ParsedPlaylist, AppError> {
    let cleaned = strip_bom(content);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(AppError::ConfigParse("Empty live playlist".into()));
    }

    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(parsed) = parse_json_live(trimmed) {
            if !parsed.groups.is_empty() {
                return Ok(parsed);
            }
        }
    }

    let is_m3u = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(8)
        .any(|l| l.starts_with("#EXTM3U") || l.starts_with("#EXTINF"));

    if is_m3u {
        parse_m3u(cleaned)
    } else {
        parse_txt(cleaned)
    }
}

/// Parses a TVBox JSON live playlist such as:
/// `[{"name": "央视频道", "channels": [{"name": "CCTV-1", "urls": ["http://..."]}]}]`.
pub fn parse_json_live(content: &str) -> Result<ParsedPlaylist, AppError> {
    let val: serde_json::Value = serde_json::from_str(strip_bom(content).trim())
        .map_err(|e| AppError::ConfigParse(format!("Invalid JSON live playlist: {e}")))?;

    let mut epg_urls = Vec::new();
    let mut builder = GroupBuilder::default();

    let groups_array = if let Some(arr) = val.as_array() {
        arr
    } else if let Some(obj) = val.as_object() {
        for key in ["epg", "epgUrl", "epg_url", "x-tvg-url"] {
            if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
                push_unique_epg_urls(&mut epg_urls, s);
            }
        }
        obj.get("groups")
            .or_else(|| obj.get("lives"))
            .or_else(|| obj.get("channels"))
            .or_else(|| obj.get("data"))
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                AppError::ConfigParse("JSON live playlist missing group/channel array".into())
            })?
    } else {
        return Err(AppError::ConfigParse(
            "JSON live playlist must be an array or object".into(),
        ));
    };

    for entry in groups_array {
        let Some(obj) = entry.as_object() else {
            continue;
        };

        // Case 1: group object with `channels` array
        if let Some(channels) = obj.get("channels").and_then(|v| v.as_array()) {
            let group_name = obj
                .get("name")
                .or_else(|| obj.get("group"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_GROUP_NAME);

            if let Some(epg) = obj.get("epg").and_then(|v| v.as_str()) {
                push_unique_epg_urls(&mut epg_urls, epg);
            }

            let group_headers =
                parse_json_headers(obj.get("headers").or_else(|| obj.get("header")));
            for ch in channels {
                ingest_json_channel(&mut builder, group_name, &group_headers, ch);
            }
            continue;
        }

        // Case 2: flat channel object directly inside top-level array
        let group_name = obj
            .get("group")
            .or_else(|| obj.get("group-title"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_GROUP_NAME);
        ingest_json_channel(&mut builder, group_name, &HashMap::new(), entry);
    }

    Ok(ParsedPlaylist {
        epg_urls,
        groups: builder.finish(),
    })
}

fn ingest_json_channel(
    builder: &mut GroupBuilder,
    group_name: &str,
    inherited_headers: &HashMap<String, String>,
    ch: &serde_json::Value,
) {
    let Some(obj) = ch.as_object() else {
        return;
    };
    let name = obj
        .get("name")
        .or_else(|| obj.get("title"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string();
    if name.is_empty() {
        return;
    }

    let tvg_id = obj
        .get("tvg_id")
        .or_else(|| obj.get("tvg-id"))
        .or_else(|| obj.get("epg_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let tvg_name = obj
        .get("tvg_name")
        .or_else(|| obj.get("tvg-name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let tvg_logo = obj
        .get("tvg_logo")
        .or_else(|| obj.get("tvg-logo"))
        .or_else(|| obj.get("logo"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let mut base_headers = inherited_headers.clone();
    for (k, v) in parse_json_headers(obj.get("headers").or_else(|| obj.get("header"))) {
        base_headers.insert(k, v);
    }
    if let Some(ua) = obj
        .get("ua")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        base_headers
            .entry("User-Agent".to_string())
            .or_insert_with(|| ua.to_string());
    }

    let mut raw_urls: Vec<String> = Vec::new();
    if let Some(arr) = obj.get("urls").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(u) = item.as_str() {
                raw_urls.push(u.to_string());
            } else if let Some(u) = item.get("url").and_then(|v| v.as_str()) {
                raw_urls.push(u.to_string());
            }
        }
    } else if let Some(u) = obj.get("url").and_then(|v| v.as_str()) {
        raw_urls.push(u.to_string());
    }

    for raw_url in raw_urls {
        for candidate in split_txt_backup_urls(&raw_url) {
            let (clean_url, pipe_headers) = parse_stream_url_and_headers(candidate);
            if clean_url.is_empty() {
                continue;
            }
            let mut merged = base_headers.clone();
            for (k, v) in pipe_headers {
                merged.insert(k, v);
            }
            builder.add_channel(
                group_name,
                name.clone(),
                clean_url,
                tvg_id.clone(),
                tvg_name.clone(),
                tvg_logo.clone(),
                merged,
            );
        }
    }
}

/// Parses a standard `#EXTM3U` playlist including `tvg-id`, `tvg-name`,
/// `tvg-logo`, `group-title`, `#EXTGRP`, `#EXTVLCOPT`, `#EXTHTTP`,
/// `#KODIPROP`, and pipe `|Header=Value` syntax.
pub fn parse_m3u(content: &str) -> Result<ParsedPlaylist, AppError> {
    let cleaned = strip_bom(content);
    let mut epg_urls = Vec::new();
    let mut builder = GroupBuilder::default();

    let mut pending_meta: Option<PendingExtInf> = None;
    let mut pending_group_override: Option<String> = None;
    let mut pending_headers: HashMap<String, String> = HashMap::new();

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(rest) = line.strip_prefix("#EXTM3U") {
            let attrs = parse_m3u_attributes(rest);
            for key in ["x-tvg-url", "url-tvg", "tvg-url"] {
                if let Some(val) = attrs.get(key) {
                    push_unique_epg_urls(&mut epg_urls, val);
                }
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_headers.clear();
            pending_group_override = None;
            pending_meta = Some(parse_extinf_line(rest));
            continue;
        }

        if let Some(grp) = strip_prefix_ignore_ascii_case(line, "#EXTGRP:") {
            let g = grp.trim();
            if !g.is_empty() {
                pending_group_override = Some(g.to_string());
                if let Some(meta) = pending_meta.as_mut() {
                    meta.group = g.to_string();
                }
            }
            continue;
        }

        if let Some(opt) = strip_prefix_ignore_ascii_case(line, "#EXTVLCOPT:") {
            if let Some((k, v)) = opt.split_once('=') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "http-user-agent" => {
                        pending_headers.insert("User-Agent".to_string(), v.trim().to_string());
                    }
                    "http-referrer" | "http-referer" => {
                        pending_headers.insert("Referer".to_string(), v.trim().to_string());
                    }
                    "http-origin" => {
                        pending_headers.insert("Origin".to_string(), v.trim().to_string());
                    }
                    _ => {}
                }
            }
            continue;
        }

        if let Some(raw_json) = strip_prefix_ignore_ascii_case(line, "#EXTHTTP:") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json.trim()) {
                for (k, v) in parse_json_headers(Some(&val)) {
                    pending_headers.insert(k, v);
                }
            }
            continue;
        }

        if let Some(prop) = strip_prefix_ignore_ascii_case(line, "#KODIPROP:") {
            if let Some((k, v)) = prop.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "inputstream.adaptive.stream_headers"
                    | "inputstream.adaptive.manifest_headers" => {
                        for pair in val.split('&') {
                            if let Some((hk, hv)) = pair.split_once('=') {
                                let hk = hk.trim();
                                let hv = percent_decode_header_value(hv.trim());
                                if !hk.is_empty() && !hv.is_empty() {
                                    pending_headers.insert(hk.to_string(), hv);
                                }
                            }
                        }
                    }
                    "http-user-agent" if !val.is_empty() => {
                        pending_headers.insert("User-Agent".to_string(), val.to_string());
                    }
                    "http-referrer" | "http-referer" if !val.is_empty() => {
                        pending_headers.insert("Referer".to_string(), val.to_string());
                    }
                    _ => {}
                }
            }
            continue;
        }

        if line.starts_with('#') {
            continue;
        }

        // Stream URL line
        let (clean_url, pipe_headers) = parse_stream_url_and_headers(line);
        if clean_url.is_empty() {
            pending_meta = None;
            pending_group_override = None;
            pending_headers.clear();
            continue;
        }

        let mut merged_headers = std::mem::take(&mut pending_headers);
        for (k, v) in pipe_headers {
            merged_headers.insert(k, v);
        }

        let override_group = pending_group_override.take();
        let meta = pending_meta.take().unwrap_or_else(|| PendingExtInf {
            name: clean_url.clone(),
            group: override_group
                .clone()
                .unwrap_or_else(|| DEFAULT_GROUP_NAME.to_string()),
            tvg_id: None,
            tvg_name: None,
            tvg_logo: None,
        });
        let group = override_group.unwrap_or(meta.group);

        builder.add_channel(
            &group,
            meta.name,
            clean_url,
            meta.tvg_id,
            meta.tvg_name,
            meta.tvg_logo,
            merged_headers,
        );
    }

    Ok(ParsedPlaylist {
        epg_urls,
        groups: builder.finish(),
    })
}

/// Parses a TVBox TXT live playlist using `分组名,#genre#` group headers.
pub fn parse_txt(content: &str) -> Result<ParsedPlaylist, AppError> {
    let cleaned = strip_bom(content);
    let mut builder = GroupBuilder::default();
    let mut current_group = DEFAULT_GROUP_NAME.to_string();

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        let Some((left, right)) = line.split_once(',') else {
            continue;
        };
        let left = left.trim();
        let right = right.trim();
        if left.is_empty() || right.is_empty() {
            continue;
        }

        if right.eq_ignore_ascii_case("#genre#") {
            current_group = left.to_string();
            continue;
        }

        for candidate in split_txt_backup_urls(right) {
            let (clean_url, headers) = parse_stream_url_and_headers(candidate);
            if clean_url.is_empty() {
                continue;
            }
            builder.add_channel(
                &current_group,
                left.to_string(),
                clean_url,
                None,
                None,
                None,
                headers,
            );
        }
    }

    Ok(ParsedPlaylist {
        epg_urls: Vec::new(),
        groups: builder.finish(),
    })
}

/// Splits TVBox backup URLs joined by `#` ONLY when the text following `#`
/// starts with a stream URL scheme, preserving URL `#fragment` suffixes.
fn split_txt_backup_urls(right: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in right.char_indices() {
        if ch == '#' && idx > start {
            let after = right[idx + 1..].trim_start();
            if starts_with_stream_scheme(after) {
                let seg = right[start..idx].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                start = idx + 1;
            }
        }
    }
    let tail = right[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn starts_with_stream_scheme(s: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "http://",
        "https://",
        "rtmp://",
        "rtmps://",
        "rtsp://",
        "udp://",
        "rtp://",
        "mms://",
        "mmsh://",
        "p2p://",
        "p3p://",
        "mitv://",
        "tvbus://",
        "webview://",
        "file://",
    ];
    let lower_prefix: String = s.chars().take(12).map(|c| c.to_ascii_lowercase()).collect();
    SCHEMES
        .iter()
        .any(|scheme| lower_prefix.starts_with(scheme))
}

struct PendingExtInf {
    name: String,
    group: String,
    tvg_id: Option<String>,
    tvg_name: Option<String>,
    tvg_logo: Option<String>,
}

fn parse_extinf_line(rest: &str) -> PendingExtInf {
    let (meta_part, name_part) = split_extinf_header_and_title(rest);
    let attrs = parse_m3u_attributes(meta_part);

    let group = attrs
        .get("group-title")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_GROUP_NAME)
        .to_string();

    let tvg_id = attrs
        .get("tvg-id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let tvg_name = attrs
        .get("tvg-name")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let tvg_logo = attrs
        .get("tvg-logo")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let name = name_part
        .trim()
        .is_empty()
        .then(|| tvg_name.clone().or_else(|| tvg_id.clone()))
        .flatten()
        .unwrap_or_else(|| name_part.trim().to_string());

    PendingExtInf {
        name,
        group,
        tvg_id,
        tvg_name,
        tvg_logo,
    }
}

/// Splits `#EXTINF:` payload at the first comma outside double quotes.
fn split_extinf_header_and_title(s: &str) -> (&str, &str) {
    let mut in_quotes = false;
    for (idx, ch) in s.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return (&s[..idx], &s[idx + 1..]),
            _ => {}
        }
    }
    (s, "")
}

/// Parses `key="value"` and `key=value` attributes inside `#EXTM3U` / `#EXTINF`.
fn parse_m3u_attributes(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        let key = input[key_start..i].trim().to_ascii_lowercase();
        i += 1; // skip '='

        if i >= bytes.len() {
            break;
        }

        let value = if bytes[i] == b'"' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let val = input[val_start..i].to_string();
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            val
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            input[val_start..i].to_string()
        };

        if !key.is_empty() {
            map.insert(key, value);
        }
    }

    map
}

/// Strips optional `$remark` suffix and parses optional `|Key=Val&Key2=Val2` headers.
fn parse_stream_url_and_headers(raw: &str) -> (String, HashMap<String, String>) {
    let trimmed = raw.trim();
    let mut headers = HashMap::new();

    if let Some((url_part, header_part)) = trimmed.split_once('|') {
        let clean_url = strip_dollar_remark(url_part);
        let clean_header_part = strip_dollar_remark(header_part);
        for pair in clean_header_part.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                if !key.is_empty() && !val.is_empty() {
                    headers.insert(key.to_string(), val.to_string());
                }
            }
        }
        (clean_url, headers)
    } else {
        (strip_dollar_remark(trimmed), headers)
    }
}

fn strip_dollar_remark(s: &str) -> String {
    let trimmed = s.trim();
    let Some(q_idx) = trimmed.find('?') else {
        return match trimmed.split_once('$') {
            Some((before, _)) => before.trim().to_string(),
            None => trimmed.to_string(),
        };
    };

    // URL has a query string: preserve `$` inside query parameter tokens (e.g. `?a=x$y&b=1`),
    // and only strip a trailing `$remark` after `?` when it clearly looks like a TVBox remark.
    if let Some((before, after)) = trimmed.rsplit_once('$') {
        if before.len() > q_idx
            && !after.contains('&')
            && !after.contains('=')
            && !after.contains('/')
        {
            let tag = after.trim();
            let lower = tag.to_ascii_lowercase();
            let is_remark = tag.is_empty()
                || !tag.is_ascii()
                || after.starts_with(char::is_whitespace)
                || matches!(
                    lower.as_str(),
                    "hd" | "sd"
                        | "fhd"
                        | "uhd"
                        | "4k"
                        | "8k"
                        | "1080p"
                        | "720p"
                        | "ipv4"
                        | "ipv6"
                        | "main"
                        | "backup"
                        | "live"
                )
                || lower.starts_with("line")
                || lower.starts_with("ipv");
            if is_remark {
                return before.trim().to_string();
            }
        }
    }

    trimmed.to_string()
}

fn parse_json_headers(val: Option<&serde_json::Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(obj) = val.and_then(|v| v.as_object()) else {
        return out;
    };
    for (k, v) in obj {
        let key = k.trim();
        let value = match v {
            serde_json::Value::String(s) => s.trim().to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            _ => continue,
        };
        if !key.is_empty() && !value.is_empty() {
            out.insert(key.to_string(), value);
        }
    }
    out
}

fn push_unique_epg_urls(target: &mut Vec<String>, raw: &str) {
    for url in raw.split(',').map(str::trim).filter(|u| !u.is_empty()) {
        if !target.iter().any(|existing| existing == url) {
            target.push(url.to_string());
        }
    }
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let pbytes = prefix.as_bytes();
    if bytes.len() >= pbytes.len() && bytes[..pbytes.len()].eq_ignore_ascii_case(pbytes) {
        Some(&s[pbytes.len()..])
    } else {
        None
    }
}

fn percent_decode_header_value(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

#[derive(Default)]
struct GroupBuilder {
    groups: Vec<LiveGroup>,
    group_indices: HashMap<String, usize>,
    channel_indices: HashMap<(usize, String), usize>,
}

impl GroupBuilder {
    #[allow(clippy::too_many_arguments)]
    fn add_channel(
        &mut self,
        group_name: &str,
        channel_name: String,
        url: String,
        tvg_id: Option<String>,
        tvg_name: Option<String>,
        tvg_logo: Option<String>,
        headers: HashMap<String, String>,
    ) {
        let group_idx = match self.group_indices.get(group_name).copied() {
            Some(idx) => idx,
            None => {
                let idx = self.groups.len();
                self.groups.push(LiveGroup {
                    name: group_name.to_string(),
                    channels: Vec::new(),
                });
                self.group_indices.insert(group_name.to_string(), idx);
                idx
            }
        };

        let ch_key = (group_idx, channel_name.clone());
        if let Some(&ch_idx) = self.channel_indices.get(&ch_key) {
            let existing = &mut self.groups[group_idx].channels[ch_idx];
            if !existing.urls.iter().any(|u| u == &url) {
                existing.urls.push(url);
            }
            if existing.tvg_id.is_none() {
                existing.tvg_id = tvg_id;
            }
            if existing.tvg_name.is_none() {
                existing.tvg_name = tvg_name;
            }
            if existing.tvg_logo.is_none() {
                existing.tvg_logo = tvg_logo;
            }
            for (k, v) in headers {
                existing.headers.entry(k).or_insert(v);
            }
        } else {
            let ch_idx = self.groups[group_idx].channels.len();
            self.groups[group_idx].channels.push(LiveChannel {
                name: channel_name,
                group: group_name.to_string(),
                urls: vec![url],
                tvg_id,
                tvg_name,
                tvg_logo,
                headers,
            });
            self.channel_indices.insert(ch_key, ch_idx);
        }
    }

    fn finish(self) -> Vec<LiveGroup> {
        self.groups
    }
}
