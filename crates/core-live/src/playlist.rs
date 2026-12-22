//! IPTV playlist parsers for standard `#EXTM3U` and TVBox `分组,#genre#` TXT formats.

use std::collections::HashMap;

use core_model::{AppError, LiveChannel, LiveGroup};

const DEFAULT_GROUP_NAME: &str = "未分组";

/// Parsed IPTV playlist containing grouped channels and optional EPG URLs
/// discovered from `#EXTM3U` headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlaylist {
    pub epg_urls: Vec<String>,
    pub groups: Vec<LiveGroup>,
}

/// Auto-detects `#EXTM3U` vs TVBox TXT format and parses the playlist.
pub fn parse_playlist(content: &str) -> Result<ParsedPlaylist, AppError> {
    let cleaned = strip_bom(content);
    if cleaned.trim().is_empty() {
        return Err(AppError::ConfigParse("Empty live playlist".into()));
    }

    let is_m3u = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(5)
        .any(|l| l.starts_with("#EXTM3U") || l.starts_with("#EXTINF"));

    if is_m3u {
        parse_m3u(cleaned)
    } else {
        parse_txt(cleaned)
    }
}

/// Parses a standard `#EXTM3U` playlist including `tvg-id`, `tvg-name`,
/// `tvg-logo`, `group-title`, `#EXTVLCOPT` headers, and pipe `|Header=Value` syntax.
pub fn parse_m3u(content: &str) -> Result<ParsedPlaylist, AppError> {
    let cleaned = strip_bom(content);
    let mut epg_urls = Vec::new();
    let mut builder = GroupBuilder::default();

    let mut pending_meta: Option<PendingExtInf> = None;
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
                    for url in val.split(',').map(str::trim).filter(|u| !u.is_empty()) {
                        if !epg_urls.iter().any(|u| u == url) {
                            epg_urls.push(url.to_string());
                        }
                    }
                }
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_headers.clear();
            pending_meta = Some(parse_extinf_line(rest));
            continue;
        }

        if let Some(opt) = line.strip_prefix("#EXTVLCOPT:") {
            if let Some((k, v)) = opt.split_once('=') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "http-user-agent" => {
                        pending_headers.insert("User-Agent".to_string(), v.trim().to_string());
                    }
                    "http-referrer" | "http-referer" => {
                        pending_headers.insert("Referer".to_string(), v.trim().to_string());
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
            pending_headers.clear();
            continue;
        }

        let mut merged_headers = std::mem::take(&mut pending_headers);
        for (k, v) in pipe_headers {
            merged_headers.insert(k, v);
        }

        let meta = pending_meta.take().unwrap_or_else(|| PendingExtInf {
            name: clean_url.clone(),
            group: DEFAULT_GROUP_NAME.to_string(),
            tvg_id: None,
            tvg_name: None,
            tvg_logo: None,
        });

        builder.add_channel(
            &meta.group,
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

        for candidate in right.split('#') {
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
    match s.split_once('$') {
        Some((before, _)) => before.trim().to_string(),
        None => s.trim().to_string(),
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
