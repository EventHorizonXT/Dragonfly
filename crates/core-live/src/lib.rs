//! IPTV live playlist parsing (M3U / TXT / JSON), EPG XMLTV/JSON schedule parsing &
//! caching (including `.xml.gz` decompression and DIYP per-channel templates), and
//! concurrent stream probing / speed testing.

pub mod epg;
mod epg_http;
pub mod playlist;
pub mod probe;

use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, Instant};

use core_model::{AppError, EpgProgram};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, HOST};

pub use core_network::Cancellation;
pub use epg::{
    normalize_channel_key, parse_epg_json, parse_xmltv, parse_xmltv_timestamp, EpgCache,
    ParsedXmltv,
};
pub use playlist::{parse_json_live, parse_m3u, parse_playlist, parse_txt, ParsedPlaylist};
pub use probe::{
    probe_channels, probe_channels_with_client, probe_channels_with_headers,
    DEFAULT_PROBE_CONCURRENCY, DEFAULT_PROBE_TIMEOUT,
};

const MAX_LIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_DECOMPRESSED_BYTES: u64 = MAX_LIVE_BYTES as u64;

/// Fetches and parses a remote M3U, TXT, or JSON IPTV playlist asynchronously.
pub async fn fetch_playlist(
    url: &str,
    user_agent: Option<&str>,
    timeout: Duration,
) -> Result<ParsedPlaylist, AppError> {
    fetch_playlist_with_headers(url, user_agent, &HashMap::new(), timeout).await
}

/// Fetches and parses a remote M3U, TXT, or JSON IPTV playlist with custom HTTP headers.
pub async fn fetch_playlist_with_headers(
    url: &str,
    user_agent: Option<&str>,
    headers: &HashMap<String, String>,
    timeout: Duration,
) -> Result<ParsedPlaylist, AppError> {
    let (body, _) = fetch_text_resource(url, user_agent, headers, timeout).await?;
    parse_playlist(&body)
}

/// Fetches and parses a remote XMLTV EPG feed (supports plain `.xml`, `.xml.gz` raw GZIP,
/// and Zlib-compressed payloads).
pub async fn fetch_xmltv_epg(url: &str, timeout: Duration) -> Result<ParsedXmltv, AppError> {
    epg_http::fetch(url, timeout, |body| {
        let xml = parse_xmltv(body)?;
        let nonempty = !xml.programs.is_empty();
        Ok((xml, nonempty))
    })
    .await
}

/// Returns true when an EPG URL is a per-channel template (DIYP / TVBox style with
/// `{name}` / `{channel}` / `{ch}` / `{date}` placeholders).
pub fn is_per_channel_epg_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("{name}")
        || lower.contains("{channel}")
        || lower.contains("{ch}")
        || lower.contains("{date}")
}

/// Fetches a DIYP-style JSON EPG schedule for a single channel and date (`YYYY-MM-DD`).
pub async fn fetch_epg_for_channel(
    epg_template: &str,
    channel_name: &str,
    date_yyyy_mm_dd: &str,
    tz_offset_secs: i32,
    timeout: Duration,
) -> Result<Vec<EpgProgram>, AppError> {
    let enc_name = percent_encode_query(channel_name.trim());
    let enc_date = percent_encode_query(date_yyyy_mm_dd.trim());
    let resolved_url = if is_per_channel_epg_url(epg_template) {
        epg_template
            .replace("{name}", &enc_name)
            .replace("{NAME}", &enc_name)
            .replace("{channel}", &enc_name)
            .replace("{ch}", &enc_name)
            .replace("{date}", &enc_date)
            .replace("{DATE}", &enc_date)
    } else if epg_template.contains('?') {
        format!("{epg_template}&ch={enc_name}&date={enc_date}")
    } else {
        format!("{epg_template}?ch={enc_name}&date={enc_date}")
    };

    let mut programs = epg_http::fetch(&resolved_url, timeout, |body| {
        let programs = parse_epg_json(body, tz_offset_secs)?;
        let nonempty = !programs.is_empty();
        Ok((programs, nonempty))
    })
    .await?;
    for prog in &mut programs {
        if prog.channel.trim().is_empty() {
            prog.channel = channel_name.trim().to_string();
        }
    }
    Ok(programs)
}

