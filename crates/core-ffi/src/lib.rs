//! Cross-platform FFI & HarmonyOS NAPI core export boundary (`crates/core-ffi`).
//!
//! Exposes both an idiomatic async Rust facade ([`OmniBoxCore`]) and C-ABI JSON
//! functions (`omnibox_init_app`, `omnibox_sync_repo`, `omnibox_get_home`,
//! `omnibox_search_stream`, `omnibox_get_detail`, `omnibox_resolve_play`,
//! `omnibox_save_history`, `omnibox_list_history`, `omnibox_sync_webdav`).

pub mod c_abi;
pub mod service;

pub use c_abi::{
    omnibox_activate_repo, omnibox_clear_history, omnibox_delete_history, omnibox_delete_repo,
    omnibox_export_logs, omnibox_free_string, omnibox_get_category, omnibox_get_category_filtered,
    omnibox_get_detail, omnibox_get_epg_current_next, omnibox_get_history, omnibox_get_home,
    omnibox_get_kv, omnibox_get_state, omnibox_init_app, omnibox_is_favorite,
    omnibox_list_favorites, omnibox_list_history, omnibox_list_site_rules, omnibox_load_live,
    omnibox_probe_live_urls, omnibox_proxy_image, omnibox_proxy_stream, omnibox_rename_repo,
    omnibox_resolve_play, omnibox_save_history, omnibox_search_json, omnibox_search_stream,
    omnibox_set_home_site, omnibox_set_kv, omnibox_set_kv_batch, omnibox_set_remote_jar_bridge,
    omnibox_sync_repo, omnibox_sync_repo_named, omnibox_sync_webdav, omnibox_toggle_favorite,
    omnibox_upsert_site_rule, SearchEventCallback,
};
pub use service::{
    AppStateSnapshot, HomeResponse, InitResult, OmniBoxCore, SearchCollectResponse, SearchSummary,
    SyncRepoResponse,
};

