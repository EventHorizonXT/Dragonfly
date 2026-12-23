//! Data source engine for OmniBox.
//!
//! Supports:
//! - Apple CMS v10 JSON & CMS XML (`CmsSpider`)
//! - Sandboxed QuickJS CatVod / `drpy` JS scripts (`JsSpider`)
//! - WebDAV media libraries (`WebDavSpider`)
//! - Cloud drive / NetDisk providers (`NetDiskSpider`: Quark / Aliyun Drive)
//! - Concurrent streaming aggregate search (`AggregateSearcher`)

pub mod cms;
pub mod js;
pub mod netdisk;
pub mod search;
pub mod tvbox_native;
pub mod webdav;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use core_model::{AppError, Category, PlayableStream, SiteConfig, SiteType, VodDetail, VodSummary};
use core_storage::Storage;

pub use cms::{
    parse_cms_json_detail, parse_cms_json_list, parse_cms_xml_detail, parse_cms_xml_list,
    parse_play_sources, CmsFormat, CmsSpider,
};
pub use js::{JsSandboxConfig, JsSpider, DEFAULT_JS_EXEC_TIMEOUT, DEFAULT_JS_MEMORY_LIMIT};
pub use netdisk::{
    global_cloud_credentials, sanitize_header_secret, set_global_cloud_credentials,
    CloudDriveCredentials, NetDiskProvider, NetDiskSpider,
};
pub use search::{AggregateSearchConfig, AggregateSearcher, SearchTarget};
pub use tvbox_native::{
    detect_native_csp, looks_like_direct_stream, resolve_play_via_parses,
    should_try_external_parses, AlistSpider, AppYsV2Spider, DoubanSpider, NativeCspKind,
    XbpqSpider,
};
pub use webdav::{parse_propfind_xml, DavEntry, WebDavSpider};

/// Unified spider engine contract shared across CMS, QuickJS, WebDAV, and NetDisk sources.
#[async_trait]
pub trait SpiderEngine: Send + Sync {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError>;
    async fn category(
        &self,
        tid: &str,
        page: u32,
        filters: &HashMap<String, String>,
    ) -> Result<Vec<VodSummary>, AppError>;
    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError>;
    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError>;
    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError>;
}

/// Returns `true` if a `SiteType::WebDav` (`type = 4`) entry is an actual WebDAV server
/// rather than a TVBox T4 remote HTTP JSON spider API.
pub fn is_webdav_site(site: &SiteConfig) -> bool {
    if site.site_type != SiteType::WebDav {
        return false;
    }
    let api_lower = site.api.trim().to_ascii_lowercase();
    if api_lower.starts_with("dav://")
        || api_lower.starts_with("webdav://")
        || api_lower.contains("/dav")
    {
        return true;
    }
    if let Some(serde_json::Value::Object(map)) = &site.ext {
        if map.contains_key("username")
            || map.contains_key("password")
            || map.contains_key("webdav")
        {
            return true;
        }
    }
    false
}

/// Returns `true` if Dragonfly's native Rust / QuickJS engine can execute this site directly
/// (including native implementations of `csp_Douban`, `csp_AppYsV2`, `csp_XBPQ`, `csp_XYQ`,
/// `csp_Alist`, `csp_WebDAV`, plus CatVod JS / drpy2 / CMS JSON / CMS XML / TVBox T4 / WebDAV / NetDisk).
pub fn is_site_runnable(site: &SiteConfig) -> bool {
    let api = site.api.trim();
    if api.is_empty() {
        return false;
    }
    let api_lower = api.to_ascii_lowercase();
    match site.site_type {
        SiteType::Xml | SiteType::Json => {
            api_lower.starts_with("http://") || api_lower.starts_with("https://")
        }
        SiteType::Js => {
            if detect_native_csp(site).is_some() {
                return true;
            }
            if api_lower.starts_with("csp_") || api_lower.ends_with(".jar") {
                return false;
            }
            if api_lower.starts_with("http://")
                || api_lower.starts_with("https://")
                || api_lower.starts_with("file://")
                || api_lower.starts_with("inline://")
                || api_lower.ends_with(".js")
            {
                return true;
            }
            if api_lower.contains("drpy") {
                if let Some(ext_s) = site.ext.as_ref().and_then(|v| v.as_str()) {
                    let ext_l = ext_s.trim().to_ascii_lowercase();
                    return ext_l.starts_with("http://")
                        || ext_l.starts_with("https://")
                        || ext_l.starts_with("file://");
                }
            }
            false
        }
        SiteType::WebDav => {
            api_lower.starts_with("http://")
                || api_lower.starts_with("https://")
                || api_lower.starts_with("dav://")
                || api_lower.starts_with("webdav://")
        }
        SiteType::NetDisk => api_lower.starts_with("http://") || api_lower.starts_with("https://"),
        SiteType::Unknown(_) => false,
    }
}