async fn fetch_text_resource(
    url: &str,
    user_agent: Option<&str>,
    headers: &HashMap<String, String>,
    timeout: Duration,
) -> Result<(String, Option<Instant>), AppError> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        if let Some((_, b64)) = rest.split_once(";base64,") {
            use base64::Engine;
            let max_encoded = MAX_LIVE_BYTES.div_ceil(3) * 4;
            if b64.trim().len() > max_encoded {
                return Err(AppError::ConfigParse(format!(
                    "Inline live payload exceeds {MAX_LIVE_BYTES} bytes limit"
                )));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| AppError::Network(format!("Invalid inline live data: {e}")))?;
            return decode_live_bytes(&bytes).map(|text| (text, None));
        }
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let decoded = rest.replace("%20", " ");
        let local_path = std::path::PathBuf::from(decoded);
        let file = std::fs::File::open(&local_path).map_err(|e| {
            AppError::Network(format!(
                "Failed to read local live resource '{}': {e}",
                local_path.display()
            ))
        })?;
        let mut bytes = Vec::new();
        file.take((MAX_LIVE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                AppError::Network(format!(
                    "Failed to read local live resource '{}': {e}",
                    local_path.display()
                ))
            })?;
        if bytes.len() > MAX_LIVE_BYTES {
            return Err(AppError::ConfigParse(format!(
                "Local live payload exceeds {MAX_LIVE_BYTES} bytes limit"
            )));
        }
        return decode_live_bytes(&bytes).map(|text| (text, None));
    }

    let (target_url, host_override) = core_model::hosts::resolve_host_override(trimmed);
    let is_local = reqwest::Url::parse(&target_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .is_some_and(|host| {
            let trimmed_host = host.trim_start_matches('[').trim_end_matches(']');
            if let Ok(v4) = trimmed_host.parse::<std::net::Ipv4Addr>() {
                return v4.is_loopback();
            }
            if let Ok(v6) = trimmed_host.parse::<std::net::Ipv6Addr>() {
                return v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback());
            }
            let dom = trimmed_host.trim_end_matches('.');
            dom.eq_ignore_ascii_case("localhost")
                || dom.to_ascii_lowercase().ends_with(".localhost")
        });

    let ua = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.as_str())
        .or(user_agent)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("okhttp/3.15");

    let mut req_headers = HeaderMap::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.trim().as_bytes()),
            HeaderValue::from_str(v.trim()),
        ) {
            req_headers.insert(name, val);
        }
    }
    if let Some(host) = host_override {
        if !req_headers.contains_key(HOST) {
            if let Ok(val) = HeaderValue::from_str(&host) {
                req_headers.insert(HOST, val);
            }
        }
    }

    let build_client = |insecure: bool| {
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(core_network::redirect_policy(10, !req_headers.is_empty()))
            .user_agent(ua);
        if is_local {
            builder = builder.no_proxy();
        }
        if insecure {
            builder = builder.danger_accept_invalid_certs(true);
        }
        builder.build()
    };

    core_network::within(timeout, async {
        let send = |client: reqwest::Client| {
            core_network::send_read(client.get(&target_url).headers(req_headers.clone()))
        };
        let network_error = |err: reqwest::Error| {
            AppError::Network(format!(
                "Live resource request failed [{}]",
                core_network::error_kind(&err)
            ))
        };
        let client = build_client(false).map_err(network_error)?;
        let (mut response, relaxed) = match send(client).await {
            Ok(resp) => (resp, false),
            Err(err)
                if !is_local
                    && req_headers.is_empty()
                    && core_network::anonymous_url(&target_url)
                    && core_network::error_kind(&err) == "tls" =>
            {
                let insecure = build_client(true).map_err(network_error)?;
                (send(insecure).await.map_err(network_error)?, true)
            }
            Err(err) => return Err(network_error(err)),
        };

        let status = response.status();
        if !status.is_success() {
            return Err(AppError::Network(format!("Live resource HTTP {status}")));
        }
        let expires = if !relaxed
            && status == reqwest::StatusCode::OK
            && headers.is_empty()
            && user_agent.is_none()
            && req_headers.is_empty()
            && target_url == trimmed
            && response.url().as_str() == trimmed
        {
            epg_http::lifetime(response.headers()).map(|ttl| Instant::now() + ttl)
        } else {
            None
        };

        let too_large = || {
            AppError::ConfigParse(format!(
                "Live resource exceeds {MAX_LIVE_BYTES} bytes limit"
            ))
        };
        if response
            .content_length()
            .is_some_and(|len| len > MAX_LIVE_BYTES as u64)
        {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            if bytes.len().saturating_add(chunk.len()) > MAX_LIVE_BYTES {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((decode_live_bytes(&bytes)?, expires))
    })
    .await
}

/// Decompresses raw GZIP/Zlib payloads if present (such as `.xml.gz` EPG feeds)
/// and decodes bytes as UTF-8 with automatic GB18030/GBK fallback.
pub fn decode_live_bytes(raw: &[u8]) -> Result<String, AppError> {
    if raw.len() > MAX_LIVE_BYTES {
        return Err(AppError::ConfigParse(format!(
            "Live payload exceeds {MAX_LIVE_BYTES} bytes limit"
        )));
    }
    let decompressed = maybe_decompress_bytes(raw)?;
    let slice = decompressed
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(&decompressed);

    if let Ok(utf8) = std::str::from_utf8(slice) {
        return Ok(utf8.strip_prefix('\u{FEFF}').unwrap_or(utf8).to_string());
    }

    let (cow, _, _) = encoding_rs::GB18030.decode(slice);
    Ok(cow.strip_prefix('\u{FEFF}').unwrap_or(&cow).to_string())
}

fn maybe_decompress_bytes(raw: &[u8]) -> Result<Vec<u8>, AppError> {
    // Raw GZIP magic: 1f 8b
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = flate2::read::GzDecoder::new(raw).take(MAX_DECOMPRESSED_BYTES + 1);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() && !out.is_empty() {
            if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
                return Err(AppError::ConfigParse(format!(
                    "Decompressed GZIP live payload exceeds {MAX_DECOMPRESSED_BYTES} bytes limit"
                )));
            }
            return Ok(out);
        }
    }
    // Raw Zlib magic: 78 (01 | 5e | 9c | da)
    if raw.len() >= 2 && raw[0] == 0x78 && matches!(raw[1], 0x01 | 0x5e | 0x9c | 0xda) {
        let mut decoder = flate2::read::ZlibDecoder::new(raw).take(MAX_DECOMPRESSED_BYTES + 1);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() && !out.is_empty() {
            if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
                return Err(AppError::ConfigParse(format!(
                    "Decompressed Zlib live payload exceeds {MAX_DECOMPRESSED_BYTES} bytes limit"
                )));
            }
            return Ok(out);
        }
    }
    Ok(raw.to_vec())
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::Duration;

    use flate2::write::GzEncoder;
    use flate2::Compression;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn fixture(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"))
    }

    #[test]
    fn parse_m3u_fixture_extracts_metadata_headers_and_merges_backups() {
        let raw = fixture("live_sample.m3u");
        let parsed = parse_playlist(&raw).expect("parse M3U");

        assert_eq!(parsed.epg_urls, vec!["https://epg.example.com/e.xml"]);
        assert_eq!(parsed.groups.len(), 3);
        assert_eq!(parsed.groups[0].name, "央视频道");
        assert_eq!(parsed.groups[1].name, "卫视频道");
        assert_eq!(parsed.groups[2].name, "未分组");

        let cctv1 = &parsed.groups[0].channels[0];
        assert_eq!(cctv1.name, "CCTV-1 综合");
        assert_eq!(cctv1.tvg_id.as_deref(), Some("CCTV1"));
        assert_eq!(cctv1.tvg_name.as_deref(), Some("CCTV-1"));
        assert_eq!(
            cctv1.tvg_logo.as_deref(),
            Some("https://logo.example.com/cctv1.png")
        );
        assert_eq!(
            cctv1.urls,
            vec![
                "http://live.example.com/cctv1/index.m3u8",
                "http://backup.example.com/cctv1/index.m3u8",
            ]
        );
        assert_eq!(
            cctv1.headers.get("User-Agent").map(String::as_str),
            Some("OmniBoxPlayer/1.0")
        );
        assert_eq!(
            cctv1.headers.get("Referer").map(String::as_str),
            Some("https://live.example.com/")
        );

        let cctv5 = &parsed.groups[0].channels[1];
        assert_eq!(cctv5.urls, vec!["http://live.example.com/cctv5/index.m3u8"]);
    }

    #[test]
    fn parse_txt_fixture_handles_genres_hash_urls_remarks_and_headers() {
        let raw = fixture("live_sample.txt");
        let parsed = parse_playlist(&raw).expect("parse TXT");

        assert_eq!(parsed.groups.len(), 2);
        assert_eq!(parsed.groups[0].name, "央视频道");
        assert_eq!(parsed.groups[0].channels.len(), 2);

        let cctv1 = &parsed.groups[0].channels[0];
        assert_eq!(cctv1.name, "CCTV-1 综合");
        assert_eq!(
            cctv1.urls,
            vec![
                "http://live.example.com/cctv1_a.m3u8",
                "http://live.example.com/cctv1_b.m3u8",
            ]
        );

        let cctv2 = &parsed.groups[0].channels[1];
        assert_eq!(
            cctv2.urls,
            vec![
                "http://live.example.com/cctv2_a.m3u8",
                "http://live.example.com/cctv2_b.m3u8",
            ]
        );

        let hunan = &parsed.groups[1].channels[0];
        assert_eq!(hunan.name, "湖南卫视");
        assert_eq!(hunan.urls, vec!["http://live.example.com/hunan.m3u8"]);
        assert_eq!(
            hunan.headers.get("User-Agent").map(String::as_str),
            Some("TVBoxLive/1.0")
        );
    }

    #[test]
    fn parse_xmltv_and_json_epg_and_query_cache() {
        let xml_raw = fixture("epg_sample.xml");
        let parsed = parse_xmltv(&xml_raw).expect("parse XMLTV");
        assert_eq!(parsed.programs.len(), 3);

        let cache = EpgCache::new();
        cache.insert_xmltv("2026-12-21", parsed);

        // Lookup works by tvg-id ("CCTV1") or display-name ("CCTV-1" / "CCTV-1 综合")
        let progs = cache.get_programs("2026-12-21", "CCTV-1 综合");
        assert_eq!(progs.len(), 3);
        assert_eq!(progs[0].title, "新闻联播");

        // 2026-12-21 19:15:00 +08:00 -> during 新闻联播, next is 天气预报
        let now_ts = parse_xmltv_timestamp("20261221191500 +0800").unwrap();
        let (curr, next) = cache.current_and_next("2026-12-21", "cctv-1", now_ts);
        assert_eq!(curr.unwrap().title, "新闻联播");
        assert_eq!(next.unwrap().title, "天气预报");

        // Verify JSON EPG matches identical timestamps (UTC+8 = 28800)
        let json_raw = fixture("epg_sample.json");
        let json_progs = parse_epg_json(&json_raw, 8 * 3600).expect("parse JSON EPG");
        assert_eq!(json_progs.len(), 3);
        assert_eq!(json_progs[0].start_ts, progs[0].start_ts);
        assert_eq!(json_progs[0].end_ts, progs[0].end_ts);

        // Evict stale dates
        cache.retain_date("2026-12-22");
        assert!(cache.get_programs("2026-12-21", "CCTV1").is_empty());
    }

    #[test]
    fn empty_playlist_and_midnight_epg_rollover() {
        assert!(parse_playlist("   \n\t ").is_err());

        let midnight_json = r#"{
            "channel_name": "CCTV-6",
            "date": "2026-12-21",
            "epg_data": [
                { "title": "午夜场电影", "start": "23:40", "end": "01:15" }
            ]
        }"#;
        let progs = parse_epg_json(midnight_json, 8 * 3600).expect("parse midnight rollover");
        assert_eq!(progs.len(), 1);
        assert_eq!(progs[0].end_ts - progs[0].start_ts, 95 * 60);
    }

    #[test]
    fn phase_b5_playlist_formats_m3u_directives_json_and_url_edge_cases() {
        // 1. M3U with #EXTHTTP, #KODIPROP, and #EXTGRP
        let m3u = r#"#EXTM3U x-tvg-url="https://epg.a.com/e.xml.gz,https://epg.b.com/e.xml"
#EXTINF:-1 tvg-id="CCTV1",CCTV-1 高清
#EXTGRP:央视超清
#EXTHTTP:{"User-Agent":"ExtHttpUA/1.0","Origin":"https://origin.example"}
#KODIPROP:inputstream.adaptive.stream_headers=Referer=https%3A%2F%2Fref.example%2F&X-Token=abc
http://live.example.com/c1.m3u8?tok=a$b&x=1$高清线路
"#;
        let parsed = parse_playlist(m3u).expect("parse extended M3U");
        assert_eq!(
            parsed.epg_urls,
            vec!["https://epg.a.com/e.xml.gz", "https://epg.b.com/e.xml"]
        );
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].name, "央视超清");
        let ch = &parsed.groups[0].channels[0];
        assert_eq!(ch.urls, vec!["http://live.example.com/c1.m3u8?tok=a$b&x=1"]);
        assert_eq!(
            ch.headers.get("User-Agent").map(String::as_str),
            Some("ExtHttpUA/1.0")
        );
        assert_eq!(
            ch.headers.get("Origin").map(String::as_str),
            Some("https://origin.example")
        );
        assert_eq!(
            ch.headers.get("Referer").map(String::as_str),
            Some("https://ref.example/")
        );
        assert_eq!(ch.headers.get("X-Token").map(String::as_str), Some("abc"));

        // 2. TXT preserving #fragment while splitting #https:// backup URLs & preserving query `$`
        let txt = "测试分组,#genre#\n频道A,http://a.example/live.m3u8?sig=a$1&k=2#frag1#https://b.example/live.m3u8$备用\n";
        let txt_parsed = parse_playlist(txt).expect("parse TXT edge cases");
        assert_eq!(
            txt_parsed.groups[0].channels[0].urls,
            vec![
                "http://a.example/live.m3u8?sig=a$1&k=2#frag1",
                "https://b.example/live.m3u8",
            ]
        );

        // 3. TVBox JSON live playlist
        let json_live = r#"[
            {
                "name": "央视",
                "channels": [
                    {
                        "name": "CCTV-5+",
                        "urls": ["http://live.example/c5p_1.m3u8", "http://live.example/c5p_2.m3u8"]
                    }
                ]
            }
        ]"#;
        let json_parsed = parse_playlist(json_live).expect("parse JSON live");
        assert_eq!(json_parsed.groups.len(), 1);
        assert_eq!(json_parsed.groups[0].name, "央视");
        assert_eq!(json_parsed.groups[0].channels[0].name, "CCTV-5+");
        assert_eq!(json_parsed.groups[0].channels[0].urls.len(), 2);

        // 4. GB18030 TXT playlist bytes
        let (gbk_bytes, _, _) = encoding_rs::GB18030
            .encode("央视频道,#genre#\nCCTV-1 综合,http://gbk.example/1.m3u8\n");
        let decoded = decode_live_bytes(&gbk_bytes).expect("decode GB18030");
        let gbk_parsed = parse_playlist(&decoded).expect("parse decoded GBK TXT");
        assert_eq!(gbk_parsed.groups[0].name, "央视频道");
        assert_eq!(gbk_parsed.groups[0].channels[0].name, "CCTV-1 综合");
    }

    #[test]
    fn phase_b5_epg_normalization_bare_ampersand_dedup_and_multiday_bucketing() {
        assert_eq!(normalize_channel_key("CCTV-01 [HD]"), "cctv1");
        assert_eq!(normalize_channel_key("CCTV-1 高清 4K"), "cctv1");
        assert_eq!(normalize_channel_key("CCTV-5+ 超清"), "cctv5+");
        assert_eq!(normalize_channel_key("CCTV-4K 超高清"), "cctv4k");
        assert_eq!(normalize_channel_key("湖南卫视 (FHD)"), "湖南卫视");

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="CCTV1"><display-name>CCTV-1</display-name></channel>
  <programme start="20261221190000 +0800" stop="20261221193000 +0800" channel="CCTV1">
    <title>Tom & Jerry R&B</title>
  </programme>
  <programme start="20261222080000 +0800" stop="20261222090000 +0800" channel="CCTV1">
    <title>早间新闻</title>
  </programme>
</tv>"#;
        let parsed = parse_xmltv(xml).expect("parse XMLTV with bare &");
        assert_eq!(parsed.programs.len(), 2);
        assert_eq!(parsed.programs[0].title, "Tom & Jerry R&B");

        let cache = EpgCache::new();
        cache.insert_xmltv_by_program_date(parsed.clone(), 8 * 3600);
        // Re-inserting same programmes deduplicates cleanly
        cache.insert_xmltv_by_program_date(parsed, 8 * 3600);

        // Matches via CCTV descriptive fallback ("CCTV-1 综合 [HD]" -> "cctv1")
        let day1 = cache.get_programs("2026-12-21", "CCTV-1 综合 [HD]");
        assert_eq!(day1.len(), 1);
        assert_eq!(day1[0].title, "Tom & Jerry R&B");

        let day2 = cache.get_programs("2026-12-22", "CCTV-01 高清");
        assert_eq!(day2.len(), 1);
        assert_eq!(day2[0].title, "早间新闻");
    }

    #[tokio::test]
    async fn phase_b5_fetch_gzip_xmltv_diyp_epg_and_probe_rejects_html() {
        let xml_raw = fixture("epg_sample.xml");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(xml_raw.as_bytes()).unwrap();
        let gz_bytes = encoder.finish().unwrap();

        let diyp_json = fixture("epg_sample.json");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let gz = gz_bytes.clone();
                let diyp = diyp_json.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    let path = first.split_whitespace().nth(1).unwrap_or("/");
                    if path == "/e.xml.gz" {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            gz.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&gz).await;
                    } else if path.starts_with("/diyp") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            diyp.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(diyp.as_bytes()).await;
                    } else if path == "/html_error" {
                        let body = "<!DOCTYPE html><html><body>404 Stream Offline</body></html>";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(body.as_bytes()).await;
                    } else if path == "/needs_ref" {
                        if req
                            .to_ascii_lowercase()
                            .contains("referer: https://valid.ref/")
                        {
                            let hdr = "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: 7\r\nConnection: close\r\n\r\n#EXTM3U";
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        } else {
                            let hdr = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        }
                    }
                });
            }
        });

        // 1. Raw .xml.gz EPG fetch without Content-Encoding: gzip header
        let xmltv = fetch_xmltv_epg(&format!("http://{addr}/e.xml.gz"), Duration::from_secs(3))
            .await
            .expect("fetch raw .xml.gz EPG");
        assert_eq!(xmltv.programs.len(), 3);

        // 2. DIYP template EPG fetch
        let diyp_progs = fetch_epg_for_channel(
            &format!("http://{addr}/diyp?ch={{name}}&date={{date}}"),
            "CCTV-1 综合",
            "2026-12-21",
            8 * 3600,
            Duration::from_secs(3),
        )
        .await
        .expect("fetch DIYP EPG");
        assert_eq!(diyp_progs.len(), 3);
        assert_eq!(diyp_progs[0].title, "新闻联播");

        // 3. Prober rejects 200 text/html error page & honors custom Referer header
        let mut hdrs = HashMap::new();
        hdrs.insert("Referer".to_string(), "https://valid.ref/".to_string());
        let urls = vec![
            format!("http://{addr}/html_error"),
            format!("http://{addr}/needs_ref"),
        ];
        let results = probe_channels_with_headers(&urls, &hdrs, 2, Duration::from_secs(2)).await;
        assert_eq!(results.len(), 2);
        assert!(results[0].reachable);
        assert!(results[0].url.ends_with("/needs_ref"));
        assert!(!results[1].reachable);
        assert!(results[1].url.ends_with("/html_error"));

        server.abort();
    }

    #[tokio::test]
    async fn probe_channels_sorts_by_latency_handles_range_fallback_and_marks_failures() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut first_line = req.lines().next().unwrap_or("").split_whitespace();
                    let method = first_line.next().unwrap_or("GET");
                    let path = first_line.next().unwrap_or("/");

                    match path {
                        "/fast" => {
                            let resp =
                                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes()).await;
                        }
                        "/slow_range_only" => {
                            if method == "HEAD" {
                                let resp = "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                let _ = stream.write_all(resp.as_bytes()).await;
                            } else {
                                tokio::time::sleep(Duration::from_millis(80)).await;
                                let body = b"#EXTM3U\n";
                                let resp = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(resp.as_bytes()).await;
                                let _ = stream.write_all(body).await;
                            }
                        }
                        "/broken" => {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes()).await;
                        }
                        "/timeout" => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        _ => {}
                    }
                });
            }
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(250))
            .build()
            .unwrap();

        let urls = vec![
            format!("http://{addr}/broken"),
            format!("http://{addr}/slow_range_only"),
            format!("http://{addr}/timeout"),
            format!("http://{addr}/fast"),
        ];

        let results =
            probe_channels_with_client(&client, &urls, 4, Duration::from_millis(250)).await;
        assert_eq!(results.len(), 4);

        // First two must be reachable, sorted fastest first
        assert!(results[0].reachable);
        assert!(results[0].url.ends_with("/fast"));
        assert!(results[1].reachable);
        assert!(results[1].url.ends_with("/slow_range_only"));
        assert_eq!(results[1].status_code, Some(206));
        assert!(results[0].latency_ms.unwrap() <= results[1].latency_ms.unwrap());

        // Last two must be marked unreachable
        assert!(!results[2].reachable);
        assert!(!results[3].reachable);

        server.abort();
    }

    #[test]
    fn epg_clear_all_evicts_old_source_aliases_h07() {
        let cache = EpgCache::new();
        let xml_a = r#"<tv>
            <channel id="srcA_id"><display-name>SharedName</display-name></channel>
            <programme start="20261221190000 +0800" stop="20261221200000 +0800" channel="srcA_id">
                <title>Old Source Show</title>
            </programme>
        </tv>"#;
        cache.insert_xmltv("2026-12-21", parse_xmltv(xml_a).unwrap());
        assert_eq!(cache.get_programs("2026-12-21", "SharedName").len(), 1);

        // H07: clear_all() must wipe BOTH dates and aliases so a reused channel ID in source B
        // cannot resolve through source A's stale display-name alias!
        cache.clear_all();
        let xml_b = r#"<tv>
            <channel id="srcA_id"><display-name>CompletelyDifferentChannel</display-name></channel>
            <programme start="20261221190000 +0800" stop="20261221200000 +0800" channel="srcA_id">
                <title>New Source Show</title>
            </programme>
        </tv>"#;
        cache.insert_xmltv("2026-12-21", parse_xmltv(xml_b).unwrap());
        assert!(
            cache.get_programs("2026-12-21", "SharedName").is_empty(),
            "stale alias from source A must not hijack reused channel id in source B"
        );
        assert_eq!(
            cache.get_programs("2026-12-21", "CompletelyDifferentChannel")[0].title,
            "New Source Show"
        );
    }

    #[test]
    fn decode_live_bytes_rejects_oversized_gzip_payload_instead_of_truncating() {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        let zeros = vec![b'A'; 1024 * 1024];
        for _ in 0..65 {
            enc.write_all(&zeros).unwrap();
        }
        let compressed = enc.finish().unwrap();
        let err = decode_live_bytes(&compressed).expect_err("oversized gzip must error");
        assert!(matches!(err, AppError::ConfigParse(_)));
    }
}
