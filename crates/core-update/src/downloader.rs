//! Streaming installer downloader with exact failure detection, automatic route fallback,
//! SHA-256 & magic-byte verification, cache hits, and atomic file replacement.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use core_model::{
    AppError, RouteAttemptRecord, UpdateAsset, UpdateDownloadProgress, UpdateDownloadRoute,
    UpdateDownloadState, UpdateFailureKind,
};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, Mutex as AsyncMutex, Notify};
use tracing::{debug, info, warn};

use crate::routes::{
    is_html_content_type, normalize_sha256_hex, validate_magic_bytes, validate_safe_asset_name,
    UpdateServiceConfig,
};

const STALE_PART_MAX_AGE: Duration = Duration::from_secs(3600);
const MAGIC_CHECK_PREFIX_LEN: usize = 32;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// Serializes final file replacement with user cancellation so a download can never both publish
/// a file to `final_path` and report `Cancelled`, and cancellation after commit atomically
/// observes the final `Completed` snapshot instead of an intermediate `Verifying` state (H03).
#[derive(Debug, Clone)]
pub(crate) enum CommitGateState {
    Active,
    Cancelled,
    Committed(Box<UpdateDownloadProgress>),
}

static DESTINATION_LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>> =
    OnceLock::new();
static ACTIVE_PART_PATHS: OnceLock<StdMutex<HashSet<PathBuf>>> = OnceLock::new();

fn destination_lock_for(final_path: &Path) -> Arc<AsyncMutex<()>> {
    let map = DESTINATION_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        guard
            .entry(final_path.to_path_buf())
            .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
    )
}

/// Own the partial path until publication. A detached blocking writer keeps this guard
/// even when the async consumer is aborted, and closes its file before unlinking it.
struct ActivePartGuard {
    path: PathBuf,
    published: bool,
}

impl ActivePartGuard {
    fn publish(mut self, destination: &Path, verified: bool) -> std::io::Result<()> {
        if verified {
            atomic_replace(&self.path, destination)?;
            self.published = true;
        } else {
            // Unverified direct downloads may only create a new file. Hard linking
            // refuses an existing destination without a check-then-replace race.
            std::fs::hard_link(&self.path, destination)?;
        }
        Ok(())
    }

