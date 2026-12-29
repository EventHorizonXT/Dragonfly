use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_model::{
    UpdateAsset, UpdateDownloadProgress, UpdateDownloadRoute, UpdateDownloadState,
    UpdateFailureKind, UpdatePlatform,
};
use core_update::{
    check_update, download_asset_with_fallback, UpdateDownloadManager, UpdateServiceConfig,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "dragonfly_update_test_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn valid_apk_payload(size: usize) -> Vec<u8> {
    let mut data = vec![0x5Au8; size.max(64)];
    data[0..4].copy_from_slice(b"PK\x03\x04");
    data
}

#[derive(Clone)]
enum RouteBehavior {
    /// Serves a valid binary payload with exact Content-Length.
    ServeBinary {
        body: Vec<u8>,
        content_type: &'static str,
    },
    /// Returns HTTP status with plain body.
    Status(u16, String),
    /// Returns 200 OK with text/html error page.
    Html200,
    /// Accepts TCP connection and hangs before sending headers (triggers header_timeout).
    HangHeaders(Duration),
    /// Sends 200 headers + partial prefix, then hangs (triggers per-chunk stall_timeout).
    StallMidStream {
        total_len: usize,
        prefix: Vec<u8>,
        pause: Duration,
    },
    /// Sends 200 headers with Content-Length = total_len, sends only prefix, then closes socket.
    TruncateEof { total_len: usize, prefix: Vec<u8> },
    /// Redirects with 302 to `location`.
    Redirect302(String),
    /// Full mock GitHub/Proxy handler supporting API JSON, releases/latest 302, SHA256SUMS.txt,
    /// and binary download.
    FullRelease {
        tag: String,
        api_status: u16,
        redirect_location: String,
        sums_body: String,
        release_notes: String,
        asset_name: String,
        asset_body: Vec<u8>,
    },
}

struct MockServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    _task: tokio::task::JoinHandle<()>,
}

impl MockServer {
    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn hit_count(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

async fn spawn_mock_server(behavior: RouteBehavior) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = Arc::clone(&hits);

    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let behavior = behavior.clone();
            let hits_req = Arc::clone(&hits_bg);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                hits_req.fetch_add(1, Ordering::SeqCst);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                match behavior {
                    RouteBehavior::ServeBinary { body, content_type } => {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&body).await;
                    }
                    RouteBehavior::Status(code, text) => {
                        let hdr = format!(
                            "HTTP/1.1 {code} Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            text.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(text.as_bytes()).await;
                    }
                    RouteBehavior::Html200 => {
                        let html =
                            "<!DOCTYPE html><html><body><h1>Mirror Rate Limited</h1></body></html>";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            html.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(html.as_bytes()).await;
                    }
                    RouteBehavior::HangHeaders(delay) => {
                        tokio::time::sleep(delay).await;
                    }
                    RouteBehavior::StallMidStream {
                        total_len,
                        prefix,
                        pause,
                    } => {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&prefix).await;
                        let _ = stream.flush().await;
                        tokio::time::sleep(pause).await;
                    }
                    RouteBehavior::TruncateEof { total_len, prefix } => {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&prefix).await;
                        let _ = stream.shutdown().await;
                    }
                    RouteBehavior::Redirect302(loc) => {
                        let hdr = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                    }
                    RouteBehavior::FullRelease {
                        tag,
                        api_status,
                        redirect_location,
                        sums_body,
                        release_notes,
                        asset_name,
                        asset_body,
                    } => {
                        if path.contains("/repos/EventHorizonXT/Dragonfly/releases/latest") {
                            if api_status != 200 {
                                let body = r#"{"message":"API rate limit exceeded"}"#;
                                let hdr = format!(
                                    "HTTP/1.1 {api_status} Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(body.as_bytes()).await;
                            } else {
                                let api_json = serde_json::json!({
                                    "tag_name": tag,
                                    "body": release_notes,
                                    "published_at": "2026-12-25T10:00:00Z",
                                    "assets": [
                                        { "name": "Dragonfly-26.12.25_fix1-macos-arm64.dmg", "size": 2048 },
                                        { "name": "Dragonfly-Setup-26.12.25_fix1-windows-x64.exe", "size": 3072 },
                                        { "name": "Dragonfly-Portable-26.12.25_fix1-windows-x64.zip", "size": 4096 },
                                        { "name": "Dragonfly-26.12.25_fix1-ios-universal.ipa", "size": 5120 },
                                        { "name": asset_name, "size": asset_body.len() },
                                        { "name": "Dragonfly-TV-26.12.25_fix1-android-universal.apk", "size": 6144 },
                                        { "name": "SHA256SUMS.txt", "size": sums_body.len() }
                                    ]
                                })
                                .to_string();
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    api_json.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(api_json.as_bytes()).await;
                            }
                        } else if path.ends_with("/EventHorizonXT/Dragonfly/releases/latest") {
                            let hdr = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {redirect_location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        } else if path.ends_with("/SHA256SUMS.txt") {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                sums_body.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                            let _ = stream.write_all(sums_body.as_bytes()).await;
                        } else if path.ends_with(&format!("/{asset_name}")) {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                asset_body.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                            let _ = stream.write_all(&asset_body).await;
                        } else {
                            let hdr = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        }
                    }
                }
            });
        }
    });

    MockServer {
        addr,
        hits,
        _task: task,
    }
}

