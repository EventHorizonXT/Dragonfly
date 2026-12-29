//! Shared desktop and mobile settings. Consent and transmission are separate actions.
use crate::design::{ButtonVariant, app_button_touch};
use crate::state::{AppStore, privacy::PrivacyAction};
use nsh_base::theme;
use nsh_core::prelude::*;

pub fn controls(store: AppStore) -> impl IntoElement {
    let confirm = signal(None::<PrivacyAction>);
    let privacy = store.privacy;
    view()
        .gap(px(8.0))
        .child(
            text("隐私与诊断")
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(
                "摘要仅含数据库版本及仓库、历史、收藏、站点规则的数量。不含日志正文、片名或凭据。",
            )
            .text_xs()
            .text_color(move || theme().muted_foreground),
        )
        .child(dynamic(move || {
            if privacy.busy.get() {
                return text("正在处理…")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
                    .into_element();
            }
            if let Some(action) = confirm.get() {
                let question = match action {
                    PrivacyAction::ClearLogs => "确定清除本机运行日志？已导出的文件将保留。",
                    _ => "确定移除本机 WebDAV 凭据并关闭共享？远端数据将保留。",
                };
                return view()
                    .gap(px(8.0))
                    .child(
                        text(question)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(app_button_touch(
                                "privacy-cancel",
                                ButtonVariant::Secondary,
                                "取消",
                                move || confirm.set(None),
                            ))
                            .child(app_button_touch(
                                "privacy-confirm",
                                ButtonVariant::Destructive,
                                "确定清除",
                                move || {
                                    confirm.set(None);
                                    store.perform_privacy_action(action);
                                },
                            )),
                    )
                    .into_element();
            }
            let enabled = privacy.sharing.get();
            let destination = privacy.destination.get();
            let explanation = match &destination {
                Some(host) => format!("已保存的接收端 https://{host} · 仅在点击上传时发送"),
                None => {
                    "诊断共享已关闭。需先保存带有账号和密码的 HTTPS WebDAV 地址才能上传。".into()
                }
            };
            let mut actions = view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .child(app_button_touch(
                    "privacy-export",
                    ButtonVariant::Secondary,
                    "导出摘要",
                    move || store.perform_privacy_action(PrivacyAction::Export),
                ))
                .child(app_button_touch(
                    "privacy-clear-logs",
                    ButtonVariant::Secondary,
                    "清除日志",
                    move || confirm.set(Some(PrivacyAction::ClearLogs)),
                ))
                .child(app_button_touch(
                    "privacy-forget-webdav",
                    ButtonVariant::Secondary,
                    "移除 WebDAV 凭据",
                    move || confirm.set(Some(PrivacyAction::ForgetWebDav)),
                ));
            if destination.is_some() {
                actions = actions.child(app_button_touch(
                    "privacy-sharing",
                    ButtonVariant::Secondary,
                    if enabled {
                        "关闭诊断共享"
                    } else {
                        "允许手动上传"
                    },
                    move || store.perform_privacy_action(PrivacyAction::Sharing(!enabled)),
                ));
                if enabled {
                    actions = actions.child(app_button_touch(
                        "privacy-upload",
                        ButtonVariant::Primary,
                        "上传本次摘要",
                        move || store.perform_privacy_action(PrivacyAction::Upload),
                    ));
                }
            }
            view()
                .gap(px(8.0))
                .child(
                    text(explanation)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(actions)
                .child(
                    text(move || privacy.status.get())
                        .test_id("privacy-status")
                        .text_xs()
                        .text_color(move || theme().foreground),
                )
                .into_element()
        }))
}