    fn create(first: &Path) -> std::io::Result<(Self, File)> {
        // Restarting the manager can reuse a task id. Never truncate an existing file,
        // follow a symlink, or unlink another writer's staging file.
        let id = first
            .extension()
            .and_then(|v| v.to_str())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_default();
        let set = ACTIVE_PART_PATHS.get_or_init(|| StdMutex::new(HashSet::new()));
        for offset in 0..32 {
            let path = first.with_extension(id.wrapping_add(offset).to_string());
            match File::create_new(&path) {
                Ok(file) => {
                    set.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(path.clone());
                    return Ok((
                        Self {
                            path,
                            published: false,
                        },
                        file,
                    ));
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::AlreadyExists
                        && path.symlink_metadata().is_ok_and(|m| m.is_file()) =>
                {
                    continue
                }
                Err(err) => return Err(err),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "No free update staging path",
        ))
    }
}

impl Drop for ActivePartGuard {
    fn drop(&mut self) {
        let set = ACTIVE_PART_PATHS.get_or_init(|| StdMutex::new(HashSet::new()));
        let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
        if !self.published {
            let _ = std::fs::remove_file(&self.path);
        }
        guard.remove(&self.path);
    }
}

fn is_active_part_path(path: &Path) -> bool {
    let set = ACTIVE_PART_PATHS.get_or_init(|| StdMutex::new(HashSet::new()));
    let guard = set.lock().unwrap_or_else(|e| e.into_inner());
    guard.contains(path)
}

#[derive(Debug)]
struct AttemptFailure {
    kind: UpdateFailureKind,
    message: String,
}

#[derive(Debug)]
struct AttemptSuccess {
    completed_progress: UpdateDownloadProgress,
}

/// Downloads `asset` into `dest_dir/<asset.name>` using `selected_route` and its fallback chain.
///
/// Guarantees:
/// - `asset.name` is strictly validated against path traversal.
/// - `asset.download_url` is strictly validated against the repository allowlist.
/// - Third-party mirrors (`gh_proxy_com`, `gh_proxy_net`) are rejected when `asset.sha256` is
///   missing, falling back to `github_direct`.
/// - `github_direct` NEVER contacts any third-party proxy/mirror.
/// - Writes atomically via `<asset.name>.part.<task_id>` and cleans `.part` immediately on any
///   failure or cancellation.
/// - Immediately returns `Completed` (`cache_hit = true`) if `<dest_dir>/<asset.name>` already
///   exists and matches `asset.sha256` (and `asset.size` when `> 0`) + magic bytes.
#[allow(clippy::too_many_arguments)]
pub async fn download_asset_with_fallback<F>(
    config: &UpdateServiceConfig,
    asset: &UpdateAsset,
    dest_dir: &Path,
    selected_route: UpdateDownloadRoute,
    task_id: u64,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    on_progress: F,
) -> Result<UpdateDownloadProgress, AppError>
where
    F: Fn(UpdateDownloadProgress) + Send + Sync,
{
    let commit_gate = Arc::new(StdMutex::new(CommitGateState::Active));
    download_asset_with_fallback_and_gate(
        config,
        asset,
        dest_dir,
        selected_route,
        task_id,
        cancel_flag,
        cancel_notify,
        commit_gate,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn download_asset_with_fallback_and_gate<F>(
    config: &UpdateServiceConfig,
    asset: &UpdateAsset,
    dest_dir: &Path,
    selected_route: UpdateDownloadRoute,
    task_id: u64,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    commit_gate: Arc<StdMutex<CommitGateState>>,
    on_progress: F,
) -> Result<UpdateDownloadProgress, AppError>
where
    F: Fn(UpdateDownloadProgress) + Send + Sync,
{
    let safe_name = validate_safe_asset_name(&asset.name)?.to_string();
    config.validate_canonical_github_url(&asset.download_url)?;

    let expected_sha256 = match asset.sha256.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => Some(normalize_sha256_hex(raw)?),
        _ => None,
    };

    let final_path = dest_dir.join(&safe_name);
    let part_path = dest_dir.join(format!("{safe_name}.part.{task_id}"));

    // Serialize all concurrent jobs targeting the same final asset path (H02).
    let dest_lock = destination_lock_for(&final_path);
    let _dest_guard = tokio::select! {
        biased;
        _ = wait_cancelled(&cancel_flag, &cancel_notify) => {
            let cancelled = UpdateDownloadProgress {
                task_id,
                state: UpdateDownloadState::Cancelled,
                selected_route,
                active_route: selected_route,
                asset_name: safe_name,
                downloaded_bytes: 0,
                total_bytes: asset.size,
                speed_bytes_per_sec: 0,
                saved_path: None,
                computed_sha256: None,
                verified_sha256: None,
                cache_hit: false,
                status_message: "已取消下载".to_string(),
                error: None,
                attempts: Vec::new(),
            };
            on_progress(cancelled.clone());
            return Ok(cancelled);
        }
        guard = dest_lock.lock() => guard,
    };

    let dest_dir_owned = dest_dir.to_path_buf();
    let safe_name_for_prep = safe_name.clone();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        std::fs::create_dir_all(&dest_dir_owned).map_err(|e| {
            AppError::Storage(format!(
                "Failed to create update download directory '{}': {e}",
                dest_dir_owned.display()
            ))
        })?;
        cleanup_stale_part_files(&dest_dir_owned, &safe_name_for_prep);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Storage(format!("Download directory setup task failed: {e}")))??;

    let mut progress = UpdateDownloadProgress {
        task_id,
        state: UpdateDownloadState::Queued,
        selected_route,
        active_route: selected_route,
        asset_name: safe_name.clone(),
        downloaded_bytes: 0,
        total_bytes: asset.size,
        speed_bytes_per_sec: 0,
        saved_path: None,
        computed_sha256: None,
        verified_sha256: None,
        cache_hit: false,
        status_message: format!("准备通过 {} 下载...", selected_route.short_name()),
        error: None,
        attempts: Vec::new(),
    };
    on_progress(progress.clone());

    if cancel_flag.load(Ordering::SeqCst) {
        progress.state = UpdateDownloadState::Cancelled;
        progress.status_message = "已取消下载".to_string();
        on_progress(progress.clone());
        return Ok(progress);
    }

    // 1. Check verified local cache hit before touching the network.
    if let Some(ref expected) = expected_sha256 {
        let cache_path = final_path.clone();
        let cache_name = safe_name.clone();
        let expected_size = asset.size;
        let expected_hash = expected.clone();
        let cancel = cancel_flag.clone();
        let cache_hit = tokio::task::spawn_blocking(move || {
            let verify = |path: &Path| {
                verify_cached_file(path, &cache_name, expected_size, &expected_hash, &cancel)
            };
            if let Some(size) = verify(&cache_path) {
                return Some((size, None));
            }
            // A crash can leave a complete file between sync_all and atomic_replace.
            // Only accept an inactive regular file matching the currently trusted release.
            let parent = cache_path.parent()?;
            let prefix = format!("{cache_name}.part.");
            let parts = std::fs::read_dir(parent)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .filter(|path| owned_part(path, &prefix) && !is_active_part_path(path))
                .filter(|path| {
                    path.symlink_metadata().is_ok_and(|meta| {
                        meta.is_file() && (expected_size == 0 || meta.len() == expected_size)
                    })
                });
            for path in parts.take(4) {
                if let Some(size) = verify(&path) {
                    return Some((size, Some(path)));
                }
            }
            None
        })
        .await
        .ok()
        .flatten();

        if let Some((file_size, recovered_part)) = cache_hit {
            let mut completed = progress.clone();
            completed.state = UpdateDownloadState::Completed;
            completed.downloaded_bytes = file_size;
            completed.total_bytes = file_size;
            completed.speed_bytes_per_sec = 0;
            completed.saved_path = Some(final_path.to_string_lossy().into_owned());
            completed.computed_sha256 = Some(expected.clone());
            completed.verified_sha256 = Some(expected.clone());
            completed.cache_hit = true;
            completed.error = None;
            completed.status_message = if recovered_part.is_some() {
                "已恢复中断的安装包并通过 SHA-256 校验".into()
            } else {
                "安装包已就绪（已通过本地 SHA-256 校验）".into()
            };

            let committed = {
                let mut gate = commit_gate.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(*gate, CommitGateState::Cancelled) || cancel_flag.load(Ordering::SeqCst)
                {
                    *gate = CommitGateState::Cancelled;
                    false
                } else {
                    if let Some(path) = recovered_part {
                        atomic_replace(&path, &final_path)
                            .map_err(|err| AppError::Storage(format!("恢复安装包失败: {err}")))?;
                    }
                    *gate = CommitGateState::Committed(Box::new(completed.clone()));
                    true
                }
            };
            if !committed {
                progress.state = UpdateDownloadState::Cancelled;
                progress.status_message = "已取消下载".to_string();
                on_progress(progress.clone());
                return Ok(progress);
            }
            info!(
                target: "core_update",
                asset = %safe_name,
                bytes = file_size,
                "Update installer cache hit (verified SHA-256)"
            );
            on_progress(completed.clone());
            return Ok(completed);
        }
    }

    // 2. Iterate strictly through selected_route's fallback chain.
    let chain = selected_route.fallback_chain();
    for (idx, &route) in chain.iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            progress.state = UpdateDownloadState::Cancelled;
            progress.status_message = "已取消下载".to_string();
            on_progress(progress.clone());
            return Ok(progress);
        }

