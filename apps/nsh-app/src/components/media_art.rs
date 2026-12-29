//! Shared media artwork, content-hugging pills, HTML synopsis sanitizer,
//! friendly site/protocol normalization, episode range helpers, and live probe index matching.
//! Reuses `crate::layouts::tv::poster::cinema_poster_art_svg` without modifying TV files.

use std::sync::RwLock;

use core_model::{EpgProgram, ProbeResult, SiteConfig, SiteType, VodSummary};
use core_player::LocalMediaProxy;
use nsh_base::{button, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{Motion, Radius, is_store_dark, middle_truncate, trigger_haptic};
use crate::layouts::tv::poster::cinema_poster_art_svg;
use crate::state::{AppStore, PosterContextMenu};

static IMAGE_PROXY: RwLock<Option<LocalMediaProxy>> = RwLock::new(None);

/// Registers the process-wide loopback image proxy so anti-hotlink movie posters
/// (e.g. Douban `img*.doubanio.com`) load cleanly with automatic `Referer` headers.
pub fn set_image_proxy(proxy: Option<LocalMediaProxy>) {
    if let Ok(mut guard) = IMAGE_PROXY.write() {
        *guard = proxy;
    }
}

/// Rewrites a remote poster URL through the loopback anti-hotlink proxy when active.
pub fn resolve_cover_url(raw: &str) -> String {
    if let Ok(guard) = IMAGE_PROXY.read()
        && let Some(ref proxy) = *guard
    {
        return proxy.image_proxy_url(raw, None);
    }
    raw.to_string()
}

/// Returns `true` when the poster URL looks like a real fetchable cover (skipping known
/// offline test placeholder hosts like `img.example.com` so bespoke cinema art shines cleanly).
pub fn is_fetchable_cover(url: &str) -> bool {
    let trimmed = url.trim().split('@').next().unwrap_or("").trim();
    if !(trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("//"))
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("img.example.com") || lower.contains("example.com/") {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    !path.ends_with(".html") && !path.ends_with(".htm") && !path.ends_with(".json")
}

/// Returns a human-readable friendly Chinese site name, never leaking raw snake_case internal keys.
pub fn friendly_site(sites: &[SiteConfig], key: &str) -> String {
    let trimmed_key = key.trim();
    if trimmed_key.is_empty() {
        return "未知站点".to_string();
    }
    if trimmed_key == "local_file" {
        return "本地文件".to_string();
    }
    if let Some((idx, site)) = sites.iter().enumerate().find(|(_, s)| s.key == trimmed_key) {
        let name = site.name.trim();
        if !name.is_empty() && name != trimmed_key && !looks_like_internal_key(name) {
            return name.to_string();
        }
        return demo_site_name(trimmed_key)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("站点 {}", idx + 1));
    }
    demo_site_name(trimmed_key)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "原站点已移除".to_string())
}

fn demo_site_name(key: &str) -> Option<&'static str> {
    match key {
        "cms_json_hd" => Some("极速蓝光资源"),
        "cms_xml_classic" => Some("经典XML影视"),
        "catvod_js_demo" => Some("QuickJS演示源"),
        "local_file" => Some("本地文件"),
        _ => None,
    }
}

fn looks_like_internal_key(s: &str) -> bool {
    !s.is_empty()
        && s.contains('_')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Returns the readable protocol label for a site configuration.
pub fn site_type_label(site_type: SiteType) -> &'static str {
    match site_type {
        SiteType::Json => "CMS JSON",
        SiteType::Xml => "CMS XML",
        SiteType::Js => "QuickJS",
        SiteType::WebDav => "T4 / WebDAV",
        SiteType::NetDisk => "网盘",
        _ => "扩展源",
    }
}

/// Returns the precise protocol label for a concrete `SiteConfig` (distinguishing native CSP, JAR, JS, T4, and WebDAV).
pub fn site_protocol_label(site: &SiteConfig) -> &'static str {
    if site.site_type == SiteType::Js {
        if let Some(kind) = core_spider::detect_native_csp(site) {
            return match kind {
                core_spider::NativeCspKind::Douban => "豆瓣片单",
                core_spider::NativeCspKind::AppYsV2 => "AppYsV2",
                core_spider::NativeCspKind::AppGet => "AppGet",
                core_spider::NativeCspKind::Xbpq => "XBPQ",
                core_spider::NativeCspKind::XyqHiker => "XYQ",
                core_spider::NativeCspKind::Bili => "B站",
                core_spider::NativeCspKind::Alist => "Alist",
                core_spider::NativeCspKind::WebDav => "WebDAV",
            };
        }
        if core_spider::is_android_only_jar_site(site) {
            return if core_spider::remote_jar_bridge().is_some() {
                "局域网 JAR"
            } else {
                "安卓 JAR"
            };
        }
        if !core_spider::is_site_runnable(site) {
            return "暂不支持";
        }
        return "QuickJS";
    }
    if site.site_type == SiteType::WebDav {
        return if core_spider::is_webdav_site(site) {
            "WebDAV"
        } else {
            "TVBox T4"
        };
    }
    if site.site_type == SiteType::Unknown(2) {
        return "CMS";
    }
    site_type_label(site.site_type)
}

/// Returns an honest, compact protocol badge for a concrete `SiteConfig` (never mislabeling Douban or Android JAR as `JS`).
pub fn site_protocol_short(site: &SiteConfig) -> &'static str {
    if site.site_type == SiteType::Js {
        if let Some(kind) = core_spider::detect_native_csp(site) {
            return match kind {
                core_spider::NativeCspKind::Douban => "豆瓣",
                core_spider::NativeCspKind::AppYsV2 => "AppYs",
                core_spider::NativeCspKind::AppGet => "App",
                core_spider::NativeCspKind::Xbpq => "XBPQ",
                core_spider::NativeCspKind::XyqHiker => "XYQ",
                core_spider::NativeCspKind::Bili => "B站",
                core_spider::NativeCspKind::Alist => "Alist",
                core_spider::NativeCspKind::WebDav => "DAV",
            };
        }
        if core_spider::is_android_only_jar_site(site) {
            return if core_spider::remote_jar_bridge().is_some() {
                "桥接"
            } else {
                "JAR"
            };
        }
        return "JS";
    }
    if site.site_type == SiteType::WebDav {
        return if core_spider::is_webdav_site(site) {
            "DAV"
        } else {
            "T4"
        };
    }
    site_type_short(site.site_type)
}

