//! Centered Mobile Liquid Glass repository configuration sheet (FongMi parity):
//! custom name (`input-repo-name`), URL / local file / M3U / inline JSON (`input-repo-url`),
//! in-place edit / refresh / delete for saved configs, multi-repo/DC sub-list, and LAN QR Push.

use nsh_base::{button, input, theme};
use nsh_core::file_dialog::FileFilter;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, qr_code_view};
use crate::components::media_art::safe_url_summary;
use crate::components::modal_visible_bounds;
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass, inner_radius,
};
use crate::state::AppStore;

pub fn mobile_repo_modal(store: AppStore) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        // Scoped inside `when` so closing via X, scrim, Esc, or Android Back always disarms delete.
        let armed_delete_id = signal(None::<String>);
        let cfg = GlassConfig::from_store(store);
        let is_dark = cfg.is_dark;
        let modal_r = Radius::MODAL;
        let pad = 16.0;
        let inner_r = inner_radius(modal_r, 12.0);
        // HIG-78: Share unified visible rect subtracting OS safe areas AND soft keyboard height
        let calc_modal_w = move || px(modal_visible_bounds(store, 520.0, 600.0).avail_w);
        let calc_max_modal_h = move || modal_visible_bounds(store, 520.0, 600.0).avail_h;

        let close_modal = move || {
            armed_delete_id.set(None);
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
            .test_id("mobile-repo-modal-card")
            .p(px(pad))
            .w(calc_modal_w)
            .max_w(relative(0.93))
            .max_h(move || px(calc_max_modal_h()))
            .rounded(px(modal_r))
            .gap(px(12.0))
            .on_press(|| {})
            .child(
                view()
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
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .number_of_lines(1)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_color(move || theme().card_foreground),
                    )
                    .child(
                        button()
                            .test_id(if store.app_push_modal_open.get() {
                                "mobile-push-close"
                            } else {
                                "btn-close-repo-modal"
                            })
                            .accessibility_label("关闭")
                            .w(px(44.0))
                            .h(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(inner_r))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .items_center()
                            .justify_center()
                            .on_press(move || {
                                if store.app_push_modal_open.get_untracked() {
                                    store.close_app_push_modal();
                                } else {
                                    armed_delete_id.set(None);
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
                        .max_h(move || px((calc_max_modal_h() - 78.0).max(0.0)))
                        .child(mobile_lan_push_body(store, inner_r))
                        .into_element();
                }

                let is_loading = store.loading.get();
                let is_editing = store.editing_repo_id.with(Option::is_some);

                scroll()
                    .max_h(move || px((calc_max_modal_h() - 78.0).max(0.0)))
                    .child(
                        view()
                            .gap(px(10.0))
                            .child(
                                text("支持单仓/多仓/DC、AES 加密、本地文件、M3U 直播源或直接粘贴 JSON。")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                input()
                                    .test_id("input-repo-name")
                                    .min_h(px(44.0))
                                    .value(store.repo_input_name)
                                    .on_change(move |v: &str| {
                                        store.repo_modal_error.set(None);
                                        store.repo_input_name.set(v.to_string())
                                    })
                                    .placeholder("配置名称（可选，留空自动识别）")
                                    .px_3()
                                    .rounded(px(inner_r))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                input()
                                    .test_id("input-repo-url")
                                    .min_h(px(44.0))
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
                                    .placeholder("订阅链接、本地路径、M3U 或粘贴 JSON...")
                                    .px_3()
                                    .rounded(px(inner_r))
                                    .bg(move || theme().muted)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            )
                            .child(dynamic(move || {
                                let err = store.repo_modal_error.get()?;
                                Some(
                                    view()
                                        .test_id("mobile-repo-inline-error")
                                        .p_2()
                                        .rounded(px(inner_r))
                                        .bg(move || theme().destructive.opacity(0.14))
                                        .border_1()
                                        .border_color(move || theme().destructive.opacity(0.55))
                                        .child(
                                            text(err)
                                                .text_xs()
                                                .line_height(px(17.0))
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
                                        if is_loading { "导入中..." } else { "导入" },
                                        move || {
                                            if !store.loading.get_untracked() {
                                                store.import_repo_url(
                                                    store.repo_input_url.get_untracked(),
                                                    None,
                                                )
                                            }
                                        },
                                    ))
                                    .child(
                                        button()
                                            .test_id("btn-pick-local-config")
                                            .h(px(44.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(5.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .on_press(pick_local_config)
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::Folder),
                                                14.0,
                                                IconColors::fg(is_dark),
                                            ))
                                            .child(
                                                text("本地文件")
                                                    .text_xs()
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
                                        "测试订阅",
                                        move || store.load_demo_subscription(),
                                    ))
                                    .child(
                                        button()
                                            .h(px(44.0))
                                            .px_3()
                                            .flex_shrink_0()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(5.0))
                                            .overflow_hidden()
                                            .rounded(px(Radius::CONTROL))
                                            .bg(move || theme().secondary)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .on_press(move || store.open_app_push_modal())
                                            .child(app_icon(
                                                AppIcon::Shared(TvIcon::PushQr),
                                                14.0,
                                                IconColors::fg(is_dark),
                                            ))
                                            .child(
                                                text("扫码推送")
                                                    .text_xs()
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
                                Some(view().gap(px(6.0)).children(
                                    entries.into_iter().enumerate().map(move |(idx, entry)| {
                                        let label = format!(
                                            "{} ({})",
                                            entry.name,
                                            safe_url_summary(&entry.url, 26)
                                        );
                                        button()
                                            .test_id(&format!("sub-repo-{idx}"))
                                            .min_h(px(44.0))
                                            .px_3()
                                            .py_2()
                                            .overflow_hidden()
                                            .rounded(px(inner_r))
                                            .bg(move || theme().secondary)
                                            .on_press(move || store.select_sub_repo(entry.clone()))
                                            .child(
                                                text(label)
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(move || {
                                                        theme().secondary_foreground
                                                    }),
                                            )
                                    }),
                                ))
                            }))
                            .child(dynamic(move || {
                                let saved = store.repos.get();
                                if saved.is_empty() {
                                    return None;
                                }
                                let editing_id = store.editing_repo_id.get();
                                Some(
                                    view()
                                        .gap(px(6.0))
                                        .child(
                                            text(format!("已保存的配置（{}）", saved.len()))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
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

                                            view()
                                                .min_h(px(46.0))
                                                .px_3()
                                                .py(px(6.0))
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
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
                                                .child(
                                                    button()
                                                        .test_id(&format!("repo-switch-{repo_id}"))
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .overflow_hidden()
                                                        .on_press(move || {
                                                            store.switch_saved_repo(
                                                                id_switch.clone(),
                                                            )
                                                        })
                                                        .child(is_active.then(|| {
                                                            view().flex_shrink_0().child(app_icon(
                                                                AppIcon::Shared(TvIcon::Check),
                                                                14.0,
                                                                IconColors::primary(is_dark),
                                                            ))
                                                        }))
                                                        .child(
                                                            text(repo.name)
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .number_of_lines(1)
                                                                .text_color(move || {
                                                                    if is_active {
                                                                        theme().accent_foreground
                                                                    } else {
                                                                        theme().foreground
                                                                    }
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .flex_shrink_0()
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-edit-{repo_id}"
                                                                ))
                                                                .accessibility_label("编辑")
                                                                .w(px(44.0))
                                                                .h(px(44.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || theme().secondary)
                                                                .items_center()
                                                                .justify_center()
                                                                .on_press(move || {
                                                                    armed_delete_id.set(None);
                                                                    store.start_edit_repo(
                                                                        repo_for_edit.clone(),
                                                                    )
                                                                })
                                                                .child(app_icon(
                                                                    AppIcon::Shared(TvIcon::Edit),
                                                                    15.0,
                                                                    IconColors::fg(is_dark),
                                                                )),
                                                        )
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-refresh-{repo_id}"
                                                                ))
                                                                .accessibility_label("刷新")
                                                                .w(px(44.0))
                                                                .h(px(44.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || theme().secondary)
                                                                .items_center()
                                                                .justify_center()
                                                                .on_press(move || {
                                                                    armed_delete_id.set(None);
                                                                    store.refresh_saved_repo(
                                                                        id_refresh.clone(),
                                                                    )
                                                                })
                                                                .child(app_icon(
                                                                    AppIcon::Shared(
                                                                        TvIcon::Refresh,
                                                                    ),
                                                                    15.0,
                                                                    IconColors::fg(is_dark),
                                                                )),
                                                        )
                                                        .child(
                                                            button()
                                                                .test_id(&format!(
                                                                    "repo-delete-{repo_id}"
                                                                ))
                                                                .accessibility_label("删除")
                                                                .w(px(44.0))
                                                                .h(px(44.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(Radius::BADGE))
                                                                .bg(move || {
                                                                    theme()
                                                                        .destructive
                                                                        .opacity(0.14)
                                                                })
                                                                .items_center()
                                                                .justify_center()
                                                                .on_press(move || {
                                                                    armed_delete_id.set(None);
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
                                                                    15.0,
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
            .test_id("mobile-repo-modal-scrim")
            .absolute()
            .inset_0()
            .z_index(72)
            .pt(move || px(modal_visible_bounds(store, 520.0, 600.0).pad_top))
            .pb(move || px(modal_visible_bounds(store, 520.0, 600.0).pad_bottom))
            .pl(move || px(modal_visible_bounds(store, 520.0, 600.0).pad_left))
            .pr(move || px(modal_visible_bounds(store, 520.0, 600.0).pad_right))
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .on_press(close_modal)
            .child(apply_liquid_glass(card, GlassKind::Modal, cfg))
    })
}

fn mobile_lan_push_body(store: AppStore, inner_r: f32) -> impl IntoElement {
    let consented = store.app_push_consent_given.get();
    let url_opt = store.tv_lan_push_url.get();
    let err_opt = store.app_push_error.get();

    if !consented && url_opt.is_none() {
        return view()
            .gap(px(12.0))
            .child(
                text("开启后将在本机临时启动局域网接收服务，同一网络下的设备可推送订阅、搜索词或直播地址。仅在可信局域网使用。")
                    .text_sm()
                    .line_height(px(20.0))
                    .text_color(move || theme().foreground),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(app_button(
                        "mobile-push-confirm-start",
                        ButtonVariant::Primary,
                        "开启局域网推送",
                        move || store.confirm_start_app_push(),
                    ))
                    .child(app_button(
                        "mobile-push-cancel-consent",
                        ButtonVariant::Secondary,
                        "返回",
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
        .items_center()
        .gap(px(10.0))
        .child(
            text("仅在可信局域网开启。收到搜索或直播指令后将自动关闭此面板。")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(err_opt.clone().map(|err| {
            view()
                .w_full()
                .p_2()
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
            text("提示：仅检测到回环地址（127.0.0.1），其他设备无法访问。")
                .text_xs()
                .text_color(move || theme().muted_foreground)
        }))
        .child(match url_opt.clone() {
            Some(url) => view()
                .test_id("mobile-push-qr")
                .child(qr_code_view(&url, 176.0))
                .into_element(),
            None => view()
                .test_id("mobile-push-qr")
                .w(px(176.0))
                .h(px(176.0))
                .rounded(px(14.0))
                .bg(move || theme().muted)
                .items_center()
                .justify_center()
                .child(
                    text(if err_opt.is_some() {
                        "接收服务未就绪"
                    } else {
                        "启动接收服务..."
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
                .into_element(),
        })
        .child(
            text(url_opt.clone().unwrap_or_else(|| "等待地址...".to_string()))
                .test_id("mobile-push-url")
                .text_xs()
                .tabular_nums()
                .number_of_lines(2)
                .text_color(move || theme().foreground),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .justify_center()
                .gap(px(8.0))
                .child(url_opt.map(|copy_url| {
                    // HIG-67: Await clipboard result and show inline button feedback inside modal
                    let copy_label = signal("复制地址".to_string());
                    let copy_nonce = signal(0u64);
                    button()
                        .test_id("mobile-push-copy")
                        .h(px(44.0))
                        .px_4()
                        .rounded(px(Radius::CONTROL))
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .on_press(move || {
                            let text_to_copy = copy_url.clone();
                            let tok = copy_nonce.get_untracked().wrapping_add(1);
                            copy_nonce.set(tok);
                            copy_label.set("复制中...".to_string());
                            spawn(async move {
                                let msg = match set_clipboard_text(text_to_copy).await {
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
                                                copy_label.set("复制地址".to_string());
                                            }
                                        },
                                    );
                                }
                            });
                        })
                        .child(
                            text(move || copy_label.get())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().secondary_foreground),
                        )
                }))
                .child(app_button(
                    "mobile-push-stop",
                    ButtonVariant::Secondary,
                    "停止并返回",
                    move || {
                        store.stop_lan_push_server();
                    },
                )),
        )
        .into_element()
}
