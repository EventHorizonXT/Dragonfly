//! Background update download task manager (`start` / `poll` / `cancel`) shared by
//! `OmniBoxCore` and C-ABI hosts.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};

use core_model::{
    AppError, UpdateAsset, UpdateDownloadProgress, UpdateDownloadRoute, UpdateDownloadState,
};
use tokio::sync::Notify;

use crate::downloader::{download_asset_with_fallback_and_gate, CommitGateState};
use crate::routes::{normalize_sha256_hex, validate_safe_asset_name, UpdateServiceConfig};

const MAX_RETAINED_TASKS: usize = 64;

struct ManagedDownload {
    progress: UpdateDownloadProgress,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    commit_gate: Arc<StdMutex<CommitGateState>>,
}

/// Manages concurrent background installer download tasks keyed by monotonic `task_id`.
pub struct UpdateDownloadManager {
    config: UpdateServiceConfig,
    next_task_id: AtomicU64,
    tasks: Arc<RwLock<HashMap<u64, ManagedDownload>>>,
}

impl Default for UpdateDownloadManager {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateDownloadManager {
    /// Creates a download manager using the production [`UpdateServiceConfig::default()`].
    pub fn new() -> Self {
        Self::with_config(UpdateServiceConfig::default())
    }

    /// Creates a download manager with a custom [`UpdateServiceConfig`] (primarily for tests).
    pub fn with_config(config: UpdateServiceConfig) -> Self {
        Self {
            config,
            next_task_id: AtomicU64::new(0),
            tasks: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Returns the active [`UpdateServiceConfig`].
    pub fn config(&self) -> &UpdateServiceConfig {
        &self.config
    }

    /// Validates `asset` and spawns a background download task on the current Tokio runtime,
    /// immediately returning the initial [`UpdateDownloadProgress`] snapshot (with `task_id`).
    pub fn start_download(
        &self,
        asset: UpdateAsset,
        dest_dir: PathBuf,
        selected_route: UpdateDownloadRoute,
    ) -> Result<UpdateDownloadProgress, AppError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|_| {
            AppError::Network("UpdateDownloadManager requires an active Tokio runtime".into())
        })?;
        self.start_download_on(&handle, asset, dest_dir, selected_route)
    }

    /// Same as [`Self::start_download`], spawning on an explicit Tokio runtime handle.
    pub fn start_download_on(
        &self,
        handle: &tokio::runtime::Handle,
        asset: UpdateAsset,
        dest_dir: PathBuf,
        selected_route: UpdateDownloadRoute,
    ) -> Result<UpdateDownloadProgress, AppError> {
        self.start_download_on_with_callback(handle, asset, dest_dir, selected_route, |_| {})
    }

