use std::time::Duration;

use core_live::probe_channels_with_client;
use tokio::net::TcpListener;

#[tokio::test]
async fn probe_failure_keeps_head_and_range_diagnostics() {
    // Reserve and release a local port so both attempts fail immediately with a deterministic
    // connection error. The probe should retain the failed fallback details instead of exposing
    // only the initial HEAD error.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(250))
        .build()
        .unwrap();
    let results = probe_channels_with_client(
        &client,
        &[format!("http://user:secret@{addr}/tls-secret?token=secret")],
        1,
        Duration::from_millis(250),
    )
    .await;

    let result = &results[0];
    assert!(!result.reachable);
    let error = result
        .error
        .as_deref()
        .expect("failed probe has diagnostics");
    assert!(
        !error.contains("secret") && !error.contains("http://"),
        "{error}"
    );
    assert!(error.starts_with("HEAD request [connection]:"), "{error}");
    assert!(
        error.contains("Range GET request [connection]:"),
        "fallback failure must be retained: {error}"
    );
}

#[tokio::test]
async fn epg_retries_transient_reads_and_caches_only_anonymous_success() {
    use core_live::{fetch_playlist_with_headers, fetch_xmltv_epg};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0; 4096];
            let n = stream.read(&mut request).await.unwrap();
            let req = String::from_utf8_lossy(&request[..n]).to_ascii_lowercase();
            let count = counter.fetch_add(1, Ordering::SeqCst);
            let status = if count == 0 { "503 Busy" } else { "200 OK" };
            let (headers, body) = if req.contains("x-playlist-key: private") {
                (
                    "",
                    "#EXTM3U\n#EXTINF:-1,Test\nhttp://example.invalid/private\n",
                )
            } else {
                let header = if req.contains("get /private") {
                    "Cache-Control: private\r\n"
                } else {
                    ""
                };
                (
                    header,
                    include_str!("../../../tests/fixtures/epg_sample.xml"),
                )
            };
            let response = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });

    let timeout = Duration::from_secs(3);
    let public = format!("http://{addr}/schedule.xml");
    for _ in 0..2 {
        assert_eq!(
            fetch_xmltv_epg(&public, timeout)
                .await
                .unwrap()
                .programs
                .len(),
            3
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    let headers = [("X-Playlist-Key".into(), "private".into())]
        .into_iter()
        .collect();
    fetch_playlist_with_headers(&public, None, &headers, timeout)
        .await
        .unwrap();
    assert_eq!(
        fetch_xmltv_epg(&public, timeout)
            .await
            .unwrap()
            .programs
            .len(),
        3
    );
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    for url in [
        format!("{public}?token=secret"),
        format!("http://{addr}/private"),
        format!("http://user:pass@{addr}/schedule.xml"),
    ] {
        let before = hits.load(Ordering::SeqCst);
        for _ in 0..2 {
            fetch_xmltv_epg(&url, timeout).await.unwrap();
        }
        assert_eq!(hits.load(Ordering::SeqCst), before + 2);
    }
    server.abort();
}

#[tokio::test]
async fn cancellation_drops_an_in_progress_epg_body() {
    use core_live::{fetch_xmltv_epg, Cancellation};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/epg", listener.local_addr().unwrap());
    let (tx, rx) = oneshot::channel();
    let (finish, release) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        stream.read_exact(&mut request[..3]).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n<tv>")
            .await
            .unwrap();
        tx.send(()).unwrap();
        release.await.unwrap();
    });
    let cancel = Cancellation::default();
    let work = cancel.run(fetch_xmltv_epg(&url, Duration::from_secs(10)));
    let stop = async {
        rx.await.unwrap();
        cancel.cancel();
    };
    let (_, result) = tokio::join!(biased; stop, work);
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    finish.send(()).unwrap();
    assert!(cancel.is_cancelled());
    server.await.unwrap();
}

#[tokio::test]
async fn custom_playlist_headers_never_follow_a_cross_origin_redirect() {
    use core_live::fetch_playlist_with_headers;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dest = target.local_addr().unwrap();
    let url = format!("http://{}/live", origin.local_addr().unwrap());
    let redirect = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut buf = [0; 2048];
        let count = stream.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..count])
            .to_ascii_lowercase()
            .contains("x-key: secret"));
        stream.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{dest}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    });
    let headers = [("X-Key".into(), "secret".into())].into_iter().collect();
    let result = fetch_playlist_with_headers(&url, None, &headers, Duration::from_secs(2)).await;
    let message = result.unwrap_err().to_string();
    assert!(message.contains("302") && !message.contains("secret"));
    redirect.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(30), target.accept())
            .await
            .is_err()
    );
}
