//! Subscription configuration fetching, image steganography stripping,
//! non-standard JSON sanitization, multi-repo resolution, and spam filtering.

pub mod decoder;
pub mod fetcher;
pub mod filter;
pub mod parser;

pub use decoder::{
    decode_and_parse_value, decode_and_parse_value_with_key, decode_payload,
    decode_payload_with_key, decrypt_tvbox_ecb_hex, encode_tvbox_cbc_hex, encode_tvbox_ecb_hex,
    sanitize_json,
};
pub use fetcher::ConfigFetcher;
pub use filter::{
    apply_site_rules, ConfigFilterOptions, SiteFilter, DEFAULT_SPAM_KEYWORDS_PATTERN,
};
pub use parser::{
    parse_subscription_bytes, parse_subscription_bytes_with_key, stable_repo_id, ParsedPayload,
    ParsedSubscription,
};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use core_model::{SiteRule, SiteType};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
    }

    fn read_fixture(name: &str) -> Vec<u8> {
        std::fs::read(fixture_path(name))
            .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"))
    }

    #[test]
    fn sanitize_json_preserves_urls_and_strips_comments_and_trailing_commas() {
        let raw = r#"
        {
            // top comment
            "api": "https://api.example.com//v1/vod", /* inline comment */
            "arr": [1, 2, /* trailing */ ],
        }
        "#;
        let sanitized = sanitize_json(raw).expect("sanitize_json");
        let parsed: serde_json::Value =
            serde_json::from_str(&sanitized).expect("valid strict JSON after sanitize");
        assert_eq!(parsed["api"], "https://api.example.com//v1/vod");
        assert_eq!(parsed["arr"], serde_json::json!([1, 2]));
    }

    #[test]
    fn parse_commented_single_repo_fixture_with_builtin_spam_filter() {
        let bytes = read_fixture("config_commented.json");
        let parsed = parse_subscription_bytes(
            &bytes,
            Some("application/json"),
            "https://repo.example.com/tvbox/config.json",
            Some("测试主仓"),
            &ConfigFilterOptions::default(),
        )
        .expect("parse commented fixture");

        let repo = match parsed.subscription {
            ParsedSubscription::SingleRepo(r) => r,
            ParsedSubscription::MultiRepo { .. } => panic!("expected SingleRepo"),
        };

        assert_eq!(repo.name, "测试主仓");
        // Relative spider URL resolved while keeping ;md5; suffix
        assert_eq!(
            repo.spider_jar.as_deref(),
            Some("https://repo.example.com/tvbox/spider.jar;md5;abcdef0123456789")
        );

        // Built-in spam filter removes "澳门新葡京高清影院"
        assert_eq!(repo.sites.len(), 4);
        assert!(repo.sites.iter().all(|s| s.key != "spam_casino"));

        // Verify site types & relative URL resolution
        let cms_json = repo.sites.iter().find(|s| s.key == "cms_json_hd").unwrap();
        assert_eq!(cms_json.site_type, SiteType::Json);
        assert!(cms_json.searchable);
        assert!(cms_json.quick_search);
        assert!(cms_json.filterable);

        let cms_xml = repo
            .sites
            .iter()
            .find(|s| s.key == "cms_xml_classic")
            .unwrap();
        assert_eq!(cms_xml.site_type, SiteType::Xml);
        assert!(cms_xml.searchable);
        assert!(!cms_xml.quick_search);
        assert!(cms_xml.filterable);

        let drpy = repo.sites.iter().find(|s| s.key == "drpy_demo").unwrap();
        assert_eq!(drpy.site_type, SiteType::Js);
        assert_eq!(drpy.api, "https://repo.example.com/tvbox/js/drpy2.min.js");
        assert_eq!(
            drpy.ext,
            Some(serde_json::Value::String(
                "https://repo.example.com/tvbox/js/douban.js".into()
            ))
        );

        let webdav = repo.sites.iter().find(|s| s.key == "webdav_home").unwrap();
        assert_eq!(webdav.site_type, SiteType::WebDav);
        assert!(!webdav.searchable);

        // Lives & parses
        assert_eq!(repo.lives.len(), 1);
        assert_eq!(
            repo.lives[0].url,
            "https://repo.example.com/tvbox/live/iptv.m3u"
        );
        assert!(repo.lives[0].boot);
        assert_eq!(repo.parses.len(), 1);
        assert_eq!(repo.parses[0].url, "https://parse.example.com/?url=");
    }

    #[test]
    fn disabling_builtin_filter_keeps_all_sites() {
        let bytes = read_fixture("config_commented.json");
        let opts = ConfigFilterOptions {
            enable_builtin_filter: false,
            ..Default::default()
        };
        let parsed = parse_subscription_bytes(
            &bytes,
            None,
            "https://repo.example.com/config.json",
            None,
            &opts,
        )
        .expect("parse without filter");

        let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.sites.len(), 5);
        assert!(repo.sites.iter().any(|s| s.key == "spam_casino"));
    }

    #[test]
    fn parse_image_steganography_fixture_with_and_without_header() {
        let bytes = read_fixture("config_stego.png");

        for ct in [Some("image/png"), None] {
            let parsed = parse_subscription_bytes(
                &bytes,
                ct,
                "https://cdn.example.com/stego.png",
                Some("隐写仓"),
                &ConfigFilterOptions::default(),
            )
            .expect("parse stego png");

            let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
                panic!("expected SingleRepo");
            };
            assert_eq!(repo.sites.len(), 1);
            assert_eq!(repo.sites[0].key, "stego_cms");
            assert_eq!(repo.sites[0].name, "隐写高清影院");
            assert_eq!(repo.lives.len(), 1);
            assert_eq!(repo.lives[0].name, "隐写直播源");
        }
    }

    #[test]
    fn parse_multirepo_fixture() {
        let bytes = read_fixture("config_multirepo.json");
        let parsed = parse_subscription_bytes(
            &bytes,
            Some("application/json"),
            "https://hub.example.com/index.json",
            Some("多仓入口"),
            &ConfigFilterOptions::default(),
        )
        .expect("parse multirepo");

        let ParsedSubscription::MultiRepo { name, repos } = parsed.subscription else {
            panic!("expected MultiRepo");
        };
        assert_eq!(name.as_deref(), Some("多仓入口"));
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].name, "主仓 · 精选4K");
        assert_eq!(repos[0].url, "https://repo.example.com/main/config.json");
        assert_eq!(repos[1].name, "备仓 · 图片隐写源");
        assert_eq!(repos[1].url, "https://hub.example.com/sub/backup.png");
    }

    #[test]
    fn apply_site_rules_hides_and_reorders_by_weight() {
        let bytes = read_fixture("config_commented.json");
        let parsed = parse_subscription_bytes(
            &bytes,
            None,
            "https://repo.example.com/config.json",
            None,
            &ConfigFilterOptions::default(),
        )
        .unwrap();
        let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
            panic!("expected SingleRepo");
        };

        let rules = vec![
            SiteRule {
                site_key: "drpy_demo".into(),
                is_hidden: false,
                custom_weight: 100,
            },
            SiteRule {
                site_key: "webdav_home".into(),
                is_hidden: true,
                custom_weight: 0,
            },
        ];

        let updated = apply_site_rules(repo.sites, &rules);
        assert_eq!(updated.len(), 3);
        assert_eq!(updated[0].key, "drpy_demo");
        assert_eq!(updated[0].weight, 100);
        assert!(updated.iter().all(|s| s.key != "webdav_home"));
    }

    #[tokio::test]
    async fn fetcher_downloads_multirepo_and_switches_to_stego_sub_repo() {
        let stego_bytes = read_fixture("config_stego.png");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let index_json = format!(
            r#"{{
                // multi-repo served by mock HTTP server
                "urls": [
                    {{ "name": "隐写子仓", "url": "http://{addr}/sub/stego.png", }},
                ],
            }}"#
        );

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                if path == "/index.json" {
                    let body = index_json.as_bytes();
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(header.as_bytes()).await.unwrap();
                    stream.write_all(body).await.unwrap();
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        stego_bytes.len()
                    );
                    stream.write_all(header.as_bytes()).await.unwrap();
                    stream.write_all(&stego_bytes).await.unwrap();
                }
            }
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let fetcher = ConfigFetcher::with_client(client);
        let opts = ConfigFilterOptions::default();

        let index = fetcher
            .fetch_subscription(&format!("http://{addr}/index.json"), None, &opts)
            .await
            .expect("fetch index");

        let ParsedSubscription::MultiRepo { repos, .. } = index.subscription else {
            panic!("expected MultiRepo");
        };
        assert_eq!(repos.len(), 1);

        let (_raw_json, sub_repo) = fetcher
            .fetch_sub_repo(&repos[0], &opts)
            .await
            .expect("fetch sub repo");

        assert_eq!(sub_repo.name, "隐写子仓");
        assert_eq!(sub_repo.sites.len(), 1);
        assert_eq!(sub_repo.sites[0].key, "stego_cms");

        server.await.unwrap();
    }

    #[test]
    fn error_and_edge_cases_never_panic() {
        // Unterminated block comment returns ConfigParse error
        assert!(sanitize_json("{ /* unterminated").is_err());

        // Image stego missing "**" delimiter returns ConfigParse error
        let bad_png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
        assert!(decode_payload(&bad_png, Some("image/png")).is_err());

        // Corrupted Base64 after "**" returns ConfigParse error
        assert!(decode_payload(b"prefix**!!!not_base64!!!", None).is_err());

        // JSON5 unquoted keys + single quotes + legacy grouped lives format
        let json5_raw = br#"{
            sites: [
                { key: 's1', name: 'Site 1', type: 1, api: 'https://s1.test/vod', },
            ],
            lives: [
                {
                    group: 'legacy',
                    channels: [{ name: 'OldLive', urls: ['https://old.test/live.txt'] }],
                },
            ],
        }"#;
        let parsed = parse_subscription_bytes(
            json5_raw,
            None,
            "https://example.com/cfg.json",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("parse json5 + legacy lives");
        let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.sites.len(), 1);
        assert_eq!(repo.lives.len(), 1);
        assert_eq!(repo.lives[0].name, "OldLive");
        assert_eq!(repo.lives[0].url, "https://old.test/live.txt");
    }

    #[test]
    fn decode_and_parse_tvbox_aes_cbc_ecb_base64_storehouse_and_messy_json() {
        // 1. TVBox AES-128-CBC hex (`2423...2324...` + 13-byte IV)
        let plain_cfg = r#"{
            "sites": [
                { "key": "s_cbc", "name": "饭太硬极速源", "type": "1", "api": "https://api.test/vod", "searchable": "1" },
                { "key": null, "name": "缺key站点", "type": 4, "api": "https://t4.test/spider", "ext": { "flag": "ok" } }
            ],
            "lives": [
                {
                    "group": "redirect",
                    "channels": [{
                        "name": "live",
                        "urls": ["proxy://do=live&type=txt&ext=aHR0cHM6Ly9saXZlLnRlc3QvbGl2ZS50eHQ="]
                    }]
                }
            ]
        }"#;
        let cbc_hex = encode_tvbox_cbc_hex(plain_cfg, "fantaiying", "1700000000123").unwrap();
        let parsed_cbc = parse_subscription_bytes(
            cbc_hex.as_bytes(),
            Some("text/plain"),
            "http://example.com/tv",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("parse TVBox AES-128-CBC hex");
        let ParsedSubscription::SingleRepo(repo) = parsed_cbc.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.sites.len(), 2);
        assert_eq!(repo.sites[0].site_type, SiteType::Json);
        assert_eq!(repo.sites[1].key, "缺key站点");
        assert_eq!(repo.lives.len(), 1);
        assert_eq!(repo.lives[0].url, "https://live.test/live.txt");

        // 2. Image steganography wrapping TVBox AES-128-CBC hex!
        let mut stego_cbc = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
        stego_cbc.extend_from_slice(b"**");
        stego_cbc.extend_from_slice(
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                cbc_hex.as_bytes(),
            )
            .as_bytes(),
        );
        let parsed_stego_cbc = parse_subscription_bytes(
            &stego_cbc,
            Some("image/png"),
            "https://cdn.test/img.png",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("parse image-wrapped AES-CBC");
        assert!(matches!(
            parsed_stego_cbc.subscription,
            ParsedSubscription::SingleRepo(_)
        ));

        // 3. TVBox AES-128-ECB hex with explicit key
        let ecb_hex = encode_tvbox_ecb_hex(plain_cfg, "secretkey").unwrap();
        let parsed_ecb = parse_subscription_bytes_with_key(
            ecb_hex.as_bytes(),
            None,
            "http://example.com/ecb",
            None,
            &ConfigFilterOptions::default(),
            Some("secretkey"),
        )
        .expect("parse AES-128-ECB");
        assert!(matches!(
            parsed_ecb.subscription,
            ParsedSubscription::SingleRepo(_)
        ));

        // 4. Plain Base64 JSON without `**` prefix
        let b64_plain = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            plain_cfg.as_bytes(),
        );
        let parsed_b64 = parse_subscription_bytes(
            b64_plain.as_bytes(),
            None,
            "https://example.com/b64.txt",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("parse plain Base64 JSON");
        assert!(matches!(
            parsed_b64.subscription,
            ParsedSubscription::SingleRepo(_)
        ));

        // 5. TVBox DC multi-repo (`storeHouse`)
        let dc_json = r#"{
            "storeHouse": [
                { "sourceName": "主线仓", "sourceUrl": "./main.json" },
                { "sourceName": "备用仓", "sourceUrl": "https://mirror.test/sub.json" }
            ]
        }"#
        .as_bytes();
        let parsed_dc = parse_subscription_bytes(
            dc_json,
            None,
            "https://dc.test/repo/dc.json",
            Some("DC总仓"),
            &ConfigFilterOptions::default(),
        )
        .expect("parse storeHouse DC multi-repo");
        let ParsedSubscription::MultiRepo { repos, .. } = parsed_dc.subscription else {
            panic!("expected MultiRepo for storeHouse");
        };
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].name, "主线仓");
        assert_eq!(repos[0].url, "https://dc.test/repo/main.json");
        assert_eq!(repos[1].name, "备用仓");

        // 5b. Plain UTF-8 JSON served with spoofed `Content-Type: image/jpeg` (e.g. 王二小 mirror)
        let parsed_spoofed_img = parse_subscription_bytes(
            plain_cfg.as_bytes(),
            Some("image/jpeg"),
            "http://tvbox.example.top/config",
            Some("王二小自定义名"),
            &ConfigFilterOptions::default(),
        )
        .expect("parse plain JSON even with spoofed image/jpeg Content-Type");
        let ParsedSubscription::SingleRepo(spoofed_repo) = parsed_spoofed_img.subscription else {
            panic!("expected SingleRepo for spoofed image/jpeg JSON");
        };
        assert_eq!(spoofed_repo.name, "王二小自定义名");
        assert_eq!(spoofed_repo.sites.len(), 2);

        // 5c. Direct M3U IPTV live playlist imported directly into config modal
        let raw_m3u =
            "#EXTM3U\n#EXTINF:-1 group-title=\"央视\",CCTV-1\nhttp://live.test/cctv1.m3u8\n";
        let parsed_m3u = parse_subscription_bytes(
            raw_m3u.as_bytes(),
            Some("audio/x-mpegurl"),
            "https://iptv.test/cn.m3u",
            Some("我的电视直播"),
            &ConfigFilterOptions::default(),
        )
        .expect("parse direct M3U live subscription");
        let ParsedSubscription::SingleRepo(live_repo) = parsed_m3u.subscription else {
            panic!("expected SingleRepo for direct M3U");
        };
        assert_eq!(live_repo.name, "我的电视直播");
        assert!(live_repo.sites.is_empty());
        assert_eq!(live_repo.lives.len(), 1);
        assert_eq!(live_repo.lives[0].url, "https://iptv.test/cn.m3u");

        // 6. Non-TVBox JSON and HTML anti-bot page both return clear errors
        assert!(parse_subscription_bytes(
            br#"{"code":403,"msg":"denied"}"#,
            Some("application/json"),
            "https://bad.test/api",
            None,
            &ConfigFilterOptions::default(),
        )
        .is_err());
        let html_err = parse_subscription_bytes(
            b"<!DOCTYPE html><html><body>Please use TVBox</body></html>",
            Some("text/html"),
            "https://bad.test/tv",
            None,
            &ConfigFilterOptions::default(),
        )
        .unwrap_err();
        assert!(html_err.to_string().contains("HTML"));
    }

    #[tokio::test]
    async fn fetcher_imports_local_json_file_and_inline_json() {
        let tmp =
            std::env::temp_dir().join(format!("dragonfly_local_cfg_{}.json", std::process::id()));
        std::fs::write(
            &tmp,
            r#"{
                "sites": [
                    { "key": "local_cms", "name": "本地测试站", "type": 1, "api": "https://cms.test/api" }
                ],
                "lives": [
                    { "name": "本地直播", "url": "./live.m3u" }
                ]
            }"#,
        )
        .unwrap();

        let fetcher = ConfigFetcher::new(Duration::from_secs(5)).unwrap();
        let opts = ConfigFilterOptions::default();

        // Direct local path
        let res = fetcher
            .fetch_subscription(tmp.to_str().unwrap(), None, &opts)
            .await
            .expect("fetch local file path");
        let ParsedSubscription::SingleRepo(repo) = res.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.sites.len(), 1);
        assert!(repo.lives[0].url.starts_with("file://"));

        // Inline pasted JSON
        let inline = fetcher
            .fetch_subscription(
                r#"{"sites":[{"key":"pasted","name":"粘贴站","type":1,"api":"https://pasted.test/vod"}]}"#,
                None,
                &opts,
            )
            .await
            .expect("fetch inline JSON");
        let ParsedSubscription::SingleRepo(repo2) = inline.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo2.sites[0].key, "pasted");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn phase_b1_handles_real_world_hash_comments_double_star_regex_gzip_clan_and_hosts() {
        use std::io::Write;

        // 1. JSON with `#` comments, `wd=**`, unescaped `\d+` XBPQ regex, `clan://localhost/`,
        // nested `ext` relative URLs, `hosts`, `lives.ua`, and `searchable: null`!
        let messy_real_json = r#"
        # PG / 潇洒 style hash comment
        {
            "hosts": ["sub.ottiptv.cc=cmcc.vvvv.ee"],
            "spider": "./jar/spider.jar;md5;abcdef",
            "sites": [
                {
                    "key": "xbpq_regex",
                    "name": "测试XBPQ",
                    "type": 3,
                    "api": "csp_XBPQ",
                    "searchable": null,
                    "ext": {
                        "搜索url": "https://site.test/search?wd=**&pg={pg}",
                        "规则": "\d+\.\d+",
                        "子配置": "clan://localhost/lib/rule.json"
                    }
                },
                {
                    "key": "bare_js",
                    "name": "裸路径JS",
                    "type": 3,
                    "api": "js/drpy2.min.js",
                    "ext": "./js/site.js?type=url&params=./lib/cfg.json"
                }
            ],
            "lives": [
                {
                    "name": "虎牙一起看",
                    "type": 0,
                    "url": "clan://localhost/live/huya.m3u",
                    "ua": "okHttp/Mod-1.5.0.0",
                    "header": {"Referer": "https://huya.com/"}
                }
            ]
        }"#;

        let parsed = parse_subscription_bytes(
            messy_real_json.as_bytes(),
            Some("image/jpeg"),
            "https://cdn.example.test/dir/tv.json",
            Some("实测配置"),
            &ConfigFilterOptions::default(),
        )
        .expect("must parse messy JSON with wd=**, # comments, and \\d regex");

        let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.hosts, vec!["sub.ottiptv.cc=cmcc.vvvv.ee"]);
        assert_eq!(
            repo.spider_jar.as_deref(),
            Some("https://cdn.example.test/dir/jar/spider.jar;md5;abcdef")
        );
        assert_eq!(repo.sites.len(), 2);
        assert!(
            repo.sites[0].searchable,
            "searchable: null must default true"
        );
        assert_eq!(
            repo.sites[0].ext.as_ref().unwrap()["子配置"],
            "https://cdn.example.test/dir/lib/rule.json"
        );
        assert_eq!(
            repo.sites[1].api,
            "https://cdn.example.test/dir/js/drpy2.min.js"
        );
        assert_eq!(
            repo.sites[1].ext.as_ref().unwrap().as_str().unwrap(),
            "https://cdn.example.test/dir/js/site.js?type=url&params=https://cdn.example.test/dir/lib/cfg.json"
        );
        assert_eq!(
            repo.lives[0].url,
            "https://cdn.example.test/dir/live/huya.m3u"
        );
        assert_eq!(repo.lives[0].ua.as_deref(), Some("okHttp/Mod-1.5.0.0"));
        assert_eq!(
            repo.lives[0].headers.get("Referer").map(String::as_str),
            Some("https://huya.com/")
        );

        // 2. Raw GZIP payload without Content-Encoding header
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(messy_real_json.as_bytes()).unwrap();
        let gz_bytes = gz.finish().unwrap();
        let gz_parsed = parse_subscription_bytes(
            &gz_bytes,
            Some("application/octet-stream"),
            "https://cdn.example.test/dir/tv.json.gz",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("must decompress raw gzip subscription");
        assert!(matches!(
            gz_parsed.subscription,
            ParsedSubscription::SingleRepo(_)
        ));

        // 3. PNG image carrying raw 2423...2324 AES-CBC hex WITHOUT `**` delimiter
        let cbc = encode_tvbox_cbc_hex(
            r#"{"sites":[{"key":"img_cbc","name":"图隐CBC","type":1,"api":"https://a.test/vod"}]}"#,
            "fan123",
            "1234567890123",
        )
        .unwrap();
        let mut png_cbc = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
        png_cbc.extend_from_slice(cbc.as_bytes());
        let img_parsed = parse_subscription_bytes(
            &png_cbc,
            Some("image/png"),
            "https://cdn.example.test/logo.png",
            None,
            &ConfigFilterOptions::default(),
        )
        .expect("must decode PNG-embedded 2423 CBC without **");
        let ParsedSubscription::SingleRepo(img_repo) = img_parsed.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(img_repo.sites[0].key, "img_cbc");
    }

    #[tokio::test]
    async fn fetcher_rejects_oversized_response_and_handles_uppercase_scheme_and_md5_suffix() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let ok_body =
            br#"{"sites":[{"key":"upper_s","name":"OK","type":1,"api":"https://a.test/vod"}]}"#;
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                if path == "/huge.json" {
                    let header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 20000000\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(header.as_bytes()).await;
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ok_body.len()
                    );
                    stream.write_all(header.as_bytes()).await.unwrap();
                    stream.write_all(ok_body).await.unwrap();
                }
            }
        });

        let fetcher = ConfigFetcher::new(Duration::from_secs(5)).unwrap();
        let opts = ConfigFilterOptions::default();

        // Oversized Content-Length must fail closed with size limit error
        let huge_err = fetcher
            .fetch_subscription(&format!("http://{addr}/huge.json"), None, &opts)
            .await
            .unwrap_err();
        assert!(
            huge_err.to_string().contains("size limit"),
            "unexpected error: {huge_err}"
        );

        // Uppercase scheme + `;md5;<hash>` suffix must not be rejected or misparsed as an AES key
        let parsed = fetcher
            .fetch_subscription(
                &format!("HTTP://{addr}/cfg.json;md5;abcdef0123456789"),
                None,
                &opts,
            )
            .await
            .expect("uppercase HTTP scheme with ;md5; suffix");
        let ParsedSubscription::SingleRepo(repo) = parsed.subscription else {
            panic!("expected SingleRepo");
        };
        assert_eq!(repo.sites[0].key, "upper_s");

        server.await.unwrap();
    }
}