/// Builds a `SpiderEngine` instance with a caller-supplied `reqwest::Client`.
pub fn create_spider(
    site: SiteConfig,
    client: reqwest::Client,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    if !is_site_runnable(&site) {
        return Err(AppError::Spider {
            site_key: site.key,
            message: format!(
                "站点「{}」使用安卓专用 DEX/JAR 爬虫（{}），当前非安卓 JVM 环境暂无法直接执行",
                site.name, site.api
            ),
        });
    }
    match site.site_type {
        SiteType::Xml | SiteType::Json => Ok(Arc::new(CmsSpider::with_client(site, client)?)),
        SiteType::Js => {
            if let Some(kind) = detect_native_csp(&site) {
                return create_native_csp_spider(kind, site, Duration::from_secs(10));
            }
            Ok(Arc::new(JsSpider::new(
                site,
                JsSandboxConfig::default(),
                None,
            )))
        }
        SiteType::WebDav => {
            if is_webdav_site(&site) {
                Ok(Arc::new(WebDavSpider::with_client(site, client)))
            } else {
                Ok(Arc::new(CmsSpider::with_client(site, client)?))
            }
        }
        SiteType::NetDisk => Ok(Arc::new(NetDiskSpider::with_client(site, client))),
        other => Err(AppError::Spider {
            site_key: site.key,
            message: format!("Unsupported spider site type {other:?}"),
        }),
    }
}

fn create_native_csp_spider(
    kind: NativeCspKind,
    mut site: SiteConfig,
    timeout: Duration,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    match kind {
        NativeCspKind::Douban => Ok(Arc::new(DoubanSpider::new(site, timeout)?)),
        NativeCspKind::AppYsV2 => Ok(Arc::new(AppYsV2Spider::new(site, timeout)?)),
        NativeCspKind::Xbpq => Ok(Arc::new(XbpqSpider::new(site, timeout)?)),
        NativeCspKind::Alist => Ok(Arc::new(AlistSpider::new(site, timeout)?)),
        NativeCspKind::WebDav => {
            // Promote `ext` URL into `site.api` when `csp_WebDAV` specifies server inside `ext`
            if let Some(url) = site.ext.as_ref().and_then(|v| {
                v.as_str().map(ToOwned::to_owned).or_else(|| {
                    v.get("url")
                        .or_else(|| v.get("server"))
                        .and_then(|u| u.as_str())
                        .map(ToOwned::to_owned)
                })
            }) {
                site.api = url;
            }
            Ok(Arc::new(WebDavSpider::new(site, timeout)?))
        }
    }
}

/// Builds a `SpiderEngine` with a managed HTTP client and timeout (no `reqwest` needed in UI layer).
pub fn create_spider_with_timeout(
    site: SiteConfig,
    timeout: Duration,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    create_spider_with_storage(site, timeout, None)
}

