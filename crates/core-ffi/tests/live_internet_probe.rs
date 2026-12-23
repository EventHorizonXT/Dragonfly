//! Real-world live internet verification suite ("真源地狱验收套件").
//!
//! Marked `#[ignore]` so offline `cargo test --workspace` stays hermetic and deterministic.
//! Execute live against real TVBox subscriptions, CMS/Bili/Douban/DrPy2 spiders,
//! real `.xml.gz` EPG feeds, and real `LocalMediaProxy` `AVPlayer` `Range: bytes=0-1` probing:
//!
//! ```bash
//! cargo test -p core-ffi --test live_internet_probe -- --ignored --nocapture
//! ```

use std::collections::HashMap;
use std::time::Duration;

use chrono::Local;
use core_config::{ConfigFetcher, ConfigFilterOptions, ParsedSubscription};
use core_live::{fetch_playlist_with_headers, fetch_xmltv_epg, is_per_channel_epg_url, EpgCache};
use core_model::{SiteConfig, SiteType};
use core_player::LocalMediaProxy;
use core_spider::{
    create_spider_with_storage, is_android_only_jar_site, is_searchable_for_aggregate,
    is_site_runnable,
};

#[tokio::test]
#[ignore = "Hits live internet TVBox/IPTV/EPG endpoints; run explicitly with --ignored --nocapture"]
async fn live_probe_fantaiying_real_subscription_spiders_and_iptv() {
    let fetcher = ConfigFetcher::new(Duration::from_secs(15)).expect("ConfigFetcher init");
    let url = "http://www.xn--sss604efuw.cc/tv";
    println!("\n=== [LIVE PROBE 1] Fetching real 饭太硬 subscription: {url} ===");

    let parsed = fetcher
        .fetch_subscription(url, Some("饭太硬"), &ConfigFilterOptions::default())
        .await
        .expect("Failed to fetch/decode real 饭太硬 subscription");

    let repo = match parsed.subscription {
        ParsedSubscription::SingleRepo(r) => r,
        ParsedSubscription::MultiRepo { repos, .. } => {
            panic!(
                "Expected SingleRepo from 饭太硬, got MultiRepo({} repos)",
                repos.len()
            );
        }
    };

    core_model::hosts::set_host_overrides(&repo.hosts);

    let total_sites = repo.sites.len();
    let runnable_sites: Vec<&SiteConfig> =
        repo.sites.iter().filter(|s| is_site_runnable(s)).collect();
    let searchable_sites: Vec<&SiteConfig> = repo
        .sites
        .iter()
        .filter(|s| is_searchable_for_aggregate(s))
        .collect();
    let android_jar_sites: Vec<&SiteConfig> = repo
        .sites
        .iter()
        .filter(|s| is_android_only_jar_site(s))
        .collect();

    println!(
        "[FTY] name={} | total_sites={} | native_runnable={} | native_searchable={} | android_jar_only={} | lives={} | parses={} | hosts={}",
        repo.name,
        total_sites,
        runnable_sites.len(),
        searchable_sites.len(),
        android_jar_sites.len(),
        repo.lives.len(),
        repo.parses.len(),
        repo.hosts.len(),
    );
    for s in &runnable_sites {
        println!(
            "  [RUNNABLE] key={} | name={} | api={} | searchable={} | agg_search={}",
            s.key,
            s.name,
            s.api,
            s.searchable,
            is_searchable_for_aggregate(s)
        );
    }

    assert!(total_sites >= 20, "Expected >=20 sites in 饭太硬");
    assert!(
        !runnable_sites.is_empty(),
        "Expected native runnable sites (Douban/Bili/DrPy2) in 饭太硬"
    );

    // 1. Verify Douban is NOT included in aggregate search slots
    for s in &repo.sites {
        if s.api.to_ascii_lowercase().contains("douban") {
            assert!(
                !is_searchable_for_aggregate(s),
                "Douban site {} must never consume aggregate search slots",
                s.key
            );
        }
    }

    // 2. Test a real Bili site from 饭太硬 natively (home + search + detail)
    if let Some(bili_site) = runnable_sites
        .iter()
        .find(|s| s.api.to_ascii_lowercase().contains("bili"))
    {
        println!(
            "\n--- [FTY Bili] Testing native BiliSpider on {} ({}) ---",
            bili_site.name, bili_site.key
        );
        let engine =
            create_spider_with_storage((*bili_site).clone(), Duration::from_secs(12), None)
                .expect("create BiliSpider");
        let (cats, items) = engine.home().await.expect("BiliSpider home()");
        println!(
            "[FTY Bili] home -> {} categories, {} items (first: {:?})",
            cats.len(),
            items.len(),
            items.first().map(|v| &v.title)
        );
        assert!(!cats.is_empty(), "BiliSpider should return categories");
        let search_hits = engine.search("流浪地球2", 1).await.unwrap_or_else(|e| {
            println!("[FTY Bili] search warning: {e}");
            Vec::new()
        });
        println!(
            "[FTY Bili] search('流浪地球2') -> {} hits (first: {:?})",
            search_hits.len(),
            search_hits.first().map(|v| (&v.title, &v.vod_id))
        );
        if let Some(first) = search_hits.first().or_else(|| items.first()) {
            match engine.detail(&first.vod_id).await {
                Ok(det) => {
                    println!(
                        "[FTY Bili] detail({}) -> '{}' | {} play_sources",
                        first.vod_id,
                        det.summary.title,
                        det.play_sources.len()
                    );
                }
                Err(e) => println!("[FTY Bili] detail warning: {e}"),
            }
        }
    }

    // 3. Test real DrPy2 JS site from 饭太硬 (e.g. 虎牙 / 斗鱼 / 兔小贝)
    let mut js_ok = 0usize;
    for js_site in runnable_sites
        .iter()
        .filter(|s| s.api.starts_with("http") && s.api.contains(".js"))
        .take(3)
    {
        println!(
            "\n--- [FTY JS/DrPy2] Testing {} ({}) api={} ---",
            js_site.name, js_site.key, js_site.api
        );
        match create_spider_with_storage((*js_site).clone(), Duration::from_secs(12), None) {
            Ok(engine) => match engine.home().await {
                Ok((cats, items)) => {
                    println!(
                        "[FTY JS/DrPy2] {} home -> {} categories, {} items",
                        js_site.name,
                        cats.len(),
                        items.len()
                    );
                    if !cats.is_empty() || !items.is_empty() {
                        js_ok += 1;
                    }
                }
                Err(e) => println!("[FTY JS/DrPy2] {} home err: {e}", js_site.name),
            },
            Err(e) => println!("[FTY JS/DrPy2] {} init err: {e}", js_site.name),
        }
    }
    println!("[FTY JS/DrPy2] succeeded sites: {js_ok}");

    // 4. Test real IPTV live sources + embedded EPG URLs from 饭太硬
    let mut live_ok = false;
    let mut discovered_epg_urls: Vec<String> = Vec::new();
    for live in repo.lives.iter().take(5) {
        println!(
            "\n--- [FTY Live] Testing {} url={} ua={:?} epg={:?} ---",
            live.name, live.url, live.ua, live.epg
        );
        if let Some(ref e) = live.epg {
            for u in e.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                discovered_epg_urls.push(u.to_string());
            }
        }
        match fetch_playlist_with_headers(
            &live.url,
            live.ua.as_deref(),
            &live.headers,
            Duration::from_secs(12),
        )
        .await
        {
            Ok(pl) if !pl.groups.is_empty() => {
                let ch_count: usize = pl.groups.iter().map(|g| g.channels.len()).sum();
                println!(
                    "[FTY Live] OK: {} groups, {} channels, {} epg_urls",
                    pl.groups.len(),
                    ch_count,
                    pl.epg_urls.len()
                );
                discovered_epg_urls.extend(pl.epg_urls);
                live_ok = true;
                break;
            }
            Ok(_) => println!("[FTY Live] empty groups for {}", live.name),
            Err(e) => println!("[FTY Live] err for {}: {e}", live.name),
        }
    }
    println!(
        "[FTY Live] live_ok={live_ok} | discovered_epg_urls={:?}",
        discovered_epg_urls
    );

    // 5. Test real `.xml.gz` EPG decompression & multi-day bucketing!
    let mut epg_candidates = discovered_epg_urls;
    epg_candidates.extend([
        "https://epg.112114.xyz/pp.xml.gz".to_string(),
        "https://epg.51zmt.top:8001/e.xml.gz".to_string(),
        "https://epg.v1.mk/fy.xml.gz".to_string(),
        "https://epg.pw/xmltv/epg_CN.xml.gz".to_string(),
    ]);
    let mut epg_loaded = false;
    let cache = EpgCache::new();
    let tz_offset = Local::now().offset().local_minus_utc();
    let today = Local::now().format("%Y-%m-%d").to_string();
    for epg_u in epg_candidates
        .into_iter()
        .filter(|u| !is_per_channel_epg_url(u))
    {
        println!("\n--- [LIVE EPG] Fetching {epg_u} ---");
        match fetch_xmltv_epg(&epg_u, Duration::from_secs(15)).await {
            Ok(xmltv) if !xmltv.programs.is_empty() => {
                println!(
                    "[LIVE EPG] OK! aliases={} | programs={}",
                    xmltv.aliases.len(),
                    xmltv.programs.len()
                );
                let sample_date = xmltv
                    .programs
                    .first()
                    .and_then(|p| {
                        chrono::FixedOffset::east_opt(tz_offset)
                            .and_then(|off| {
                                chrono::TimeZone::timestamp_opt(&off, p.start_ts, 0).single()
                            })
                            .map(|dt| dt.format("%Y-%m-%d").to_string())
                    })
                    .unwrap_or_else(|| today.clone());
                cache.insert_xmltv_by_program_date(xmltv, tz_offset);
                let cctv2 = cache.get_programs(&sample_date, "CCTV-2 财经 [HD]");
                let cctv5p = cache.get_programs(&sample_date, "CCTV-5+ 体育赛事 [4K]");
                println!(
                    "[LIVE EPG] Date ({sample_date}) CCTV-2 programmes: {} (sample: {:?}) | CCTV-5+ programmes: {} (sample: {:?})",
                    cctv2.len(),
                    cctv2.first().map(|p| &p.title),
                    cctv5p.len(),
                    cctv5p.first().map(|p| &p.title),
                );
                assert!(
                    !cctv2.is_empty() || !cctv5p.is_empty(),
                    "Expected real CCTV programmes matched via normalized key on date {sample_date}"
                );
                epg_loaded = true;
                break;
            }
            Ok(_) => println!("[LIVE EPG] empty XMLTV from {epg_u}"),
            Err(e) => println!("[LIVE EPG] failed {epg_u}: {e}"),
        }
    }
    assert!(
        epg_loaded,
        "At least one real internet .xml.gz EPG feed must decompress and parse cleanly"
    );
}

