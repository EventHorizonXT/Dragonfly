//! Built-in offline mock HTTP server serving the repository's `tests/fixtures/`
//! assets (enriched with a full 10-title home catalog and 24-episode series detail)
//! so manual testing, TV screenshots, and `nsh test --trace` exercise the full
//! `core-config` -> `core-spider` -> `core-live` -> `core-player` -> `core-storage`
//! stack without external network flakiness.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const FIXTURE_CMS_XML_HOME: &str = include_str!("../../../../tests/fixtures/cms_xml_home.xml");
const FIXTURE_CMS_XML_DETAIL: &str = include_str!("../../../../tests/fixtures/cms_xml_detail.xml");
const FIXTURE_LIVE_M3U: &str = include_str!("../../../../tests/fixtures/live_sample.m3u");
const FIXTURE_EPG_XML: &str = include_str!("../../../../tests/fixtures/epg_sample.xml");
const FIXTURE_CATVOD_JS: &str = include_str!("../../../../tests/fixtures/spider_catvod_demo.js");

const DEMO_CMS_JSON_HOME: &str = r#"{
  "code": 1,
  "msg": "数据列表",
  "page": 1,
  "pagecount": 12,
  "limit": "20",
  "total": 240,
  "class": [
    { "type_id": 1, "type_name": "电影" },
    { "type_id": 2, "type_name": "连续剧" },
    { "type_id": 3, "type_name": "动漫" },
    { "type_id": 4, "type_name": "纪录片" },
    { "type_id": 5, "type_name": "综艺" }
  ],
  "list": [
    {
      "vod_id": 1001,
      "vod_name": "流浪地球2",
      "type_id": 1,
      "type_name": "科幻片",
      "vod_pic": "https://img.example.com/1001.jpg",
      "vod_remarks": "4K HDR",
      "vod_year": "2023"
    },
    {
      "vod_id": "1002",
      "vod_name": "三体",
      "type_id": 2,
      "type_name": "国产剧",
      "vod_pic": "https://img.example.com/1002.jpg",
      "vod_remarks": "全30集",
      "vod_year": "2023"
    },
    {
      "vod_id": "1003",
      "vod_name": "沙丘2",
      "type_id": 1,
      "type_name": "科幻片",
      "vod_pic": "https://img.example.com/1003.jpg",
      "vod_remarks": "杜比视界",
      "vod_year": "2024"
    },
    {
      "vod_id": "1004",
      "vod_name": "奥本海默",
      "type_id": 1,
      "type_name": "剧情片",
      "vod_pic": "https://img.example.com/1004.jpg",
      "vod_remarks": "IMAX 4K",
      "vod_year": "2023"
    },
    {
      "vod_id": "1005",
      "vod_name": "繁花",
      "type_id": 2,
      "type_name": "国产剧",
      "vod_pic": "https://img.example.com/1005.jpg",
      "vod_remarks": "全30集",
      "vod_year": "2024"
    },
    {
      "vod_id": "1006",
      "vod_name": "庆余年 第二季",
      "type_id": 2,
      "type_name": "古装剧",
      "vod_pic": "https://img.example.com/1006.jpg",
      "vod_remarks": "全36集",
      "vod_year": "2024"
    },
    {
      "vod_id": "1007",
      "vod_name": "漫长的季节",
      "type_id": 2,
      "type_name": "悬疑剧",
      "vod_pic": "https://img.example.com/1007.jpg",
      "vod_remarks": "全12集",
      "vod_year": "2023"
    },
    {
      "vod_id": "1008",
      "vod_name": "铃芽之旅",
      "type_id": 3,
      "type_name": "动画电影",
      "vod_pic": "https://img.example.com/1008.jpg",
      "vod_remarks": "原盘蓝光",
      "vod_year": "2023"
    },
    {
      "vod_id": "1009",
      "vod_name": "瞬息全宇宙",
      "type_id": 1,
      "type_name": "奇幻片",
      "vod_pic": "https://img.example.com/1009.jpg",
      "vod_remarks": "4K 60fps",
      "vod_year": "2022"
    },
    {
      "vod_id": "1010",
      "vod_name": "地球脉动 第三季",
      "type_id": 4,
      "type_name": "纪录片",
      "vod_pic": "https://img.example.com/1010.jpg",
      "vod_remarks": "全8集 4K",
      "vod_year": "2023"
    }
  ]
}"#;