fn make_test_config(
    github: &MockServer,
    proxy_com: &MockServer,
    proxy_net: &MockServer,
) -> UpdateServiceConfig {
    UpdateServiceConfig {
        github_web_base: github.base_url(),
        github_api_base: github.base_url(),
        gh_proxy_com_base: proxy_com.base_url(),
        gh_proxy_net_base: proxy_net.base_url(),
        require_https: false,
        no_proxy: true,
        connect_timeout: Duration::from_secs(2),
        header_timeout: Duration::from_millis(350),
        stall_timeout: Duration::from_millis(350),
        metadata_timeout: Duration::from_secs(2),
        enrich_timeout: Duration::from_millis(300),
        ..UpdateServiceConfig::default()
    }
}

fn make_sample_asset(
    cfg: &UpdateServiceConfig,
    payload: &[u8],
    sha: Option<String>,
) -> UpdateAsset {
    let name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();
    let download_url = cfg
        .release_asset_download_url("v26.12.25_fix1", &name)
        .unwrap();
    UpdateAsset {
        name,
        download_url,
        size: payload.len() as u64,
        sha256: sha,
    }
}

fn make_sums_manifest(apk_name: &str, apk_sha: &str) -> String {
    format!(
        "1111111111111111111111111111111111111111111111111111111111111111  Dragonfly-26.12.25_fix1-macos-arm64.dmg\n\
         2222222222222222222222222222222222222222222222222222222222222222  Dragonfly-Setup-26.12.25_fix1-windows-x64.exe\n\
         3333333333333333333333333333333333333333333333333333333333333333  Dragonfly-Portable-26.12.25_fix1-windows-x64.zip\n\
         4444444444444444444444444444444444444444444444444444444444444444  Dragonfly-26.12.25_fix1-ios-universal.ipa\n\
         {apk_sha}  {apk_name}\n\
         6666666666666666666666666666666666666666666666666666666666666666  Dragonfly-TV-26.12.25_fix1-android-universal.apk\n"
    )
}

#[tokio::test]
async fn download_fallback_on_http_502() {
    let payload = valid_apk_payload(4096);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::Status(502, "Bad Gateway".into())).await;
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha.clone()));
    let temp = TempDir::new("http502");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        1,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(progress.verified_sha256.as_deref(), Some(sha.as_str()));
    assert_eq!(progress.attempts.len(), 2);
    assert_eq!(progress.attempts[0].route, UpdateDownloadRoute::GhProxyCom);
    assert_eq!(
        progress.attempts[0].failure_kind,
        Some(UpdateFailureKind::HttpError)
    );
    assert_eq!(progress.attempts[1].route, UpdateDownloadRoute::GhProxyNet);
    assert!(progress.attempts[1].succeeded);
    assert_eq!(github.hit_count(), 0);
    assert_eq!(
        std::fs::read(progress.saved_path.unwrap()).unwrap(),
        payload
    );
}

#[tokio::test]
async fn download_fallback_on_html_200_page() {
    let payload = valid_apk_payload(2048);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::Html200).await;
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha));
    let temp = TempDir::new("html200");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        2,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(
        progress.attempts[0].failure_kind,
        Some(UpdateFailureKind::HttpError)
    );
}

#[tokio::test]
async fn download_fallback_on_header_timeout() {
    let payload = valid_apk_payload(2048);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::HangHeaders(Duration::from_secs(3))).await;
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha));
    let temp = TempDir::new("timeout");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        3,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(
        progress.attempts[0].failure_kind,
        Some(UpdateFailureKind::Timeout)
    );
}

#[tokio::test]
async fn download_fallback_on_mid_stream_stall_and_premature_eof() {
    let payload = valid_apk_payload(4096);
    let sha = sha256_hex(&payload);

    // 1st route stalls mid-stream; 2nd route truncates with premature EOF; 3rd route (GitHub) succeeds!
    let proxy_com = spawn_mock_server(RouteBehavior::StallMidStream {
        total_len: payload.len(),
        prefix: payload[..128].to_vec(),
        pause: Duration::from_secs(3),
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::TruncateEof {
        total_len: payload.len(),
        prefix: payload[..512].to_vec(),
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha));
    let temp = TempDir::new("stall_eof");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        4,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GithubDirect);
    assert_eq!(progress.attempts.len(), 3);
    assert_eq!(
        progress.attempts[0].failure_kind,
        Some(UpdateFailureKind::Stalled)
    );
    assert_eq!(
        progress.attempts[1].failure_kind,
        Some(UpdateFailureKind::Stalled)
    );
    assert!(progress.attempts[2].succeeded);
    // Ensure no leftover .part files exist
    let leftovers: Vec<_> = std::fs::read_dir(&temp.0)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".part."))
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn download_fallback_on_sha256_mismatch_and_bad_magic_bytes() {
    let payload = valid_apk_payload(2048);
    let sha = sha256_hex(&payload);
    let mut tampered = payload.clone();
    tampered[100] ^= 0xFF;

    // 1st route (ghproxy.net) serves bad magic bytes; 2nd route (gh-proxy.com) serves SHA-256 mismatch;
    // 3rd route (GitHub) serves valid payload! Also verifies gh_proxy_net fallback order.
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: vec![0xDEu8; payload.len()],
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: tampered,
        content_type: "application/octet-stream",
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha.clone()));
    let temp = TempDir::new("verify_order");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyNet,
        5,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GithubDirect);
    assert_eq!(progress.verified_sha256.as_deref(), Some(sha.as_str()));
    assert_eq!(progress.attempts.len(), 3);
    assert_eq!(progress.attempts[0].route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(
        progress.attempts[0].failure_kind,
        Some(UpdateFailureKind::VerificationFailed)
    );
    assert_eq!(progress.attempts[1].route, UpdateDownloadRoute::GhProxyCom);
    assert_eq!(
        progress.attempts[1].failure_kind,
        Some(UpdateFailureKind::VerificationFailed)
    );
    assert_eq!(
        progress.attempts[2].route,
        UpdateDownloadRoute::GithubDirect
    );
    assert!(progress.attempts[2].succeeded);
}