/// Builds a `SpiderEngine` with managed HTTP timeout and optional SQLite `Storage`
/// (used by QuickJS `local.get` / `local.set` persistence).
pub fn create_spider_with_storage(
    site: SiteConfig,
    timeout: Duration,
    storage: Option<Storage>,
) -> Result<Arc<dyn SpiderEngine>, AppError> {
    if !is_site_runnable(&site) {
        return Err(AppError::Spider {
            site_key: site.key,
            message: format!(
                "站点「{}」使用安卓专用 DEX/JAR 爬虫（{}），当前非安卓 JVM 环境暂无法直接执行",
                site.name, site.api
            ),
        });
    }
    match site.site_type {
        SiteType::Xml | SiteType::Json => Ok(Arc::new(CmsSpider::new(site, timeout)?)),
        SiteType::Js => {
            if let Some(kind) = detect_native_csp(&site) {
                return create_native_csp_spider(kind, site, timeout);
            }
            Ok(Arc::new(JsSpider::new(
                site,
                JsSandboxConfig {
                    exec_timeout: timeout,
                    ..JsSandboxConfig::default()
                },
                storage,
            )))
        }
        SiteType::WebDav => {
            if is_webdav_site(&site) {
                Ok(Arc::new(WebDavSpider::new(site, timeout)?))
            } else {
                Ok(Arc::new(CmsSpider::new(site, timeout)?))
            }
        }
        SiteType::NetDisk => Ok(Arc::new(NetDiskSpider::new(site, timeout)?)),
        other => Err(AppError::Spider {
            site_key: site.key,
            message: format!("Unsupported spider site type {other:?}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use core_model::{
        AppError, Category, PlayableStream, SearchEvent, SiteConfig, SiteType, VodDetail,
        VodSummary,
    };
    use core_storage::Storage;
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

    fn test_site(key: &str, site_type: SiteType, api: &str, searchable: bool) -> SiteConfig {
        SiteConfig {
            key: key.to_string(),
            name: format!("Site {key}"),
            site_type,
            api: api.to_string(),
            ext: None,
            jar: None,
            play_url: None,
            changeable: true,
            player_type: None,
            searchable,
            quick_search: searchable,
            filterable: true,
            weight: 0,
        }
    }

    #[test]
    fn parse_cms_json_fixtures() {
        let home_raw = fixture("cms_v10_home.json");
        let (cats, items) = parse_cms_json_list("cms_json", &home_raw).expect("parse home json");
        assert_eq!(cats.len(), 3);
        assert_eq!(cats[0].type_id, "1");
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(cats[2].type_id, "3");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].vod_id, "1001");
        assert_eq!(items[0].title, "流浪地球2");
        assert_eq!(items[0].remarks, "4K HDR");
        assert_eq!(items[1].vod_id, "1002");

        let detail_raw = fixture("cms_v10_detail.json");
        let detail = parse_cms_json_detail("cms_json", &detail_raw).expect("parse detail json");
        assert_eq!(detail.summary.vod_id, "1002");
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.director.as_deref(), Some("杨磊"));
        assert_eq!(detail.area.as_deref(), Some("中国大陆"));
        assert_eq!(
            detail.content.as_deref(),
            Some("2007年，地球基础科学出现了异常的扰动，科学界人心惶惶。")
        );
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "蓝光直连");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "第01集");
        assert_eq!(
            detail.play_sources[0].episodes[0].url,
            "https://cdn.example.com/santi/01.m3u8"
        );
        assert_eq!(detail.play_sources[1].flag, "极速M3U8");
        assert_eq!(detail.play_sources[1].episodes.len(), 2);
        assert_eq!(detail.play_sources[1].episodes[1].name, "第2集");
    }

    #[test]
    fn parse_cms_xml_fixtures() {
        let home_raw = fixture("cms_xml_home.xml");
        let (cats, items) = parse_cms_xml_list("cms_xml", &home_raw).expect("parse home xml");
        assert_eq!(cats.len(), 3);
        assert_eq!(cats[0].type_id, "1");
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(cats[2].type_id, "4");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].vod_id, "2001");
        assert_eq!(items[0].title, "星际穿越");
        assert_eq!(items[0].remarks, "IMAX 4K");
        assert_eq!(items[0].year.as_deref(), Some("2014"));

        let detail_raw = fixture("cms_xml_detail.xml");
        let detail = parse_cms_xml_detail("cms_xml", &detail_raw).expect("parse detail xml");
        assert_eq!(detail.summary.vod_id, "2001");
        assert_eq!(detail.director.as_deref(), Some("克里斯托弗·诺兰"));
        assert_eq!(detail.actors.as_deref(), Some("马修·麦康纳,安妮·海瑟薇"));
        assert_eq!(detail.area.as_deref(), Some("美国"));
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "m3u8");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "正片");
        assert_eq!(detail.play_sources[1].flag, "mp4");
        assert_eq!(detail.play_sources[1].episodes.len(), 1);
    }

    #[tokio::test]
    async fn cms_json_and_xml_end_to_end_over_mock_http() {
        let json_home = fixture("cms_v10_home.json");
        let json_detail = fixture("cms_v10_detail.json");
        let xml_home = fixture("cms_xml_home.xml");
        let xml_detail = fixture("cms_xml_detail.xml");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (content_type, body): (&str, &str) = if path.starts_with("/json") {
                    if path.contains("ids=") || path.contains("wd=") {
                        ("application/json; charset=utf-8", &json_detail)
                    } else {
                        ("application/json; charset=utf-8", &json_home)
                    }
                } else if path.contains("ids=") {
                    ("application/xml; charset=utf-8", &xml_detail)
                } else {
                    ("application/xml; charset=utf-8", &xml_home)
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();

        let mut json_site = test_site(
            "json_hd",
            SiteType::Json,
            &format!("http://{addr}/json"),
            true,
        );
        json_site.ext = Some(serde_json::json!({
            "headers": { "Referer": "https://ref.example.com/" }
        }));
        let json_spider = create_spider(json_site, client.clone()).unwrap();

        let (cats, home_vods) = json_spider.home().await.unwrap();
        assert_eq!(cats.len(), 3);
        assert_eq!(home_vods.len(), 2);

        let mut filters = HashMap::new();
        filters.insert("year".to_string(), "2023".to_string());
        let cat_vods = json_spider.category("1", 1, &filters).await.unwrap();
        assert_eq!(cat_vods.len(), 2);

        let detail = json_spider.detail("1002").await.unwrap();
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.play_sources.len(), 2);

        let searched = json_spider.search("三体", 1).await.unwrap();
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].title, "三体");

        let playable = json_spider
            .resolve_play_url(
                &detail.play_sources[0].flag,
                &detail.play_sources[0].episodes[0].url,
            )
            .await
            .unwrap();
        assert_eq!(playable.url, "https://cdn.example.com/santi/01.m3u8");
        assert_eq!(
            playable.headers.get("Referer").map(String::as_str),
            Some("https://ref.example.com/")
        );
        assert!(!playable.is_live);

        let xml_site = test_site("xml_hd", SiteType::Xml, &format!("http://{addr}/xml"), true);
        let xml_spider = create_spider(xml_site, client).unwrap();
        let (xml_cats, xml_vods) = xml_spider.home().await.unwrap();
        assert_eq!(xml_cats.len(), 3);
        assert_eq!(xml_vods.len(), 2);

        let xml_detail = xml_spider.detail("2001").await.unwrap();
        assert_eq!(xml_detail.summary.title, "星际穿越");
        assert_eq!(xml_detail.play_sources.len(), 2);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_catvod_spider_runs_home_category_detail_search_and_aes_play() {
        let home_json = fixture("cms_v10_home.json");
        let detail_json = fixture("cms_v10_detail.json");
        let script = fixture("spider_catvod_demo.js");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_token = js::crypto::md5_hex("omnibox-catvod");

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let body = if path.starts_with("/api/home") {
                    assert!(
                        req.to_ascii_lowercase()
                            .contains(&format!("x-token: {expected_token}")),
                        "expected MD5 token from local.get() in header"
                    );
                    home_json.as_str()
                } else if path.starts_with("/api/cat") {
                    home_json.as_str()
                } else {
                    detail_json.as_str()
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let storage = Storage::open_in_memory().unwrap();
        let mut site = test_site("catvod_js", SiteType::Js, "inline://catvod.js", true);
        site.ext = Some(serde_json::Value::String(format!("http://{addr}")));

        let spider = JsSpider::from_source(
            site,
            script,
            JsSandboxConfig::default(),
            Some(storage.clone()),
        );

        let (cats, vods) = spider.home().await.expect("CatVod JS home()");
        assert_eq!(cats.len(), 3);
        assert_eq!(vods.len(), 2);
        assert_eq!(vods[0].title, "流浪地球2");

        // Verify local.set persisted into SQLite kv_settings
        assert_eq!(
            storage
                .get_kv("spider_local::catvod_js::catvod_demo::boot_token")
                .await
                .unwrap()
                .as_deref(),
            Some(js::crypto::md5_hex("omnibox-catvod").as_str())
        );

        let cat_items = spider.category("1", 1, &HashMap::new()).await.unwrap();
        assert_eq!(cat_items.len(), 2);

        let detail = spider.detail("1002").await.unwrap();
        assert_eq!(detail.summary.title, "三体");
        assert_eq!(detail.play_sources.len(), 2);

        let searched = spider.search("三体", 1).await.unwrap();
        assert_eq!(searched.len(), 1);

        // Encrypt a URL with AES-128-CBC and verify JS play() decrypts it via bridge
        let plain_url = "https://cdn.example.com/decrypted/ep01.m3u8";
        let enc =
            js::crypto::aes_cbc_encrypt_b64(plain_url, "1234567890123456", "abcdef1234567890")
                .unwrap();
        let stream = spider
            .resolve_play_url("蓝光直连", &format!("aes:{enc}"))
            .await
            .expect("CatVod JS play()");
        assert_eq!(stream.url, plain_url);
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("OmniBox-CatVod/1.0")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_drpy_rule_spider_scrapes_html_across_full_flow() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let list_html = r#"<!doctype html><html><body>
          <div class="vod-card">
            <a class="title" href="/vod/9001">沙丘2</a>
            <img src="/img/9001.jpg" />
            <span class="badge">4K 杜比</span>
          </div>
          <div class="vod-card">
            <a class="title" href="/vod/9002">奥本海默</a>
            <img src="/img/9002.jpg" />
            <span class="badge">蓝光原盘</span>
          </div>
        </body></html>"#;

        let detail_html = r#"<!doctype html><html><body>
          <h1 class="vod-title">沙丘2</h1>
          <img class="poster" src="/img/9001.jpg" />
          <p class="synopsis">保罗·厄崔迪与弗雷曼人联手展开复仇之战。</p>
          <ul class="source-tabs"><li>蓝光线路</li><li>备用线路</li></ul>
          <div class="episode-group">
            <a href="https://cdn.example.com/dune2/hd.m3u8">正片4K</a>
            <a href="https://cdn.example.com/dune2/trailer.m3u8">预告片</a>
          </div>
          <div class="episode-group">
            <a href="https://bak.example.com/dune2/1080p.mp4">1080P</a>
          </div>
        </body></html>"#;

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let body = if path.starts_with("/vod/") {
                    detail_html
                } else {
                    list_html
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let raw_script =
            fixture("spider_drpy_demo.js").replace("__DRPY_HOST__", &format!("http://{addr}"));
        let site = test_site("drpy_demo", SiteType::Js, "inline://drpy.js", true);
        let spider = JsSpider::from_source(site, raw_script, JsSandboxConfig::default(), None);

        let (cats, home_items) = spider.home().await.expect("drpy home()");
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(home_items.len(), 2);
        assert_eq!(home_items[0].title, "沙丘2");
        assert_eq!(home_items[0].vod_id, format!("http://{addr}/vod/9001"));
        assert_eq!(home_items[0].poster, format!("http://{addr}/img/9001.jpg"));

        let cat_items = spider.category("movie", 1, &HashMap::new()).await.unwrap();
        assert_eq!(cat_items.len(), 2);

        let detail = spider.detail(&home_items[0].vod_id).await.unwrap();
        assert_eq!(detail.summary.title, "沙丘2");
        assert_eq!(detail.play_sources.len(), 2);
        assert_eq!(detail.play_sources[0].flag, "蓝光线路");
        assert_eq!(detail.play_sources[0].episodes.len(), 2);
        assert_eq!(detail.play_sources[0].episodes[0].name, "正片4K");

        let searched = spider.search("沙丘", 1).await.unwrap();
        assert_eq!(searched.len(), 2);

        let stream = spider
            .resolve_play_url("蓝光线路", &detail.play_sources[0].episodes[0].url)
            .await
            .unwrap();
        assert_eq!(stream.url, "https://cdn.example.com/dune2/hd.m3u8");
        assert_eq!(
            stream.headers.get("User-Agent").map(String::as_str),
            Some("OmniBox-Drpy/1.0")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn quickjs_sandbox_safely_terminates_infinite_loop_oom_and_exceptions() {
        // 1. Infinite loop must be interrupted cleanly within timeout without crashing host process
        let loop_site = test_site("evil_loop", SiteType::Js, "inline://loop.js", true);
        let loop_spider = JsSpider::from_source(
            loop_site,
            "export default { home() { while (true) {} } };",
            JsSandboxConfig {
                memory_limit_bytes: 8 * 1024 * 1024,
                exec_timeout: Duration::from_millis(120),
            },
            None,
        );
        let started = Instant::now();
        let err = loop_spider.home().await.unwrap_err();
        let elapsed = started.elapsed();
        assert!(matches!(err, AppError::Spider { ref site_key, .. } if site_key == "evil_loop"));
        assert!(
            elapsed < Duration::from_secs(2),
            "infinite loop should terminate promptly, took {elapsed:?}"
        );

        // 2. Uncaught runtime exception returns AppError::Spider cleanly
        let throw_site = test_site("evil_throw", SiteType::Js, "inline://throw.js", true);
        let throw_spider = JsSpider::from_source(
            throw_site,
            "export default { home() { throw new Error('script boom'); } };",
            JsSandboxConfig::default(),
            None,
        );
        let err = throw_spider.home().await.unwrap_err();
        assert!(err.to_string().contains("evil_throw"));

        // 3. Memory exhaustion hits QuickJS memory cap cleanly without aborting process
        let oom_site = test_site("evil_oom", SiteType::Js, "inline://oom.js", true);
        let oom_spider = JsSpider::from_source(
            oom_site,
            "export default { home() { const a = []; while (true) { a.push('x'.repeat(256 * 1024)); } } };",
            JsSandboxConfig {
                memory_limit_bytes: 4 * 1024 * 1024,
                exec_timeout: Duration::from_secs(2),
            },
            None,
        );
        assert!(oom_spider.home().await.is_err());
    }

    #[tokio::test]
    async fn webdav_spider_browses_folders_discovers_subtitles_and_attaches_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let root_xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/</D:href>
            <D:propstat><D:prop><D:displayname>dav</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/</D:href>
            <D:propstat><D:prop><D:displayname>Movies</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Demo.mkv</D:href>
            <D:propstat><D:prop><D:displayname>Demo.mkv</D:displayname><D:resourcetype/><D:getcontentlength>2147483648</D:getcontentlength></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Demo.zh.srt</D:href>
            <D:propstat><D:prop><D:displayname>Demo.zh.srt</D:displayname><D:resourcetype/></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;

        let movies_xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/Movies/</D:href>
            <D:propstat><D:prop><D:displayname>Movies</D:displayname><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/Movies/Interstellar.4K.mkv</D:href>
            <D:propstat><D:prop><D:displayname>Interstellar.4K.mkv</D:displayname><D:resourcetype/><D:getcontentlength>4294967296</D:getcontentlength></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.contains("PROPFIND"));
                assert!(req.to_ascii_lowercase().contains("authorization: basic "));
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path.contains("Movies") {
                    movies_xml
                } else {
                    root_xml
                };
                let header = format!(
                    "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let mut site = test_site(
            "nas_dav",
            SiteType::WebDav,
            &format!("http://{addr}/dav/"),
            true,
        );
        site.ext = Some(serde_json::json!({ "username": "alice", "password": "secret" }));
        let spider = create_spider_with_timeout(site, Duration::from_secs(5)).unwrap();

        let (cats, items) = spider.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].type_name, "Movies");
        assert_eq!(items.len(), 2); // Movies dir + Demo.mkv (excludes .srt)

        let movies = spider
            .category("/dav/Movies/", 1, &HashMap::new())
            .await
            .unwrap();
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].title, "Interstellar.4K.mkv");

        let detail = spider.detail("/dav/Movies/").await.unwrap();
        assert_eq!(detail.play_sources[0].episodes.len(), 1);

        let playable = spider
            .resolve_play_url("WebDAV直连", "/dav/Demo.mkv")
            .await
            .unwrap();
        assert!(playable.headers.contains_key("Authorization"));
        assert_eq!(playable.subtitles.len(), 1);
        assert_eq!(playable.subtitles[0].name, "Demo.zh.srt");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn netdisk_spider_handles_quark_listing_detail_and_play_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path.contains("action=list") {
                    r#"{"folders":[{"id":"f1","name":"4K收藏"}],"files":[{"id":"v1","name":"流浪地球2.4K.mkv","remarks":"4K原盘"}]}"#
                } else if path.contains("action=detail") {
                    r#"{"title":"流浪地球2","items":[{"name":"4K HDR正片","file_id":"fid_1001"}]}"#
                } else {
                    r#"{"url":"https://dl.quark.example.com/1001.mkv","headers":{"X-Drive":"Quark"}}"#
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let mut site = test_site(
            "quark_4k",
            SiteType::NetDisk,
            &format!("http://{addr}/quark"),
            true,
        );
        site.ext = Some(serde_json::json!({ "provider": "quark", "cookie": "mock=1" }));
        let spider = create_spider_with_timeout(site, Duration::from_secs(5)).unwrap();

        let (cats, files) = spider.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(files.len(), 1);
        let detail = spider.detail("v1").await.unwrap();
        assert_eq!(detail.play_sources[0].flag, "夸克原画");
        let stream = spider
            .resolve_play_url("夸克原画", "fid_1001")
            .await
            .unwrap();
        assert_eq!(stream.url, "https://dl.quark.example.com/1001.mkv");
        assert_eq!(
            stream.headers.get("Referer").map(String::as_str),
            Some("https://pan.quark.cn/")
        );

        server.await.unwrap();
    }

    struct MockSpider {
        site_key: String,
        delay: Duration,
        fail: bool,
    }

    #[async_trait]
    impl SpiderEngine for MockSpider {
        async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError> {
            Ok((Vec::new(), Vec::new()))
        }

        async fn category(
            &self,
            _tid: &str,
            _page: u32,
            _filters: &HashMap<String, String>,
        ) -> Result<Vec<VodSummary>, AppError> {
            Ok(Vec::new())
        }

        async fn detail(&self, _vod_id: &str) -> Result<VodDetail, AppError> {
            Err(AppError::Spider {
                site_key: self.site_key.clone(),
                message: "unused".into(),
            })
        }

        async fn search(&self, keyword: &str, _page: u32) -> Result<Vec<VodSummary>, AppError> {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            if self.fail {
                return Err(AppError::Spider {
                    site_key: self.site_key.clone(),
                    message: "upstream 502".into(),
                });
            }
            Ok(vec![VodSummary {
                site_key: self.site_key.clone(),
                vod_id: format!("{}_1", self.site_key),
                title: format!("{keyword} - {}", self.site_key),
                poster: String::new(),
                remarks: "HD".into(),
                year: Some("2025".into()),
            }])
        }

        async fn resolve_play_url(
            &self,
            _flag: &str,
            url: &str,
        ) -> Result<PlayableStream, AppError> {
            Ok(PlayableStream {
                url: url.to_string(),
                headers: HashMap::new(),
                subtitles: Vec::new(),
                is_live: false,
            })
        }
    }

    #[tokio::test]
    async fn aggregate_search_streams_fast_sites_and_circuit_breaks_slow_sites() {
        let targets = vec![
            SearchTarget {
                site: test_site("fast_site", SiteType::Json, "https://fast.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "fast_site".into(),
                    delay: Duration::from_millis(20),
                    fail: false,
                }),
            },
            SearchTarget {
                site: test_site("hung_site", SiteType::Json, "https://hung.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "hung_site".into(),
                    delay: Duration::from_secs(10),
                    fail: false,
                }),
            },
            SearchTarget {
                site: test_site("error_site", SiteType::Xml, "https://err.test", true),
                engine: Arc::new(MockSpider {
                    site_key: "error_site".into(),
                    delay: Duration::from_millis(10),
                    fail: true,
                }),
            },
            SearchTarget {
                site: test_site("skipped_site", SiteType::Json, "https://skip.test", false),
                engine: Arc::new(MockSpider {
                    site_key: "skipped_site".into(),
                    delay: Duration::ZERO,
                    fail: false,
                }),
            },
        ];

        let searcher = AggregateSearcher::new(
            targets,
            AggregateSearchConfig {
                site_timeout: Duration::from_millis(150),
                max_concurrency: 4,
                channel_buffer: 16,
            },
        );

        let started = Instant::now();
        let mut rx = searcher.search_stream("三体", 1);

        let mut events = Vec::new();
        let mut fast_arrival = None;
        while let Some(ev) = rx.recv().await {
            if let SearchEvent::SiteResults { ref site_key, .. } = ev {
                if site_key == "fast_site" {
                    fast_arrival = Some(started.elapsed());
                }
            }
            events.push(ev);
        }
        let total_elapsed = started.elapsed();

        let fast_arrival = fast_arrival.expect("fast_site result received");
        assert!(fast_arrival < Duration::from_millis(120));
        assert!(total_elapsed < Duration::from_secs(1));

        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteResults { site_key, items, .. }
                if site_key == "fast_site" && items.len() == 1
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteTimeout { site_key, .. } if site_key == "hung_site"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SearchEvent::SiteError { site_key, .. } if site_key == "error_site"
        )));
        assert!(!events.iter().any(|e| match e {
            SearchEvent::SiteResults { site_key, .. }
            | SearchEvent::SiteTimeout { site_key, .. }
            | SearchEvent::SiteError { site_key, .. } => site_key == "skipped_site",
            SearchEvent::Completed { .. } => false,
        }));
        assert_eq!(
            events.last(),
            Some(&SearchEvent::Completed {
                total_sites: 3,
                succeeded_sites: 1,
                timed_out_sites: 1,
                failed_sites: 1,
            })
        );
    }

    #[tokio::test]
    async fn spider_error_paths_return_structured_errors() {
        assert!(parse_cms_json_list("bad", "not json").is_err());
        assert!(parse_cms_json_detail("bad", r#"{"list":[]}"#).is_err());
        assert!(parse_cms_xml_detail("bad", "<rss><list></list></rss>").is_err());
        assert!(parse_cms_xml_list("bad", "<rss><video></rss>").is_err());

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let unknown_site = test_site("jar_legacy", SiteType::Unknown(99), "https://x.test", true);
        assert!(create_spider(unknown_site, client.clone()).is_err());

        let cms_site = test_site("cms", SiteType::Json, "https://cms.test/vod", true);
        let spider = create_spider(cms_site, client).unwrap();
        assert!(spider.resolve_play_url("m3u8", "   ").await.is_err());
    }

    #[tokio::test]
    async fn site_runnability_null_safe_cms_and_t4_http_spider_work() {
        // 1. Distinguish Android-only DEX JAR `csp_*Guard` from native Rust `csp_Douban`/`csp_XBPQ`/`csp_AppYsV2`, QuickJS, T4, and WebDAV
        let csp_jar = test_site("WoGG", SiteType::Js, "csp_WoGGGuard", true);
        assert!(!is_site_runnable(&csp_jar));

        let douban_native = test_site("Douban", SiteType::Js, "csp_Douban", true);
        assert!(is_site_runnable(&douban_native));

        let mut xbpq_site = test_site("xbpq_demo", SiteType::Js, "csp_XBPQ", true);
        xbpq_site.ext = Some(serde_json::json!({"主页url": "http://127.0.0.1/"}));
        assert!(is_site_runnable(&xbpq_site));

        let real_js = test_site(
            "drpy_ok",
            SiteType::Js,
            "https://example.com/drpy2.min.js",
            true,
        );
        assert!(is_site_runnable(&real_js));

        let t4_site = test_site("t4_vod", SiteType::WebDav, "https://t4.test/spider", true);
        assert!(is_site_runnable(&t4_site));
        assert!(!is_webdav_site(&t4_site));

        let dav_site = test_site("nas", SiteType::WebDav, "https://nas.test/dav/", true);
        assert!(is_site_runnable(&dav_site));
        assert!(is_webdav_site(&dav_site));

        // 2. Null-safe CMS JSON with leading PHP warning
        let messy_json = "Warning: deprecated\n{\"class\":[{\"type_id\":1,\"type_name\":\"电影\"}],\"list\":[{\"vod_id\":42,\"vod_name\":\"测试片\",\"vod_pic\":null,\"vod_remarks\":null,\"vod_year\":null}]}";
        let (cats, items) = parse_cms_json_list("messy", messy_json).expect("null-safe cms json");
        assert_eq!(cats.len(), 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "测试片");
        assert_eq!(items[0].poster, "");

        // 3. TVBox type=4 remote HTTP spider end-to-end (dispatched as T4, not WebDAV PROPFIND!)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                assert!(
                    first_line.starts_with("GET "),
                    "T4 must use GET, got {first_line}"
                );
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.contains("play=") {
                    r#"{"url":"https://stream.t4.test/final.m3u8","header":{"Referer":"https://t4.test/"}}"#
                } else if path.contains("ids=") {
                    r#"{"list":[{"vod_id":"99","vod_name":"T4大片","vod_pic":"https://img.t4.test/99.jpg","vod_play_from":"T4直连","vod_play_url":"正片$ep_token_99"}]}"#
                } else {
                    r#"{"class":[{"type_id":"1","type_name":"电影"}],"list":[{"vod_id":"99","vod_name":"T4大片","vod_pic":"https://img.t4.test/99.jpg","vod_remarks":"4K"}]}"#
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        let t4 = test_site(
            "t4_demo",
            SiteType::WebDav,
            &format!("http://{addr}/t4"),
            true,
        );
        let engine = create_spider_with_timeout(t4, Duration::from_secs(5)).unwrap();
        let (cats, vods) = engine.home().await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(vods[0].title, "T4大片");
        let detail = engine.detail("99").await.unwrap();
        assert_eq!(detail.play_sources[0].episodes[0].url, "ep_token_99");
        let playable = engine
            .resolve_play_url("T4直连", "ep_token_99")
            .await
            .unwrap();
        assert_eq!(playable.url, "https://stream.t4.test/final.m3u8");
        assert_eq!(
            playable.headers.get("Referer").map(String::as_str),
            Some("https://t4.test/")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn native_tvbox_spiders_xbpq_appysv2_parses_and_catvod_imports_work() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let (ct, body) = if path.starts_with("/appys/nav") {
                    (
                        "application/json",
                        r#"{"list":[{"type_id":1,"type_name":"电影"}]}"#,
                    )
                } else if path.starts_with("/appys/video_detail") {
                    (
                        "application/json",
                        r#"{"data":{"vod_id":7,"vod_name":"流浪地球","vod_pic":"https://img.test/7.jpg","vod_play_from":"蓝光","vod_play_url":"正片$https://cdn.test/7.m3u8"}}"#,
                    )
                } else if path.starts_with("/appys/video") {
                    (
                        "application/json",
                        r#"{"list":[{"vod_id":7,"vod_name":"流浪地球","vod_pic":"https://img.test/7.jpg","vod_remarks":"4K"}]}"#,
                    )
                } else if path.starts_with("/xbpq/home") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><div class="card"><a href="/xbpq/vod/1" title="黑客帝国">黑客帝国</a><img src="/pic/1.jpg"/><span>HD</span></div></body></html>"#,
                    )
                } else if path.starts_with("/xbpq/vod/1") {
                    (
                        "text/html; charset=utf-8",
                        r#"<html><body><h1>黑客帝国</h1><div class="line"><span>极速线</span></div><div class="eps"><a href="https://cdn.test/matrix.m3u8">正片</a></div></body></html>"#,
                    )
                } else {
                    (
                        "application/json",
                        r#"{"url":"https://parsed.test/real.m3u8","header":{"Referer":"https://parsed.test/"}}"#,
                    )
                };

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(body.as_bytes()).await.unwrap();
            }
        });

        // 1. AppYsV2 native spider
        let mut appys = test_site("appys", SiteType::Js, "csp_AppYsV2", true);
        appys.ext = Some(serde_json::Value::String(format!("http://{addr}/appys")));
        let appys_engine = create_spider_with_timeout(appys, Duration::from_secs(5)).unwrap();
        let (cats, items) = appys_engine.home().await.unwrap();
        assert_eq!(cats[0].type_name, "电影");
        assert_eq!(items[0].title, "流浪地球");
        let det = appys_engine.detail("7").await.unwrap();
        assert_eq!(
            det.play_sources[0].episodes[0].url,
            "https://cdn.test/7.m3u8"
        );

        // 2. XBPQ native spider
        let mut xbpq = test_site("xbpq", SiteType::Js, "csp_XBPQ", true);
        xbpq.ext = Some(serde_json::json!({
            "主页url": format!("http://{addr}/xbpq/home"),
            "分类": "电影$1#剧集$2",
            "数组": "<div class=\"card\">&&</div>",
            "标题": "title=\"&&\"",
            "图片": "src=\"&&\"",
            "副标题": "<span>&&</span>",
            "链接": "href=\"&&\"",
            "线路数组": "<div class=\"line\">&&</div>",
            "线路标题": "<span>&&</span>",
            "播放数组": "<div class=\"eps\">&&</div>",
            "播放列表": "<a&&</a>"
        }));
        let xbpq_engine = create_spider_with_timeout(xbpq, Duration::from_secs(5)).unwrap();
        let (xcats, xitems) = xbpq_engine.home().await.unwrap();
        assert_eq!(xcats.len(), 2);
        assert_eq!(xitems[0].title, "黑客帝国");
        let xdet = xbpq_engine.detail(&xitems[0].vod_id).await.unwrap();
        assert_eq!(xdet.play_sources[0].flag, "极速线");
        assert_eq!(
            xdet.play_sources[0].episodes[0].url,
            "https://cdn.test/matrix.m3u8"
        );

        // 3. TVBox JSON `parses` resolution
        let parses = vec![core_model::ParseConfig {
            name: "JSON解析".into(),
            parse_type: 1,
            url: format!("http://{addr}/parse?url="),
            ext: None,
        }];
        let resolved = resolve_play_via_parses(
            &parses,
            "https://v.qq.com/x/cover/demo.html",
            Duration::from_secs(5),
        )
        .await
        .expect("JSON parser resolves webpage URL");
        assert_eq!(resolved.url, "https://parsed.test/real.m3u8");

        // 4. CatVod JS script with `import { load, _ } from 'assets://js/lib/cat.js'`
        let cat_script = r#"
            import { load, _ } from 'assets://js/lib/cat.js';
            export default {
                init() {},
                home() {
                    const $ = load('<ul><li class="m">三体</li></ul>');
                    const title = _.trim($('li.m').text());
                    return JSON.stringify({
                        class: [{ type_id: '1', type_name: '科幻' }],
                        list: [{ vod_id: '1', vod_name: title, vod_pic: '', vod_remarks: 'JS' }]
                    });
                }
            };
        "#;
        let cat_site = test_site("cat_imp", SiteType::Js, "inline://cat_imp.js", true);
        let cat_spider =
            JsSpider::from_source(cat_site, cat_script, JsSandboxConfig::default(), None);
        let (ccats, citems) = cat_spider.home().await.expect("CatVod JS with ES import");
        assert_eq!(ccats[0].type_name, "科幻");
        assert_eq!(citems[0].title, "三体");

        server.await.unwrap();
    }
}