fn build_demo_detail_json(path: &str) -> String {
    let mut eps_a = Vec::new();
    let mut eps_b = Vec::new();
    for i in 1..=24 {
        eps_a.push(format!(
            "第{i:02}集$https://cdn.example.com/santi/{i:02}.m3u8"
        ));
        eps_b.push(format!(
            "HD{i:02}$https://fast.example.com/santi/{i:02}.mp4"
        ));
    }
    let play_url = format!("{}#$$${}", eps_a.join("#"), eps_b.join("#"));

    if path.contains("ids=1001") {
        return r#"{
  "code": 1,
  "msg": "数据列表",
  "page": 1,
  "pagecount": 1,
  "limit": "20",
  "total": 1,
  "list": [
    {
      "vod_id": 1001,
      "vod_name": "流浪地球2",
      "type_id": 1,
      "type_name": "科幻片",
      "vod_pic": "https://img.example.com/1001.jpg",
      "vod_remarks": "4K HDR",
      "vod_year": "2023",
      "vod_area": "中国大陆",
      "vod_director": "郭帆",
      "vod_actor": "吴京,刘德华,李雪健,沙溢,宁理",
      "vod_content": "太阳即将毁灭，人类在地球表面建造出巨大的推进器，寻找新的家园。然而宇宙之路危机四伏，为了拯救地球，流浪地球时代的年轻人再次挺身而出，展开争分夺秒的生死之战。",
      "vod_play_from": "蓝光直连$$$极速M3U8$$$4K原盘",
      "vod_play_url": "4K 杜比视界$https://cdn.example.com/wandering2/4k.m3u8#HDR10 高码$https://cdn.example.com/wandering2/hdr.m3u8$$$极速主线$https://fast.example.com/wandering2/fast.mp4$$$原盘主轨$https://cdn.example.com/wandering2/remux.m3u8"
    }
  ]
}"#
        .to_string();
    }

    format!(
        r#"{{
  "code": 1,
  "msg": "数据列表",
  "page": 1,
  "pagecount": 1,
  "limit": "20",
  "total": 1,
  "list": [
    {{
      "vod_id": 1002,
      "vod_name": "三体",
      "type_id": 2,
      "type_name": "国产剧",
      "vod_pic": "https://img.example.com/1002.jpg",
      "vod_remarks": "全30集",
      "vod_year": "2023",
      "vod_area": "中国大陆",
      "vod_director": "杨磊",
      "vod_actor": "张鲁一,于和伟,陈瑾,王子文,林永健",
      "vod_content": "<p>2007年，地球基础科学出现了异常的扰动，科学界人心惶惶。离奇自杀的科学家，近乎神迹的倒计时，行事隐秘的科学边界，纳米科学家汪淼与刑警史强联手揭开三体文明的惊天真相。</p>",
      "vod_play_from": "蓝光直连$$$极速M3U8",
      "vod_play_url": "{play_url}"
    }}
  ]
}}"#
    )
}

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
                            build_demo_detail_json(path),
                        )
                    } else {
                        (
                            "200 OK",
                            "application/json; charset=utf-8",
                            DEMO_CMS_JSON_HOME.to_string(),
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
                        DEMO_CMS_JSON_HOME.to_string(),
                    )
                } else if path.starts_with("/api/detail") || path.starts_with("/api/search") {
                    (
                        "200 OK",
                        "application/json; charset=utf-8",
                        build_demo_detail_json(path),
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