        progress.active_route = route;
        progress.downloaded_bytes = 0;
        progress.total_bytes = asset.size;
        progress.speed_bytes_per_sec = 0;

        // Security guard: refuse unverified third-party mirrors when SHA-256 is absent.
        if route.is_third_party_mirror() && expected_sha256.is_none() {
            let msg = format!(
                "{} 缺少 SHA-256 校验值，已拒绝未校验的第三方镜像",
                route.short_name()
            );
            warn!(target: "core_update", route = route.as_str(), "{msg}");
            progress.attempts.push(RouteAttemptRecord {
                route,
                succeeded: false,
                failure_kind: Some(UpdateFailureKind::VerificationFailed),
                message: msg,
                elapsed_ms: 0,
            });
            if let Some(&next_route) = chain.get(idx + 1) {
                progress.state = UpdateDownloadState::SwitchingRoute;
                progress.active_route = next_route;
                progress.status_message = format!(
                    "{} 无法校验完整性，正在切换至 {}...",
                    route.short_name(),
                    next_route.short_name()
                );
                on_progress(progress.clone());
            }
            continue;
        }

        let attempt_start = Instant::now();
        let attempt_res = download_single_attempt(
            config,
            route,
            asset,
            &safe_name,
            expected_sha256.as_deref(),
            &part_path,
            &final_path,
            attempt_start,
            &cancel_flag,
            &cancel_notify,
            &commit_gate,
            &mut progress,
            &on_progress,
        )
        .await;