#[tokio::test]
async fn unverified_third_party_mirrors_refused_without_sha256() {
    let payload = valid_apk_payload(1024);

    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, None);
    let temp = TempDir::new("no_sha_guard");

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        6,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert_eq!(progress.active_route, UpdateDownloadRoute::GithubDirect);
    // B02: missing expected digest MUST NOT label computed digest as verified!
    assert_eq!(progress.verified_sha256, None);
    assert_eq!(
        progress.computed_sha256.as_deref(),
        Some(sha256_hex(&payload).as_str())
    );
    assert!(
        progress.status_message.contains("未执行校验"),
        "expected unverified warning copy, got: {}",
        progress.status_message
    );
    // Neither third-party proxy was even contacted because asset.sha256 was missing!
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);
    assert_eq!(github.hit_count(), 1);
}

#[tokio::test]
async fn check_update_without_sha256sums_disables_direct_download() {
    let payload = valid_apk_payload(1024);
    let github = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.26".into(),
        api_status: 200,
        redirect_location: "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.26"
            .into(),
        // SHA256SUMS.txt present but omits the matched AndroidMobile asset (incomplete manifest!)
        sums_body: format!(
            "{}  Dragonfly-26.12.25_fix1-macos-arm64.dmg\n",
            sha256_hex(b"other")
        ),
        release_notes: "Incomplete checksum manifest test".into(),
        asset_name: "Dragonfly-Mobile-v26.12.26-android.apk".into(),
        asset_body: payload,
    })
    .await;
    let proxy_com = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let cfg = make_test_config(&github, &proxy_com, &proxy_net);

    let res = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GithubDirect,
        None,
    )
    .await
    .unwrap();
    assert!(res.has_update);
    assert!(res.asset.is_some());
    assert!(res.asset.as_ref().unwrap().sha256.is_none());
    assert!(
        !res.can_direct_download,
        "B02: absent/incomplete SHA256SUMS.txt must disable direct installer download & handoff"
    );
}

#[tokio::test]
async fn github_direct_strict_isolation_never_touches_proxies() {
    let payload = valid_apk_payload(1024);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    // Direct GitHub completely down -> MUST fail without EVER touching proxies!
    let github_down = spawn_mock_server(RouteBehavior::Status(502, "GitHub Down".into())).await;

    let cfg_down = make_test_config(&github_down, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg_down, &payload, Some(sha.clone()));
    let temp = TempDir::new("strict_direct");

    let dl_err = download_asset_with_fallback(
        &cfg_down,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GithubDirect,
        7,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await;
    assert!(dl_err.is_err());
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);
    assert_eq!(github_down.hit_count(), 1);

    let check_err = check_update(
        &cfg_down,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GithubDirect,
        None,
    )
    .await;
    assert!(check_err.is_err());
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);

    // Also verify GithubDirect refuses a malicious redirect pointing at a proxy host:port
    let github_evil_redir = spawn_mock_server(RouteBehavior::Redirect302(format!(
        "{}/evil.apk",
        proxy_com.base_url()
    )))
    .await;
    let cfg_redir = make_test_config(&github_evil_redir, &proxy_com, &proxy_net);
    let asset_redir = make_sample_asset(&cfg_redir, &payload, Some(sha.clone()));
    let redir_err = download_asset_with_fallback(
        &cfg_redir,
        &asset_redir,
        &temp.0,
        UpdateDownloadRoute::GithubDirect,
        8,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await;
    assert!(redir_err.is_err());
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);

    // Meanwhile GithubDirect DOES follow official GitHub release CDN redirects cleanly
    let github_cdn = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let github_web = spawn_mock_server(RouteBehavior::Redirect302(format!(
        "{}/cdn/asset.apk",
        github_cdn.base_url()
    )))
    .await;
    let cfg_cdn = make_test_config(&github_web, &proxy_com, &proxy_net);
    let asset_cdn = make_sample_asset(&cfg_cdn, &payload, Some(sha));
    let ok = download_asset_with_fallback(
        &cfg_cdn,
        &asset_cdn,
        &temp.0,
        UpdateDownloadRoute::GithubDirect,
        9,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(ok.state, UpdateDownloadState::Completed);
    assert_eq!(github_cdn.hit_count(), 1);
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);
}

