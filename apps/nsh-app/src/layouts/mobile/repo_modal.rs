//! Mobile Liquid Glass Sheet repository configuration modal.

use nsh_base::{button, dialog, input, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass, inner_radius,
    middle_truncate,
};
use crate::state::AppStore;

pub fn mobile_repo_modal(store: AppStore) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let cfg = GlassConfig::from_store(store);
        let modal_r = Radius::MODAL;
        let pad = 16.0;
        let inner_r = inner_radius(modal_r, pad);

        let body = dialog()
            .on_cancel(move || store.repo_modal_open.set(false))
            .p(px(pad))
            .w(px(360.0))
            .rounded(px(modal_r))
            .gap_3()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("订阅仓库配置")
                            .text_base()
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
                input()
                    .test_id("input-repo-url")
                    .value(store.repo_input_url)
                    .on_change(move |v: &str| store.repo_input_url.set(v.to_string()))
                    .on_submit(move |v: &str| store.import_repo_url(v.to_string(), None))
                    .placeholder("https://example.com/tvbox/config.json")
                    .px_3()
                    .py_2()
                    .rounded(px(inner_r))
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
                        "导入",
                        move || store.import_repo_url(store.repo_input_url.get_untracked(), None),
                    ))
                    .child(app_button(
                        "btn-load-demo-repo",
                        ButtonVariant::Secondary,
                        "载入测试订阅",
                        move || store.load_demo_subscription(),
                    )),
            )
            .child(dynamic(move || {
                let entries = store.multi_repo_entries.get();
                if entries.is_empty() {
                    return None;
                }
                Some(view().gap_2().children(entries.into_iter().enumerate().map(
                    move |(idx, entry)| {
                        let label = format!("{} ({})", entry.name, middle_truncate(&entry.url, 28));
                        button()
                            .test_id(&format!("sub-repo-{idx}"))
                            .px_3()
                            .py_2()
                            .rounded(px(inner_r))
                            .bg(move || theme().secondary)
                            .on_press(move || store.select_sub_repo(entry.clone()))
                            .child(
                                text(label)
                                    .text_xs()
                                    .text_color(move || theme().secondary_foreground),
                            )
                    },
                )))
            }));

        apply_liquid_glass(body, GlassKind::Modal, cfg)
    })
}
