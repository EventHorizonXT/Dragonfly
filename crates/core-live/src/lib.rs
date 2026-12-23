//! IPTV live playlist parsing (M3U / TXT), EPG XMLTV/JSON schedule parsing &
//! caching, and concurrent stream probing / speed testing.

pub mod epg;
pub mod playlist;
pub mod probe;

pub use epg::{
    normalize_channel_key, parse_epg_json, parse_xmltv, parse_xmltv_timestamp, EpgCache,
    ParsedXmltv,
};
pub use playlist::{parse_m3u, parse_playlist, parse_txt, ParsedPlaylist};
pub use probe::{
    probe_channels, probe_channels_with_client, DEFAULT_PROBE_CONCURRENCY, DEFAULT_PROBE_TIMEOUT,
};

/// Fetches and parses a remote M3U or TXT IPTV playlist asynchronously.
pub async fn fetch_playlist(
    url: &str,
    user_agent: Option<&str>,
    timeout: std::time::Duration,
) -> Result<ParsedPlaylist, core_model::AppError> {
    let body = fetch_text_resource(url, user_agent, timeout).await?;
    parse_playlist(&body)
}

/// Fetches and parses a remote XMLTV EPG feed asynchronously.
pub async fn fetch_xmltv_epg(
    url: &str,
    timeout: std::time::Duration,
) -> Result<ParsedXmltv, core_model::AppError> {
    let body = fetch_text_resource(url, None, timeout).await?;
    parse_xmltv(&body)
}

async fn fetch_text_resource(
    url: &str,
    user_agent: Option<&str>,
    timeout: std::time::Duration,
) -> Result<String, core_model::AppError> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("data:text/plain;base64,") {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(rest.trim())
            .map_err(|e| core_model::AppError::Network(format!("Invalid inline live data: {e}")))?;
        return String::from_utf8(bytes)
            .map(|s| s.strip_prefix('\u{FEFF}').unwrap_or(&s).to_string())
            .map_err(|e| core_model::AppError::Network(format!("Invalid UTF-8 live data: {e}")));
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let decoded = rest.replace("%20", " ");
        let local_path = std::path::PathBuf::from(decoded);
        return std::fs::read_to_string(&local_path)
            .map(|s| s.strip_prefix('\u{FEFF}').unwrap_or(&s).to_string())
            .map_err(|e| {
                core_model::AppError::Network(format!(
                    "Failed to read local live resource '{}': {e}",
                    local_path.display()
                ))
            });
    }

    let lower = trimmed.to_ascii_lowercase();
    let is_local = lower.contains("://127.0.0.1")
        || lower.contains("://localhost")
        || lower.contains("://[::1]");
    let ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("okhttp/3.15");
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(ua);
    if is_local {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| core_model::AppError::Network(format!("Live HTTP client error: {e}")))?;

    let send_once = |c: reqwest::Client| {
        let u = trimmed.to_string();
        async move {
            let resp =
                c.get(&u).send().await.map_err(|e| {
                    core_model::AppError::Network(format!("Failed to fetch {u}: {e}"))
                })?;
            if !resp.status().is_success() {
                return Err(core_model::AppError::Network(format!(
                    "Live resource HTTP {} for {u}",
                    resp.status()
                )));
            }
            resp.text()
                .await
                .map_err(|e| core_model::AppError::Network(format!("Failed to read {u}: {e}")))
        }
    };

    match send_once(client).await {
        Ok(text) => Ok(text),
        Err(first_err) => {
            let msg = first_err.to_string().to_ascii_lowercase();
            let is_tls = msg.contains("tls") || msg.contains("ssl") || msg.contains("cert");
            if !is_local && is_tls {
                if let Ok(insecure) = reqwest::Client::builder()
                    .timeout(timeout)
                    .redirect(reqwest::redirect::Policy::limited(10))
                    .danger_accept_invalid_certs(true)
                    .user_agent(ua)
                    .build()
                {
                    if let Ok(text) = send_once(insecure).await {
                        return Ok(text);
                    }
                }
            }
            Err(first_err)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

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

    #[tokio::test]
    async fn probe_channels_sorts_by_latency_handles_range_fallback_and_marks_failures() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Accept requests concurrently until dropped/finished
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
}
