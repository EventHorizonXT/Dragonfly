//! Concentric `R = 24` Atelier Liquid Glass repository configuration modal dialog
//! (`p = 16` -> inner inputs/buttons `r = 8`, Kubai 004).

use nsh_base::{button, dialog, input, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    inner_radius, middle_truncate,
};
use crate::state::AppStore;

pub fn repo_config_modal(store: AppStore) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let cfg = GlassConfig::from_store(store);
        let modal_r = Radius::MODAL; // 24
        let pad = 16.0;
        let inner_r = inner_radius(modal_r, pad); // 8

        let body = dialog()
            .on_cancel(move || store.repo_modal_open.set(false))
            .p(px(pad))
            .w(px(560.0))
            .rounded(px(modal_r))
            .gap_4()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("订阅仓库配置")
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().card_foreground),
                    )
                    .child(app_button(
                        "btn-close-repo-modal",
                        ButtonVariant::Secondary,
                        "关闭",
                        move || store.repo_modal_open.set(false),
                    )),
            )
            .child(
                view()
                    .gap_3()
                    .child(
                        text("支持单仓 JSON（自动容错注释/尾随逗号）、图片隐写（** + Base64）及多仓 urls 聚合")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        input()
                            .test_id("input-repo-url")
                            .value(store.repo_input_url)
                            .on_change(move |v: &str| store.repo_input_url.set(v.to_string()))
                            .on_submit(move |v: &str| {
                                store.import_repo_url(v.to_string(), None);
                            })
                            .placeholder("https://example.com/tvbox/config.json")
                            .px_3()
                            .py_2()
                            .rounded(px(inner_r))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().muted)
                            .border_1()
                            .border_color(move || theme().input)
                            .text_sm()
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(app_button(
                                "btn-import-repo",
                                ButtonVariant::Primary,
                                "导入订阅",
                                move || {
                                    let url = store.repo_input_url.get_untracked();
                                    store.import_repo_url(url, None);
                                },
                            ))
                            .child(app_button(
                                "btn-load-demo-repo",
                                ButtonVariant::Secondary,
                                "载入测试订阅",
                                move || store.load_demo_subscription(),
                            )),
                    ),
            )
            .child(dynamic(move || {
                let entries = store.multi_repo_entries.get();
                if entries.is_empty() {
                    return None;
                }
                Some(
                    view()
                        .gap_2()
                        .child(
                            text("选择多仓子线路")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .children(entries.into_iter().enumerate().map(move |(idx, entry)| {
                            let label =
                                format!("{} ({})", entry.name, middle_truncate(&entry.url, 42));
                            let tid = format!("sub-repo-{idx}");
                            button()
                                .test_id(&tid)
                                .px_3()
                                .py_2()
                                .rounded(px(inner_r))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().secondary)
                                .border_1()
                                .border_color(move || theme().border)
                                .cursor_pointer()
                                .transition_colors()
                                .duration(Motion::DUR_FAST)
                                .ease_bezier(
                                    Motion::EASE_OUT_STRONG.0,
                                    Motion::EASE_OUT_STRONG.1,
                                    Motion::EASE_OUT_STRONG.2,
                                    Motion::EASE_OUT_STRONG.3,
                                )
                                .hover(|s| s.bg(move || theme().accent))
                                .on_press(move || store.select_sub_repo(entry.clone()))
                                .child(
                                    text(label)
                                        .text_xs()
                                        .text_color(move || theme().secondary_foreground),
                                )
                        })),
                )
            }))
            .child(dynamic(move || {
                let saved = store.repos.get();
                if saved.is_empty() {
                    return None;
                }
                Some(
                    view()
                        .gap_2()
                        .child(
                            text("已保存的仓库（点击切换）")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .children(saved.into_iter().map(move |repo| {
                            let repo_id = repo.id.clone();
                            let tid = format!("repo-switch-{repo_id}");
                            let badge = if repo.is_active { " [当前]" } else { "" };
                            let label = format!("{}{badge}", repo.name);
                            let is_active = repo.is_active;
                            button()
                                .test_id(&tid)
                                .px_3()
                                .py_2()
                                .rounded(px(inner_r))
                                .border_curve(BorderCurve::Continuous)
                                .border_1()
                                .border_color(move || {
                                    if is_active {
                                        theme().primary.opacity(0.4)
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
                                .cursor_pointer()
                                .transition_colors()
                                .duration(Motion::DUR_FAST)
                                .ease_bezier(
                                    Motion::EASE_OUT_STRONG.0,
                                    Motion::EASE_OUT_STRONG.1,
                                    Motion::EASE_OUT_STRONG.2,
                                    Motion::EASE_OUT_STRONG.3,
                                )
                                .hover(|s| s.border_color(move || theme().primary.opacity(0.5)))
                                .on_press(move || store.switch_saved_repo(repo_id.clone()))
                                .child(
                                    text(label)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_active {
                                                theme().accent_foreground
                                            } else {
                                                theme().foreground
                                            }
                                        }),
                                )
                        })),
                )
            }));

        apply_liquid_glass(body, GlassKind::Modal, cfg)
    })
}