        let elapsed_ms = attempt_start.elapsed().as_millis() as u64;

        match attempt_res {
            Ok(success) => {
                progress = success.completed_progress;
                on_progress(progress.clone());
                return Ok(progress);
            }
            Err(failure) => {
                if failure.kind == UpdateFailureKind::Cancelled {
                    progress.state = UpdateDownloadState::Cancelled;
                    progress.speed_bytes_per_sec = 0;
                    progress.error = None;
                    progress.status_message = "已取消下载".to_string();
                    on_progress(progress.clone());
                    return Ok(progress);
                }

                warn!(
                    target: "core_update",
                    route = route.as_str(),
                    kind = ?failure.kind,
                    elapsed_ms,
                    error = %failure.message,
                    "Update download attempt failed"
                );
                progress.attempts.push(RouteAttemptRecord {
                    route,
                    succeeded: false,
                    failure_kind: Some(failure.kind),
                    message: failure.message.clone(),
                    elapsed_ms,
                });

                // Local filesystem errors won't be solved by trying another mirror.
                if failure.kind == UpdateFailureKind::IoError {
                    progress.state = UpdateDownloadState::Failed;
                    progress.speed_bytes_per_sec = 0;
                    progress.error = Some(failure.message.clone());
                    progress.status_message = format!("本地存储写入失败：{}", failure.message);
                    on_progress(progress.clone());
                    return Err(AppError::Storage(failure.message));
                }

                if let Some(&next_route) = chain.get(idx + 1) {
                    progress.state = UpdateDownloadState::SwitchingRoute;
                    progress.active_route = next_route;
                    progress.downloaded_bytes = 0;
                    progress.speed_bytes_per_sec = 0;
                    progress.status_message = format!(
                        "{} {}，正在切换至 {}...",
                        route.short_name(),
                        failure_label_zh(failure.kind),
                        next_route.short_name()
                    );
                    on_progress(progress.clone());
                }
            }
        }
    }

    let summary = build_failure_summary(&progress.attempts);
    progress.state = UpdateDownloadState::Failed;
    progress.speed_bytes_per_sec = 0;
    progress.error = Some(summary.clone());
    progress.status_message = format!("下载失败：{summary}");
    on_progress(progress.clone());
    Err(AppError::Network(summary))
}