    /// Same as [`Self::start_download_on`], additionally invoking `on_progress` with every
    /// commit-gate-validated progress snapshot so UIs stay strictly synchronized with cancellation
    /// and atomic replacement outcomes (H03).
    pub fn start_download_on_with_callback<F>(
        &self,
        handle: &tokio::runtime::Handle,
        asset: UpdateAsset,
        dest_dir: PathBuf,
        selected_route: UpdateDownloadRoute,
        on_progress: F,
    ) -> Result<UpdateDownloadProgress, AppError>
    where
        F: Fn(UpdateDownloadProgress) + Send + Sync + 'static,
    {
        let safe_name = validate_safe_asset_name(&asset.name)?.to_string();
        self.config
            .validate_canonical_github_url(&asset.download_url)?;
        if let Some(raw_sha) = asset.sha256.as_deref().map(str::trim) {
            if !raw_sha.is_empty() {
                normalize_sha256_hex(raw_sha)?;
            }
        }
        if dest_dir.as_os_str().is_empty() {
            return Err(AppError::ConfigParse(
                "Update download destination directory cannot be empty".into(),
            ));
        }

        let task_id = self.next_task_id.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_notify = Arc::new(Notify::new());
        let commit_gate = Arc::new(StdMutex::new(CommitGateState::Active));

        let initial = UpdateDownloadProgress {
            task_id,
            state: UpdateDownloadState::Queued,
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
            status_message: format!("准备通过 {} 下载...", selected_route.short_name()),
            error: None,
            attempts: Vec::new(),
        };

        {
            let mut map = self
                .tasks
                .write()
                .map_err(|_| AppError::Storage("Update task map lock poisoned".into()))?;
            if map.len() >= MAX_RETAINED_TASKS {
                let removable: Vec<u64> = map
                    .iter()
                    .filter(|(_, entry)| is_terminal(entry.progress.state))
                    .map(|(&id, _)| id)
                    .collect();
                for id in removable {
                    map.remove(&id);
                }
            }
            map.insert(
                task_id,
                ManagedDownload {
                    progress: initial.clone(),
                    cancel_flag: Arc::clone(&cancel_flag),
                    cancel_notify: Arc::clone(&cancel_notify),
                    commit_gate: Arc::clone(&commit_gate),
                },
            );
        }

        let tasks_ref = Arc::clone(&self.tasks);
        let config = self.config.clone();
        let cb = Arc::new(on_progress);
        handle.spawn(async move {
            let tasks_cb = Arc::clone(&tasks_ref);
            let cb_snap = Arc::clone(&cb);
            let result = download_asset_with_fallback_and_gate(
                &config,
                &asset,
                &dest_dir,
                selected_route,
                task_id,
                Arc::clone(&cancel_flag),
                Arc::clone(&cancel_notify),
                Arc::clone(&commit_gate),
                move |snapshot| {
                    let applied = if let Ok(mut map) = tasks_cb.write() {
                        if let Some(entry) = map.get_mut(&task_id) {
                            apply_progress_snapshot(entry, snapshot);
                            Some(entry.progress.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(effective) = applied {
                        cb_snap(effective);
                    }
                },
            )
            .await;

            // Ensure terminal error is captured even if failure happened before first callback,
            // without overwriting a user-initiated Cancelled or Committed state.
            if let Err(err) = result {
                let applied = if let Ok(mut map) = tasks_ref.write() {
                    if let Some(entry) = map.get_mut(&task_id) {
                        apply_terminal_error(entry, err.to_string());
                        Some(entry.progress.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(effective) = applied {
                    cb(effective);
                }
            }
        });

        Ok(initial)
    }

    /// Polls the current [`UpdateDownloadProgress`] snapshot for `task_id`.
    pub fn poll_download(&self, task_id: u64) -> Result<UpdateDownloadProgress, AppError> {
        let map = self
            .tasks
            .read()
            .map_err(|_| AppError::Storage("Update task map lock poisoned".into()))?;
        map.get(&task_id)
            .map(|entry| entry.progress.clone())
            .ok_or_else(|| {
                AppError::ConfigParse(format!("Unknown update download task_id {task_id}"))
            })
    }

    /// Cancels an active download task (deleting its `.part` file asynchronously) and returns the
    /// updated [`UpdateDownloadProgress`] snapshot.
    pub fn cancel_download(&self, task_id: u64) -> Result<UpdateDownloadProgress, AppError> {
        let mut map = self
            .tasks
            .write()
            .map_err(|_| AppError::Storage("Update task map lock poisoned".into()))?;
        let entry = map.get_mut(&task_id).ok_or_else(|| {
            AppError::ConfigParse(format!("Unknown update download task_id {task_id}"))
        })?;

        if !is_terminal(entry.progress.state) {
            let mut gate = entry.commit_gate.lock().unwrap_or_else(|e| e.into_inner());
            if let CommitGateState::Committed(ref completed) = *gate {
                // Commit already atomically published the final file; publish & return the exact
                // terminal Completed snapshot so callers never stop on Verifying (H03).
                let done = (**completed).clone();
                entry.progress = done.clone();
                return Ok(done);
            }
            *gate = CommitGateState::Cancelled;
            drop(gate);
            entry.cancel_flag.store(true, Ordering::SeqCst);
            entry.cancel_notify.notify_waiters();
            entry.progress.state = UpdateDownloadState::Cancelled;
            entry.progress.speed_bytes_per_sec = 0;
            entry.progress.error = None;
            entry.progress.status_message = "已取消下载".to_string();
        }
        Ok(entry.progress.clone())
    }
}

fn apply_progress_snapshot(entry: &mut ManagedDownload, snapshot: UpdateDownloadProgress) {
    let gate_guard = entry.commit_gate.lock().unwrap_or_else(|e| e.into_inner());
    match &*gate_guard {
        CommitGateState::Committed(done) => {
            entry.progress = (**done).clone();
            return;
        }
        CommitGateState::Cancelled if snapshot.state != UpdateDownloadState::Cancelled => {
            return;
        }
        _ => {}
    }
    drop(gate_guard);
    // Never overwrite a user-initiated Cancelled state with any other state
    // (including a final-ms Completed or Failed race).
    if entry.cancel_flag.load(Ordering::SeqCst) && snapshot.state != UpdateDownloadState::Cancelled
    {
        return;
    }
    entry.progress = snapshot;
}

fn apply_terminal_error(entry: &mut ManagedDownload, err_msg: String) {
    let gate_is_active = matches!(
        *entry.commit_gate.lock().unwrap_or_else(|e| e.into_inner()),
        CommitGateState::Active
    );
    if gate_is_active
        && !entry.cancel_flag.load(Ordering::SeqCst)
        && !is_terminal(entry.progress.state)
    {
        entry.progress.state = UpdateDownloadState::Failed;
        entry.progress.speed_bytes_per_sec = 0;
        entry.progress.error = Some(err_msg.clone());
        entry.progress.status_message = format!("下载失败：{err_msg}");
    }
}

fn is_terminal(state: UpdateDownloadState) -> bool {
    matches!(
        state,
        UpdateDownloadState::Completed
            | UpdateDownloadState::Failed
            | UpdateDownloadState::Cancelled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_state_never_flips_to_completed_or_failed() {
        let mut entry = ManagedDownload {
            progress: UpdateDownloadProgress {
                task_id: 1,
                state: UpdateDownloadState::Cancelled,
                status_message: "已取消下载".into(),
                ..UpdateDownloadProgress::default()
            },
            cancel_flag: Arc::new(AtomicBool::new(true)),
            cancel_notify: Arc::new(Notify::new()),
            commit_gate: Arc::new(StdMutex::new(CommitGateState::Cancelled)),
        };

        // Racing Completed snapshot must be ignored
        apply_progress_snapshot(
            &mut entry,
            UpdateDownloadProgress {
                task_id: 1,
                state: UpdateDownloadState::Completed,
                saved_path: Some("/tmp/file.apk".into()),
                ..UpdateDownloadProgress::default()
            },
        );
        assert_eq!(entry.progress.state, UpdateDownloadState::Cancelled);
        assert!(entry.progress.saved_path.is_none());

        // Racing Failed snapshot must be ignored
        apply_progress_snapshot(
            &mut entry,
            UpdateDownloadProgress {
                task_id: 1,
                state: UpdateDownloadState::Failed,
                error: Some("boom".into()),
                ..UpdateDownloadProgress::default()
            },
        );
        assert_eq!(entry.progress.state, UpdateDownloadState::Cancelled);
        assert!(entry.progress.error.is_none());

        // Terminal error fallback must also preserve Cancelled
        apply_terminal_error(&mut entry, "late error".into());
        assert_eq!(entry.progress.state, UpdateDownloadState::Cancelled);
        assert!(entry.progress.error.is_none());
    }

    #[test]
    fn committed_download_wins_over_late_cancel() {
        let committed_snap = UpdateDownloadProgress {
            task_id: 2,
            state: UpdateDownloadState::Completed,
            saved_path: Some("/tmp/final.dmg".into()),
            computed_sha256: Some("abc".into()),
            verified_sha256: Some("abc".into()),
            ..UpdateDownloadProgress::default()
        };
        let mgr = UpdateDownloadManager::new();
        {
            let mut map = mgr.tasks.write().unwrap();
            map.insert(
                2,
                ManagedDownload {
                    progress: UpdateDownloadProgress {
                        task_id: 2,
                        state: UpdateDownloadState::Verifying,
                        ..UpdateDownloadProgress::default()
                    },
                    cancel_flag: Arc::new(AtomicBool::new(false)),
                    cancel_notify: Arc::new(Notify::new()),
                    commit_gate: Arc::new(StdMutex::new(CommitGateState::Committed(Box::new(
                        committed_snap.clone(),
                    )))),
                },
            );
        }
        // H03: cancel_download racing right after atomic commit MUST atomically return Completed,
        // NEVER the stale Verifying snapshot!
        let outcome = mgr.cancel_download(2).unwrap();
        assert_eq!(outcome.state, UpdateDownloadState::Completed);
        assert_eq!(outcome.saved_path.as_deref(), Some("/tmp/final.dmg"));
        assert_eq!(outcome.verified_sha256.as_deref(), Some("abc"));
        assert_eq!(
            mgr.poll_download(2).unwrap().state,
            UpdateDownloadState::Completed
        );
    }
}
