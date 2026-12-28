//! Concentric `R = 24` centered Atelier Liquid Glass repository configuration modal (FongMi parity):
//! - Custom config name input (`input-repo-name`) + URL / local path / M3U / inline JSON input (`input-repo-url`)
//! - Native local `.json`/`.m3u`/`.txt` file picker (`btn-pick-local-config`)
//! - In-place edit (rename or change URL), refresh, and delete for every saved repository
//! - Multi-repo / DC (`storeHouse`) sub-list + inline LAN QR Push toggle

use nsh_base::{button, input, theme};
use nsh_core::file_dialog::FileFilter;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, qr_code_view};
use crate::components::media_art::safe_url_summary;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    inner_radius,
};
use crate::state::AppStore;

pub fn repo_config_modal(store: AppStore) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let calc_modal_w =
            move || px((store.desktop_window_width.get() - 48.0).clamp(320.0, 580.0));
        let calc_max_modal_h =
            move || (store.window_height.get().max(400.0) - 48.0).clamp(320.0, 640.0);
        let calc_max_scroll_h = move || px((calc_max_modal_h() - 92.0).clamp(200.0, 520.0));
        let modal_r = Radius::MODAL; // 24
        let pad = 20.0;
        let inner_r = inner_radius(modal_r, 12.0); // 12

        let close_modal = move || {
            if store.app_push_modal_open.get_untracked() {
                store.close_app_push_modal();
            }
            store.repo_modal_error.set(None);
            store.editing_repo_id.set(None);
            store.repo_modal_open.set(false);
        };

        let pick_local_config = move || {
            let picked = file_dialog()
                .filter(FileFilter::new(
                    "TVBox / 直播配置文件",
                    ["json", "json5", "txt", "m3u", "m3u8", "cfg", "tvbox"],
                ))
                .button_label("导入配置")
                .open_file();
            spawn(async move {
                if let Ok(Some(first)) = picked.await {
                    let custom = store.repo_input_name.get_untracked().trim().to_string();
                    let name = if !custom.is_empty() {
                        Some(custom)
                    } else {
                        first
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(ToOwned::to_owned)
                    };
                    let path_str = first.display().to_string();
                    store.repo_input_url.set(path_str.clone());
                    store.import_repo_url(path_str, name);
                }
            });
        };

        let card = view()
            .test_id("desktop-repo-modal-card")
            .p(px(pad))
            .w(calc_modal_w)
            .max_h(move || px(calc_max_modal_h()))
            .rounded(px(modal_r))
            .gap(px(14.0))
            .on_press(|| {})
            .child(
                view()
                    .h(px(36.0))
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        text(move || {
                            if store.app_push_modal_open.get() {
                                "局域网扫码推送"
                            } else if store.editing_repo_id.with(Option::is_some) {
                                "编辑订阅配置"
                            } else {
                                "订阅仓库配置"
                            }
                        })
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .number_of_lines(1)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_color(move || theme().card_foreground),
                    )
                    .child(
                        button()
                            .test_id(if store.app_push_modal_open.get() {
                                "desktop-push-close"
                            } else {
                                "btn-close-repo-modal"
                            })
                            .accessibility_label("关闭")
                            .w(px(34.0))
                            .h(px(34.0))
                            .flex_shrink_0()
                            .rounded(px(inner_r))
                            .items_center()
                            .justify_center()
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .cursor_pointer()
                            .on_press(move || {
                                if store.app_push_modal_open.get_untracked() {
                                    store.close_app_push_modal();
                                } else {
                                    store.repo_modal_error.set(None);
                                    store.editing_repo_id.set(None);
                                    store.repo_modal_open.set(false);
                                }
                            })
                            .child(app_icon(AppIcon::Close, 16.0, IconColors::fg(is_dark))),
                    ),
            )
            .child(dynamic(move || {
                if store.app_push_modal_open.get() {
                    return scroll()
                        .max_h(calc_max_scroll_h)
                        .child(lan_push_body(store, inner_r, is_dark))
                        .into_element();
                }

                let is_loading = store.loading.get();
                let is_editing = store.editing_repo_id.with(Option::is_some);

                scroll()
                    .max_h(calc_max_scroll_h)
                    .child(
                        view()
                            .gap(px(12.0))
                            .child(
                                text("支持单仓 / 多仓 / DC(storeHouse)、AES 加密、图片隐写、本地文件、M3U 直播源或直接粘贴 JSON。")
                                    .text_xs()
                                    .line_height(px(18.0))
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .gap(px(8.0))
                                    .child(
                                        input()
                                            .test_id("input-repo-name")
                                            .h(px(40.0))
                                            .value(store.repo_input_name)
                                            .on_change(move |v: &str| {
                                                store.repo_modal_error.set(None);
                                                store.repo_input_name.set(v.to_string())
                                            })
                                            .on_submit(move |_: &str| {
                                                if store.editing_repo_id.with(Option::is_some) {
                                                    store.save_repo_edit();
                                                } else {
                                                    let u = store.repo_input_url.get_untracked();
                                                    if !u.trim().is_empty() {
                                                        store.import_repo_url(u, None);
                                                    }
                                                }
                                            })
                                            .placeholder("配置名称（可选，留空自动识别）")
                                            .px_3()
                                            .rounded(px(inner_r))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().muted)
                                            .border_1()
                                            .border_color(move || theme().input)
                                            .text_sm()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        input()
                                            .test_id("input-repo-url")
                                            .h(px(42.0))
                                            .value(store.repo_input_url)
                                            .on_change(move |v: &str| {
                                                store.repo_modal_error.set(None);
                                                store.repo_input_url.set(v.to_string())
                                            })
                                            .on_submit(move |v: &str| {
                                                if store.editing_repo_id.with(Option::is_some) {
                                                    store.save_repo_edit();
                                                } else {
                                                    store.import_repo_url(v.to_string(), None);
                                                }
                                            })
                                            .placeholder("输入订阅链接、本地文件路径、M3U 直播源或粘贴 JSON...")
                                            .px_3()
                                            .rounded(px(inner_r))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().muted)
                                            .border_1()
                                            .border_color(move || theme().input)
                                            .text_sm()
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(dynamic(move || {
                                let err = store.repo_modal_error.get()?;
                                Some(
                                    view()
                                        .test_id("desktop-repo-inline-error")
                                        .p_3()
                                        .rounded(px(inner_r))
                                        .bg(move || theme().destructive.opacity(0.14))
                                        .border_1()
                                        .border_color(move || theme().destructive.opacity(0.55))
                                        .child(
                                            text(err)
                                                .text_xs()
                                                .line_height(px(18.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(AdaptiveColor::rgb(0x991b1b, 0xfca5a5)),
                                        ),
                                )
                            }))
                            .child(if is_editing {
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(app_button(
                                        "btn-save-repo-edit",
                                        ButtonVariant::Primary,
                                        if is_loading { "保存中..." } else { "保存修改" },
                                        move || {
                                            if !store.loading.get_untracked() {
                                                store.save_repo_edit();
                                            }
                                        },
                                    ))
                                    .child(app_button(
                                        "btn-cancel-repo-edit",
                                        ButtonVariant::Secondary,
                                        "取消编辑",
                                        move || store.cancel_edit_repo(),
                                    ))
                                    .into_element()
                            } else {
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(app_button(
                                        "btn-import-repo",
                                        ButtonVariant::Primary,
                                        if is_loading { "导入中..." } else { "导入订阅" },
                                        move || {
                                            if !store.loading.get_untracked() {
                                                let url = store.repo_input_url.get_untracked();
                                                store.import_repo_url(url, None);
                                            }
                                        },
                                    ))
                                    .child(
                                        button()
                                            .test_id("btn-pick-local-config")
                                            .h(px(36.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::CONTROL))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(move || theme().accent))
                                            .on_press(pick_local_config)
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Folder),
                                                15.0,
                                                IconColors::fg(is_dark),
                                            ))
                                            .child(
                                                text("本地文件")
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        theme().secondary_foreground
                                                    }),
                                            ),
                                    )
                                    .child(app_button(
                                        "btn-load-demo-repo",
                                        ButtonVariant::Secondary,
                                        "载入测试订阅",
                                        move || store.load_demo_subscription(),
                                    ))
                                    .child(
                                        button()
                                            .h(px(36.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::CONTROL))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(move || theme().accent))
                                            .on_press(move || store.open_app_push_modal())
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::PushQr),
                                                15.0,
                                                IconColors::fg(is_dark),
                                            ))
                                            .child(
                                                text("扫码推送")
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        theme().secondary_foreground
                                                    }),
                                            ),
                                    )
                                    .into_element()
                            })
                            .child(dynamic(move || {
                                let entries = store.multi_repo_entries.get();
                                if entries.is_empty() {
                                    return None;
                                }
                                Some(
                                    view()
                                        .gap(px(8.0))
                                        .child(
                                            text(format!("选择多仓子线路（共 {} 条）", entries.len()))
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .children(entries.into_iter().enumerate().map(
                                            move |(idx, entry)| {
                                                let tid = format!("sub-repo-{idx}");
                                                let safe_url = safe_url_summary(&entry.url, 46);
                                                let name = entry.name.clone();
                                                button()
                                                    .test_id(&tid)
                                                    .min_h(px(48.0))
                                                    .px_3()
                                                    .py_2()
                                                    .overflow_hidden()
                                                    .rounded(px(inner_r))
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .on_press(move || {
                                                        store.select_sub_repo(entry.clone())
                                                    })
                                                    .child(
                                                        view()
                                                            .gap(px(2.0))
                                                            .child(
                                                                text(name)
                                                                    .text_sm()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .number_of_lines(1)
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text(safe_url)
                                                                    .text_xs()
                                                                    .number_of_lines(1)
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    )
                                            },
                                        )),
                                )
                            }))
                            .child(dynamic(move || {
                                let saved = store.repos.get();
                                if saved.is_empty() {
                                    return None;
                                }
                                let editing_id = store.editing_repo_id.get();
                                Some(
                                    view()
                                        .gap(px(8.0))
                                        .child(
                                            text(format!(
                                                "已保存的配置（共 {} 个 · 点击切换，右侧改名/刷新/删除）",
                                                saved.len()
                                            ))
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                        )
                                        .children(saved.into_iter().map(move |repo| {
                                            let repo_id = repo.id.clone();
                                            let repo_name_del = repo.name.clone();
                                            let repo_for_edit = repo.clone();
                                            let id_switch = repo_id.clone();
                                            let id_refresh = repo_id.clone();
                                            let id_delete = repo_id.clone();
                                            let is_active = repo.is_active;
                                            let is_row_editing =
                                                editing_id.as_deref() == Some(repo_id.as_str());
                                            let safe_url = safe_url_summary(&repo.url, 38);

                                            view()
                                                .min_h(px(52.0))
                                                .px_3()
                                                .py_2()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .overflow_hidden()
                                                .rounded(px(inner_r))
                                                .border_1()
                                                .border_color(move || {
                                                    if is_row_editing {
                                                        theme().primary
                                                    } else if is_active {
                                                        theme().primary.opacity(0.45)
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .bg(move || {
                                                    if is_active {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                                .transition_colors()
                                                .duration(Motion::DUR_FAST)
                                                .child(
                                                    button()
                                                        .test_id(&format!("repo-switch-{repo_id}"))
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .overflow_hidden()
                                                        .cursor_pointer()
                                                        .on_press(move || {
                                                            store.switch_saved_repo(
                                                                id_switch.clone(),
                                                            )
                                                        })
                                                        .child(is_active.then(|| {
                                                            view().flex_shrink_0().child(app_icon(
                                                                AppIcon::Shared(TvIcon::Check),
                                                                15.0,
                                                                IconColors::primary(is_dark),
                                                            ))
                                                        }))
                                                        .child(
                                                            view()
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .gap(px(2.0))
                                                                .child(
                                                                    text(repo.name)
                                                                        .text_sm()
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .number_of_lines(1)
                                                                        .text_color(move || {
                                                                            if is_active {
                                                                                theme()
                                                                                    .accent_foreground
                                                                            } else {
                                                                                theme().foreground
                                                                            }
                                                                        }),
                                                                )
                                                                .child(
                                                                    text(safe_url)
                                                                        .text_xs()
                                                                        .number_of_lines(1)
                                                                        .text_color(move || {
                                                                            theme().muted_foreground
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .flex_shrink_0()
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-edit-{repo_id}"
                                                                ))
                                                                .accessibility_label("编辑名称与地址")
                                                                .w(px(30.0))
                                                                .h(px(30.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || theme().secondary)
                                                                .border_1()
                                                                .border_color(move || {
                                                                    theme().border
                                                                })
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(move || theme().card)
                                                                })
                                                                .on_press(move || {
                                                                    store.start_edit_repo(
                                                                        repo_for_edit.clone(),
                                                                    )
                                                                })
                                                                .child(app_icon(
                                                                    AppIcon::Shared(TvIcon::Edit),
                                                                    14.0,
                                                                    IconColors::fg(is_dark),
                                                                )),
                                                        )
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-refresh-{repo_id}"
                                                                ))
                                                                .accessibility_label("刷新订阅")
                                                                .w(px(30.0))
                                                                .h(px(30.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || theme().secondary)
                                                                .border_1()
                                                                .border_color(move || {
                                                                    theme().border
                                                                })
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(move || theme().card)
                                                                })
                                                                .on_press(move || {
                                                                    store.refresh_saved_repo(
                                                                        id_refresh.clone(),
                                                                    )
                                                                })
                                                                .child(app_icon(
                                                                    AppIcon::Shared(
                                                                        TvIcon::Refresh,
                                                                    ),
                                                                    14.0,
                                                                    IconColors::fg(is_dark),
                                                                )),
                                                        )
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-delete-{repo_id}"
                                                                ))
                                                                .accessibility_label("删除配置")
                                                                .w(px(30.0))
                                                                .h(px(30.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || {
                                                                    theme()
                                                                        .destructive
                                                                        .opacity(0.14)
                                                                })
                                                                .border_1()
                                                                .border_color(move || {
                                                                    theme()
                                                                        .destructive
                                                                        .opacity(0.45)
                                                                })
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .on_press(move || {
                                                                    // HIG-02: Confirm repo deletion with impact disclosure
                                                                    store
                                                                        .confirm_delete_repo
                                                                        .set(Some((
                                                                            id_delete.clone(),
                                                                            repo_name_del.clone(),
                                                                            is_active,
                                                                        )));
                                                                })
                                                                .child(app_icon(
                                                                    AppIcon::Shared(TvIcon::Trash),
                                                                    14.0,
                                                                    IconColors::danger(is_dark),
                                                                )),
                                                        ),
                                                )
                                        })),
                                )
                            })),
                    )
                    .into_element()
            }));

        view()
            .test_id("desktop-repo-modal-scrim")
            .absolute()
            .inset_0()
            .z_index(72)
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .on_press(close_modal)
            .child(apply_liquid_glass(card, GlassKind::Modal, cfg))
    })
}

