//! Privacy controls share a single in-flight operation with WebDAV account changes.
use super::{AppStore, StoreRuntime, WebDavSyncConfig, oneshot, tokio_rt};
use core_model::AppError;
use core_storage::{PrivateData, SyncReport};
use nsh_core::prelude::*;

#[derive(Clone, Copy)]
pub struct PrivacyState {
    pub busy: Signal<bool>,
    pub destination: Signal<Option<String>>,
    pub sharing: Signal<bool>,
    pub status: Signal<String>,
    pub(super) log_read: Signal<u64>,
}

impl PrivacyState {
    pub(super) fn new() -> Self {
        Self {
            busy: signal(true),
            destination: signal(None),
            sharing: signal(false),
            status: signal(String::new()),
            log_read: signal(0),
        }
    }

    pub(super) fn saved_account(&self, cfg: Option<&WebDavSyncConfig>, enabled: bool) {
        let destination = cfg.and_then(WebDavSyncConfig::diagnostics_destination);
        self.sharing.set(enabled && destination.is_some());
        self.destination.set(destination);
        self.status.set(String::new());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrivacyAction {
    ClearLogs,
    ForgetWebDav,
    Export,
    Sharing(bool),
    Upload,
}

impl PrivacyAction {
    async fn execute(
        self,
        rt: &StoreRuntime,
        destination: Option<String>,
    ) -> Result<String, AppError> {
        match self {
            Self::ClearLogs => {
                rt.logs.clear()?;
                Ok("已清除本机运行日志".into())
            }
            Self::ForgetWebDav => {
                rt.storage
                    .clear_private_data(PrivateData::WebDavCredentials)
                    .await?;
                Ok("已移除本机 WebDAV 凭据并关闭诊断共享".into())
            }
            Self::Export => {
                let path = rt.logs.log_path().with_file_name(format!(
                    "omnibox-diagnostics-{}.json",
                    chrono::Utc::now().format("%Y%m%dT%H%M%S%f")
                ));
                rt.storage.export_diagnostics(&path).await?;
                Ok(format!("已导出至 {}", path.display()))
            }
            Self::Sharing(enabled) => {
                rt.storage.set_diagnostics_sharing_enabled(enabled).await?;
                Ok(if enabled {
                    "已允许手动上传，尚未发送"
                } else {
                    "已关闭诊断共享"
                }
                .into())
            }
            Self::Upload => {
                let target =
                    destination.ok_or_else(|| AppError::Storage("缺少已保存的接收端".into()))?;
                rt.storage.upload_diagnostics(&target).await?;
                Ok(format!("摘要已上传至 {target}"))
            }
        }
    }
}

impl AppStore {
    pub fn perform_privacy_action(&self, action: PrivacyAction) {
        let privacy = self.privacy;
        let destination = privacy.destination.get_untracked();
        if privacy.busy.get_untracked()
            || (matches!(action, PrivacyAction::Upload | PrivacyAction::Sharing(true))
                && destination.is_none())
            || (action == PrivacyAction::Upload && !privacy.sharing.get_untracked())
        {
            return;
        }
        privacy.busy.set(true);
        privacy.status.set(String::new());
        let store = *self;
        let rt = store.rt();
        self.spawn_app(async move {
            let (tx, rx) = oneshot::channel();
            tokio_rt().spawn(async move {
                let _ = tx.send(action.execute(&rt, destination).await);
            });
            match rx.await {
                Ok(Ok(message)) => {
                    match action {
                        PrivacyAction::ClearLogs => {
                            privacy.log_read.update(|n| *n = n.wrapping_add(1));
                            store.recent_logs.set(Vec::new());
                            store.last_error_detail.set(None);
                        }
                        PrivacyAction::ForgetWebDav => {
                            store.webdav_endpoint.set(String::new());
                            store.webdav_username.set(String::new());
                            store.webdav_password.set(String::new());
                            store
                                .webdav_remote_path
                                .set("omnibox/sync_snapshot.json".into());
                            store
                                .webdav_sync_status
                                .set("尚未配置 WebDAV 跨端同步".into());
                            privacy.saved_account(None, false);
                        }
                        PrivacyAction::Sharing(enabled) => privacy.sharing.set(enabled),
                        _ => {}
                    }
                    privacy.status.set(message);
                }
                _ => {
                    privacy.status.set(
                        match action {
                            PrivacyAction::Upload => {
                                "上传失败，请检查已保存的 WebDAV 地址、权限和网络"
                            }
                            PrivacyAction::Export => "导出失败，请检查本机存储空间和写入权限",
                            _ => "操作失败，请检查本机存储权限后重试",
                        }
                        .into(),
                    );
                }
            }
            privacy.busy.set(false);
        });
    }
}

pub(super) fn sync_summary(report: &SyncReport) -> String {
    let conflicts = report.conflicts;
    let mut summary = format!(
        "WebDAV 同步完成：仓库 {} · 历史 {} · 收藏 {} · 规则 {}",
        report.merged_repos,
        report.merged_history,
        report.merged_favorites,
        report.merged_site_rules
    );
    if conflicts.total() > 0 {
        summary.push_str(&format!(
            "\n已按时间戳自动合并 {} 项冲突（历史 {}、收藏 {}、站点规则 {}）",
            conflicts.total(),
            conflicts.history,
            conflicts.favorites,
            conflicts.site_rules
        ));
    }
    summary
}
