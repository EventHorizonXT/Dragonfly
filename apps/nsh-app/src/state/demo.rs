//! Built-in offline mock HTTP server serving the repository's `tests/fixtures/`
//! assets so both manual desktop testing and `nsh test --trace` exercise the
//! full `core-config` -> `core-spider` -> `core-live` -> `core-player` -> `core-storage`
//! stack without external network flakiness.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const FIXTURE_CMS_JSON_HOME: &str = include_str!("../../../../tests/fixtures/cms_v10_home.json");
const FIXTURE_CMS_JSON_DETAIL: &str =
    include_str!("../../../../tests/fixtures/cms_v10_detail.json");
const FIXTURE_CMS_XML_HOME: &str = include_str!("../../../../tests/fixtures/cms_xml_home.xml");
const FIXTURE_CMS_XML_DETAIL: &str = include_str!("../../../../tests/fixtures/cms_xml_detail.xml");
const FIXTURE_LIVE_M3U: &str = include_str!("../../../../tests/fixtures/live_sample.m3u");
const FIXTURE_EPG_XML: &str = include_str!("../../../../tests/fixtures/epg_sample.xml");
const FIXTURE_CATVOD_JS: &str = include_str!("../../../../tests/fixtures/spider_catvod_demo.js");

/// Spawns a local loopback HTTP server on an ephemeral port and returns the
/// subscription URL (`http://127.0.0.1:<port>/config.json`).
pub async fn start_demo_subscription_server() -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed to bind local demo server: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect demo server addr: {e}"))?;

    let base = format!("http://{addr}");
    let config_body = format!(
        r#"{{
  // OmniBox 内置测试订阅（含注释与尾随逗号）
  "spider": "{base}/spider.jar",
  /* 验证垃圾站点清洗与多协议 CMS + IPTV 直播 */
  "sites": [
    {{
      "key": "cms_json_hd",
      "name": "极速蓝光资源",
      "type": 1,
      "api": "{base}/cms/json",
      "searchable": 1,
      "quickSearch": 1,
      "filterable": 1,
    }},
    {{
      "key": "cms_xml_classic",
      "name": "经典XML影视",
      "type": 0,
      "api": "{base}/cms/xml",
      "searchable": 1,
      "quickSearch": 0,
      "filterable": 1,
    }},
    {{
      "key": "catvod_js_demo",
      "name": "QuickJS演示源",
      "type": 3,
      "api": "{base}/spiders/catvod.js",
      "ext": "{base}",
      "searchable": 1,
      "quickSearch": 1,
      "filterable": 1,
    }},
    {{
      "key": "spam_casino",
      "name": "澳门新葡京影院",
      "type": 1,
      "api": "{base}/cms/spam",
      "searchable": 1,
    }},
  ],
  "lives": [
    {{
      "name": "央视卫视高清",
      "type": 0,
      "url": "{base}/live.m3u",
      "epg": "{base}/epg.xml",
      "ua": "OmniBox/0.1",
      "boot": true,
    }},
  ],
}}"#
    );

    let live_body = FIXTURE_LIVE_M3U
        .replace("https://epg.example.com/e.xml", &format!("{base}/epg.xml"))
        .replace("http://live.example.com/", &format!("{base}/stream/"))
        .replace("http://backup.example.com/", &format!("{base}/stream/bak/"));

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let config_body = config_body.clone();
            let live_body = live_body.clone();

            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");

                let (status, content_type, body): (&str, &str, String) = if path == "/config.json" {
                    ("200 OK", "text/plain; charset=utf-8", config_body)
                } else if path.starts_with("/cms/json") {
                    if path.contains("ids=") || path.contains("wd=") {
                        (
                            "200 OK",
                            "application/json; charset=utf-8",
                            FIXTURE_CMS_JSON_DETAIL.to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/json; charset=utf-8",
                            FIXTURE_CMS_JSON_HOME.to_string(),
                        )
                    }
                } else if path.starts_with("/cms/xml") {
                    if path.contains("ids=") || path.contains("wd=") {
                        (
                            "200 OK",
                            "application/xml; charset=utf-8",
                            FIXTURE_CMS_XML_DETAIL.to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/xml; charset=utf-8",
                            FIXTURE_CMS_XML_HOME.to_string(),
                        )
                    }
                } else if path == "/spiders/catvod.js" {
                    (
                        "200 OK",
                        "application/javascript; charset=utf-8",
                        FIXTURE_CATVOD_JS.to_string(),
                    )
                } else if path.starts_with("/api/home") || path.starts_with("/api/cat") {
                    (
                        "200 OK",
                        "application/json; charset=utf-8",
                        FIXTURE_CMS_JSON_HOME.to_string(),
                    )
                } else if path.starts_with("/api/detail") || path.starts_with("/api/search") {
                    (
                        "200 OK",
                        "application/json; charset=utf-8",
                        FIXTURE_CMS_JSON_DETAIL.to_string(),
                    )
                } else if path == "/live.m3u" {
                    (
                        "200 OK",
                        "application/vnd.apple.mpegurl; charset=utf-8",
                        live_body,
                    )
                } else if path == "/epg.xml" {
                    (
                        "200 OK",
                        "application/xml; charset=utf-8",
                        FIXTURE_EPG_XML.to_string(),
                    )
                } else if path.starts_with("/stream/") {
                    (
                        "200 OK",
                        "application/vnd.apple.mpegurl",
                        "#EXTM3U\n#EXT-X-VERSION:3\n".to_string(),
                    )
                } else {
                    ("404 Not Found", "text/plain", "Not Found".to_string())
                };

                let bytes = body.as_bytes();
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                if method != "HEAD" {
                    let _ = stream.write_all(bytes).await;
                }
            });
        }
    });

    Ok(format!("{base}/config.json"))
}
