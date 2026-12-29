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
    omnibox_update_cancel_download, omnibox_update_check, omnibox_update_get_prefs,
    omnibox_update_poll_download, omnibox_update_set_prefs, omnibox_update_start_download,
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

        // 6d. Update prefs & C-ABI update boundary checks
        let kv_batch = CString::new(r#"{"test_batch_k1":"v1","test_batch_k2":"v2"}"#).unwrap();
        let batch_res = take_c_json(unsafe { omnibox_set_kv_batch(kv_batch.as_ptr()) });
        assert_eq!(batch_res["ok"], true);

        let default_prefs = take_c_json(omnibox_update_get_prefs());
        assert_eq!(default_prefs["ok"], true);
        assert_eq!(default_prefs["data"]["download_route"], "gh_proxy_com");
        assert_eq!(default_prefs["data"]["auto_check"], true);

        let new_prefs = CString::new(
            r#"{"download_route":"gh_proxy_net","auto_check":false,"skipped_version":"v26.12.25_fix1"}"#,
        )
        .unwrap();
        let saved_prefs = take_c_json(unsafe { omnibox_update_set_prefs(new_prefs.as_ptr()) });
        assert_eq!(saved_prefs["ok"], true);
        assert_eq!(saved_prefs["data"]["download_route"], "gh_proxy_net");
        assert_eq!(saved_prefs["data"]["auto_check"], false);
        assert_eq!(saved_prefs["data"]["skipped_version"], "v26.12.25_fix1");

        let reloaded_prefs = take_c_json(omnibox_update_get_prefs());
        assert_eq!(reloaded_prefs["data"]["download_route"], "gh_proxy_net");

        let poll_missing = take_c_json(omnibox_update_poll_download(99_999));
        assert_eq!(poll_missing["ok"], false);
        let cancel_missing = take_c_json(omnibox_update_cancel_download(99_999));
        assert_eq!(cancel_missing["ok"], false);

        // 7. Null pointer safety check at FFI boundary (must never crash)
        let null_err = take_c_json(unsafe { omnibox_get_home(std::ptr::null()) });
        assert_eq!(null_err["ok"], false);
        let null_update_err = take_c_json(unsafe {
            omnibox_update_check(std::ptr::null(), 0, std::ptr::null(), std::ptr::null())
        });
        assert_eq!(null_update_err["ok"], false);
    }

    #[tokio::test]
    async fn omnibox_core_update_facade_full_flow() {
        use core_model::{
            UpdateDownloadRoute, UpdateDownloadState, UpdatePlatform, UpdatePreferences,
        };
        use core_update::UpdateServiceConfig;

        let mut payload = vec![0x42u8; 2048];
        payload[0..4].copy_from_slice(b"PK\x03\x04");

        // Spin up a local mock GitHub server that serves release API and binary APK.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_srv = payload.clone();
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let payload_req = payload_srv.clone();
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
                    if path.contains("/repos/EventHorizonXT/Dragonfly/releases/latest") {
                        let api_json = serde_json::json!({
                            "tag_name": "v26.12.26",
                            "body": "FFI 更新测试",
                            "published_at": "2026-12-26T08:00:00Z",
                            "assets": [
                                {
                                    "name": "Dragonfly-Mobile-26.12.26-android.apk",
                                    "size": payload_req.len()
                                },
                                {
                                    "name": "SHA256SUMS.txt",
                                    "size": 128
                                }
                            ]
                        })
                        .to_string();
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            api_json.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(api_json.as_bytes()).await;
                    } else if path.ends_with("/SHA256SUMS.txt") {
                        let sums = "825f2455ff771e24c5667f80b0af8cc79b645cda170d6725fb3169141b7bc652  Dragonfly-Mobile-26.12.26-android.apk\n";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            sums.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(sums.as_bytes()).await;
                    } else if path.ends_with("/Dragonfly-Mobile-26.12.26-android.apk") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            payload_req.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&payload_req).await;
                    } else {
                        let hdr =
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(hdr.as_bytes()).await;
                    }
                });
            }
        });

        let temp = TempDir::new("ffi_update");
        let base = format!("http://{addr}");
        let cfg = UpdateServiceConfig {
            github_web_base: base.clone(),
            github_api_base: base,
            require_https: false,
            no_proxy: true,
            ..UpdateServiceConfig::default()
        };

        let (core, _) = OmniBoxCore::init_app_with_update_config(&temp.0, cfg)
            .await
            .unwrap();

        // Default prefs
        let prefs = core.get_update_preferences().await.unwrap();
        assert_eq!(prefs.download_route, UpdateDownloadRoute::GhProxyCom);
        assert!(prefs.auto_check);

        // Switch saved route to github_direct
        let saved = core
            .set_update_preferences(UpdatePreferences {
                download_route: UpdateDownloadRoute::GithubDirect,
                auto_check: true,
                skipped_version: None,
                last_checked_at: None,
            })
            .await
            .unwrap();
        assert_eq!(saved.download_route, UpdateDownloadRoute::GithubDirect);

        // Check update (uses saved route github_direct)
        let check = core
            .check_update(
                "26.12.25",
                Some(2612252),
                UpdatePlatform::AndroidMobile,
                None,
            )
            .await
            .unwrap();
        assert!(check.has_update);
        assert_eq!(check.latest_tag, "v26.12.26");
        assert_eq!(check.resolved_route, UpdateDownloadRoute::GithubDirect);
        let asset = check.asset.unwrap();

        // H04: check_update is side-effect-free until the owning UI accepts the check & commits cooldown!
        assert!(core
            .get_update_preferences()
            .await
            .unwrap()
            .last_checked_at
            .is_none());
        let accepted = core
            .set_update_preferences(UpdatePreferences {
                download_route: UpdateDownloadRoute::GithubDirect,
                auto_check: true,
                skipped_version: None,
                last_checked_at: Some(check.checked_at),
            })
            .await
            .unwrap();
        let recorded_ts = accepted.last_checked_at.expect("recorded last_checked_at");

        // Concurrent set_update_preferences with last_checked_at=None must serialize cleanly and
        // preserve the recorded last_checked_at cooldown timestamp!
        let core = std::sync::Arc::new(core);
        let c1 = std::sync::Arc::clone(&core);
        let c2 = std::sync::Arc::clone(&core);
        let (r1, r2) = tokio::join!(
            c1.set_update_preferences(UpdatePreferences {
                download_route: UpdateDownloadRoute::GhProxyNet,
                auto_check: false,
                skipped_version: None,
                last_checked_at: None,
            }),
            c2.set_update_preferences(UpdatePreferences {
                download_route: UpdateDownloadRoute::GithubDirect,
                auto_check: true,
                skipped_version: Some("v26.12.26".into()),
                last_checked_at: None,
            })
        );
        assert_eq!(r1.unwrap().last_checked_at, Some(recorded_ts));
        assert_eq!(r2.unwrap().last_checked_at, Some(recorded_ts));
        let merged = core.get_update_preferences().await.unwrap();
        assert_eq!(merged.last_checked_at, Some(recorded_ts));

        // Restore github_direct for the download step below
        core.set_update_preferences(UpdatePreferences {
            download_route: UpdateDownloadRoute::GithubDirect,
            auto_check: true,
            skipped_version: None,
            last_checked_at: None,
        })
        .await
        .unwrap();

        // Start & poll download
        let dl_dir = temp.0.join("downloads");
        let init_prog = core
            .start_update_download(asset, &dl_dir, None)
            .await
            .unwrap();
        assert!(init_prog.task_id >= 1);

        let final_prog = loop {
            let snap = core.poll_update_download(init_prog.task_id).await.unwrap();
            if snap.state == UpdateDownloadState::Completed {
                break snap;
            }
            assert_ne!(snap.state, UpdateDownloadState::Failed);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(final_prog.active_route, UpdateDownloadRoute::GithubDirect);
        assert_eq!(
            std::fs::read(final_prog.saved_path.unwrap()).unwrap(),
            payload
        );
        assert_eq!(
            final_prog.verified_sha256.as_deref(),
            Some("825f2455ff771e24c5667f80b0af8cc79b645cda170d6725fb3169141b7bc652")
        );
        assert_eq!(final_prog.computed_sha256, final_prog.verified_sha256);

        // Cancelling an already-completed task preserves Completed state cleanly
        let after_cancel = core
            .cancel_update_download(init_prog.task_id)
            .await
            .unwrap();
        assert_eq!(after_cancel.state, UpdateDownloadState::Completed);

        server_task.abort();
    }

    #[tokio::test]
    async fn h04_superseded_old_route_check_does_not_overwrite_cooldown() {
        use core_model::{UpdateDownloadRoute, UpdatePlatform, UpdatePreferences};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let temp = TempDir::new("ffi_h04_cooldown");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let release_gate = std::sync::Arc::new(tokio::sync::Notify::new());
        let gate_srv = std::sync::Arc::clone(&release_gate);
        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let entered_srv = std::sync::Arc::clone(&entered);

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let gate = std::sync::Arc::clone(&gate_srv);
                let ent = std::sync::Arc::clone(&entered_srv);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("");
                    if path.contains("releases/latest") {
                        ent.notify_one();
                        gate.notified().await;
                        let body = r#"{"tag_name":"v26.12.26","body":"test","published_at":"2026-12-26T00:00:00Z","assets":[]}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else {
                        let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let base = format!("http://{addr}");
        let cfg = core_update::UpdateServiceConfig {
            github_api_base: base.clone(),
            github_web_base: base.clone(),
            gh_proxy_com_base: format!("{base}/proxy_com"),
            gh_proxy_net_base: format!("{base}/proxy_net"),
            require_https: false,
            no_proxy: true,
            ..core_update::UpdateServiceConfig::default()
        };
        let (core, _) = OmniBoxCore::init_app_with_update_config(&temp.0, cfg)
            .await
            .unwrap();
        let core = std::sync::Arc::new(core);
        assert!(core
            .get_update_preferences()
            .await
            .unwrap()
            .last_checked_at
            .is_none());

        // Start a slow check on default GhProxyCom route
        let c_slow = std::sync::Arc::clone(&core);
        let slow_check = tokio::spawn(async move {
            c_slow
                .check_update(
                    "26.12.25",
                    Some(2612251),
                    UpdatePlatform::AndroidMobile,
                    Some(UpdateDownloadRoute::GhProxyCom),
                )
                .await
        });

        // Order 1 (H04): Slow old-route check finishes BEFORE delayed route-B save reaches core ->
        // UI discards old check, delayed route-B save commits, and last_checked_at stays None even after reopen!
        tokio::time::timeout(std::time::Duration::from_secs(5), entered.notified())
            .await
            .expect("slow check should hit mock server");
        release_gate.notify_waiters();
        let discarded_res = slow_check.await.unwrap().unwrap();
        assert_eq!(
            discarded_res.selected_route,
            UpdateDownloadRoute::GhProxyCom
        );
        assert!(core
            .get_update_preferences()
            .await
            .unwrap()
            .last_checked_at
            .is_none());

        // Delayed route-B save commits AFTER slow check finished
        core.set_update_preferences(UpdatePreferences {
            download_route: UpdateDownloadRoute::GithubDirect,
            auto_check: true,
            skipped_version: None,
            last_checked_at: None,
        })
        .await
        .unwrap();
        let prefs_after_discard = core.get_update_preferences().await.unwrap();
        assert_eq!(
            prefs_after_discard.download_route,
            UpdateDownloadRoute::GithubDirect
        );
        assert!(
            prefs_after_discard.last_checked_at.is_none(),
            "H04: discarded old-route check must NOT pollute last_checked_at even when completing before delayed route save"
        );

        // Order 2 (H04): Accepted new-route check completes -> UI commits accepted last_checked_at ->
        // persists across cold storage reopen!
        let accepted_task = {
            let c2 = std::sync::Arc::clone(&core);
            tokio::spawn(async move {
                c2.check_update(
                    "26.12.25",
                    Some(2612251),
                    UpdatePlatform::AndroidMobile,
                    Some(UpdateDownloadRoute::GithubDirect),
                )
                .await
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), entered.notified())
            .await
            .expect("accepted check should hit mock server");
        release_gate.notify_waiters();
        let accepted_res = accepted_task.await.unwrap().unwrap();
        core.set_update_preferences(UpdatePreferences {
            download_route: UpdateDownloadRoute::GithubDirect,
            auto_check: true,
            skipped_version: None,
            last_checked_at: Some(accepted_res.checked_at),
        })
        .await
        .unwrap();
        drop(core);

        let (reopened, _) = OmniBoxCore::init_app_with_update_config(
            &temp.0,
            core_update::UpdateServiceConfig::default(),
        )
        .await
        .unwrap();
        let reopened_prefs = reopened.get_update_preferences().await.unwrap();
        assert_eq!(
            reopened_prefs.download_route,
            UpdateDownloadRoute::GithubDirect
        );
        assert_eq!(
            reopened_prefs.last_checked_at,
            Some(accepted_res.checked_at)
        );

        server_task.abort();
    }

    #[test]
    fn r12_hig_01_and_02_ffi_proxy_stream_rejects_unicode_non_http_and_all_loopback_variants() {
        use std::ffi::{CStr, CString};

        let call_proxy = |raw_url: &str, headers: &str| -> String {
            let c_url = CString::new(raw_url).unwrap();
            let c_hdr = CString::new(headers).unwrap();
            let ptr = unsafe { omnibox_proxy_stream(c_url.as_ptr(), c_hdr.as_ptr(), true) };
            assert!(!ptr.is_null());
            let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
            unsafe { omnibox_free_string(ptr) };
            let v: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(
                v["ok"], true,
                "expected ok FFI envelope for {raw_url}: {json}"
            );
            v["data"].as_str().unwrap().to_string()
        };

        let hdrs = r#"{"User-Agent":"VLC/3.0","Referer":"https://iptv.example.com/"}"#;
        // Start global proxy first by proxying one valid external URL so we know its exact port
        let first_proxied = call_proxy("https://cdn.example.com/live/init.m3u8", hdrs);
        let proxy = core_player::LocalMediaProxy::global_if_started()
            .expect("global proxy should be running");
        let port = proxy.port();
        assert!(
            first_proxied.starts_with(&proxy.base_url()),
            "valid external HTTPS URL must be proxied, got {first_proxied}"
        );
        let count_baseline = proxy.registered_stream_count();

        let bypass_cases = vec![
            // R12-HIG-01: Multibyte Unicode / emoji / whitespace / malformed
            "😀😀http://cdn.example/live".to_string(),
            "中文网址://10.0.0.1/a".to_string(),
            "   ".to_string(),
            "".to_string(),
            "http://".to_string(),
            "https://".to_string(),
            // Non-HTTP protocols
            "rtsp://10.0.0.5:554/live".to_string(),
            "rtmp://10.0.0.5:1935/live".to_string(),
            "udp://239.0.0.1:1234".to_string(),
            "file:///tmp/a.mp4".to_string(),
            // R12-HIG-02: All loopback HTTP/HTTPS variants (case, IPv4, IPv6, localhost, port & portless)
            format!("http://127.0.0.1:{port}/stream/x"),
            format!("HTTP://127.0.0.1:{port}/stream/x"),
            format!("https://127.0.0.1:{port}/stream/x"),
            format!("HTTPS://127.0.0.1:{port}/stream/x"),
            format!("http://[::1]:{port}/stream/x"),
            format!("HTTP://[::1]:{port}/stream/x"),
            format!("https://[::1]:{port}/stream/x"),
            format!("http://localhost:{port}/stream/x"),
            format!("HTTPS://LOCALHOST:{port}/stream/x"),
            "https://127.0.0.1/stream/x".to_string(),
            "HTTPS://127.0.0.1:8443/stream/x".to_string(),
            "https://[::1]/stream/x".to_string(),
            "HTTPS://[::1]:8443/stream/x".to_string(),
            "https://localhost/stream/x".to_string(),
            "http://127.0.0.1/stream/x".to_string(),
            "http://127.0.0.2:8080/stream/x".to_string(),
            "http://[::1]/stream/x".to_string(),
            "http://[::ffff:127.0.0.1]:8080/stream/x".to_string(),
            "http://localhost/stream/x".to_string(),
            "http://sub.localhost:9000/stream/x".to_string(),
        ];

        for raw in &bypass_cases {
            let out = call_proxy(raw, hdrs);
            assert_eq!(
                out,
                raw.trim(),
                "R12-HIG-01/02: FFI omnibox_proxy_stream must return original untouched URL for: {raw}"
            );
            assert_eq!(
                proxy.registered_stream_count(),
                count_baseline,
                "R12-HIG-02: FFI bypassed URL must NEVER allocate a proxy token: {raw}"
            );
        }

        // Positive control: valid external HTTP URL still allocates & returns proxy URL
        let ext_out = call_proxy("HTTP://media.example.org/live/ch2.m3u8", hdrs);
        assert!(
            ext_out.starts_with(&proxy.base_url()),
            "valid uppercase external HTTP URL must be proxied, got {ext_out}"
        );
        assert_eq!(proxy.registered_stream_count(), count_baseline + 1);
    }
}