/// Returns a compact protocol tag suitable for horizontal site strips and badges.
pub fn site_type_short(site_type: SiteType) -> &'static str {
    match site_type {
        SiteType::Json => "JSON",
        SiteType::Xml => "XML",
        SiteType::Js => "JS",
        SiteType::WebDav => "T4",
        SiteType::NetDisk => "网盘",
        _ => "扩展",
    }
}

/// Returns whether a site type is supported in general.
pub fn is_supported_site_type(site_type: SiteType) -> bool {
    matches!(
        site_type,
        SiteType::Json | SiteType::Xml | SiteType::Js | SiteType::WebDav | SiteType::NetDisk
    )
}

/// Returns whether a concrete `SiteConfig` can actually be executed by Dragonfly's native engine.
pub fn is_site_playable(site: &SiteConfig) -> bool {
    core_spider::is_site_runnable(site)
}

/// Returns a readable play-line name, falling back to `线路 n` for raw internal keys.
pub fn friendly_line_name(flag: &str, index: usize) -> String {
    let trimmed = flag.trim();
    if trimmed.is_empty() || looks_like_internal_key(trimmed) {
        format!("线路 {}", index + 1)
    } else {
        trimmed.to_string()
    }
}

/// Strips HTML tags, comments, script/style blocks, and decodes entities (including escaped tags)
/// into clean plain text suitable for NSH `text(...)`. Preserves expressions like `2 < 3`.
pub fn plain_synopsis(raw: &str) -> String {
    if raw.trim().is_empty() {
        return "暂无剧情简介".to_string();
    }
    // First pass decodes common escaped HTML entities so escaped `<p>` tags are also removed cleanly.
    let decoded_input = decode_html_entities(raw);
    let chars: Vec<char> = decoded_input.chars().collect();
    let mut out = String::with_capacity(decoded_input.len());
    let mut i = 0usize;
    let mut in_script_or_style: Option<&'static str> = None;

    while i < chars.len() {
        if let Some(closing_tag) = in_script_or_style {
            if chars[i] == '<'
                && i + 1 < chars.len()
                && chars[i + 1] == '/'
                && starts_with_ascii_ci(&chars, i + 2, closing_tag)
                && let Some(end_gt) = find_tag_end(&chars, i)
            {
                i = end_gt + 1;
                in_script_or_style = None;
                continue;
            }
            i += 1;
            continue;
        }

        if chars[i] == '<' {
            // HTML comment: <!-- ... -->
            if i + 3 < chars.len()
                && chars[i + 1] == '!'
                && chars[i + 2] == '-'
                && chars[i + 3] == '-'
            {
                if let Some(end) = find_comment_end(&chars, i + 4) {
                    i = end;
                    continue;
                }
                break;
            }
            // Only treat as a tag when followed by ASCII letter, '/', or '!' (preserves `2 < 3`).
            let next = chars.get(i + 1).copied();
            if matches!(next, Some(c) if c.is_ascii_alphabetic() || c == '/' || c == '!')
                && let Some(end_gt) = find_tag_end(&chars, i)
            {
                let tag_slice: String = chars[i + 1..end_gt].iter().collect();
                let tag_lower = tag_slice.trim().to_ascii_lowercase();
                let tag_name = tag_lower
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("");
                let is_closing = tag_lower.starts_with('/');

                if !is_closing && (tag_name == "script" || tag_name == "style") {
                    in_script_or_style = Some(if tag_name == "script" {
                        "script"
                    } else {
                        "style"
                    });
                } else if matches!(tag_name, "br" | "p" | "div" | "li")
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
                i = end_gt + 1;
                continue;
            }
        }

        out.push(chars[i]);
        i += 1;
    }

    // Collapse redundant whitespace per line and drop empty lines.
    let cleaned_lines: Vec<String> = out
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    if cleaned_lines.is_empty() {
        "暂无剧情简介".to_string()
    } else {
        cleaned_lines.join("\n")
    }
}

fn find_comment_end(chars: &[char], mut i: usize) -> Option<usize> {
    while i + 2 < chars.len() {
        if chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>' {
            return Some(i + 3);
        }
        i += 1;
    }
    None
}