#[tokio::test]
#[ignore = "Hits live internet CMS VOD & HLS stream through LocalMediaProxy; run explicitly with --ignored --nocapture"]
async fn live_probe_real_cms_search_detail_play_and_avplayer_range_0_1_proxy() {
    println!("\n=== [LIVE PROBE 2] Real CMS VOD search('流浪地球') -> detail -> play -> LocalMediaProxy AVPlayer Range 0-1 ===");

    let public_cms_apis = [
        (
            "rycj",
            "如意资源",
            "https://cj.rycjapi.com/api.php/provide/vod/",
        ),
        (
            "lzi",
            "量子资源",
            "https://cj.lziapi.com/api.php/provide/vod/",
        ),
        (
            "ffzy",
            "非凡资源",
            "https://cj.ffzyapi.com/api.php/provide/vod/",
        ),
        (
            "bfzy",
            "暴风资源",
            "https://bfzyapi.com/api.php/provide/vod/",
        ),
        ("hwba", "华为吧", "https://cjhwba.com/api.php/provide/vod/"),
    ];

    let mut verified_stream: Option<(String, HashMap<String, String>)> = None;

    for (key, name, api) in public_cms_apis {
        let site = SiteConfig {
            key: key.to_string(),
            name: name.to_string(),
            site_type: SiteType::Json,
            api: api.to_string(),
            searchable: true,
            quick_search: true,
            filterable: true,
            changeable: true,
            player_type: None,
            ext: None,
            jar: None,
            play_url: None,
            weight: 0,
            categories: Vec::new(),
            hide: false,
            timeout_secs: None,
            headers: HashMap::new(),
        };
        let engine = create_spider_with_storage(site, Duration::from_secs(12), None)
            .expect("create CMS spider");
        match engine.search("流浪地球", 1).await {
            Ok(hits) if !hits.is_empty() => {
                println!(
                    "[CMS {name}] search('流浪地球') -> {} hits (first: '{}' id={})",
                    hits.len(),
                    hits[0].title,
                    hits[0].vod_id
                );
                match engine.detail(&hits[0].vod_id).await {
                    Ok(detail) if !detail.play_sources.is_empty() => {
                        let m3u8_src = detail
                            .play_sources
                            .iter()
                            .find(|s| s.episodes.first().is_some_and(|e| e.url.contains(".m3u8")))
                            .or_else(|| detail.play_sources.first())
                            .unwrap();
                        let ep = &m3u8_src.episodes[0];
                        let stream = engine
                            .resolve_play_url(&m3u8_src.flag, &ep.url)
                            .await
                            .expect("resolve_play_url");
                        println!(
                            "[CMS {name}] resolved flag='{}' ep='{}' -> url={}",
                            m3u8_src.flag, ep.name, stream.url
                        );
                        if stream.url.starts_with("http") && stream.url.contains(".m3u8") {
                            verified_stream = Some((stream.url, stream.headers));
                            break;
                        }
                    }
                    Ok(_) => println!("[CMS {name}] detail had empty play_sources"),
                    Err(e) => println!("[CMS {name}] detail err: {e}"),
                }
            }
            Ok(_) => println!("[CMS {name}] search returned 0 hits"),
            Err(e) => println!("[CMS {name}] search err: {e}"),
        }
    }

    let (real_m3u8_url, real_headers) =
        verified_stream.expect("At least one public CMS API must return a real playable HLS .m3u8");

    // Now test the EXACT Apple AVPlayer `Range: bytes=0-1` probe on LocalMediaProxy!
    let proxy = LocalMediaProxy::start()
        .await
        .expect("start LocalMediaProxy");
    let proxy_url = proxy.register_stream(&real_m3u8_url, real_headers, false);
    println!("[PROXY] Registered real stream at: {proxy_url}");

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();

    // 1. Exact AVPlayer probe: Range: bytes=0-1
    let resp = client
        .get(&proxy_url)
        .header("Range", "bytes=0-1")
        .send()
        .await
        .expect("LocalMediaProxy GET failed");
    let status = resp.status();
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let cors = resp
        .headers()
        .get("access-control-allow-origin")
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let body = resp.text().await.expect("read rewritten M3U8");
    println!(
        "[PROXY] AVPlayer Range:0-1 probe -> HTTP {} | Content-Type='{}' | CORS={:?} | bytes={}",
        status,
        ct,
        cors,
        body.len()
    );
    assert_eq!(
        status,
        reqwest::StatusCode::OK,
        "HLS probe must return 200 OK, never 2-byte 206"
    );
    assert!(
        ct.to_ascii_lowercase().contains("mpegurl"),
        "Expected mpegurl content-type, got '{ct}'"
    );
    assert!(
        body.trim_start().starts_with("#EXTM3U"),
        "Rewritten manifest must start with #EXTM3U"
    );
    assert!(
        cors.is_none(),
        "Proxy must never emit wildcard CORS headers"
    );

    // 2. Follow first rewritten child playlist or media segment!
    let first_child = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .expect("M3U8 must contain at least one child URI");
    println!("[PROXY] Following first rewritten URI: {first_child}");
    let seg_resp = client
        .get(first_child)
        .send()
        .await
        .expect("fetch first rewritten URI");
    let seg_status = seg_resp.status();
    let seg_bytes = seg_resp.bytes().await.expect("read child bytes");
    println!(
        "[PROXY] First child URI -> HTTP {} | {} bytes",
        seg_status,
        seg_bytes.len()
    );
    assert!(seg_status.is_success(), "First rewritten URI must succeed");
    assert!(
        !seg_bytes.is_empty(),
        "First rewritten URI must return bytes"
    );

    // 3. Security verification: unregistered SSRF (raw -> 400, Base64URL with forged key -> 403)
    let ssrf_no_key = format!(
        "http://127.0.0.1:{}/img?u=http://169.254.169.254/latest/meta-data/",
        proxy.port()
    );
    let ssrf_resp = client.get(&ssrf_no_key).send().await.expect("ssrf check");
    println!(
        "[PROXY SECURITY] Unregistered /img (raw url) status: {}",
        ssrf_resp.status()
    );
    assert!(
        ssrf_resp.status() == reqwest::StatusCode::BAD_REQUEST
            || ssrf_resp.status() == reqwest::StatusCode::FORBIDDEN
    );

    // Valid Base64URL encoding of "http://169.254.169.254/latest/meta-data/" with no/forged token -> 403 Forbidden
    let ssrf_b64 = "aHR0cDovLzE2OS4yNTQuMTY5LjI1NC9sYXRlc3QvbWV0YS1kYXRhLw";
    let ssrf_forged = format!(
        "http://127.0.0.1:{}/img?u={ssrf_b64}&sig=deadbeef",
        proxy.port()
    );
    let ssrf_bad_resp = client
        .get(&ssrf_forged)
        .send()
        .await
        .expect("forged key check");
    println!(
        "[PROXY SECURITY] Unregistered /img (base64url SSRF) status: {}",
        ssrf_bad_resp.status()
    );
    assert_eq!(ssrf_bad_resp.status(), reqwest::StatusCode::FORBIDDEN);

    let secret_resp = client
        .get(format!("http://127.0.0.1:{}/file/quark.txt", proxy.port()))
        .send()
        .await
        .expect("/file/quark.txt check");
    assert!(secret_resp
        .headers()
        .get("access-control-allow-origin")
        .is_none());
    println!("[PROXY SECURITY] /file/quark.txt CORS header absent -> PASS");
}