#[cfg(test)]
mod tests {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn fixture(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        std::fs::read_to_string(path).unwrap()
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(std::env::temp_dir().join(format!(
                "omnibox_ffi_test_{tag}_{}_{nanos}",
                std::process::id()
            )))
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn take_c_json(ptr: *mut c_char) -> serde_json::Value {
        assert!(!ptr.is_null());
        let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        unsafe { omnibox_free_string(ptr) };
        serde_json::from_str(&text).expect("valid FFI JSON envelope")
    }

    extern "C" fn collect_search_event(event_json: *const c_char, user_data: *mut c_void) {
        let text = unsafe { CStr::from_ptr(event_json) }
            .to_str()
            .unwrap()
            .to_string();
        let events = unsafe { &*(user_data as *const Mutex<Vec<String>>) };
        events.lock().unwrap().push(text);
    }

    #[test]
    fn c_abi_full_lifecycle_init_sync_home_search_detail_play_history() {
        let home_json = fixture("cms_v10_home.json");
        let detail_json = fixture("cms_v10_detail.json");

        // Spin up a local mock HTTP server on a background thread
        let rt = tokio::runtime::Runtime::new().unwrap();
        let addr = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let config_json = format!(
                r#"{{
                  "sites": [
                    {{ "key": "cms_hd", "name": "极速蓝光", "type": 1, "api": "http://{addr}/cms", "searchable": 1 }}
                  ]
                }}"#
            );
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let config_json = config_json.clone();
                    let home_json = home_json.clone();
                    let detail_json = detail_json.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let body = if path == "/config.json" {
                            config_json
                        } else if path.contains("ids=") || path.contains("wd=") {
                            detail_json
                        } else {
                            home_json
                        };
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(body.as_bytes()).await;
                    });
                }
            });
            addr
        });

        let temp = TempDir::new("cabi");

        // 1. init_app
        let c_dir = CString::new(temp.0.to_str().unwrap()).unwrap();
        let init_res = take_c_json(unsafe { omnibox_init_app(c_dir.as_ptr()) });
        assert_eq!(init_res["ok"], true);

        // 2. sync_repo
        let c_url = CString::new(format!("http://{addr}/config.json")).unwrap();
        let sync_res = take_c_json(unsafe { omnibox_sync_repo(c_url.as_ptr()) });
        assert_eq!(sync_res["ok"], true);
        assert_eq!(sync_res["data"]["kind"], "single_repo");

        // 3. get_home
        let c_site = CString::new("cms_hd").unwrap();
        let home_res = take_c_json(unsafe { omnibox_get_home(c_site.as_ptr()) });
        assert_eq!(home_res["ok"], true);
        assert_eq!(home_res["data"]["items"].as_array().unwrap().len(), 2);

        // 4. search_stream with C callback
        let collected = Mutex::new(Vec::<String>::new());
        let c_kw = CString::new("三体").unwrap();
        let search_res = take_c_json(unsafe {
            omnibox_search_stream(
                c_kw.as_ptr(),
                1,
                Some(collect_search_event),
                (&collected as *const Mutex<Vec<String>>) as *mut c_void,
            )
        });
        assert_eq!(search_res["ok"], true);
        assert_eq!(search_res["data"]["succeeded_sites"], 1);
        assert!(collected.lock().unwrap().len() >= 2);

        // 5. get_detail & resolve_play
        let c_vid = CString::new("1002").unwrap();
        let detail_res =
            take_c_json(unsafe { omnibox_get_detail(c_site.as_ptr(), c_vid.as_ptr()) });
        assert_eq!(detail_res["ok"], true);
        assert_eq!(detail_res["data"]["summary"]["title"], "三体");

        let c_flag = CString::new("蓝光直连").unwrap();
        let c_ep_url = CString::new("https://cdn.example.com/santi/01.m3u8").unwrap();
        let play_res = take_c_json(unsafe {
            omnibox_resolve_play(c_site.as_ptr(), c_flag.as_ptr(), c_ep_url.as_ptr())
        });
        assert_eq!(play_res["ok"], true);
        assert_eq!(
            play_res["data"]["url"],
            "https://cdn.example.com/santi/01.m3u8"
        );

        // 6. save_history & list_history
        let hist_json = serde_json::json!({
            "id": "cms_hd::1002",
            "site_key": "cms_hd",
            "vod_id": "1002",
            "title": "三体",
            "poster": null,
            "play_flag": "蓝光直连",
            "episode_index": 0,
            "episode_name": "第01集",
            "position_ms": 180000,
            "duration_ms": 2700000,
            "intro_skip_ms": 0,
            "outro_skip_ms": 0,
            "updated_at": 1700000000
        })
        .to_string();
        let c_hist = CString::new(hist_json).unwrap();
        let save_res = take_c_json(unsafe { omnibox_save_history(c_hist.as_ptr()) });
        assert_eq!(save_res["ok"], true);

        let list_res = take_c_json(omnibox_list_history(10, 0));
        assert_eq!(list_res["ok"], true);
        assert_eq!(list_res["data"][0]["position_ms"], 180000);

        let one_hist = take_c_json(unsafe { omnibox_get_history(c_site.as_ptr(), c_vid.as_ptr()) });
        assert_eq!(one_hist["ok"], true);
        assert_eq!(one_hist["data"]["position_ms"], 180000);

        // 6b. get_state, search_json, toggle_favorite, is_favorite & list_favorites
        let state_res = take_c_json(omnibox_get_state());
        assert_eq!(state_res["ok"], true);
        assert_eq!(
            state_res["data"]["active_repo"]["sites"][0]["key"],
            "cms_hd"
        );

        let search_json_res = take_c_json(unsafe { omnibox_search_json(c_kw.as_ptr(), 1) });
        assert_eq!(search_json_res["ok"], true);
        assert!(!search_json_res["data"]["items"]
            .as_array()
            .unwrap()
            .is_empty());

        let fav_json = serde_json::json!({
            "id": "cms_hd::1002",
            "site_key": "cms_hd",
            "vod_id": "1002",
            "title": "三体",
            "poster": null,
            "created_at": 1700000000
        })
        .to_string();
        let c_fav = CString::new(fav_json).unwrap();
        let fav_on = take_c_json(unsafe { omnibox_toggle_favorite(c_fav.as_ptr()) });
        assert_eq!(fav_on["ok"], true);
        assert_eq!(fav_on["data"], true);
        let is_fav = take_c_json(unsafe { omnibox_is_favorite(c_site.as_ptr(), c_vid.as_ptr()) });
        assert_eq!(is_fav["ok"], true);
        assert_eq!(is_fav["data"], true);
        let favs = take_c_json(omnibox_list_favorites(10, 0));
        assert_eq!(favs["ok"], true);
        assert_eq!(favs["data"].as_array().unwrap().len(), 1);
        let fav_off = take_c_json(unsafe { omnibox_toggle_favorite(c_fav.as_ptr()) });
        assert_eq!(fav_off["data"], false);

        // Site rules, remote JAR bridge & diagnostics logs via C-ABI
        let c_rule =
            CString::new(r#"{"site_key":"cms_hd","is_hidden":false,"custom_weight":99}"#).unwrap();
        let rule_res = take_c_json(unsafe { omnibox_upsert_site_rule(c_rule.as_ptr()) });
        assert_eq!(rule_res["ok"], true);
        let rules_list = take_c_json(omnibox_list_site_rules());
        assert_eq!(rules_list["ok"], true);
        assert_eq!(rules_list["data"][0]["custom_weight"], 99);

        let c_bridge = CString::new("http://192.168.1.99:9978").unwrap();
        let c_pin = CString::new("123456").unwrap();
        let bridge_on = take_c_json(unsafe {
            omnibox_set_remote_jar_bridge(c_bridge.as_ptr(), c_pin.as_ptr())
        });
        assert_eq!(bridge_on["ok"], true);
        let bridge_off = take_c_json(unsafe {
            omnibox_set_remote_jar_bridge(std::ptr::null(), std::ptr::null())
        });
        assert_eq!(bridge_off["ok"], true);

        let logs_res = take_c_json(omnibox_export_logs(20));
        assert_eq!(logs_res["ok"], true);
        assert!(!logs_res["data"].as_array().unwrap().is_empty());

        // 6c. Custom-name sync, rename, and delete repo via C-ABI
        let c_custom = CString::new("自建影视主仓").unwrap();
        let named_sync =
            take_c_json(unsafe { omnibox_sync_repo_named(c_url.as_ptr(), c_custom.as_ptr()) });
        assert_eq!(named_sync["ok"], true);
        assert_eq!(named_sync["data"]["repo"]["name"], "自建影视主仓");
        let repo_id = named_sync["data"]["repo"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let c_repo_id = CString::new(repo_id).unwrap();
        let c_renamed = CString::new("客厅蜂蜜专仓").unwrap();
        let rename_res =
            take_c_json(unsafe { omnibox_rename_repo(c_repo_id.as_ptr(), c_renamed.as_ptr()) });
        assert_eq!(rename_res["ok"], true);
        assert_eq!(rename_res["data"], true);
        let state_after_rename = take_c_json(omnibox_get_state());
        assert_eq!(
            state_after_rename["data"]["active_repo"]["name"],
            "客厅蜂蜜专仓"
        );
        let del_res = take_c_json(unsafe { omnibox_delete_repo(c_repo_id.as_ptr()) });
        assert_eq!(del_res["ok"], true);
        assert!(del_res["data"]["active_repo"].is_null());
        assert_eq!(del_res["data"]["repos"].as_array().unwrap().len(), 0);

        // 7. Null pointer safety check at FFI boundary (must never crash)
        let null_err = take_c_json(unsafe { omnibox_get_home(std::ptr::null()) });
        assert_eq!(null_err["ok"], false);
    }
}
