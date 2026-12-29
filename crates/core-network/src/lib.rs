//! Shared policy for small, idempotent HTTP reads. No request data is persisted.

use std::collections::hash_map::RandomState;
use std::error::Error;
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::LazyLock;
use std::time::Duration;

use core_model::AppError;
use reqwest::{header::RETRY_AFTER, Method, RequestBuilder, Response};
use tokio::sync::{watch, Mutex};
use tokio::time::{sleep, sleep_until, timeout, Instant};

/// One cancellation signal per logical operation. Clones cancel all current and future waiters.
#[derive(Debug, Clone)]
pub struct Cancellation(watch::Sender<bool>);

impl Default for Cancellation {
    fn default() -> Self {
        Self(watch::channel(false).0)
    }
}

impl Cancellation {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    /// Dropping the inner future stops the active request, queue wait, or retry timer.
    pub async fn run<T>(
        &self,
        work: impl Future<Output = Result<T, AppError>>,
    ) -> Result<T, AppError> {
        let mut rx = self.0.subscribe();
        tokio::select! {
            biased;
            _ = rx.wait_for(|cancelled| *cancelled) => Err(AppError::Network("Request cancelled".into())),
            result = work => result,
        }
    }
}

/// Enforce a single deadline including all attempts, queue waits, fallbacks and body reads.
pub async fn within<T>(
    budget: Duration,
    work: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    timeout(budget, work)
        .await
        .map_err(|_| AppError::Network("Request timed out".into()))?
}

// Fixed hash buckets bound memory without retaining origins, paths, headers or credentials.
// Two unrelated origins can share a bucket and incur an extra delay, never extra throughput.
const SPACING: Duration = Duration::from_millis(50);
const SLOTS: usize = 256;
static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
static NEXT: [Mutex<Option<Instant>>; SLOTS] = [const { Mutex::const_new(None) }; SLOTS];

async fn pace(url: &reqwest::Url) {
    let slot = HASHER.hash_one(url.origin()) as usize % SLOTS;
    // FIFO lock: cancelled waiters leave no reservations behind.
    let mut next = NEXT[slot].lock().await;
    if let Some(when) = *next {
        sleep_until(when).await;
    }
    *next = Some(Instant::now() + SPACING);
}

/// At most three bodyless GET attempts. Wrap the whole read in [within] or an outer deadline.
/// Other requests are sent once. Never replay a partially consumed response.
pub async fn send_read(builder: RequestBuilder) -> Result<Response, reqwest::Error> {
    let (client, request) = builder.build_split();
    let request = request?;
    if request.method() != Method::GET || request.body().is_some() {
        return client.execute(request).await;
    }
    for delay_ms in [100, 200] {
        pace(request.url()).await;
        let Some(attempt) = request.try_clone() else {
            return client.execute(request).await;
        };
        let outcome = client.execute(attempt).await;
        let Some(delay) = retry_delay(&outcome, Duration::from_millis(delay_ms)) else {
            return outcome;
        };
        drop(outcome);
        sleep(delay).await;
    }
    pace(request.url()).await;
    client.execute(request).await
}

fn retry_delay(outcome: &Result<Response, reqwest::Error>, backoff: Duration) -> Option<Duration> {
    match outcome {
        Err(err) if err.is_timeout() || (err.is_connect() && error_kind(err) != "tls") => {
            Some(backoff)
        }
        Ok(response)
            if matches!(
                response.status().as_u16(),
                408 | 429 | 500 | 502 | 503 | 504
            ) =>
        {
            let Some(value) = response.headers().get(RETRY_AFTER) else {
                return Some(backoff);
            };
            // Do not shorten a long server delay or guess at an unrecognized HTTP date.
            let seconds = value.to_str().ok()?.trim().parse::<u64>().ok()?;
            (seconds <= 2).then(|| backoff.max(Duration::from_secs(seconds)))
        }
        _ => None,
    }
}

/// Compatibility fallbacks must never repeat URLs containing userinfo or query credentials
/// over an unverified TLS connection.
pub fn anonymous_url(raw: &str) -> bool {
    reqwest::Url::parse(raw).is_ok_and(|url| {
        url.username().is_empty() && url.password().is_none() && url.query().is_none()
    })
}

/// Custom headers may contain credentials under arbitrary names. Do not forward them
/// across origins, including HTTPS-to-HTTP redirects and changes of port.
pub fn redirect_policy(limit: usize, has_custom_headers: bool) -> reqwest::redirect::Policy {
    use reqwest::redirect::Policy;
    if !has_custom_headers {
        return Policy::limited(limit);
    }
    Policy::custom(move |attempt| {
        if attempt.previous().len() > limit
            || attempt
                .previous()
                .first()
                .is_some_and(|first| first.origin() != attempt.url().origin())
        {
            return attempt.stop();
        }
        attempt.follow()
    })
}

/// Classify only the transport causes. The outer error may contain arbitrary URL text.
/// Never include raw URLs, response bodies, or error chains in displayed diagnostics.
pub fn error_kind(err: &reqwest::Error) -> &'static str {
    if err.is_timeout() {
        return "timeout";
    }
    let mut source = err.source();
    for _ in 0..8 {
        let Some(cause) = source else { break };
        let message = cause.to_string().to_ascii_lowercase();
        if err.is_connect()
            && [
                "tls",
                "ssl",
                "certificate",
                "handshake",
                "unknown issuer",
                "invalidpeer",
            ]
            .iter()
            .any(|word| message.contains(word))
        {
            return "tls";
        }
        if err.is_connect()
            && ["dns", "resolve", "name or service", "no such host"]
                .iter()
                .any(|word| message.contains(word))
        {
            return "dns";
        }
        source = cause.source();
    }
    if err.is_connect() {
        "connection"
    } else if err.is_body() || err.is_decode() {
        "body"
    } else {
        "request"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn server(status: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let requests = calls.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut bytes = [0; 1024];
                if let Ok(1..) = stream.read(&mut bytes).await {
                    requests.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                }
            }
        });
        (url, calls)
    }

    #[tokio::test]
    async fn bounded_retries_only_for_bodyless_transient_gets() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (url, calls) = server("503 Busy").await;
        assert_eq!(send_read(client.get(&url)).await.unwrap().status(), 503);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        send_read(client.post(&url)).await.unwrap();
        send_read(client.get(&url).body("no replay")).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        for status in [
            "401 Unauthorized",
            "404 Not Found",
            "429 Busy\r\nRetry-After: 90",
        ] {
            let (url, calls) = server(status).await;
            send_read(client.get(url)).await.unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn cancelled_or_timed_out_reads_never_start_a_later_retry() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (url, calls) = server("429 Busy\r\nRetry-After: 2").await;
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let read = || async {
            send_read(client.get(&url))
                .await
                .map_err(|_| AppError::Network("transport".into()))
        };
        let stop = async {
            while calls.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
            token.cancel();
        };
        let (result, _) = tokio::join!(cancel.run(read()), stop);
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        assert!(cancel.run(read()).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let error = within(Duration::from_millis(250), read())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("timed out"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn overlapping_reads_are_paced_by_origin() {
        let url = reqwest::Url::parse("https://example.invalid/playlist").unwrap();
        let start = Instant::now();
        tokio::join!(pace(&url), pace(&url), pace(&url));
        assert!(start.elapsed() >= SPACING * 2);
    }
}
