//! Flat zero-blur centered TV manual subscription repository dialog with D-Pad focus tracking.

use nsh_base::input;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::design::{Radius, Spacing, inner_radius, middle_truncate};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};

pub fn tv_repo_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let modal_r = Radius::MODAL;
        let pad = Spacing::XXL;
        let inner_r = inner_radius(modal_r, pad);
        let r0 = tv_focus_ref(move || focus.is(TvZone::RepoModal, 0));
        let r1 = tv_focus_ref(move || focus.is(TvZone::RepoModal, 1));
        let r2 = tv_focus_ref(move || focus.is(TvZone::RepoModal, 2));

        view()
            .test_id("tv-repo-modal-scrim")
            .absolute()
            .inset_0()
            .z_index(73)
            .bg(rgba(0x05070bd9))
            .items_center()
            .justify_center()
            .on_press(move || focus.close_repo_modal(store))
            .child(
                view()
                    .p(px(pad))
                    .w(px(640.0))
                    .max_h(px(560.0))
                    .rounded(px(modal_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .gap(px(18.0))
                    .on_press(|| {})
                    .child(
                        view()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(tv_icon(TvIcon::Folder, 22.0, "#FBBF24"))
                                    .child(
                                        text("手动配置订阅仓库")
                                            .text_size(px(21.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("btn-close-repo-modal")
                                    .element_ref(&r2)
                                    .flex_shrink_0()
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(inner_r))
                                    .cursor_pointer()
                                    .bg(rgb(0x1b2234))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 2) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                        }
                                    })
                                    .on_press(move || focus.close_repo_modal(store))
                                    .child(
                                        text("关闭")
                                            .text_sm()
                                            .number_of_lines(1)
                                            .text_color(rgb(0xe2e8f0)),
                                    ),
                            ),
                    )
                    .child(
                        input()
                            .test_id("input-repo-url")
                            .h(px(46.0))
                            .value(store.repo_input_url)
                            .on_change(move |v: &str| store.repo_input_url.set(v.to_string()))
                            .on_submit(move |v: &str| store.import_repo_url(v.to_string(), None))
                            .placeholder("输入订阅链接、本地文件路径或粘贴 JSON 配置...")
                            .px_4()
                            .rounded(px(10.0))
                            .bg(rgb(0x0c0f17))
                            .border_1()
                            .border_color(rgb(0x273147))
                            .text_sm()
                            .text_color(rgb(0xf8fafc)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .test_id("btn-import-repo")
                                    .element_ref(&r0)
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .py(px(12.0))
                                    .rounded(px(10.0))
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .bg(rgb(0xf5a524))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 0) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .on_press(move || {
                                        let url = store.repo_input_url.get_untracked();
                                        store.import_repo_url(url, None);
                                    })
                                    .child(tv_icon(TvIcon::Check, 17.0, "#0B0E14"))
                                    .child(
                                        text("导入订阅")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0x0b0e14)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("btn-load-demo-repo")
                                    .element_ref(&r1)
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .py(px(12.0))
                                    .rounded(px(10.0))
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .bg(rgb(0x1b2234))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 1) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.close_repo_modal(store);
                                        store.load_demo_subscription();
                                    })
                                    .child(tv_icon(TvIcon::Sparkles, 17.0, "#FBBF24"))
                                    .child(
                                        text("载入测试订阅")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(rgb(0xf1f5f9)),
                                    ),
                            ),
                    )
                    .child(dynamic(move || {
                        let entries = store.multi_repo_entries.get();
                        if entries.is_empty() {
                            return None;
                        }
                        Some(
                            scroll()
                                .max_h(px(260.0))
                                .child(view().gap(px(8.0)).children(
                                    entries.into_iter().enumerate().map(move |(idx, entry)| {
                                        let is_focused =
                                            move || focus.is(TvZone::RepoModal, idx + 3);
                                        let sub_ref = tv_focus_ref(is_focused);
                                        let label = format!(
                                            "{} ({})",
                                            entry.name,
                                            middle_truncate(&entry.url, 40)
                                        );
                                        view()
                                            .test_id(&format!("sub-repo-{idx}"))
                                            .element_ref(&sub_ref)
                                            .px(px(14.0))
                                            .py(px(10.0))
                                            .rounded(px(10.0))
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .bg(rgb(0x182030))
                                            .border_2()
                                            .border_color(move || {
                                                if is_focused() {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                } else {
                                                    AdaptiveColor::rgb(0x263147, 0x263147)
                                                }
                                            })
                                            .on_press(move || store.select_sub_repo(entry.clone()))
                                            .child(
                                                text(label)
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(rgb(0xe2e8f0)),
                                            )
                                    }),
                                )),
                        )
                    })),
            )
    })
}