#[allow(clippy::too_many_arguments)]
async fn download_single_attempt<F>(
    config: &UpdateServiceConfig,
    route: UpdateDownloadRoute,
    asset: &UpdateAsset,
    safe_name: &str,
    expected_sha256: Option<&str>,
    part_path: &Path,
    final_path: &Path,
    attempt_start: Instant,
    cancel_flag: &Arc<AtomicBool>,
    cancel_notify: &Arc<Notify>,
    commit_gate: &Arc<StdMutex<CommitGateState>>,
    progress: &mut UpdateDownloadProgress,
    on_progress: &F,
) -> Result<AttemptSuccess, AttemptFailure>
where
    F: Fn(UpdateDownloadProgress) + Send + Sync,
{
    let req_url = config
        .build_route_url(route, &asset.download_url)
        .map_err(|e| AttemptFailure {
            kind: UpdateFailureKind::HttpError,
            message: e.to_string(),
        })?;

    // Disable transparent compression so downloaded bytes match Content-Length & SHA-256 exactly.
    let client = config
        .build_http_client(route, true, true)
        .map_err(|e| AttemptFailure {
            kind: UpdateFailureKind::HttpError,
            message: e.to_string(),
        })?;

    progress.state = UpdateDownloadState::Downloading;
    progress.active_route = route;
    progress.status_message = format!("正在连接 {}...", route.short_name());
    on_progress(progress.clone());

    let send_fut = client
        .get(&req_url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send();

    let mut resp = tokio::select! {
        biased;
        _ = wait_cancelled(cancel_flag, cancel_notify) => {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::Cancelled,
                message: "已取消下载".to_string(),
            });
        }
        res = tokio::time::timeout(config.header_timeout, send_fut) => {
            match res {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let kind = if e.is_timeout() {
                        UpdateFailureKind::Timeout
                    } else {
                        UpdateFailureKind::HttpError
                    };
                    return Err(AttemptFailure {
                        kind,
                        message: format!("连接/请求失败 [{}]", core_network::error_kind(&e)),
                    });
                }
                Err(_) => {
                    return Err(AttemptFailure {
                        kind: UpdateFailureKind::Timeout,
                        message: format!("响应头超时（超过 {} 秒）", config.header_timeout.as_secs()),
                    });
                }
            }
        }
    };

    let status = resp.status();
    if !status.is_success() {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::HttpError,
            message: format!("服务器返回 HTTP {}", status.as_u16()),
        });
    }

    if let Some(ct) = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        if is_html_content_type(ct) {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::HttpError,
                message: format!("返回了 HTML 页面 ({ct}) 而非安装包"),
            });
        }
    }

    let content_length = resp.content_length();
    if asset.size > 0 {
        if let Some(cl) = content_length {
            if cl != asset.size {
                return Err(AttemptFailure {
                    kind: UpdateFailureKind::Stalled,
                    message: format!(
                        "响应长度与预期不符：预期 {} 字节，Content-Length 为 {} 字节",
                        asset.size, cl
                    ),
                });
            }
        }
    }

    let total_bytes = content_length.unwrap_or(asset.size);
    progress.total_bytes = total_bytes;
    progress.downloaded_bytes = 0;
    progress.status_message = format!("正在通过 {} 下载...", route.short_name());
    on_progress(progress.clone());

    // Spawn dedicated blocking disk + SHA-256 writer so Tokio workers never block on disk I/O
    // and the file handle is guaranteed closed before any rename/remove (critical on Windows).
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(8);
    let writer_part_path = part_path.to_path_buf();
    let writer_handle = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let (part, file) = ActivePartGuard::create(&writer_part_path)
            .map_err(|e| format!("无法创建临时文件 '{}': {e}", writer_part_path.display()))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;

        while let Some(chunk) = rx.blocking_recv() {
            writer
                .write_all(&chunk)
                .map_err(|e| format!("写入临时文件失败: {e}"))?;
            hasher.update(&chunk);
            written += chunk.len() as u64;
        }

        writer
            .flush()
            .map_err(|e| format!("刷新临时文件缓冲区失败: {e}"))?;
        let inner = writer
            .into_inner()
            .map_err(|e| format!("关闭临时文件缓冲区失败: {}", e.error()))?;
        inner
            .sync_all()
            .map_err(|e| format!("同步临时文件失败: {e}"))?;
        drop(inner);

        let digest = hasher.finalize();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        Ok((written, hex, part))
    });

    let mut downloaded_bytes: u64 = 0;
    let mut head_buf: Vec<u8> = Vec::with_capacity(MAGIC_CHECK_PREFIX_LEN);
    let mut magic_checked_early = false;
    let start_instant = Instant::now();
    let mut last_emit = Instant::now();
    let mut last_speed_instant = Instant::now();
    let mut last_speed_bytes: u64 = 0;

    let stream_res: Result<(), AttemptFailure> = loop {
        let chunk_outcome = tokio::select! {
            biased;
            _ = wait_cancelled(cancel_flag, cancel_notify) => {
                break Err(AttemptFailure {
                    kind: UpdateFailureKind::Cancelled,
                    message: "已取消下载".to_string(),
                });
            }
            res = tokio::time::timeout(config.stall_timeout, resp.chunk()) => res,
        };

        let chunk = match chunk_outcome {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) => break Ok(()),
            Ok(Err(e)) => {
                break Err(AttemptFailure {
                    kind: UpdateFailureKind::Stalled,
                    message: format!("下载流中断 [{}]", core_network::error_kind(&e)),
                });
            }
            Err(_) => {
                break Err(AttemptFailure {
                    kind: UpdateFailureKind::Stalled,
                    message: format!(
                        "下载断流（超过 {} 秒无数据到达）",
                        config.stall_timeout.as_secs()
                    ),
                });
            }
        };

        if chunk.is_empty() {
            continue;
        }

        if head_buf.len() < MAGIC_CHECK_PREFIX_LEN {
            let need = MAGIC_CHECK_PREFIX_LEN - head_buf.len();
            let take = need.min(chunk.len());
            head_buf.extend_from_slice(&chunk[..take]);
            if head_buf.len() >= MAGIC_CHECK_PREFIX_LEN && !magic_checked_early {
                magic_checked_early = true;
                if let Err(msg) = validate_magic_bytes(safe_name, &head_buf) {
                    break Err(AttemptFailure {
                        kind: UpdateFailureKind::VerificationFailed,
                        message: msg,
                    });
                }
            }
        }

        downloaded_bytes += chunk.len() as u64;
        if let Some(cl) = content_length {
            if downloaded_bytes > cl {
                break Err(AttemptFailure {
                    kind: UpdateFailureKind::Stalled,
                    message: format!(
                        "下载字节数超出 Content-Length（已收 {} / 预期 {}）",
                        downloaded_bytes, cl
                    ),
                });
            }
        }
        if asset.size > 0 && downloaded_bytes > asset.size {
            break Err(AttemptFailure {
                kind: UpdateFailureKind::Stalled,
                message: format!(
                    "下载字节数超出预期文件大小（已收 {} / 预期 {}）",
                    downloaded_bytes, asset.size
                ),
            });
        }

        if tx.send(chunk.to_vec()).await.is_err() {
            break Err(AttemptFailure {
                kind: UpdateFailureKind::IoError,
                message: "本地文件写入任务异常中止".to_string(),
            });
        }

        let now = Instant::now();
        if now.duration_since(last_emit) >= PROGRESS_EMIT_INTERVAL {
            let speed_elapsed = now.duration_since(last_speed_instant);
            let speed = if speed_elapsed >= Duration::from_millis(200) {
                let delta_bytes = downloaded_bytes.saturating_sub(last_speed_bytes);
                last_speed_instant = now;
                last_speed_bytes = downloaded_bytes;
                ((delta_bytes as f64) / speed_elapsed.as_secs_f64()) as u64
            } else {
                let total_elapsed = now.duration_since(start_instant).as_secs_f64();
                if total_elapsed > 0.0 {
                    ((downloaded_bytes as f64) / total_elapsed) as u64
                } else {
                    0
                }
            };
            progress.downloaded_bytes = downloaded_bytes;
            progress.speed_bytes_per_sec = speed;
            on_progress(progress.clone());
            last_emit = now;
        }
    };

    // Always close the channel and wait for the writer task to drop its File handle!
    drop(tx);
    let writer_outcome = writer_handle.await;

    // If streaming failed with IoError (e.g., tx.send broke because the writer task errored on
    // File::create or write_all), surface the real underlying I/O error from writer_outcome.
    if let Err(err) = stream_res {
        if err.kind == UpdateFailureKind::IoError {
            match writer_outcome {
                Ok(Err(io_msg)) => {
                    return Err(AttemptFailure {
                        kind: UpdateFailureKind::IoError,
                        message: io_msg,
                    });
                }
                Err(join_err) => {
                    return Err(AttemptFailure {
                        kind: UpdateFailureKind::IoError,
                        message: format!("文件写入任务崩溃: {join_err}"),
                    });
                }
                Ok(Ok(_)) => return Err(err),
            }
        }
        return Err(err);
    }

    let (written_bytes, actual_sha256, part) = match writer_outcome {
        Ok(Ok(res)) => res,
        Ok(Err(io_msg)) => {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::IoError,
                message: io_msg,
            });
        }
        Err(join_err) => {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::IoError,
                message: format!("文件写入任务崩溃: {join_err}"),
            });
        }
    };

    if cancel_flag.load(Ordering::SeqCst) {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::Cancelled,
            message: "已取消下载".to_string(),
        });
    }

    // Verify full size (detects premature EOF / truncation).
    if downloaded_bytes == 0 {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::Stalled,
            message: "下载内容为空（0 字节）".to_string(),
        });
    }
    if let Some(cl) = content_length {
        if downloaded_bytes != cl {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::Stalled,
                message: format!(
                    "下载断流截断：预期 {} 字节，实际仅接收 {} 字节",
                    cl, downloaded_bytes
                ),
            });
        }
    }
    if asset.size > 0 && downloaded_bytes != asset.size {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::Stalled,
            message: format!(
                "文件大小不匹配：预期 {} 字节，实际接收 {} 字节",
                asset.size, downloaded_bytes
            ),
        });
    }
    if written_bytes != downloaded_bytes {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::IoError,
            message: format!(
                "磁盘写入不完整：接收 {} 字节，写入 {} 字节",
                downloaded_bytes, written_bytes
            ),
        });
    }

    // Verification stage: final magic-byte check (for files < 32 bytes) + SHA-256 check.
    progress.state = UpdateDownloadState::Verifying;
    progress.downloaded_bytes = downloaded_bytes;
    progress.total_bytes = downloaded_bytes;
    progress.speed_bytes_per_sec = 0;
    progress.status_message = "正在校验安装包完整性...".to_string();
    on_progress(progress.clone());

    if let Err(msg) = validate_magic_bytes(safe_name, &head_buf) {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::VerificationFailed,
            message: msg,
        });
    }

    let verified_sha256 = if let Some(expected) = expected_sha256 {
        if actual_sha256 != expected {
            return Err(AttemptFailure {
                kind: UpdateFailureKind::VerificationFailed,
                message: format!(
                    "SHA-256 校验不通过（预期 {}，实际 {}）",
                    expected, actual_sha256
                ),
            });
        }
        Some(actual_sha256.clone())
    } else {
        None
    };

    // Build the exact terminal Completed snapshot BEFORE committing so `cancel_download`
    // racing right after `atomic_replace` atomically receives Completed instead of Verifying (H03).
    let is_verified = verified_sha256.is_some();
    let mut completed_snapshot = progress.clone();
    completed_snapshot.attempts.push(RouteAttemptRecord {
        route,
        succeeded: true,
        failure_kind: None,
        message: if is_verified {
            "下载并校验完成".to_string()
        } else {
            "直连下载完成（缺少预期 SHA-256，未校验）".to_string()
        },
        elapsed_ms: attempt_start.elapsed().as_millis() as u64,
    });
    completed_snapshot.state = UpdateDownloadState::Completed;
    completed_snapshot.active_route = route;
    completed_snapshot.downloaded_bytes = downloaded_bytes;
    completed_snapshot.total_bytes = downloaded_bytes;
    completed_snapshot.speed_bytes_per_sec = 0;
    completed_snapshot.saved_path = Some(final_path.to_string_lossy().into_owned());
    completed_snapshot.computed_sha256 = Some(actual_sha256.clone());
    completed_snapshot.verified_sha256 = verified_sha256.clone();
    completed_snapshot.cache_hit = false;
    completed_snapshot.error = None;
    completed_snapshot.status_message = if is_verified {
        format!(
            "下载完成并已通过 SHA-256 校验（线路：{}）",
            route.short_name()
        )
    } else {
        format!(
            "下载完成（线路：{} · 缺少官方 SHA-256 清单，未执行校验）",
            route.short_name()
        )
    };

    // Atomic replacement serialized with cancellation via `commit_gate` (H03):
    // either cancellation wins (and `.part` is removed without touching `final_path`),
    // or atomic replacement commits and immediately stores `completed_snapshot` inside the gate.
    let dst = final_path.to_path_buf();
    let gate_ref = Arc::clone(commit_gate);
    let cancel_ref = Arc::clone(cancel_flag);
    let snap_for_gate = completed_snapshot.clone();
    let commit_outcome = tokio::task::spawn_blocking(move || -> Result<bool, std::io::Error> {
        let mut gate = gate_ref.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*gate, CommitGateState::Cancelled) || cancel_ref.load(Ordering::SeqCst) {
            *gate = CommitGateState::Cancelled;
            return Ok(false);
        }
        part.publish(&dst, is_verified)?;
        *gate = CommitGateState::Committed(Box::new(snap_for_gate));
        Ok(true)
    })
    .await
    .map_err(|e| AttemptFailure {
        kind: UpdateFailureKind::IoError,
        message: format!("原子重命名任务失败: {e}"),
    })?
    .map_err(|e| AttemptFailure {
        kind: UpdateFailureKind::IoError,
        message: format!("保存安装包失败: {e}"),
    })?;

    if !commit_outcome {
        return Err(AttemptFailure {
            kind: UpdateFailureKind::Cancelled,
            message: "已取消下载".to_string(),
        });
    }

    debug!(
        target: "core_update",
        route = route.as_str(),
        bytes = downloaded_bytes,
        computed_sha256 = %actual_sha256,
        verified = verified_sha256.is_some(),
        path = %final_path.display(),
        "Installer download committed atomically"
    );

    Ok(AttemptSuccess {
        completed_progress: completed_snapshot,
    })
}

