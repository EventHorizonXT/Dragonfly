//! Size-based rolling file logger for network, spider, and player errors
//! (SPEC Section 8 Redline #4: view/export logs from Settings).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use core_model::AppError;

const DEFAULT_MAX_BYTES: u64 = 1024 * 1024; // 1 MiB per file
const DEFAULT_MAX_FILES: usize = 3;

/// Thread-safe size-rotating local log store.
///
/// Callers must never pass raw secrets (WebDAV passwords, cloud tokens) to `append`.
#[derive(Clone)]
pub struct RollingLogStore {
    inner: Arc<Mutex<RollingLogInner>>,
}

struct RollingLogInner {
    path: PathBuf,
    max_bytes: u64,
    max_files: usize,
}

impl RollingLogStore {
    /// Creates a rolling log store backed by `log_file` (e.g. `<data_dir>/logs/omnibox.log`).
    pub fn open(log_file: impl AsRef<Path>) -> Result<Self, AppError> {
        Self::open_with_limits(log_file, DEFAULT_MAX_BYTES, DEFAULT_MAX_FILES)
    }

    /// Creates a rolling log store with custom size and backup rotation limits.
    pub fn open_with_limits(
        log_file: impl AsRef<Path>,
        max_bytes: u64,
        max_files: usize,
    ) -> Result<Self, AppError> {
        let path = log_file.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    AppError::Storage(format!(
                        "Failed to create log directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(RollingLogInner {
                path,
                max_bytes: max_bytes.max(1024),
                max_files: max_files.max(1),
            })),
        })
    }

    /// Returns the primary log file path.
    pub fn log_path(&self) -> PathBuf {
        self.inner
            .lock()
            .map(|g| g.path.clone())
            .unwrap_or_default()
    }

    /// Appends a structured log line (`[ISO-8601] [LEVEL] [category] message`)
    /// and rotates files when the primary log exceeds `max_bytes`.
    pub fn record(&self, level: &str, category: &str, message: &str) -> Result<(), AppError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| AppError::Storage("Log store mutex poisoned".into()))?;

        let sanitized = redact_secrets(message);
        let line = format!(
            "[{}] [{}] [{}] {}\n",
            Utc::now().to_rfc3339(),
            level.to_ascii_uppercase(),
            category,
            sanitized.replace('\n', " ")
        );

        rotate_if_needed(&guard, line.len() as u64)?;

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&guard.path)
            .map_err(|e| AppError::Storage(format!("Failed to open log file: {e}")))?;
        file.write_all(line.as_bytes())
            .map_err(|e| AppError::Storage(format!("Failed to write log line: {e}")))?;
        Ok(())
    }

    /// Reads up to the last `max_lines` entries chronologically across rotated + active logs
    /// while holding the log lock so rotation cannot race with reads.
    pub fn read_recent(&self, max_lines: usize) -> Result<Vec<String>, AppError> {
        if max_lines == 0 {
            return Ok(Vec::new());
        }
        let guard = self
            .inner
            .lock()
            .map_err(|_| AppError::Storage("Log store mutex poisoned".into()))?;
        let mut lines: Vec<String> = Vec::new();
        if guard.path.exists() {
            if let Ok(content) = fs::read_to_string(&guard.path) {
                lines.extend(content.lines().map(ToOwned::to_owned));
            }
        }
        if lines.len() < max_lines {
            let prev = rotated_path(&guard.path, 1);
            if prev.exists() {
                if let Ok(content) = fs::read_to_string(&prev) {
                    let mut older: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
                    older.extend(lines);
                    lines = older;
                }
            }
        }
        let start = lines.len().saturating_sub(max_lines);
        Ok(lines[start..].to_vec())
    }

    /// Remove the active and rotated logs under the same lock used by writers.
    /// Deliberately preserve any files previously exported by the user.
    pub fn clear(&self) -> Result<usize, AppError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| AppError::Storage("Log store mutex poisoned".into()))?;
        let mut removed = 0;
        for path in std::iter::once(guard.path.clone())
            .chain((1..=guard.max_files).map(|idx| rotated_path(&guard.path, idx)))
        {
            match fs::remove_file(path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(AppError::Storage(format!("Failed clearing logs: {e}"))),
            }
        }
        Ok(removed)
    }

    /// Exports all rotated + current logs into `dest_path` in chronological order.
    pub fn export_to(&self, dest_path: impl AsRef<Path>) -> Result<usize, AppError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| AppError::Storage("Log store mutex poisoned".into()))?;

        let mut combined = String::new();
        for idx in (1..=guard.max_files).rev() {
            let rotated = rotated_path(&guard.path, idx);
            if rotated.exists() {
                if let Ok(text) = fs::read_to_string(&rotated) {
                    combined.push_str(&text);
                }
            }
        }
        if guard.path.exists() {
            if let Ok(text) = fs::read_to_string(&guard.path) {
                combined.push_str(&text);
            }
        }

        let dest = dest_path.as_ref();
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    AppError::Storage(format!("Failed to create export directory: {e}"))
                })?;
            }
        }
        fs::write(dest, combined.as_bytes())
            .map_err(|e| AppError::Storage(format!("Failed to export logs: {e}")))?;
        Ok(combined.lines().count())
    }
}