fn find_tag_end(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start + 1;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let ch = chars[i];
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn starts_with_ascii_ci(chars: &[char], start: usize, needle: &str) -> bool {
    for (idx, expected) in (start..).zip(needle.chars()) {
        let Some(actual) = chars.get(idx).copied() else {
            return false;
        };
        if !actual.eq_ignore_ascii_case(&expected) {
            return false;
        }
    }
    true
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&'
            && let Some(semi_rel) = chars[i + 1..chars.len().min(i + 12)]
                .iter()
                .position(|&c| c == ';')
        {
            let entity: String = chars[i + 1..i + 1 + semi_rel].iter().collect();
            let decoded = match entity.as_str() {
                "nbsp" => Some(" ".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "amp" => Some("&".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" | "#39" => Some("'".to_string()),
                e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                e if e.starts_with('#') => e[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            if let Some(val) = decoded {
                out.push_str(&val);
                i += semi_rel + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Strips userinfo, query parameters, tokens, and local directory paths before truncating for safe display.
pub fn safe_url_summary(url: &str, max_chars: usize) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return "暂无地址".to_string();
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let sanitized = if let Some((scheme, rest)) = without_query.split_once("://") {
        let cleaned_rest = if let Some(at_pos) = rest.find('@') {
            let slash_pos = rest.find('/').unwrap_or(rest.len());
            if at_pos < slash_pos {
                &rest[at_pos + 1..]
            } else {
                rest
            }
        } else {
            rest
        };
        // Mask obvious long opaque path tokens (e.g. > 24 hex/alnum segment)
        let masked = cleaned_rest
            .split('/')
            .map(|seg| {
                if seg.len() >= 24
                    && seg
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    "•••"
                } else {
                    seg
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        format!("{scheme}://{masked}")
    } else if without_query.starts_with('/') || without_query.contains('\\') {
        let file_name = std::path::Path::new(without_query)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("本地文件");
        format!("本地文件：{file_name}")
    } else {
        without_query.to_string()
    };
    middle_truncate(&sanitized, max_chars)
}

/// Formats an EPG program's start and end timestamps as `HH:MM–HH:MM` (in UTC+8 for demo data, local otherwise).
pub fn format_epg_time_range(program: &EpgProgram, is_demo: bool) -> String {
    use chrono::{DateTime, FixedOffset, Local};
    let (Some(start), Some(end)) = (
        DateTime::from_timestamp(program.start_ts, 0),
        DateTime::from_timestamp(program.end_ts, 0),
    ) else {
        return String::new();
    };
    if is_demo && let Some(tz) = FixedOffset::east_opt(8 * 3600) {
        let s = start.with_timezone(&tz).format("%H:%M");
        let e = end.with_timezone(&tz).format("%H:%M");
        return format!("{s}–{e}");
    }
    let s = start.with_timezone(&Local).format("%H:%M");
    let e = end.with_timezone(&Local).format("%H:%M");
    format!("{s}–{e}")
}

/// Extracts an optional `(season, episode)` pair while ignoring resolution/codec tokens like
/// `4K`, `1080P`, `2160P`, `60FPS` (HIG-37 parity with Android & HarmonyOS).
pub fn extract_season_and_episode(name: &str) -> (Option<u32>, Option<u32>) {
    let upper = name.to_ascii_uppercase();
    let mut cleaned = upper;
    for token in [
        "2160P", "1440P", "1080P", "1080I", "720P", "480P", "360P", "120FPS", "60FPS", "30FPS",
        "10BIT", "8BIT", "HDR10+", "HDR10", "DV", "4K", "8K", "2K", "HD", "BD", "UHD",
    ] {
        cleaned = cleaned.replace(token, " ");
    }

    let mut season: Option<u32> = None;
    let mut episode: Option<u32> = None;

    // 1) Explicit S02E03 / S2 EP3 / S2-E3
    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'S'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
        {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if let Ok(s_num) = cleaned[i + 1..j].parse::<u32>()
                && s_num > 0
            {
                let mut k = j;
                while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'-' || bytes[k] == b'_')
                {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b'E' {
                    let mut e_start = k + 1;
                    if e_start < bytes.len() && bytes[e_start] == b'P' {
                        e_start += 1;
                    }
                    let mut e_end = e_start;
                    while e_end < bytes.len() && bytes[e_end].is_ascii_digit() {
                        e_end += 1;
                    }
                    if e_end > e_start
                        && let Ok(e_num) = cleaned[e_start..e_end].parse::<u32>()
                        && e_num > 0
                    {
                        return (Some(s_num), Some(e_num));
                    }
                }
                season = Some(s_num);
            }
        }
        i += 1;
    }

    // 2) Chinese `第N季` / `第N部`
    let mut search_from = 0usize;
    while let Some(rel) = cleaned[search_from..].find('第') {
        let start = search_from + rel + '第'.len_utf8();
        let after = &cleaned[start..];
        let trimmed_start = after.len() - after.trim_start().len();
        let digits_slice = &after[trimmed_start..];
        let digits_len = digits_slice
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits_len > 0
            && let Ok(num) = digits_slice[..digits_len].parse::<u32>()
            && num > 0
        {
            let suffix = digits_slice[digits_len..].trim_start();
            if suffix.starts_with('季') || suffix.starts_with('部') {
                if season.is_none() {
                    season = Some(num);
                }
            } else if suffix.starts_with('集')
                || suffix.starts_with('话')
                || suffix.starts_with('期')
            {
                if episode.is_none() {
                    episode = Some(num);
                }
            } else if episode.is_none() {
                episode = Some(num);
            }
        }
        search_from = start;
    }

    if episode.is_some() {
        return (season, episode);
    }

    // 3) Explicit `EP05` / `E05`
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'E' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let mut e_start = i + 1;
            if e_start < bytes.len() && bytes[e_start] == b'P' {
                e_start += 1;
            }
            let mut e_end = e_start;
            while e_end < bytes.len() && bytes[e_end].is_ascii_digit() {
                e_end += 1;
            }
            if e_end > e_start
                && (e_end == bytes.len() || !bytes[e_end].is_ascii_alphanumeric())
                && let Ok(e_num) = cleaned[e_start..e_end].parse::<u32>()
                && e_num > 0
            {
                return (season, Some(e_num));
            }
        }
        i += 1;
    }

    // 4) Single unambiguous standalone number
    let nums: Vec<u32> = cleaned
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .collect();
    if nums.len() == 1 {
        (season, Some(nums[0]))
    } else {
        (season, None)
    }
}

/// Extracts a clean episode number while ignoring resolution/codec tokens like `4K`, `1080P`, `2160P`, `60FPS`.
pub fn extract_episode_number_strict(name: &str) -> Option<u32> {
    extract_season_and_episode(name).1
}

/// Two-pass strict episode matcher across play sources (HIG-37):
/// 1) Exact normalized title match
/// 2) Unique exact `(season, episode)` match across the full target list BEFORE any unknown-season fallback
/// 3) Unique unambiguous unknown-season episode match (only when target has no multi-season conflict)
/// 4) Never falls back to raw index for distinct non-numeric titles or empty names.
pub fn match_episode_across_sources(
    cur_ep_name: &str,
    target_episodes: &[core_model::Episode],
) -> Option<usize> {
    let cur_norm = cur_ep_name.trim().to_ascii_lowercase();
    if cur_norm.is_empty() || target_episodes.is_empty() {
        return None;
    }
    let exact_title_hits: Vec<usize> = target_episodes
        .iter()
        .enumerate()
        .filter_map(|(i, e)| (e.name.trim().to_ascii_lowercase() == cur_norm).then_some(i))
        .collect();
    if exact_title_hits.len() == 1 {
        return Some(exact_title_hits[0]);
    }
    if exact_title_hits.len() > 1 {
        return None;
    }

    let (cur_season, cur_ep) = extract_season_and_episode(cur_ep_name);
    let cur_ep = cur_ep?;

    let mut exact_season_hits = Vec::new();
    let mut unknown_season_hits = Vec::new();
    // HIG-37: Collect ALL known seasons across the ENTIRE target list BEFORE filtering by episode
    // number so S01E02 against [S02E01, 第2集, S02E03] detects the Season 2 conflict!
    let mut all_known_seasons = Vec::new();
    for (idx, ep) in target_episodes.iter().enumerate() {
        let (t_season, t_ep) = extract_season_and_episode(&ep.name);
        if let Some(ts) = t_season
            && !all_known_seasons.contains(&ts)
        {
            all_known_seasons.push(ts);
        }
        if t_ep != Some(cur_ep) {
            continue;
        }
        match (cur_season, t_season) {
            (Some(cs), Some(ts)) if cs == ts => exact_season_hits.push(idx),
            (Some(_), None) | (None, None) => unknown_season_hits.push(idx),
            (None, Some(_)) => exact_season_hits.push(idx),
            _ => {}
        }
    }

    if let Some(cs) = cur_season {
        if exact_season_hits.len() == 1 {
            return Some(exact_season_hits[0]);
        }
        if exact_season_hits.len() > 1 {
            return None;
        }
        // Reject unknown-season fallback whenever ANY conflicting known season exists in the line!
        let any_other_season = all_known_seasons.iter().any(|&s| s != cs);
        if !any_other_season && unknown_season_hits.len() == 1 {
            return Some(unknown_season_hits[0]);
        }
        return None;
    }

    // Current episode has unknown season
    if all_known_seasons.len() > 1 {
        return None;
    }
    let total_hits = exact_season_hits.len() + unknown_season_hits.len();
    if total_hits == 1 {
        exact_season_hits
            .first()
            .or_else(|| unknown_season_hits.first())
            .copied()
    } else {
        None
    }
}

/// Formats `year · area · remarks` omitting empty segments.
pub fn format_vod_meta(year: Option<&str>, area: Option<&str>, remarks: &str) -> String {
    [year.unwrap_or(""), area.unwrap_or(""), remarks]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Computes the display label for a 20-episode range tab (spec §1.4).
/// Examples (24 eps): forward `1-20`, `21-24`; reverse `24-5`, `4-1`.
pub fn episode_range_label(total_eps: usize, range_idx: usize, reverse: bool) -> String {
    const CHUNK: usize = 20;
    if total_eps == 0 {
        return String::new();
    }
    let a = range_idx * CHUNK;
    let b = (a + CHUNK).min(total_eps);
    if reverse {
        let start = total_eps.saturating_sub(a);
        let end = total_eps.saturating_sub(b).saturating_add(1);
        format!("{start}-{end}")
    } else {
        format!("{}-{}", a + 1, b)
    }
}

/// Matches each `ProbeResult` back to its true 0-based index in `channel.urls`,
/// consuming duplicate URLs one by one and DROPPING unmatched URLs so sorting never mislabels lines.
pub fn resolve_live_probe_indices(
    urls: &[String],
    probes: &[ProbeResult],
) -> Vec<(usize, ProbeResult)> {
    let mut used = vec![false; urls.len()];
    let mut out = Vec::with_capacity(probes.len());
    for probe in probes {
        if let Some((idx, _)) = urls
            .iter()
            .enumerate()
            .find(|(idx, u)| !used[*idx] && u.as_str() == probe.url.as_str())
        {
            used[idx] = true;
            out.push((idx, probe.clone()));
        }
    }
    out
}

/// Computes the live EPG progress ratio clamped to `0.0..=1.0`, or `None` if timestamps are invalid.
pub fn epg_progress_ratio(program: &EpgProgram, now_ts: i64) -> Option<f32> {
    if program.end_ts <= program.start_ts {
        return None;
    }
    let elapsed = (now_ts - program.start_ts) as f64;
    let total = (program.end_ts - program.start_ts) as f64;
    Some((elapsed / total).clamp(0.0, 1.0) as f32)
}

/// Renders a fixed-ratio 2:3 vertical poster or 16:9 widescreen theatrical art frame.
/// Uses `cinema_poster_art_svg` as the guaranteed base layer, and overlays a real `<image>`
/// cover with 140ms fade-in when `poster_url` is a fetchable HTTP(S) image on portrait frames.
pub fn media_art_frame(
    title: &str,
    poster_url: Option<&str>,
    width: f32,
    height: f32,
    radius: f32,
    use_remote_cover: bool,
) -> AnyElement {
    let svg_markup = cinema_poster_art_svg(title, width.round() as u32, height.round() as u32);
    let cover_url = if use_remote_cover {
        poster_url
            .filter(|u| is_fetchable_cover(u))
            .map(resolve_cover_url)
    } else {
        None
    };

    let mut frame = view()
        .relative()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .border_curve(BorderCurve::Continuous)
        .overflow_hidden()
        .flex_shrink_0()
        .bg(rgb(0x0b1022))
        .child(
            svg(ImageSrc::svg_markup(&svg_markup))
                .absolute()
                .inset_0()
                .w(px(width))
                .h(px(height)),
        );

    if let Some(url) = cover_url {
        let loaded = signal(false);
        let failed = signal(false);
        frame = frame.child(when(
            move || !failed.get(),
            move || {
                image(url.clone())
                    .absolute()
                    .inset_0()
                    .w(px(width))
                    .h(px(height))
                    .object_fit(ResizeMode::Cover)
                    .opacity(move || if loaded.get() { 1.0_f32 } else { 0.0_f32 })
                    .transition_opacity()
                    .duration(Motion::DUR_FAST)
                    .on_load(move |_: &nsh_core::Size<DevicePixels>| loaded.set(true))
                    .on_error(move |_: &str| failed.set(true))
            },
        ));
    }

    frame.into_element()
}

/// Renders a strictly content-hugging capsule pill badge (`self_start()`, never stretched).
pub fn content_badge(
    label: impl Into<String>,
    bg_color: AdaptiveColor,
    fg_color: AdaptiveColor,
    border_color: Option<AdaptiveColor>,
    radius: f32,
) -> AnyElement {
    let mut pill = view()
        .self_start()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.0))
        .rounded(px(radius))
        .border_curve(BorderCurve::Continuous)
        .bg(bg_color);
    if let Some(bc) = border_color {
        pill = pill.border_1().border_color(bc);
    }
    pill.child(
        text(label.into())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .number_of_lines(1)
            .text_color(fg_color),
    )
    .into_element()
}

/// Renders a responsive 2:3 cinema poster card with real cover / theatrical SVG artwork,
/// corner badges (never overlapping, never stretched), and fixed-height 2-line title below.
#[allow(clippy::too_many_arguments)]
pub fn media_poster_card(
    vod: VodSummary,
    sites: &[SiteConfig],
    test_id_str: String,
    card_width: f32,
    radius: f32,
    show_site_badge: bool,
    reduce_transparency: bool,
    show_year_below: bool,
    on_open: impl Fn(String, String) + 'static,
) -> AnyElement {
    let site_key = vod.site_key.clone();
    let vod_id = vod.vod_id.clone();
    let title = vod.title.clone();
    let remarks = vod.remarks.clone();
    let year = vod.year.clone().unwrap_or_default();
    let poster_h = (card_width * 1.5).round();
    let compact = card_width < 144.0;
    let site_label = friendly_site(sites, &site_key);
    let badge_bg = if reduce_transparency {
        AdaptiveColor::rgb(0x16171d, 0x16171d)
    } else {
        AdaptiveColor::new(rgba(0x09090bc4), rgba(0x09090bc4))
    };

    // Apple HIG Content-First declutter: only stamp top-left badge for multi-site Search results;
    // keep Discover posters clean with at most 1 bottom-right quality/episode badge and move year below title.
    let top_badge_text = if !compact && show_site_badge {
        Some((site_label.clone(), true))
    } else {
        None
    };

    let art = view()
        .relative()
        .w(px(card_width))
        .h(px(poster_h))
        .rounded(px(radius))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .child(media_art_frame(
            &title,
            Some(&vod.poster),
            card_width,
            poster_h,
            radius,
            true,
        ))
        .child(
            // Top-left single solid badge (zero per-card blur inside scrolling grids, spec §1.2)
            top_badge_text.map(|(txt, is_site)| {
                view()
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .max_w(px((card_width - 16.0).max(40.0)))
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(Radius::BADGE))
                    .border_curve(BorderCurve::Continuous)
                    .bg(if is_site {
                        AdaptiveColor::rgb(0x0058b3, 0x4a9eff)
                    } else {
                        badge_bg
                    })
                    .border_1()
                    .border_color(if reduce_transparency || is_site {
                        AdaptiveColor::rgb(0x222a3b, 0x222a3b)
                    } else {
                        AdaptiveColor::new(rgba(0xffffff26), rgba(0xffffff1f))
                    })
                    .backdrop_filter_none()
                    .child(
                        text(txt)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .number_of_lines(1)
                            .text_color(if is_site {
                                AdaptiveColor::rgb(0xffffff, 0x06111e)
                            } else {
                                AdaptiveColor::rgb(0xf3f6fc, 0xf3f6fc)
                            }),
                    )
            }),
        )
        .child(
            // Bottom-right solid remarks badge
            (!remarks.is_empty()).then(|| {
                view()
                    .absolute()
                    .bottom(px(8.0))
                    .right(px(8.0))
                    .max_w(px((card_width - 16.0).max(40.0)))
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(Radius::BADGE))
                    .border_curve(BorderCurve::Continuous)
                    .bg(badge_bg)
                    .border_1()
                    .border_color(if reduce_transparency {
                        AdaptiveColor::rgb(0x2d2e38, 0x2d2e38)
                    } else {
                        AdaptiveColor::new(rgba(0xffffff26), rgba(0xffffff1f))
                    })
                    .backdrop_filter_none()
                    .child(
                        text(remarks)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .number_of_lines(1)
                            .text_color(AdaptiveColor::rgb(0xf2f2f5, 0xf2f2f5)),
                    )
            }),
        );

    let _ = show_year_below;
    let sub_row = if compact && show_site_badge {
        Some(
            text(site_label)
                .text_xs()
                .number_of_lines(1)
                .text_color(move || theme().accent_foreground),
        )
    } else if !year.is_empty() {
        Some(
            text(year)
                .text_xs()
                .tabular_nums()
                .number_of_lines(1)
                .text_color(move || theme().muted_foreground),
        )
    } else {
        None
    };

    let a11y_title = title.clone();
    let on_open_key_sk = site_key.clone();
    let on_open_key_vid = vod_id.clone();
    let on_open = std::rc::Rc::new(on_open);
    let on_open_key = std::rc::Rc::clone(&on_open);
    view()
        .test_id(&test_id_str)
        .accessible(true)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(a11y_title)
        .w(px(card_width))
        .gap(px(8.0))
        .cursor_pointer()
        .transition_all()
        .duration(Motion::dur(Motion::DUR_FAST))
        .ease_bezier(
            Motion::EASE_OUT_STRONG.0,
            Motion::EASE_OUT_STRONG.1,
            Motion::EASE_OUT_STRONG.2,
            Motion::EASE_OUT_STRONG.3,
        )
        .hover(|s| s.scale(if reduce_motion() { 1.0 } else { 1.018 }))
        .active(|s| {
            s.scale(if reduce_motion() { 1.0 } else { 0.97 })
                .opacity(0.88)
        })
        .on_key_down(move |ev: &KeyEvent| {
            if matches!(ev.key.as_str(), "Enter" | " " | "Space") {
                on_open_key(on_open_key_sk.clone(), on_open_key_vid.clone());
            }
        })
        .on_press(move || on_open(site_key.clone(), vod_id.clone()))
        .child(art)
        .child(
            view()
                .gap(px(2.0))
                .min_h(px(40.0))
                .child(
                    text(title)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(20.0))
                        .number_of_lines(2)
                        .text_color(move || theme().foreground),
                )
                .child(sub_row),
        )
        .into_element()
}

/// Poster card wrapper adding Apple HIG right-click / long-press context menu AND an accessible
/// visible "更多" button (`HIG-55`) so keyboard and VoiceOver users have full parity.
#[allow(clippy::too_many_arguments)]
pub fn media_poster_card_with_menu(
    store: AppStore,
    vod: VodSummary,
    sites: &[SiteConfig],
    test_id_str: String,
    card_width: f32,
    radius: f32,
    show_site_badge: bool,
    reduce_transparency: bool,
    show_year_below: bool,
    on_open: impl Fn(String, String) + 'static,
) -> AnyElement {
    let ctx_sk = vod.site_key.clone();
    let ctx_vid = vod.vod_id.clone();
    let ctx_title = vod.title.clone();
    let ctx_poster = vod.poster.clone();
    let ctx_remarks = vod.remarks.clone();

    let lp_sk = ctx_sk.clone();
    let lp_vid = ctx_vid.clone();
    let lp_title = ctx_title.clone();
    let lp_poster = ctx_poster.clone();
    let lp_remarks = ctx_remarks.clone();

    let more_sk = ctx_sk.clone();
    let more_vid = ctx_vid.clone();
    let more_title = ctx_title.clone();
    let more_poster = ctx_poster.clone();
    let more_remarks = ctx_remarks.clone();
    let more_a11y_label = format!("{} 更多操作", ctx_title);
    let more_tid = format!("{test_id_str}-more");

    view()
        .relative()
        .on_context_menu(move |ev: &ContextMenuEvent| {
            store.poster_context_menu.set(Some(PosterContextMenu {
                site_key: ctx_sk.clone(),
                vod_id: ctx_vid.clone(),
                title: ctx_title.clone(),
                poster: ctx_poster.clone(),
                remarks: ctx_remarks.clone(),
                page_x: ev.page_position.x.0,
                page_y: ev.page_position.y.0,
            }));
        })
        .on_long_press(move || {
            trigger_haptic(Haptic::Impact(HapticImpact::Medium));
            let win_w = store
                .desktop_window_width
                .get_untracked()
                .clamp(280.0, 1440.0);
            let win_h = store.window_height.get_untracked().clamp(280.0, 1200.0);
            let menu_w = 220.0;
            let menu_h = 204.0;
            store.poster_context_menu.set(Some(PosterContextMenu {
                site_key: lp_sk.clone(),
                vod_id: lp_vid.clone(),
                title: lp_title.clone(),
                poster: lp_poster.clone(),
                remarks: lp_remarks.clone(),
                page_x: ((win_w - menu_w) * 0.5).max(12.0),
                page_y: ((win_h - menu_h) * 0.5).clamp(16.0, (win_h - menu_h - 16.0).max(16.0)),
            }));
        })
        .child(media_poster_card(
            vod,
            sites,
            test_id_str,
            card_width,
            radius,
            show_site_badge,
            reduce_transparency,
            show_year_below,
            on_open,
        ))
        .child(
            button()
                .test_id(&more_tid)
                .accessibility_label(more_a11y_label)
                .absolute()
                .top(px(6.0))
                .right(px(6.0))
                .w(px(32.0))
                .h(px(32.0))
                .hit_slop(Edges::all(px(6.0)))
                .rounded(px(Radius::PILL))
                .bg(rgba(0x0a0d16b8))
                .border_1()
                .border_color(rgba(0xffffff28))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x0a0d16e6)))
                .on_press(move || {
                    trigger_haptic(Haptic::Selection);
                    let win_w = store
                        .desktop_window_width
                        .get_untracked()
                        .clamp(280.0, 1440.0);
                    let win_h = store.window_height.get_untracked().clamp(280.0, 1200.0);
                    let menu_w = 220.0;
                    let menu_h = 208.0;
                    store.poster_context_menu.set(Some(PosterContextMenu {
                        site_key: more_sk.clone(),
                        vod_id: more_vid.clone(),
                        title: more_title.clone(),
                        poster: more_poster.clone(),
                        remarks: more_remarks.clone(),
                        page_x: ((win_w - menu_w) * 0.5).max(12.0),
                        page_y: ((win_h - menu_h) * 0.5)
                            .clamp(16.0, (win_h - menu_h - 16.0).max(16.0)),
                    }));
                })
                .child(
                    text("⋯")
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(AdaptiveColor::rgb(0xffffff, 0xffffff)),
                ),
        )
        .into_element()
}

