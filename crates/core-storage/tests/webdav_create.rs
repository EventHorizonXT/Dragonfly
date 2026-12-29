//! Exercise first-write preconditions on loopback, with no external WebDAV.
use std::time::Duration;

use core_model::SiteRule;
use core_storage::{Storage, SyncSnapshot, WebDavSyncClient, WebDavSyncConfig};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn config(listener: &TcpListener) -> WebDavSyncConfig {
    WebDavSyncConfig {
        endpoint_url: format!("http://{}/dav", listener.local_addr().unwrap()),
        username: "test".into(),
        password: "test".into(),
        remote_path: "sync.json".into(),
    }
}

async fn request(listener: &TcpListener, method: &str) -> (TcpStream, String, Vec<u8>) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut input = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(input.read_line(&mut headers).await.unwrap(), 0);
    }
    assert!(headers.starts_with(&format!("{method} /dav/sync.json ")));
    let headers = headers.to_ascii_lowercase();
    let len = headers
        .lines()
        .find_map(|h| h.strip_prefix("content-length: "))
        .map(|s| s.parse().unwrap())
        .unwrap_or_default();
    let mut body = vec![0; len];
    input.read_exact(&mut body).await.unwrap();
    (input.into_inner(), headers, body)
}

async fn respond(mut stream: TcpStream, status: &str, data: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        data.len()
    );
    stream.write_all(header.as_bytes()).await.unwrap();
    stream.write_all(data).await.unwrap();
}

#[tokio::test]
async fn two_devices_creating_the_same_snapshot_remerge_on_precondition_failure() {
    let dav = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = config(&dav);
    let a = Storage::open_in_memory().unwrap();
    let b = Storage::open_in_memory().unwrap();
    for (key, db) in [("a", &a), ("b", &b)] {
        db.upsert_site_rule(SiteRule {
            site_key: key.into(),
            is_hidden: true,
            custom_weight: 0,
        })
        .await
        .unwrap();
    }
    let serve = async {
        // Both GETs observe absence before either client can write.
        let (first, _, _) = request(&dav, "GET").await;
        let (second, _, _) = request(&dav, "GET").await;
        respond(first, "404 Not Found", &[]).await;
        respond(second, "404 Not Found", &[]).await;

        let (first, headers, initial) = request(&dav, "PUT").await;
        assert!(headers.contains("if-none-match: *\r\n"));
        respond(first, "201 Created", &[]).await;
        let (second, headers, _) = request(&dav, "PUT").await;
        assert!(headers.contains("if-none-match: *\r\n"));
        respond(second, "412 Precondition Failed", &[]).await;

        let (retry, _, _) = request(&dav, "GET").await;
        respond(retry, "200 OK\r\nETag: \"winner\"", &initial).await;
        let (retry, headers, merged) = request(&dav, "PUT").await;
        assert!(headers.contains("if-match: \"winner\"\r\n"));
        assert!(!headers.contains("if-none-match:"));
        let snapshot: SyncSnapshot = serde_json::from_slice(&merged).unwrap();
        let sites: Vec<_> = snapshot
            .site_rules
            .iter()
            .map(|r| r.site_key.as_str())
            .collect();
        assert_eq!(sites, ["a", "b"]);
        respond(retry, "200 OK", &[]).await;
    };

    let client = WebDavSyncClient::default();
    let ((), a, b) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            serve,
            client.sync_bidirectional(&a, &cfg, "a"),
            client.sync_bidirectional(&b, &cfg, "b")
        )
    })
    .await
    .unwrap();
    let mut counts = [a.unwrap().merged_site_rules, b.unwrap().merged_site_rules];
    counts.sort();
    assert_eq!(counts, [1, 2]);
}

#[tokio::test]
async fn repeated_missing_snapshots_never_downgrade_to_unconditional_writes() {
    let dav = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = config(&dav);
    let db = Storage::open_in_memory().unwrap();
    let serve = async {
        for _ in 0..2 {
            let (get, _, _) = request(&dav, "GET").await;
            respond(get, "404 Not Found", &[]).await;
            let (put, headers, _) = request(&dav, "PUT").await;
            assert!(headers.contains("if-none-match: *\r\n"));
            respond(put, "412 Precondition Failed", &[]).await;
        }
    };
    let client = WebDavSyncClient::default();
    let ((), result) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(serve, client.sync_bidirectional(&db, &cfg, "local"))
    })
    .await
    .unwrap();
    assert!(result.unwrap_err().to_string().contains("412"));
}

#[tokio::test]
async fn an_existing_snapshot_without_etag_fails_closed_without_put() {
    let dav = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = config(&dav);
    let db = Storage::open_in_memory().unwrap();
    let remote = db.export_sync_snapshot("remote").await.unwrap();
    let body = serde_json::to_vec(&remote).unwrap();
    let server = async {
        let (stream, _, _) = request(&dav, "GET").await;
        respond(stream, "200 OK", &body).await;
        // No second request is accepted. A client that attempted an
        // unconditional overwrite would make this assertion fail.
        assert!(
            tokio::time::timeout(Duration::from_millis(150), dav.accept())
                .await
                .is_err()
        );
    };
    let client = WebDavSyncClient::default();
    let ((), result) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, client.sync_bidirectional(&db, &cfg, "local"))
    })
    .await
    .unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("no ETag"), "{error}");
}
