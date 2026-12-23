//! Flat zero-blur centered TV subscription repository dialog (FongMi parity):
//! supports custom config name (`input-repo-name`), URL/path/M3U/JSON (`input-repo-url`),
//! in-place edit / refresh / delete for saved configs, and multi-repo/DC sub-list with D-Pad focus.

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
            .on_press(move || {
                store.editing_repo_id.set(None);
                focus.close_repo_modal(store);
            })
            .child(
                view()
                    .test_id("tv-repo-modal-card")
                    .p(px(pad))
                    .w(px(680.0))
                    .max_h(px(600.0))
                    .rounded(px(modal_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .gap(px(14.0))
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
                                    .child(tv_icon(TvIcon::Folder, 22.0, "#7CC0FF"))
                                    .child(
                                        text(move || {
                                            if store.editing_repo_id.with(Option::is_some) {
                                                "编辑订阅仓库"
                                            } else {
                                                "手动配置订阅仓库"
                                            }
                                        })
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
                                    .on_press(move || {
                                        store.editing_repo_id.set(None);
                                        focus.close_repo_modal(store);
                                    })
                                    .child(
                                        text("关闭")
                                            .text_sm()
                                            .number_of_lines(1)
                                            .text_color(rgb(0xe2e8f0)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .gap(px(10.0))
                            .child(
                                input()
                                    .test_id("input-repo-name")
                                    .h(px(42.0))
                                    .value(store.repo_input_name)
                                    .on_change(move |v: &str| {
                                        store.repo_input_name.set(v.to_string())
                                    })
                                    .placeholder("配置名称（可选，留空自动识别）")
                                    .px_4()
                                    .rounded(px(10.0))
                                    .bg(rgb(0x0c0f17))
                                    .border_1()
                                    .border_color(rgb(0x273147))
                                    .text_sm()
                                    .text_color(rgb(0xf8fafc)),
                            )
                            .child(
                                input()
                                    .test_id("input-repo-url")
                                    .h(px(44.0))
                                    .value(store.repo_input_url)
                                    .on_change(move |v: &str| {
                                        store.repo_input_url.set(v.to_string())
                                    })
                                    .on_submit(move |v: &str| {
                                        if store.editing_repo_id.with(Option::is_some) {
                                            store.save_repo_edit();
                                        } else {
                                            store.import_repo_url(v.to_string(), None);
                                        }
                                    })
                                    .placeholder(
                                        "输入订阅链接、本地文件路径、M3U 直播源或粘贴 JSON...",
                                    )
                                    .px_4()
                                    .rounded(px(10.0))
                                    .bg(rgb(0x0c0f17))
                                    .border_1()
                                    .border_color(rgb(0x273147))
                                    .text_sm()
                                    .text_color(rgb(0xf8fafc)),
                            ),
                    )
                    .child(dynamic(move || {
                        let is_editing = store.editing_repo_id.with(Option::is_some);
                        if is_editing {
                            view()
                                .flex_row()
                                .gap(px(12.0))
                                .child(
                                    view()
                                        .test_id("btn-save-repo-edit")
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
                                        .bg(rgb(0x4a9eff))
                                        .border_2()
                                        .border_color(move || {
                                            if focus.is(TvZone::RepoModal, 0) {
                                                AdaptiveColor::rgb(0xffffff, 0xffffff)
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .on_press(move || store.save_repo_edit())
                                        .child(tv_icon(TvIcon::Check, 17.0, "#06111E"))
                                        .child(
                                            text("保存修改")
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::BOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0x06111e)),
                                        ),
                                )
                                .child(
                                    view()
                                        .test_id("btn-cancel-repo-edit")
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
                                        .on_press(move || store.cancel_edit_repo())
                                        .child(
                                            text("取消编辑")
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0xf1f5f9)),
                                        ),
                                )
                                .into_element()
                        } else {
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
                                        .bg(rgb(0x4a9eff))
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
                                        .child(tv_icon(TvIcon::Check, 17.0, "#06111E"))
                                        .child(
                                            text("导入订阅")
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::BOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0x06111e)),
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
                                        .child(tv_icon(TvIcon::Sparkles, 17.0, "#7CC0FF"))
                                        .child(
                                            text("载入测试订阅")
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(1)
                                                .text_color(rgb(0xf1f5f9)),
                                        ),
                                )
                                .into_element()
                        }
                    }))
                    .child(dynamic(move || {
                        let entries = store.multi_repo_entries.get();
                        let multi_len = entries.len();
                        let saved = store.repos.get();
                        if entries.is_empty() && saved.is_empty() {
                            return None;
                        }
                        Some(
                            scroll().max_h(px(260.0)).child(
                                view()
                                    .gap(px(10.0))
                                    .child((!entries.is_empty()).then(|| {
                                        view()
                                            .gap(px(6.0))
                                            .child(
                                                text(format!(
                                                    "选择多仓子线路（共 {} 条）",
                                                    entries.len()
                                                ))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x94a3b8)),
                                            )
                                            .children(entries.into_iter().enumerate().map(
                                                move |(idx, entry)| {
                                                    let is_focused = move || {
                                                        focus.is(TvZone::RepoModal, idx + 3)
                                                    };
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
                                                                AdaptiveColor::rgb(
                                                                    0xffffff, 0xffffff,
                                                                )
                                                            } else {
                                                                AdaptiveColor::rgb(
                                                                    0x263147, 0x263147,
                                                                )
                                                            }
                                                        })
                                                        .on_press(move || {
                                                            store.select_sub_repo(entry.clone())
                                                        })
                                                        .child(
                                                            text(label)
                                                                .text_xs()
                                                                .number_of_lines(1)
                                                                .text_color(rgb(0xe2e8f0)),
                                                        )
                                                },
                                            ))
                                    }))
                                    .child((!saved.is_empty()).then(|| {
                                        view()
                                            .gap(px(6.0))
                                            .child(
                                                text(format!(
                                                    "已保存的配置（共 {} 个）",
                                                    saved.len()
                                                ))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x94a3b8)),
                                            )
                                            .children(saved.into_iter().enumerate().map(
                                                move |(s_idx, repo)| {
                                                    let rid = repo.id.clone();
                                                    let repo_edit = repo.clone();
                                                    let id_sw = rid.clone();
                                                    let id_rf = rid.clone();
                                                    let id_del = rid.clone();
                                                    let is_act = repo.is_active;
                                                    let focus_slot = 3 + multi_len + s_idx;
                                                    let is_focused = move || {
                                                        focus.is(TvZone::RepoModal, focus_slot)
                                                    };
                                                    let row_ref = tv_focus_ref(is_focused);
                                                    view()
                                                        .element_ref(&row_ref)
                                                        .px(px(12.0))
                                                        .py(px(8.0))
                                                        .rounded(px(10.0))
                                                        .bg(if is_act {
                                                            rgb(0x122238)
                                                        } else {
                                                            rgb(0x182030)
                                                        })
                                                        .border_2()
                                                        .border_color(move || {
                                                            if is_focused() {
                                                                AdaptiveColor::rgb(
                                                                    0xffffff, 0xffffff,
                                                                )
                                                            } else if is_act {
                                                                AdaptiveColor::rgb(
                                                                    0x4a9eff, 0x4a9eff,
                                                                )
                                                            } else {
                                                                AdaptiveColor::rgb(
                                                                    0x263147, 0x263147,
                                                                )
                                                            }
                                                        })
                                                        .flex_row()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(8.0))
                                                        .child(
                                                            view()
                                                                .test_id(&format!(
                                                                    "repo-switch-{rid}"
                                                                ))
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(8.0))
                                                                .cursor_pointer()
                                                                .on_press(move || {
                                                                    store.switch_saved_repo(
                                                                        id_sw.clone(),
                                                                    )
                                                                })
                                                                .child(is_act.then(|| {
                                                                    tv_icon(
                                                                        TvIcon::Check,
                                                                        15.0,
                                                                        "#7CC0FF",
                                                                    )
                                                                }))
                                                                .child(
                                                                    text(repo.name)
                                                                        .flex_1()
                                                                        .min_w(px(0.0))
                                                                        .text_sm()
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .number_of_lines(1)
                                                                        .text_color(rgb(0xf8fafc)),
                                                                ),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(6.0))
                                                                .flex_shrink_0()
                                                                .child(
                                                                    view()
                                                                        .test_id(&format!(
                                                                            "repo-edit-{rid}"
                                                                        ))
                                                                        .w(px(32.0))
                                                                        .h(px(32.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(rgb(0x222c42))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            store.start_edit_repo(
                                                                                repo_edit.clone(),
                                                                            )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Edit,
                                                                            14.0,
                                                                            "#E2E8F0",
                                                                        )),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .test_id(&format!(
                                                                            "repo-refresh-{rid}"
                                                                        ))
                                                                        .w(px(32.0))
                                                                        .h(px(32.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(rgb(0x222c42))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            store
                                                                                .refresh_saved_repo(
                                                                                    id_rf.clone(),
                                                                                )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Refresh,
                                                                            14.0,
                                                                            "#E2E8F0",
                                                                        )),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .test_id(&format!(
                                                                            "repo-delete-{rid}"
                                                                        ))
                                                                        .w(px(32.0))
                                                                        .h(px(32.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(rgb(0x3a1c22))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            store.delete_saved_repo(
                                                                                id_del.clone(),
                                                                            )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Trash,
                                                                            14.0,
                                                                            "#FB7185",
                                                                        )),
                                                                ),
                                                        )
                                                },
                                            ))
                                    })),
                            ),
                        )
                    })),
            )
    })
}