/// Clean, restrained 1px-hairline floating context menu for poster cards (zero murky blur/shadow).
pub fn poster_context_menu_overlay(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        let menu = store.poster_context_menu.get()?;
        let is_dark = is_store_dark(store);
        let is_fav = store.favorite_items.with(|list| {
            list.iter()
                .any(|f| f.site_key == menu.site_key && f.vod_id == menu.vod_id)
        });
        let win_w = store.desktop_window_width.get().max(280.0);
        let win_h = store.window_height.get().max(280.0);
        let menu_w = 220.0;
        let menu_h = 208.0;
        let left = menu.page_x.clamp(12.0, (win_w - menu_w - 12.0).max(12.0));
        let top = menu.page_y.clamp(16.0, (win_h - menu_h - 16.0).max(16.0));

        let sk_play = menu.site_key.clone();
        let vid_play = menu.vod_id.clone();
        let sk_det = menu.site_key.clone();
        let vid_det = menu.vod_id.clone();
        let sk_fav = menu.site_key.clone();
        let vid_fav = menu.vod_id.clone();
        let title_fav = menu.title.clone();
        let poster_fav = menu.poster.clone();
        let remarks_fav = menu.remarks.clone();
        let title_search = menu.title.clone();
        let header_title = menu.title.clone();

        let item_row = |tid: &'static str,
                        icon: AppIcon,
                        label: &'static str,
                        on_tap: Box<dyn Fn() + 'static>| {
            button()
                .test_id(tid)
                .h(px(36.0))
                .px(px(10.0))
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .rounded(px(Radius::BADGE))
                .border_curve(BorderCurve::Continuous)
                .bg(AdaptiveColor::TRANSPARENT)
                .cursor_pointer()
                .transition_all()
                .duration(Motion::dur(Motion::DUR_FAST))
                .ease_bezier(
                    Motion::EASE_OUT_STRONG.0,
                    Motion::EASE_OUT_STRONG.1,
                    Motion::EASE_OUT_STRONG.2,
                    Motion::EASE_OUT_STRONG.3,
                )
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.scale(0.98).opacity(0.86))
                .on_press(move || {
                    store.poster_context_menu.set(None);
                    on_tap();
                })
                .child(app_icon(icon, 15.0, IconColors::fg(is_dark)))
                .child(
                    text(label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .number_of_lines(1)
                        .text_color(move || theme().popover_foreground),
                )
        };

        Some(
            view()
                .test_id("poster-context-menu-backdrop")
                .absolute()
                .inset_0()
                .z_index(80)
                .bg(rgba(0x00000018))
                .on_press(move || store.poster_context_menu.set(None))
                .child(
                    view()
                        .test_id("poster-context-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
                        .p(px(6.0))
                        .gap(px(2.0))
                        .rounded(px(Radius::CARD))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().popover)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(|| {})
                        .child(
                            view()
                                .px(px(10.0))
                                .py(px(6.0))
                                .border_b_1()
                                .border_color(move || theme().border.opacity(0.7))
                                .child(
                                    text(header_title)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(item_row(
                            "ctx-poster-play",
                            AppIcon::Shared(TvIcon::Play),
                            "立即播放",
                            Box::new(move || {
                                store.quick_play_vod(sk_play.clone(), vid_play.clone())
                            }),
                        ))
                        .child(item_row(
                            "ctx-poster-detail",
                            AppIcon::Shared(TvIcon::Vod),
                            "查看详情",
                            Box::new(move || store.open_detail(sk_det.clone(), vid_det.clone())),
                        ))
                        .child(item_row(
                            "ctx-poster-favorite",
                            AppIcon::Shared(TvIcon::Favorite),
                            if is_fav {
                                "取消收藏"
                            } else {
                                "加入收藏"
                            },
                            Box::new(move || {
                                store.toggle_favorite_vod(
                                    sk_fav.clone(),
                                    vid_fav.clone(),
                                    title_fav.clone(),
                                    poster_fav.clone(),
                                    remarks_fav.clone(),
                                )
                            }),
                        ))
                        .child(item_row(
                            "ctx-poster-search",
                            AppIcon::Shared(TvIcon::Search),
                            "跨源搜片",
                            Box::new(move || store.run_aggregate_search(title_search.clone())),
                        )),
                ),
        )
    })
}