fn lan_push_body(store: AppStore, inner_r: f32, is_dark: bool) -> impl IntoElement {
    let consented = store.app_push_consent_given.get();
    let url_opt = store.tv_lan_push_url.get();
    let err_opt = store.app_push_error.get();

    if !consented && url_opt.is_none() {
        return view()
            .gap(px(14.0))
            .child(
                text("开启后将在本机临时启动局域网接收服务，同一网络下的设备可推送订阅链接、搜索词或直播地址。仅在可信局域网使用。")
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(move || theme().foreground),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(app_button(
                        "desktop-push-confirm-start",
                        ButtonVariant::Primary,
                        "开启局域网扫码推送",
                        move || store.confirm_start_app_push(),
                    ))
                    .child(app_button(
                        "desktop-push-cancel-consent",
                        ButtonVariant::Secondary,
                        "返回手动输入",
                        move || {
                            store.app_push_modal_open.set(false);
                            store.app_push_error.set(None);
                        },
                    )),
            )
            .into_element();
    }

    let loopback_note = url_opt
        .as_deref()
        .is_some_and(|u| u.contains("127.0.0.1") || u.contains("localhost"));

    view()
        .gap(px(14.0))
        .child(
            text("仅在可信局域网开启。同一网络中的设备可发送订阅、搜索词或直播地址；收到搜索或直播指令后将自动关闭此面板。")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(err_opt.clone().map(|err| {
            view()
                .p_3()
                .rounded(px(inner_r))
                .bg(move || theme().destructive.opacity(0.14))
                .border_1()
                .border_color(move || theme().destructive.opacity(0.55))
                .child(
                    text(err)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(AdaptiveColor::rgb(0x991b1b, 0xfca5a5)),
                )
        }))
        .child(loopback_note.then(|| {
            text("提示：当前仅检测到回环地址（127.0.0.1），其他设备无法访问；请连接同一 Wi-Fi 后重试。")
                .text_xs()
                .text_color(move || theme().muted_foreground)
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(20.0))
                .child(match url_opt.clone() {
                    Some(url) => view()
                        .test_id("desktop-push-qr")
                        .child(qr_code_view(&url, 196.0))
                        .into_element(),
                    None => view()
                        .test_id("desktop-push-qr")
                        .w(px(196.0))
                        .h(px(196.0))
                        .rounded(px(14.0))
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .child(
                            text(if err_opt.is_some() {
                                "接收服务未就绪"
                            } else {
                                "正在启动接收服务..."
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        )
                        .into_element(),
                })
                .child(
                    view()
                        .flex_1()
                        .min_w(px(160.0))
                        .gap(px(10.0))
                        .child(
                            text("浏览器打开以下地址推送：")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(url_opt.clone().unwrap_or_else(|| "等待服务就绪...".to_string()))
                                .test_id("desktop-push-url")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .number_of_lines(2)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(url_opt.map(|copy_url| {
                                    // HIG-67: Await clipboard result and show inline button feedback inside repo modal
                                    let copy_label = signal("复制地址".to_string());
                                    let copy_nonce = signal(0u64);
                                    button()
                                        .test_id("desktop-push-copy")
                                        .h(px(36.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .overflow_hidden()
                                        .rounded(px(inner_r))
                                        .bg(move || theme().secondary)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .cursor_pointer()
                                        .on_press(move || {
                                            let text_to_copy = copy_url.clone();
                                            let tok = copy_nonce.get_untracked().wrapping_add(1);
                                            copy_nonce.set(tok);
                                            copy_label.set("复制中...".to_string());
                                            spawn(async move {
                                                let msg = match set_clipboard_text(text_to_copy)
                                                    .await
                                                {
                                                    nsh_core::element::ClipboardWrite::Written => {
                                                        "已复制".to_string()
                                                    }
                                                    nsh_core::element::ClipboardWrite::Requested => {
                                                        "已请求复制".to_string()
                                                    }
                                                    nsh_core::element::ClipboardWrite::Failed => {
                                                        "复制失败，请手动复制".to_string()
                                                    }
                                                };
                                                if copy_nonce.get_untracked() == tok {
                                                    copy_label.set(msg);
                                                    set_timeout(
                                                        std::time::Duration::from_millis(2600),
                                                        move || {
                                                            if copy_nonce.get_untracked() == tok {
                                                                copy_label
                                                                    .set("复制地址".to_string());
                                                            }
                                                        },
                                                    );
                                                }
                                            });
                                        })
                                        .child(app_icon(
                                            AppIcon::Copy,
                                            14.0,
                                            IconColors::fg(is_dark),
                                        ))
                                        .child(
                                            text(move || copy_label.get())
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().secondary_foreground),
                                        )
                                }))
                                .child(
                                    button()
                                        .h(px(36.0))
                                        .px_3()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .rounded(px(inner_r))
                                        .bg(move || theme().accent)
                                        .on_press(move || {
                                            store.stop_lan_push_server();
                                        })
                                        .child(
                                            text("停止并返回")
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .number_of_lines(1)
                                                .text_color(move || theme().accent_foreground),
                                        ),
                                ),
                        ),
                ),
        )
        .into_element()
}
