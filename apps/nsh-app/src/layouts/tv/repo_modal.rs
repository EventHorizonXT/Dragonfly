//! Flat zero-blur TV repository configuration dialog.

use nsh_base::{button, dialog, input, theme};
use nsh_core::prelude::*;

use crate::design::{Radius, Spacing, inner_radius, middle_truncate};
use crate::state::AppStore;

pub fn tv_repo_modal(store: AppStore) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let modal_r = Radius::MODAL;
        let pad = Spacing::LG;
        let inner_r = inner_radius(modal_r, pad);

        dialog()
            .on_cancel(move || store.repo_modal_open.set(false))
            .p(px(pad))
            .w(px(620.0))
            .rounded(px(modal_r))
            .bg(move || theme().card)
            .border_1()
            .border_color(move || theme().border)
            .gap_4()
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text("TV 订阅仓库配置")
                            .text_size(px(22.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        button()
                            .test_id("btn-close-repo-modal")
                            .px_4()
                            .py_2()
                            .rounded(px(inner_r))
                            .bg(move || theme().secondary)
                            .on_press(move || store.repo_modal_open.set(false))
                            .child(
                                text("关闭")
                                    .text_sm()
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    ),
            )
            .child(
                input()
                    .test_id("input-repo-url")
                    .value(store.repo_input_url)
                    .on_change(move |v: &str| store.repo_input_url.set(v.to_string()))
                    .on_submit(move |v: &str| store.import_repo_url(v.to_string(), None))
                    .placeholder("https://example.com/tvbox/config.json")
                    .px_3()
                    .py_3()
                    .rounded(px(inner_r))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().border)
                    .text_sm()
                    .text_color(move || theme().foreground),
            )
            .child(
                view()
                    .flex_row()
                    .gap_3()
                    .child(
                        button()
                            .test_id("btn-import-repo")
                            .px_5()
                            .py_2()
                            .rounded(px(inner_r))
                            .bg(move || theme().primary)
                            .on_press(move || {
                                let url = store.repo_input_url.get_untracked();
                                store.import_repo_url(url, None);
                            })
                            .child(
                                text("导入订阅")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    )
                    .child(
                        button()
                            .test_id("btn-load-demo-repo")
                            .px_5()
                            .py_2()
                            .rounded(px(inner_r))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .on_press(move || store.load_demo_subscription())
                            .child(
                                text("载入测试订阅")
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                            ),
                    ),
            )
            .child(dynamic(move || {
                let entries = store.multi_repo_entries.get();
                if entries.is_empty() {
                    return None;
                }
                Some(view().gap_2().children(entries.into_iter().enumerate().map(
                    move |(idx, entry)| {
                        let tid = format!("sub-repo-{idx}");
                        let label = format!("{} ({})", entry.name, middle_truncate(&entry.url, 40));
                        button()
                            .test_id(&tid)
                            .px_3()
                            .py_2()
                            .rounded(px(inner_r))
                            .bg(move || theme().secondary)
                            .on_press(move || store.select_sub_repo(entry.clone()))
                            .child(text(label).text_xs().text_color(move || theme().foreground))
                    },
                )))
            }))
    })
}
