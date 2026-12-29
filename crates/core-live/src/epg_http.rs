//! Small, process-local cache of public schedule responses. Store text, not interpreted
//! timestamps, so each call still uses the requesting channel's name and timezone.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_model::AppError;
use reqwest::header::{HeaderMap, AGE, CACHE_CONTROL, EXPIRES, PRAGMA, SET_COOKIE, VARY};

const MAX_ENTRIES: usize = 32;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(30);

struct Entry {
    url: String,
    text: Arc<str>,
    expires: Instant,
}

#[derive(Default)]
struct Cache(Mutex<VecDeque<Entry>>);

static CACHE: Cache = Cache(Mutex::new(VecDeque::new()));

fn eligible(raw: &str) -> bool {
    if raw.len() > 2048 {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url
            .query_pairs()
            .all(|(key, _)| matches!(key.as_ref(), "ch" | "name" | "channel" | "date"))
        && core_model::hosts::resolve_host_override(raw).0 == raw
}

pub(super) fn lifetime(headers: &HeaderMap) -> Option<Duration> {
    if [SET_COOKIE, VARY, PRAGMA, EXPIRES]
        .iter()
        .any(|key| headers.contains_key(key))
    {
        return None;
    }
    let mut ttl = TTL;
    for header in headers.get_all(CACHE_CONTROL) {
        for directive in header.to_str().ok()?.split(',') {
            let lower = directive.trim().to_ascii_lowercase();
            match lower.as_str() {
                "public" | "immutable" => (),
                other => {
                    // Reject private, no-cache, no-store and unknown/malformed policies.
                    let seconds = other.strip_prefix("max-age=")?.parse().ok()?;
                    ttl = ttl.min(Duration::from_secs(seconds));
                }
            }
        }
    }
    if let Some(age) = headers.get(AGE) {
        ttl = ttl.saturating_sub(Duration::from_secs(age.to_str().ok()?.parse().ok()?));
    }
    (!ttl.is_zero()).then_some(ttl)
}

impl Cache {
    fn lookup(&self, url: &str) -> Option<Arc<str>> {
        let mut entries = self.0.lock().ok()?;
        let now = Instant::now();
        entries.retain(|entry| entry.expires > now);
        entries
            .iter()
            .find(|entry| entry.url == url)
            .map(|entry| Arc::clone(&entry.text))
    }

    fn insert(&self, url: &str, body: String, expires: Instant) {
        if body.len() > MAX_BYTES || expires <= Instant::now() {
            return;
        }
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        entries.retain(|entry| entry.url != url);
        let mut bytes = body.len() + entries.iter().map(|entry| entry.text.len()).sum::<usize>();
        while bytes > MAX_BYTES || entries.len() >= MAX_ENTRIES {
            let Some(old) = entries.pop_front() else {
                break;
            };
            bytes -= old.text.len();
        }
        entries.push_back(Entry {
            url: url.to_owned(),
            text: body.into(),
            expires,
        });
    }
}

// Only this EPG-only path can touch the cache. Playlists and custom requests never consult it.
pub(super) async fn fetch<T>(
    url: &str,
    timeout: Duration,
    parse: impl Fn(&str) -> Result<(T, bool), AppError>,
) -> Result<T, AppError> {
    let url = url.trim();
    let cacheable = eligible(url);
    if cacheable {
        if let Some(text) = CACHE.lookup(url) {
            return parse(&text).map(|(value, _)| value);
        }
    }

    let (body, expires) =
        super::fetch_text_resource(url, None, &Default::default(), timeout).await?;
    let (value, nonempty) = parse(&body)?;
    if cacheable && nonempty {
        if let Some(expires) = expires {
            CACHE.insert(url, body, expires);
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_honors_expiry_and_server_restrictions() {
        let mut headers = HeaderMap::new();
        assert_eq!(lifetime(&headers), Some(TTL));
        headers.insert(CACHE_CONTROL, "public, max-age=12".parse().unwrap());
        headers.insert(AGE, "9".parse().unwrap());
        assert_eq!(lifetime(&headers), Some(Duration::from_secs(3)));
        headers.insert(AGE, "15".parse().unwrap());
        assert_eq!(lifetime(&headers), None);
        for value in ["private", "no-store", "no-cache", "max-age=0"] {
            headers.clear();
            headers.insert(CACHE_CONTROL, value.parse().unwrap());
            assert_eq!(lifetime(&headers), None);
        }
        for name in [SET_COOKIE, VARY, PRAGMA, EXPIRES] {
            headers.clear();
            headers.insert(name, "test".parse().unwrap());
            assert_eq!(lifetime(&headers), None);
        }
        let cache = Cache::default();
        cache.insert("expired", "text".to_owned(), Instant::now());
        assert!(cache.lookup("expired").is_none());
    }

    #[test]
    fn short_lived_cache_is_bounded_by_entry_count_and_bytes() {
        let cache = Cache::default();
        for index in 0..MAX_ENTRIES + 1 {
            cache.insert(
                &format!("url-{index}"),
                "text".to_owned(),
                Instant::now() + TTL,
            );
        }
        assert!(cache.lookup("url-0").is_none());
        assert!(cache.lookup("url-1").is_some());
        cache.insert("large", "x".repeat(MAX_BYTES), Instant::now() + TTL);
        assert!(cache.lookup("url-1").is_none());
        assert!(cache.lookup("large").is_some());
        cache.insert("too-large", "y".repeat(MAX_BYTES + 1), Instant::now() + TTL);
        assert!(cache.lookup("too-large").is_none());
    }
}