async fn wait_cancelled(cancel_flag: &AtomicBool, cancel_notify: &Notify) {
    if cancel_flag.load(Ordering::SeqCst) {
        return;
    }
    loop {
        let notified = cancel_notify.notified();
        if cancel_flag.load(Ordering::SeqCst) {
            return;
        }
        notified.await;
        if cancel_flag.load(Ordering::SeqCst) {
            return;
        }
    }
}

/// Re-check the installer immediately before a user-initiated OS handoff. Accept only
/// the trusted in-memory progress snapshot produced by this downloader. This checks the
/// current file contents without executing anything or trusting a local checksum file.
pub async fn verify_downloaded_installer(
    progress: &UpdateDownloadProgress,
) -> Result<(), AppError> {
    let invalid = || AppError::ConfigParse("安装包缺少完整的可信校验记录，请重新下载".into());
    if progress.state != UpdateDownloadState::Completed
        || progress.total_bytes == 0
        || progress.total_bytes != progress.downloaded_bytes
    {
        return Err(invalid());
    }
    let name = validate_safe_asset_name(&progress.asset_name)?.to_owned();
    let path = PathBuf::from(progress.saved_path.as_deref().ok_or_else(invalid)?);
    if path.file_name().and_then(|file| file.to_str()) != Some(name.as_str()) {
        return Err(invalid());
    }
    let expected = normalize_sha256_hex(progress.verified_sha256.as_deref().ok_or_else(invalid)?)?;
    if !progress
        .computed_sha256
        .as_deref()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(&expected))
    {
        return Err(invalid());
    }

    let size = progress.total_bytes;
    tokio::task::spawn_blocking(move || {
        verify_cached_file(&path, &name, size, &expected, &AtomicBool::new(false))
            .map(|_| ())
            .ok_or_else(|| AppError::Storage("安装包缺失或内容已变化，请重新下载".into()))
    })
    .await
    .map_err(|_| AppError::Storage("安装包校验任务中断，请重试".into()))?
}