fn rotate_if_needed(inner: &RollingLogInner, incoming_bytes: u64) -> Result<(), AppError> {
    let current_size = fs::metadata(&inner.path).map(|m| m.len()).unwrap_or(0);
    if current_size + incoming_bytes <= inner.max_bytes {
        return Ok(());
    }

    let oldest = rotated_path(&inner.path, inner.max_files);
    let _ = fs::remove_file(oldest);

    for idx in (1..inner.max_files).rev() {
        let src = rotated_path(&inner.path, idx);
        let dst = rotated_path(&inner.path, idx + 1);
        if src.exists() {
            let _ = fs::remove_file(&dst);
            let _ = fs::rename(src, dst);
        }
    }

    if inner.path.exists() {
        let first = rotated_path(&inner.path, 1);
        let _ = fs::remove_file(&first);
        let _ = fs::rename(&inner.path, first);
    }
    Ok(())
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    PathBuf::from(format!("{}.{index}", base.display()))
}

/// Comprehensive multi-occurrence redaction for credentials in logs and error strings.
/// Covers query params, HTTP headers (`Cookie:`, `Authorization:`, `Bearer`, `Basic`),
/// JSON secret keys (`quark_cookie`, `uc_cookie`, `ali_token`, `password`, `token`, etc.),
/// and embedded URL credentials (`https://user:pass@host`).
pub fn redact_secrets(input: &str) -> String {
    let mut out = redact_url_userinfo(input);

    // 1. Key-value / header patterns (loop across ALL occurrences!)
    for needle in [
        "password=",
        "passwd=",
        "token=",
        "cookie=",
        "secret=",
        "auth=",
        "apikey=",
        "api_key=",
        "authorization:",
        "cookie:",
        "bearer ",
        "basic ",
    ] {
        let mut search_from = 0usize;
        while search_from < out.len() {
            let lower = out[search_from..].to_ascii_lowercase();
            let Some(rel) = lower.find(needle) else {
                break;
            };
            let pos = search_from + rel;
            let mut val_start = pos + needle.len();
            while val_start < out.len() && out.as_bytes()[val_start] == b' ' {
                val_start += 1;
            }
            let val_end = out[val_start..]
                .find(|c: char| {
                    c == '\r'
                        || c == '\n'
                        || c == '&'
                        || c == '"'
                        || c == '\''
                        || c == '}'
                        || ((needle.ends_with('=') || needle.ends_with(' '))
                            && (c.is_whitespace() || c == ';'))
                })
                .map(|off| val_start + off)
                .unwrap_or(out.len());
            if val_start < val_end && &out[val_start..val_end] != "***" {
                out.replace_range(val_start..val_end, "***");
                search_from = val_start + 3;
            } else {
                search_from = val_end.max(pos + needle.len());
            }
        }
    }

    // 2. JSON string fields ("password":"...", "quark_cookie":"...", etc.)
    for field in [
        "\"password\"",
        "\"passwd\"",
        "\"token\"",
        "\"refresh_token\"",
        "\"access_token\"",
        "\"cookie\"",
        "\"quark_cookie\"",
        "\"uc_cookie\"",
        "\"ali_token\"",
        "\"ali_open_token\"",
        "\"cookie_115\"",
        "\"bili_cookie\"",
        "\"baidu_cookie\"",
        "\"tianyi_cookie\"",
        "\"cookie_123\"",
    ] {
        let mut search_from = 0usize;
        while search_from < out.len() {
            let lower = out[search_from..].to_ascii_lowercase();
            let Some(rel) = lower.find(field) else {
                break;
            };
            let after_key = search_from + rel + field.len();
            let rest = &out[after_key..];
            let Some(colon_rel) = rest.find(':') else {
                break;
            };
            let after_colon = &rest[colon_rel + 1..];
            let ws_len = after_colon.len() - after_colon.trim_start().len();
            let val_pos = after_key + colon_rel + 1 + ws_len;
            if out.as_bytes().get(val_pos) == Some(&b'"') {
                let content_start = val_pos + 1;
                if let Some(end_quote_rel) = out[content_start..].find('"') {
                    let content_end = content_start + end_quote_rel;
                    if content_end > content_start && &out[content_start..content_end] != "***" {
                        out.replace_range(content_start..content_end, "***");
                        search_from = content_start + 4;
                        continue;
                    }
                    search_from = content_end + 1;
                    continue;
                }
            }
            search_from = val_pos.max(after_key);
        }
    }

    out
}

fn redact_url_userinfo(input: &str) -> String {
    let mut out = input.to_string();
    let mut search_from = 0usize;
    while search_from < out.len() {
        let Some(rel) = out[search_from..].find("://") else {
            break;
        };
        let auth_start = search_from + rel + 3;
        let rest = &out[auth_start..];
        let seg_end = rest
            .find(|c: char| {
                c.is_whitespace() || c == '/' || c == '?' || c == '#' || c == '"' || c == '\''
            })
            .unwrap_or(rest.len());
        let authority = &rest[..seg_end];
        if let Some(at_rel) = authority.rfind('@') {
            if authority[..at_rel].contains(':') {
                let end = auth_start + at_rel;
                out.replace_range(auth_start..end, "***");
                search_from = auth_start + 4;
                continue;
            }
        }
        search_from = auth_start + seg_end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_secrets_covers_multiple_occurrences_headers_json_and_urls() {
        let raw = "GET https://alice:s3cr3t@nas.local/dav?token=abc&token=def Authorization: Bearer xyz123 Cookie: __pus=111; __kp=222 {\"quark_cookie\":\"q999\",\"password\":\"p888\"}";
        let clean = redact_secrets(raw);
        assert!(!clean.contains("s3cr3t"));
        assert!(!clean.contains("abc"));
        assert!(!clean.contains("def"));
        assert!(!clean.contains("xyz123"));
        assert!(!clean.contains("__pus=111"));
        assert!(!clean.contains("q999"));
        assert!(!clean.contains("p888"));
        assert!(clean.contains("***@nas.local"));
    }
}
