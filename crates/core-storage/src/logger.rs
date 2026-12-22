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

    /// Reads up to the last `max_lines` entries from the active log file.
    pub fn read_recent(&self, max_lines: usize) -> Result<Vec<String>, AppError> {
        let path = self.log_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let content = fs::read_to_string(&path)
            .map_err(|e| AppError::Storage(format!("Failed to read log file: {e}")))?;
        let lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
        let start = lines.len().saturating_sub(max_lines);
        Ok(lines[start..].to_vec())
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
            let _ = fs::rename(src, dst);
        }
    }

    if inner.path.exists() {
        let _ = fs::rename(&inner.path, rotated_path(&inner.path, 1));
    }
    Ok(())
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    PathBuf::from(format!("{}.{index}", base.display()))
}

/// Best-effort redaction for common credential patterns in error messages.
fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for needle in ["password=", "token=", "authorization:", "passwd="] {
        let lower = out.to_ascii_lowercase();
        if let Some(pos) = lower.find(needle) {
            let val_start = pos + needle.len();
            let val_end = out[val_start..]
                .find(|c: char| c.is_whitespace() || c == '&' || c == ';')
                .map(|off| val_start + off)
                .unwrap_or(out.len());
            out.replace_range(val_start..val_end, "***");
        }
    }
    out
}