#[tokio::test]
async fn cache_hit_stale_part_cleanup_and_path_traversal_rejection() {
    let payload = valid_apk_payload(1536);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::Status(500, "should not hit".into())).await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "should not hit".into())).await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "should not hit".into())).await;
    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha.clone()));
    let temp = TempDir::new("cache_hit");

    // Pre-populate verified final file, an EXPIRED stale .part file, a FRESH sibling .part file,
    // and an OLD unrelated file containing `.part.` (H02: only expired owned parts are deleted!)
    let final_path = temp.0.join(&asset.name);
    let stale_part = temp.0.join(format!("{}.part.999", asset.name));
    let fresh_sibling_part = temp.0.join(format!("{}.part.888", asset.name));
    let unrelated_old_part = temp.0.join("other-user-file.part.bak");
    std::fs::write(&final_path, &payload).unwrap();
    std::fs::write(&stale_part, b"stale partial data").unwrap();
    std::fs::write(&fresh_sibling_part, b"fresh sibling partial").unwrap();
    std::fs::write(&unrelated_old_part, b"unrelated old file").unwrap();
    let old_time = std::time::SystemTime::now() - Duration::from_secs(7200);
    std::fs::File::options()
        .write(true)
        .open(&stale_part)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&unrelated_old_part)
        .unwrap()
        .set_modified(old_time)
        .unwrap();

    let progress = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        10,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(progress.state, UpdateDownloadState::Completed);
    assert!(progress.cache_hit);
    assert_eq!(progress.verified_sha256.as_deref(), Some(sha.as_str()));
    assert_eq!(progress.computed_sha256.as_deref(), Some(sha.as_str()));
    assert!(
        !stale_part.exists(),
        "expired owned .part.<id> file must be cleaned up"
    );
    assert!(
        fresh_sibling_part.exists(),
        "H02: fresh sibling .part file must NOT be unlinked"
    );
    assert!(
        unrelated_old_part.exists(),
        "H02: unrelated file containing .part. must NOT be deleted even when old"
    );
    assert_eq!(proxy_com.hit_count(), 0);
    assert_eq!(proxy_net.hit_count(), 0);
    assert_eq!(github.hit_count(), 0);

    // Path traversal asset name must be rejected
    let evil_asset = UpdateAsset {
        name: "../escape.apk".into(),
        download_url: asset.download_url,
        size: payload.len() as u64,
        sha256: Some(sha),
    };
    let err = download_asset_with_fallback(
        &cfg,
        &evil_asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        11,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await;
    assert!(err.is_err());
}