fn verify_cached_file(
    path: &Path,
    asset_name: &str,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    if file_len == 0 || (expected_size > 0 && file_len != expected_size) {
        return None;
    }

    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut head = Vec::with_capacity(MAGIC_CHECK_PREFIX_LEN);
    let mut total: u64 = 0;

    loop {
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        if head.len() < MAGIC_CHECK_PREFIX_LEN {
            let take = (MAGIC_CHECK_PREFIX_LEN - head.len()).min(n);
            head.extend_from_slice(&buf[..take]);
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }

    if total != file_len {
        return None;
    }
    if validate_magic_bytes(asset_name, &head).is_err() {
        return None;
    }

    let digest = hasher.finalize();
    let actual_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if actual_hex == expected_sha256 {
        Some(file_len)
    } else {
        None
    }
}

/// Cleans up ONLY owned, inactive, expired `<safe_asset_name>.part.<numeric_task_id>` files.
/// Never touches unrelated files containing `.part.`, never deletes active writers, and never
/// removes fresh sibling parts (H02).
fn cleanup_stale_part_files(dest_dir: &Path, safe_asset_name: &str) {
    let prefix = format!("{safe_asset_name}.part.");
    let now = SystemTime::now();
    let Ok(entries) = std::fs::read_dir(dest_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !owned_part(&path, &prefix) || is_active_part_path(&path) {
            continue;
        }
        let is_expired = entry
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|mtime| now.duration_since(mtime).ok())
            .map(|age| age >= STALE_PART_MAX_AGE)
            .unwrap_or(false);

        if is_expired {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn owned_part(path: &Path, prefix: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(prefix))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn atomic_replace(part_path: &Path, final_path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }
        let src: Vec<u16> = part_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst: Vec<u16> = final_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Single atomic replacement on NTFS: preserves existing `final_path` if replacement fails!
        let ok = unsafe {
            MoveFileExW(
                src.as_ptr(),
                dst.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(part_path, final_path)
    }
}

fn failure_label_zh(kind: UpdateFailureKind) -> &'static str {
    match kind {
        UpdateFailureKind::HttpError => "请求失败",
        UpdateFailureKind::Timeout => "连接超时",
        UpdateFailureKind::Stalled => "下载断流",
        UpdateFailureKind::VerificationFailed => "校验不通过",
        UpdateFailureKind::Cancelled => "已取消",
        UpdateFailureKind::IoError => "写入失败",
    }
}

fn build_failure_summary(attempts: &[RouteAttemptRecord]) -> String {
    if attempts.is_empty() {
        return "没有可用的下载线路".to_string();
    }
    attempts
        .iter()
        .map(|a| format!("{}({})", a.route.short_name(), a.message))
        .collect::<Vec<_>>()
        .join("；")
}