#[tokio::test]
#[ignore = "Hits live internet multi-repo subscriptions (肥猫/欧歌/潇洒/王二小); run explicitly with --ignored --nocapture"]
async fn live_probe_other_mainstream_subscriptions() {
    let fetcher = ConfigFetcher::new(Duration::from_secs(12)).expect("ConfigFetcher init");
    let urls = [
        ("肥猫", "http://肥猫.com"),
        ("欧歌多仓", "http://tv.nxog.top/m/"),
        ("王二小", "http://tvbox.王二小放牛娃.top"),
        ("潇洒", "https://9877.kstore.space/AnotherD/api.json"),
    ];
    let mut parsed_ok = 0usize;
    for (name, url) in urls {
        println!("\n=== [LIVE PROBE 3] Testing {name}: {url} ===");
        match fetcher
            .fetch_subscription(url, Some(name), &ConfigFilterOptions::default())
            .await
        {
            Ok(res) => match res.subscription {
                ParsedSubscription::SingleRepo(r) => {
                    let runnable = r.sites.iter().filter(|s| is_site_runnable(s)).count();
                    let jar_only = r
                        .sites
                        .iter()
                        .filter(|s| is_android_only_jar_site(s))
                        .count();
                    println!(
                        "[SUB {name}] OK SingleRepo: {} sites ({} native runnable, {} android-jar-only), {} lives, {} hosts",
                        r.sites.len(),
                        runnable,
                        jar_only,
                        r.lives.len(),
                        r.hosts.len()
                    );
                    parsed_ok += 1;
                }
                ParsedSubscription::MultiRepo { repos, .. } => {
                    println!("[SUB {name}] OK MultiRepo: {} sub-repos", repos.len());
                    if let Some(first) = repos.first() {
                        match fetcher
                            .fetch_subscription(
                                &first.url,
                                Some(&first.name),
                                &ConfigFilterOptions::default(),
                            )
                            .await
                        {
                            Ok(sub) => {
                                println!(
                                    "[SUB {name} -> {}] sub-repo decoded OK ({} bytes JSON)",
                                    first.name,
                                    sub.decoded_json.len()
                                );
                            }
                            Err(e) => println!("[SUB {name} -> {}] sub-repo err: {e}", first.name),
                        }
                    }
                    parsed_ok += 1;
                }
            },
            Err(e) => println!("[SUB {name}] unavailable/err: {e}"),
        }
    }
    println!(
        "\n[LIVE PROBE 3 SUMMARY] {parsed_ok}/{} mainstream subscriptions decoded cleanly",
        urls.len()
    );
    assert!(
        parsed_ok >= 1,
        "At least one mainstream subscription must decode live"
    );
}