/// Renders a crisp vector empty-state icon badge (replaces old single-character glyphs).
pub fn icon_empty_box(icon: AppIcon, is_dark: bool, size: f32) -> AnyElement {
    let icon_sz = (size * 0.48).round();
    view()
        .w(px(size))
        .h(px(size))
        .rounded(px(Radius::CARD))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().accent)
        .border_1()
        .border_color(move || theme().primary.opacity(0.32))
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(app_icon(icon, icon_sz, IconColors::primary(is_dark)))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_synopsis_strips_html_and_preserves_math() {
        assert_eq!(
            plain_synopsis("<p>2007年，地球基础科学出现了异常。</p>"),
            "2007年，地球基础科学出现了异常。"
        );
        assert_eq!(
            plain_synopsis("&lt;p&gt;转义标签&lt;/p&gt;<br/>第二行"),
            "转义标签\n第二行"
        );
        assert_eq!(plain_synopsis("满足 2 < 3 的条件"), "满足 2 < 3 的条件");
        assert_eq!(
            plain_synopsis("<script>alert(1)</script><p>正文</p>"),
            "正文"
        );
        assert_eq!(plain_synopsis("   "), "暂无剧情简介");
    }

    #[test]
    fn friendly_site_never_leaks_internal_keys() {
        let sites = vec![SiteConfig {
            key: "cms_json_hd".into(),
            name: "极速蓝光资源".into(),
            site_type: SiteType::Json,
            api: "http://127.0.0.1/cms".into(),
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: std::collections::HashMap::new(),
            searchable: true,
            quick_search: true,
            filterable: true,
            ext: None,
            weight: 0,
        }];
        assert_eq!(friendly_site(&sites, "cms_json_hd"), "极速蓝光资源");
        assert_eq!(friendly_site(&sites, "catvod_js_demo"), "QuickJS演示源");
        assert_eq!(friendly_site(&sites, "local_file"), "本地文件");
        assert_eq!(friendly_site(&sites, "removed_unknown_key"), "原站点已移除");
    }

    #[test]
    fn episode_range_labels_match_spec() {
        assert_eq!(episode_range_label(24, 0, false), "1-20");
        assert_eq!(episode_range_label(24, 1, false), "21-24");
        assert_eq!(episode_range_label(24, 0, true), "24-5");
        assert_eq!(episode_range_label(24, 1, true), "4-1");
        assert_eq!(episode_range_label(41, 2, false), "41-41");
    }

    #[test]
    fn probe_indices_match_true_url_order_even_when_sorted() {
        let urls = vec![
            "http://a.example/live.m3u8".to_string(),
            "http://b.example/live.m3u8".to_string(),
            "http://a.example/live.m3u8".to_string(),
        ];
        let probes = vec![
            ProbeResult {
                url: "http://b.example/live.m3u8".to_string(),
                reachable: true,
                latency_ms: Some(40),
                status_code: Some(200),
                error: None,
            },
            ProbeResult {
                url: "http://a.example/live.m3u8".to_string(),
                reachable: true,
                latency_ms: Some(120),
                status_code: Some(200),
                error: None,
            },
            ProbeResult {
                url: "http://a.example/live.m3u8".to_string(),
                reachable: false,
                latency_ms: None,
                status_code: None,
                error: Some("timeout".into()),
            },
        ];
        let matched = resolve_live_probe_indices(&urls, &probes);
        assert_eq!(matched[0].0, 1);
        assert_eq!(matched[1].0, 0);
        assert_eq!(matched[2].0, 2);
    }

    #[test]
    fn epg_progress_clamps_and_handles_invalid_intervals() {
        let prog = EpgProgram {
            channel: "CCTV-1".into(),
            title: "新闻联播".into(),
            start_ts: 1000,
            end_ts: 2800,
            description: None,
        };
        assert!((epg_progress_ratio(&prog, 1900).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(epg_progress_ratio(&prog, 500), Some(0.0));
        assert_eq!(epg_progress_ratio(&prog, 5000), Some(1.0));
        let bad = EpgProgram {
            channel: "CCTV-1".into(),
            title: "bad".into(),
            start_ts: 2000,
            end_ts: 2000,
            description: None,
        };
        assert_eq!(epg_progress_ratio(&bad, 2000), None);
    }

    #[test]
    fn probe_indices_drop_unmatched_urls() {
        let urls = vec!["http://a.example/1.m3u8".to_string()];
        let probes = vec![ProbeResult {
            url: "http://foreign.example/x.m3u8".to_string(),
            reachable: true,
            latency_ms: Some(15),
            status_code: Some(200),
            error: None,
        }];
        assert!(resolve_live_probe_indices(&urls, &probes).is_empty());
    }

    #[test]
    fn strict_episode_number_ignores_resolution_tokens() {
        assert_eq!(extract_episode_number_strict("第21集"), Some(21));
        assert_eq!(extract_episode_number_strict("HD21"), Some(21));
        assert_eq!(extract_episode_number_strict("第05集 1080P"), Some(5));
        assert_eq!(extract_episode_number_strict("4K HDR"), None);
        assert_eq!(extract_episode_number_strict("花絮特辑"), None);

        // HIG-37: Exact (season, episode) must win over an earlier unknown-season candidate;
        // distinct non-numeric titles must NEVER fall back by index!
        let eps = vec![
            core_model::Episode {
                name: "第2集".to_string(),
                url: "u1".to_string(),
            },
            core_model::Episode {
                name: "第2季 第2集".to_string(),
                url: "u2".to_string(),
            },
        ];
        assert_eq!(match_episode_across_sources("S02E02", &eps), Some(1));
        let non_num = vec![
            core_model::Episode {
                name: "预告片".to_string(),
                url: "u1".to_string(),
            },
            core_model::Episode {
                name: "幕后花絮".to_string(),
                url: "u2".to_string(),
            },
        ];
        assert_eq!(match_episode_across_sources("正片", &non_num), None);

        // HIG-37 Round 5: Duplicate identical normalized titles must return None (ambiguous),
        // and S01E02 against [S02E02, 第2集] must reject unknown-season fallback on season conflict!
        let dup_titles = vec![
            core_model::Episode {
                name: "第2集".to_string(),
                url: "u1".to_string(),
            },
            core_model::Episode {
                name: "第2集".to_string(),
                url: "u2".to_string(),
            },
        ];
        assert_eq!(match_episode_across_sources("第2集", &dup_titles), None);
        let s1_conflict = vec![
            core_model::Episode {
                name: "S02E02".to_string(),
                url: "u1".to_string(),
            },
            core_model::Episode {
                name: "第2集".to_string(),
                url: "u2".to_string(),
            },
        ];
        assert_eq!(match_episode_across_sources("S01E02", &s1_conflict), None);
        // HIG-37 Round 6: Whole-line season evidence ([S02E01, 第2集, S02E03]) must also block S01E02!
        let s2_line_with_bare2 = vec![
            core_model::Episode {
                name: "S02E01".to_string(),
                url: "u1".to_string(),
            },
            core_model::Episode {
                name: "第2集".to_string(),
                url: "u2".to_string(),
            },
            core_model::Episode {
                name: "S02E03".to_string(),
                url: "u3".to_string(),
            },
        ];
        assert_eq!(
            match_episode_across_sources("S01E02", &s2_line_with_bare2),
            None
        );
    }

    #[test]
    fn safe_url_summary_masks_local_paths_and_tokens() {
        assert_eq!(
            safe_url_summary("/Users/alice/Movies/secret_film.mp4", 60),
            "本地文件：secret_film.mp4"
        );
        let masked = safe_url_summary(
            "https://user:pass@cdn.example.com/0123456789abcdef0123456789/index.m3u8?token=xyz",
            80,
        );
        assert!(!masked.contains("user:pass"));
        assert!(!masked.contains("token=xyz"));
        assert!(!masked.contains("0123456789abcdef0123456789"));
    }
}