#[tokio::test]
async fn check_update_routes_fallbacks_and_platform_semantics() {
    let payload = valid_apk_payload(2048);
    let sha = sha256_hex(&payload);
    let apk_name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();
    let sums = make_sums_manifest(&apk_name, &sha);

    // Scenario A: gh-proxy.com succeeds via API + SHA256SUMS.txt
    let proxy_com = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 200,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: sums.clone(),
        release_notes: "安全热修与体验优化".into(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 403, // real ghproxy.net returns 403 on api.github.com
        redirect_location:
            "/https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: sums.clone(),
        release_notes: String::new(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;
    let github = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 403, // simulate GitHub API rate limit -> direct redirect fallback
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: sums.clone(),
        release_notes: String::new(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);

    // 1. Default route GhProxyCom: base 26.12.25 (build 2612251) sees update to v26.12.25_fix1
    let res_android = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();
    assert!(res_android.has_update);
    assert!(!res_android.is_skipped);
    assert!(res_android.can_direct_download);
    assert_eq!(res_android.resolved_route, UpdateDownloadRoute::GhProxyCom);
    assert_eq!(res_android.release_notes, "安全热修与体验优化");
    let matched = res_android.asset.as_ref().unwrap();
    assert_eq!(matched.name, apk_name);
    assert_eq!(matched.sha256.as_deref(), Some(sha.as_str()));
    assert!(matched
        .download_url
        .ends_with("/EventHorizonXT/Dragonfly/releases/download/v26.12.25_fix1/Dragonfly-Mobile-26.12.25_fix1-android.apk"));
    assert!(res_android
        .routed_download_url
        .as_deref()
        .unwrap()
        .starts_with(&proxy_com.base_url()));

    // 2. Same build 2612252 (v26.12.25_fix1) reports up to date + skipped check
    let res_same = check_update(
        &cfg,
        "26.12.25",
        Some(2612252),
        UpdatePlatform::IosUniversal,
        UpdateDownloadRoute::GhProxyCom,
        Some("v26.12.25_fix1"),
    )
    .await
    .unwrap();
    assert!(!res_same.has_update);
    assert!(res_same.is_skipped);
    assert!(!res_same.can_direct_download); // iOS cannot sideload locally
    assert_eq!(
        res_same.asset.as_ref().unwrap().name,
        "Dragonfly-26.12.25_fix1-ios-universal.ipa"
    );

    // 3. HarmonyOS has asset=None and can_direct_download=false
    let res_harmony = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::HarmonyOs,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();
    assert!(res_harmony.asset.is_none());
    assert!(!res_harmony.can_direct_download);

    // 4. GhProxyNet primary route uses 302 redirect + mirror discovery (NEVER contacts gh-proxy.com)
    //    and independently fetches SHA256SUMS.txt from official GitHub origin (B02).
    let com_before_net = proxy_com.hit_count();
    let github_before_net = github.hit_count();
    let res_net = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::MacosArm64,
        UpdateDownloadRoute::GhProxyNet,
        None,
    )
    .await
    .unwrap();
    assert_eq!(res_net.resolved_route, UpdateDownloadRoute::GhProxyNet);
    assert!(res_net.can_direct_download);
    assert_eq!(
        res_net.asset.as_ref().unwrap().name,
        "Dragonfly-26.12.25_fix1-macos-arm64.dmg"
    );
    assert_eq!(
        proxy_com.hit_count(),
        com_before_net,
        "ghproxy.net success must NOT make any request to gh-proxy.com"
    );
    assert_eq!(
        github.hit_count(),
        github_before_net + 1,
        "B02: mirror-resolved metadata MUST independently verify SHA256SUMS.txt from official GitHub origin"
    );

    // 5. GithubDirect when API returns 403 falls back ONLY to direct GitHub redirect + SHA256SUMS
    let com_before = proxy_com.hit_count();
    let net_before = proxy_net.hit_count();
    let res_direct = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidTvUniversal,
        UpdateDownloadRoute::GithubDirect,
        None,
    )
    .await
    .unwrap();
    assert_eq!(res_direct.resolved_route, UpdateDownloadRoute::GithubDirect);
    assert_eq!(
        res_direct.asset.as_ref().unwrap().name,
        "Dragonfly-TV-26.12.25_fix1-android-universal.apk"
    );
    assert_eq!(proxy_com.hit_count(), com_before);
    assert_eq!(proxy_net.hit_count(), net_before);

    // 6. GhProxyCom check fallback -> GhProxyNet when gh-proxy.com returns 502
    let proxy_com_down = spawn_mock_server(RouteBehavior::Status(502, "down".into())).await;
    let cfg_fb = make_test_config(&github, &proxy_com_down, &proxy_net);
    let res_fb = check_update(
        &cfg_fb,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::WindowsX64Setup,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();
    assert_eq!(res_fb.resolved_route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(
        res_fb.asset.as_ref().unwrap().name,
        "Dragonfly-Setup-26.12.25_fix1-windows-x64.exe"
    );

    // 7. GhProxyCom double check fallback -> GithubDirect when both proxies fail
    let proxy_net_down = spawn_mock_server(RouteBehavior::Status(502, "down".into())).await;
    let cfg_double_fb = make_test_config(&github, &proxy_com_down, &proxy_net_down);
    let res_double_fb = check_update(
        &cfg_double_fb,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::WindowsX64Portable,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        res_double_fb.resolved_route,
        UpdateDownloadRoute::GithubDirect
    );
    assert_eq!(
        res_double_fb.asset.as_ref().unwrap().name,
        "Dragonfly-Portable-26.12.25_fix1-windows-x64.zip"
    );

    // 8. GhProxyNet check fallback -> GhProxyCom when ghproxy.net fails
    let cfg_net_fb = make_test_config(&github, &proxy_com, &proxy_net_down);
    let res_net_fb = check_update(
        &cfg_net_fb,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::MacosArm64,
        UpdateDownloadRoute::GhProxyNet,
        None,
    )
    .await
    .unwrap();
    assert_eq!(res_net_fb.resolved_route, UpdateDownloadRoute::GhProxyCom);
    assert_eq!(
        res_net_fb.asset.as_ref().unwrap().name,
        "Dragonfly-26.12.25_fix1-macos-arm64.dmg"
    );
}

#[tokio::test]
async fn manager_start_poll_complete_and_cancel_lifecycle() {
    let payload = valid_apk_payload(4096);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let mgr = UpdateDownloadManager::with_config(cfg.clone());
    let asset = make_sample_asset(&cfg, &payload, Some(sha.clone()));
    let temp = TempDir::new("manager_ok");

    let started = mgr
        .start_download(asset, temp.0.clone(), UpdateDownloadRoute::GhProxyCom)
        .unwrap();
    assert!(started.task_id >= 1);

    let mut latest: UpdateDownloadProgress;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        latest = mgr.poll_download(started.task_id).unwrap();
        if latest.state == UpdateDownloadState::Completed {
            break;
        }
        assert_ne!(latest.state, UpdateDownloadState::Failed);
        assert!(tokio::time::Instant::now() < deadline, "download timed out");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(latest.verified_sha256.as_deref(), Some(sha.as_str()));
    assert_eq!(std::fs::read(latest.saved_path.unwrap()).unwrap(), payload);

    // Cancel lifecycle on a stalling server
    let stalling = spawn_mock_server(RouteBehavior::StallMidStream {
        total_len: payload.len(),
        prefix: payload[..64].to_vec(),
        pause: Duration::from_secs(10),
    })
    .await;
    let cfg_cancel = UpdateServiceConfig {
        stall_timeout: Duration::from_secs(10),
        ..make_test_config(&github, &stalling, &proxy_net)
    };
    let mgr_cancel = UpdateDownloadManager::with_config(cfg_cancel.clone());
    let asset_cancel = make_sample_asset(&cfg_cancel, &payload, Some(sha));
    let temp_cancel = TempDir::new("manager_cancel");

    let task = mgr_cancel
        .start_download(
            asset_cancel,
            temp_cancel.0.clone(),
            UpdateDownloadRoute::GhProxyCom,
        )
        .unwrap();

    // Wait briefly for the download to start writing its .part file
    tokio::time::sleep(Duration::from_millis(80)).await;
    let cancelled = mgr_cancel.cancel_download(task.task_id).unwrap();
    assert_eq!(cancelled.state, UpdateDownloadState::Cancelled);

    // Give background task a moment to close & unlink .part file
    tokio::time::sleep(Duration::from_millis(120)).await;
    let polled = mgr_cancel.poll_download(task.task_id).unwrap();
    assert_eq!(polled.state, UpdateDownloadState::Cancelled);
    let entries: Vec<_> = std::fs::read_dir(&temp_cancel.0)
        .unwrap()
        .flatten()
        .collect();
    assert!(
        entries.is_empty(),
        "cancelled download must leave no .part or final files"
    );
}

#[tokio::test]
async fn writer_io_error_surfaces_underlying_os_error() {
    // Use a payload large enough to overflow the mpsc channel if needed and trigger File::create failure.
    let payload = valid_apk_payload(128 * 1024);
    let sha = sha256_hex(&payload);

    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let asset = make_sample_asset(&cfg, &payload, Some(sha));
    let temp = TempDir::new("io_err_surface");

    // Pre-create a directory at the exact .part.<task_id> path so File::create fails deterministically
    // even when running as root.
    let blocking_part_dir = temp.0.join(format!("{}.part.42", asset.name));
    std::fs::create_dir(&blocking_part_dir).unwrap();

    let err = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        42,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap_err();

    let msg = err.to_string();
    assert!(
        msg.contains("无法创建临时文件"),
        "expected underlying File::create error to surface, got: {msg}"
    );
    assert!(
        !msg.contains("本地文件写入任务异常中止"),
        "must not mask writer error behind generic channel-closed message: {msg}"
    );
    // Must fail fast on local I/O error without retrying other mirrors
    assert_eq!(proxy_net.hit_count(), 0);
    assert_eq!(github.hit_count(), 0);
}

#[tokio::test]
async fn oversized_metadata_response_rejected_and_falls_back() {
    let payload = valid_apk_payload(1024);
    let sha = sha256_hex(&payload);
    let apk_name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();
    let valid_sums = make_sums_manifest(&apk_name, &sha);

    // Hostile proxy serves > 256 KiB SHA256SUMS.txt
    let oversized_sums = "a".repeat(300 * 1024);
    let proxy_com = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 200,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: oversized_sums,
        release_notes: "oversized".into(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 403,
        redirect_location:
            "/https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: valid_sums.clone(),
        release_notes: String::new(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;
    // B02: Official GitHub origin independently serves SHA256SUMS.txt
    let github = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 403,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: valid_sums,
        release_notes: String::new(),
        asset_name: apk_name.clone(),
        asset_body: payload.clone(),
    })
    .await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let res = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();

    assert_eq!(res.resolved_route, UpdateDownloadRoute::GhProxyNet);
    assert!(res.can_direct_download);
    assert_eq!(
        res.asset.as_ref().unwrap().sha256.as_deref(),
        Some(sha.as_str())
    );
}

#[tokio::test]
async fn mirror_only_metadata_with_unavailable_origin_disables_direct_download_b02() {
    let payload = valid_apk_payload(1024);
    let mirror_fake_sha = sha256_hex(&payload);
    let apk_name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();
    let mirror_sums = make_sums_manifest(&apk_name, &mirror_fake_sha);

    // Mirror supplies BOTH release metadata AND a matching SHA256SUMS.txt,
    // while official GitHub origin is unavailable (503).
    let proxy_com = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 200,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: mirror_sums,
        release_notes: "Mirror-only metadata".into(),
        asset_name: apk_name.clone(),
        asset_body: payload,
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let github_down =
        spawn_mock_server(RouteBehavior::Status(503, "origin unavailable".into())).await;

    let cfg = make_test_config(&github_down, &proxy_com, &proxy_net);
    let res = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();

    assert!(res.has_update);
    assert_eq!(res.resolved_route, UpdateDownloadRoute::GhProxyCom);
    assert!(
        res.asset.as_ref().unwrap().sha256.is_none(),
        "B02: MUST NEVER trust SHA-256 supplied solely by a third-party mirror when official origin is unavailable"
    );
    assert!(
        !res.can_direct_download,
        "B02: MUST disable direct download & installer handoff when official origin cannot verify SHA-256"
    );
    assert!(
        res.routed_download_url.is_none(),
        "B02: MUST NOT emit a mirror-routed download URL when official origin SHA-256 is unavailable"
    );
}

#[tokio::test]
async fn tampered_mirror_binary_and_fake_mirror_manifest_rejected_by_origin_sha256_b02() {
    let real_payload = valid_apk_payload(2048);
    let real_sha = sha256_hex(&real_payload);
    let mut tampered_payload = valid_apk_payload(2048);
    tampered_payload[64] ^= 0xFF;
    let fake_sha = sha256_hex(&tampered_payload);
    let apk_name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();

    // Hostile mirror serves a tampered APK AND a matching forged SHA256SUMS.txt!
    let evil_proxy_com = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 200,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: make_sums_manifest(&apk_name, &fake_sha),
        release_notes: "evil mirror".into(),
        asset_name: apk_name.clone(),
        asset_body: tampered_payload,
    })
    .await;
    // Honest secondary mirror serves the real binary
    let good_proxy_net = spawn_mock_server(RouteBehavior::ServeBinary {
        body: real_payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    // Official GitHub origin independently holds the real SHA256SUMS.txt
    let github = spawn_mock_server(RouteBehavior::FullRelease {
        tag: "v26.12.25_fix1".into(),
        api_status: 403,
        redirect_location:
            "https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.25_fix1".into(),
        sums_body: make_sums_manifest(&apk_name, &real_sha),
        release_notes: String::new(),
        asset_name: apk_name.clone(),
        asset_body: real_payload.clone(),
    })
    .await;

    let cfg = make_test_config(&github, &evil_proxy_com, &good_proxy_net);
    let check = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GhProxyCom,
        None,
    )
    .await
    .unwrap();
    let asset = check.asset.unwrap();
    assert_eq!(asset.sha256.as_deref(), Some(real_sha.as_str()));

    let temp = TempDir::new("tampered_mirror_b02");
    let prog = download_asset_with_fallback(
        &cfg,
        &asset,
        &temp.0,
        UpdateDownloadRoute::GhProxyCom,
        99,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(prog.state, UpdateDownloadState::Completed);
    assert_eq!(prog.active_route, UpdateDownloadRoute::GhProxyNet);
    assert_eq!(prog.verified_sha256.as_deref(), Some(real_sha.as_str()));
    assert_eq!(
        prog.attempts[0].failure_kind,
        Some(UpdateFailureKind::VerificationFailed)
    );
}

#[tokio::test]
async fn absent_sha256sums_404_on_official_origin_disables_direct_download_b02() {
    let payload = valid_apk_payload(1024);
    let apk_name = "Dragonfly-Mobile-26.12.25_fix1-android.apk".to_string();
    // Custom origin returning 200 API JSON without SHA256SUMS.txt asset and 404 on SHA256SUMS.txt
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let apk_name_bg = apk_name.clone();
    let payload_len = payload.len();
    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let apk_name_req = apk_name_bg.clone();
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
                if path.contains("/releases/latest") {
                    let body = serde_json::json!({
                        "tag_name": "v26.12.25_fix1",
                        "body": "No checksum file",
                        "assets": [{ "name": apk_name_req, "size": payload_len }]
                    })
                    .to_string();
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(body.as_bytes()).await;
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let origin_base = format!("http://{addr}");
    let cfg = UpdateServiceConfig {
        github_web_base: origin_base.clone(),
        github_api_base: origin_base.clone(),
        gh_proxy_com_base: origin_base.clone(),
        gh_proxy_net_base: origin_base,
        require_https: false,
        no_proxy: true,
        ..UpdateServiceConfig::default()
    };

    let res = check_update(
        &cfg,
        "26.12.25",
        Some(2612251),
        UpdatePlatform::AndroidMobile,
        UpdateDownloadRoute::GithubDirect,
        None,
    )
    .await
    .unwrap();
    assert!(res.has_update);
    assert!(res.asset.is_some());
    assert!(res.asset.as_ref().unwrap().sha256.is_none());
    assert!(!res.can_direct_download);
}

#[tokio::test]
async fn cancel_racing_against_real_commit_and_cache_hit_never_returns_verifying_h03() {
    let payload = valid_apk_payload(32 * 1024);
    let sha = sha256_hex(&payload);
    let proxy_com = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let proxy_net = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;
    let github = spawn_mock_server(RouteBehavior::Status(500, "unused".into())).await;

    let cfg = make_test_config(&github, &proxy_com, &proxy_net);
    let mgr = UpdateDownloadManager::with_config(cfg.clone());
    let asset = make_sample_asset(&cfg, &payload, Some(sha.clone()));

    // Hammer concurrent cancel_download across 20 fast real downloads + cache hits
    for i in 0..20u64 {
        let temp = TempDir::new(&format!("h03_race_{i}"));
        if i % 2 == 1 {
            // Seed valid cached file on odd iterations to exercise cache-hit commit race
            std::fs::write(temp.0.join(&asset.name), &payload).unwrap();
        }
        let started = mgr
            .start_download(
                asset.clone(),
                temp.0.clone(),
                UpdateDownloadRoute::GhProxyCom,
            )
            .unwrap();
        if i % 3 == 0 {
            tokio::time::sleep(Duration::from_millis((i % 5) + 1)).await;
        }
        let outcome = mgr.cancel_download(started.task_id).unwrap();
        assert!(
            matches!(
                outcome.state,
                UpdateDownloadState::Completed | UpdateDownloadState::Cancelled
            ),
            "H03: cancel_download MUST ALWAYS return terminal Completed or Cancelled, NEVER {:?}",
            outcome.state
        );
        if outcome.state == UpdateDownloadState::Completed {
            assert_eq!(outcome.verified_sha256.as_deref(), Some(sha.as_str()));
            assert!(temp.0.join(&asset.name).exists());
        }
    }
}

async fn direct_download(
    cfg: &UpdateServiceConfig,
    asset: &UpdateAsset,
    dest: &std::path::Path,
) -> Result<UpdateDownloadProgress, core_model::AppError> {
    download_asset_with_fallback(
        cfg,
        asset,
        dest,
        UpdateDownloadRoute::GithubDirect,
        15,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        |_| {},
    )
    .await
}

#[tokio::test]
async fn restart_recovers_only_a_complete_verified_interrupted_download() {
    let payload = valid_apk_payload(1024);
    let offline = spawn_mock_server(RouteBehavior::Status(500, "offline".into())).await;
    let cfg = make_test_config(&offline, &offline, &offline);
    let asset = make_sample_asset(&cfg, &payload, Some(sha256_hex(&payload)));
    let temp = TempDir::new("restart");
    let complete = temp.0.join(format!("{}.part.75", asset.name));
    let truncated = temp.0.join(format!("{}.part.15", asset.name));
    let unrelated = temp.0.join(format!("{}.part.other", asset.name));
    std::fs::write(&complete, &payload).unwrap();
    std::fs::write(&truncated, &payload[..200]).unwrap();
    std::fs::write(&unrelated, &payload).unwrap();

    let result = direct_download(&cfg, &asset, &temp.0).await.unwrap();
    assert!(result.cache_hit);
    assert_eq!(result.verified_sha256, asset.sha256);
    assert_eq!(std::fs::read(temp.0.join(&asset.name)).unwrap(), payload);
    assert!(!complete.exists());
    assert!(truncated.exists() && unrelated.exists());
    assert_eq!(offline.hit_count(), 0);
}

#[tokio::test]
async fn failed_or_unverified_refresh_preserves_previous_installer_and_sibling() {
    let old = valid_apk_payload(2048);
    let new = valid_apk_payload(1024);
    let mut bad = new.clone();
    bad[40] ^= 1;
    let origin = spawn_mock_server(RouteBehavior::ServeBinary {
        body: bad.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let cfg = make_test_config(&origin, &origin, &origin);
    let mut asset = make_sample_asset(&cfg, &new, Some(sha256_hex(&new)));
    let temp = TempDir::new("preserve");
    let previous = temp.0.join(&asset.name);
    let sibling = temp.0.join(format!("{}.part.15", asset.name));
    std::fs::write(&previous, &old).unwrap();
    std::fs::write(&sibling, &bad).unwrap();

    let error = direct_download(&cfg, &asset, &temp.0).await.unwrap_err();
    assert!(error.to_string().contains("SHA-256"));
    assert_eq!(std::fs::read(&previous).unwrap(), old);
    asset.sha256 = None;
    let error = direct_download(&cfg, &asset, &temp.0).await.unwrap_err();
    assert!(matches!(error, core_model::AppError::Storage(_)));
    assert_eq!(std::fs::read(&previous).unwrap(), old);
    assert_eq!(std::fs::read(&sibling).unwrap(), bad);
    assert_eq!(std::fs::read_dir(&temp.0).unwrap().count(), 2);
}

#[tokio::test]
async fn aborting_an_active_stream_cleans_the_detached_writers_part() {
    let payload = valid_apk_payload(1024);
    let origin = spawn_mock_server(RouteBehavior::StallMidStream {
        total_len: payload.len(),
        prefix: payload[..64].to_vec(),
        pause: Duration::from_secs(10),
    })
    .await;
    let mut cfg = make_test_config(&origin, &origin, &origin);
    cfg.stall_timeout = Duration::from_secs(10);
    let asset = make_sample_asset(&cfg, &payload, Some(sha256_hex(&payload)));
    let temp = TempDir::new("abort");
    let part = temp.0.join(format!("{}.part.15", asset.name));
    let dest = temp.0.clone();
    let task = tokio::spawn(async move { direct_download(&cfg, &asset, &dest).await });

    tokio::time::timeout(Duration::from_secs(3), async {
        while !part.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        while part.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read_dir(&temp.0).unwrap().count(), 0);
}

#[tokio::test]
async fn installer_handoff_rechecks_disk_and_requires_a_verified_completed_snapshot() {
    use core_update::verify_downloaded_installer;
    let mut payload = valid_apk_payload(4096);
    let origin = spawn_mock_server(RouteBehavior::ServeBinary {
        body: payload.clone(),
        content_type: "application/octet-stream",
    })
    .await;
    let cfg = make_test_config(&origin, &origin, &origin);
    let asset = make_sample_asset(&cfg, &payload, Some(sha256_hex(&payload)));
    let temp = TempDir::new("handoff");
    let progress = direct_download(&cfg, &asset, &temp.0).await.unwrap();
    verify_downloaded_installer(&progress).await.unwrap();

    let mut untrusted = progress.clone();
    untrusted.verified_sha256 = None;
    assert!(verify_downloaded_installer(&untrusted).await.is_err());
    for bad in [
        UpdateDownloadProgress {
            state: UpdateDownloadState::Cancelled,
            ..progress.clone()
        },
        UpdateDownloadProgress {
            total_bytes: 2048,
            ..progress.clone()
        },
        UpdateDownloadProgress {
            asset_name: "another.apk".into(),
            ..progress.clone()
        },
        UpdateDownloadProgress {
            computed_sha256: None,
            ..progress.clone()
        },
    ] {
        assert!(verify_downloaded_installer(&bad).await.is_err());
    }

    let path = temp.0.join(&asset.name);
    payload[200] ^= 1;
    std::fs::write(&path, &payload).unwrap();
    assert!(verify_downloaded_installer(&progress).await.is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(verify_downloaded_installer(&progress).await.is_err());

    #[cfg(unix)]
    {
        payload[200] ^= 1;
        let target = temp.0.join("outside.apk");
        std::fs::write(&target, payload).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
        assert!(verify_downloaded_installer(&progress).await.is_err());
    }
    assert_eq!(origin.hit_count(), 1);
}
