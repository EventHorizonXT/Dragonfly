//! Flat zero-blur centered TV subscription repository dialog (FongMi parity):
//! Shares one unified action table (`tv_repo_actions`) across rendering and D-Pad OK
//! (HIG-06), confirms destructive repo deletion (HIG-02), and clamps cleanly inside safe viewport
//! bounds (HIG-71).

use nsh_base::input;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::design::{Radius, Spacing, inner_radius, middle_truncate};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};
use super::tv_modal_bounds;

pub fn tv_repo_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.repo_modal_open, move || {
        let modal_r = Radius::MODAL;
        let pad = Spacing::XL;
        let inner_r = inner_radius(modal_r, pad);

        // Shared action indices match `tv_repo_actions(store)` 1:1:
        // 0 = InputName, 1 = InputUrl, 2 = SaveEdit/Import, 3 = CancelEdit/LoadDemo, 4 = Close,
        // 5..5+multi = SubRepo(i), then 4 slots per saved repo: Switch, Edit, Refresh, Delete.
        let r_name = tv_focus_ref(move || focus.is(TvZone::RepoModal, 0));
        let r_url = tv_focus_ref(move || focus.is(TvZone::RepoModal, 1));
        let r_act0 = tv_focus_ref(move || focus.is(TvZone::RepoModal, 2));
        let r_act1 = tv_focus_ref(move || focus.is(TvZone::RepoModal, 3));
        let r_close = tv_focus_ref(move || focus.is(TvZone::RepoModal, 4));

        let name_input_el = element_ref();
        let url_input_el = element_ref();
        focus.repo_name_input_ref.set(Some(name_input_el));
        focus.repo_url_input_ref.set(Some(url_input_el));

        view()
            .test_id("tv-repo-modal-scrim")
            .absolute()
            .inset_0()
            .z_index(73)
            .bg(rgba(0x05070bd9))
            .items_center()
            .justify_center()
            .on_press(move || {
                focus.close_repo_modal(store);
            })
            .child(dynamic(move || {
                let (card_w, card_h) = tv_modal_bounds(store, 740.0, 620.0);
                let card_pad = if card_h < 340.0 { 12.0 } else { pad };
                let body_max_h = (card_h - card_pad * 2.0 - 54.0).max(40.0);
                let is_editing = store.editing_repo_id.with(Option::is_some);
                let entries = store.multi_repo_entries.get();
                let multi_len = entries.len();
                let saved = store.repos.get();

                view()
                    .test_id("tv-repo-modal-card")
                    .p(px(card_pad))
                    .w(px(card_w))
                    .max_h(px(card_h))
                    .overflow_hidden()
                    .rounded(px(modal_r))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .gap(px(10.0))
                    .on_press(|| {})
                    // Pinned header + Close (slot 4)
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
                                        text(if is_editing {
                                            "编辑订阅仓库"
                                        } else {
                                            "手动配置订阅仓库"
                                        })
                                        .text_size(px(21.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("btn-close-repo-modal")
                                    .element_ref(&r_close)
                                    .flex_shrink_0()
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(inner_r))
                                    .cursor_pointer()
                                    .bg(rgb(0x1b2234))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 4) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                        }
                                    })
                                    .on_press(move || focus.close_repo_modal(store))
                                    .child(
                                        text("关闭")
                                            .text_size(px(15.0))
                                            .number_of_lines(1)
                                            .text_color(rgb(0xe2e8f0)),
                                    ),
                            ),
                    )
                    // HIG-71: Single outer scrollable body so even 400x280 preview windows have
                    // visible scrollable height for inputs, actions, sub-repos, and saved repos!
                    .child(
                        scroll()
                            .flex_1()
                            .max_h(px(body_max_h))
                            .child(
                                view()
                                    .gap(px(12.0))
                                    // Focusable inputs (slots 0 & 1, HIG-06)
                                    .child(
                        view()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .element_ref(&r_name)
                                    .rounded(px(10.0))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 0) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x273147, 0x273147)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.repo_modal_idx.set(0);
                                        focus.repo_editing_input.set(Some(0));
                                        name_input_el.focus();
                                    })
                                    .child(
                                        input()
                                            .test_id("input-repo-name")
                                            .element_ref(&name_input_el)
                                            .h(px(44.0))
                                            .value(store.repo_input_name)
                                            .on_change(move |v: &str| {
                                                store.repo_input_name.set(v.to_string())
                                            })
                                            // HIG-06: Pressing Enter/Next in Name moves directly to URL input
                                            .on_submit(move |_: &str| {
                                                focus.repo_modal_idx.set(1);
                                                focus.repo_editing_input.set(Some(1));
                                                url_input_el.focus();
                                            })
                                            .placeholder("配置名称（可选，留空自动识别）")
                                            .px_4()
                                            .rounded(px(8.0))
                                            .bg(rgb(0x0c0f17))
                                            .text_size(px(15.0))
                                            .text_color(rgb(0xf8fafc)),
                                    ),
                            )
                            .child(
                                view()
                                    .element_ref(&r_url)
                                    .rounded(px(10.0))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::RepoModal, 1) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x273147, 0x273147)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.repo_modal_idx.set(1);
                                        focus.repo_editing_input.set(Some(1));
                                        url_input_el.focus();
                                    })
                                    .child(
                                        input()
                                            .test_id("input-repo-url")
                                            .element_ref(&url_input_el)
                                            .h(px(44.0))
                                            .value(store.repo_input_url)
                                            .on_change(move |v: &str| {
                                                store.repo_input_url.set(v.to_string())
                                            })
                                            .on_submit(move |v: &str| {
                                                let _ = focus.exit_repo_text_edit(store);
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
                                            .rounded(px(8.0))
                                            .bg(rgb(0x0c0f17))
                                            .text_size(px(15.0))
                                            .text_color(rgb(0xf8fafc)),
                                    ),
                            ),
                    )
                    // Primary action row (slots 2 & 3, synced cleanly with Edit mode vs Add mode!)
                    .child(if is_editing {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .test_id("btn-save-repo-edit")
                                    .element_ref(&r_act0)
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
                                        if focus.is(TvZone::RepoModal, 2) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .on_press(move || focus.activate_repo_modal_item(store, 2))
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
                                    .element_ref(&r_act1)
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
                                        if focus.is(TvZone::RepoModal, 3) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                        }
                                    })
                                    .on_press(move || focus.activate_repo_modal_item(store, 3))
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
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .test_id("btn-import-repo")
                                    .element_ref(&r_act0)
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
                                        if focus.is(TvZone::RepoModal, 2) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .on_press(move || focus.activate_repo_modal_item(store, 2))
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
                                    .element_ref(&r_act1)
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
                                        if focus.is(TvZone::RepoModal, 3) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a354d, 0x2a354d)
                                        }
                                    })
                                    .on_press(move || focus.activate_repo_modal_item(store, 3))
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
                    })
                    // Sub-repos & saved repos inside the single scrollable modal body (HIG-06, HIG-02, HIG-71)
                    .child((!entries.is_empty() || !saved.is_empty()).then(|| {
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
                                                .text_size(px(14.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x98a4bc)),
                                            )
                                            .children(entries.into_iter().enumerate().map(
                                                move |(idx, entry)| {
                                                    let slot = 5 + idx;
                                                    let is_focused =
                                                        move || focus.is(TvZone::RepoModal, slot);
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
                                                            focus.activate_repo_modal_item(
                                                                store, slot,
                                                            )
                                                        })
                                                        .child(
                                                            text(label)
                                                                .text_size(px(14.0))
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
                                                .text_size(px(14.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x98a4bc)),
                                            )
                                            .children(saved.into_iter().enumerate().map(
                                                move |(s_idx, repo)| {
                                                    let rid = repo.id.clone();
                                                    let is_act = repo.is_active;
                                                    let base = 5 + multi_len + s_idx * 4;
                                                    let sw_slot = base;
                                                    let ed_slot = base + 1;
                                                    let rf_slot = base + 2;
                                                    let dl_slot = base + 3;

                                                    let sw_focused = move || {
                                                        focus.is(TvZone::RepoModal, sw_slot)
                                                    };
                                                    let ed_focused = move || {
                                                        focus.is(TvZone::RepoModal, ed_slot)
                                                    };
                                                    let rf_focused = move || {
                                                        focus.is(TvZone::RepoModal, rf_slot)
                                                    };
                                                    let dl_focused = move || {
                                                        focus.is(TvZone::RepoModal, dl_slot)
                                                    };

                                                    let sw_ref = tv_focus_ref(sw_focused);
                                                    let ed_ref = tv_focus_ref(ed_focused);
                                                    let rf_ref = tv_focus_ref(rf_focused);
                                                    let dl_ref = tv_focus_ref(dl_focused);

                                                    view()
                                                        .px(px(10.0))
                                                        .py(px(8.0))
                                                        .rounded(px(10.0))
                                                        .bg(if is_act {
                                                            rgb(0x122238)
                                                        } else {
                                                            rgb(0x182030)
                                                        })
                                                        .border_1()
                                                        .border_color(if is_act {
                                                            rgb(0x4a9eff)
                                                        } else {
                                                            rgb(0x263147)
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
                                                                .element_ref(&sw_ref)
                                                                .flex_1()
                                                                .min_w(px(0.0))
                                                                .px(px(8.0))
                                                                .py(px(6.0))
                                                                .rounded(px(8.0))
                                                                .border_2()
                                                                .border_color(move || {
                                                                    if sw_focused() {
                                                                        AdaptiveColor::rgb(
                                                                            0xffffff, 0xffffff,
                                                                        )
                                                                    } else {
                                                                        AdaptiveColor::TRANSPARENT
                                                                    }
                                                                })
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(8.0))
                                                                .cursor_pointer()
                                                                .on_press(move || {
                                                                    focus.activate_repo_modal_item(
                                                                        store, sw_slot,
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
                                                                        .text_size(px(15.0))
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
                                                                        .element_ref(&ed_ref)
                                                                        .w(px(36.0))
                                                                        .h(px(36.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(rgb(0x222c42))
                                                                        .border_2()
                                                                        .border_color(move || {
                                                                            if ed_focused() {
                                                                                AdaptiveColor::rgb(
                                                                                    0xffffff,
                                                                                    0xffffff,
                                                                                )
                                                                            } else {
                                                                                AdaptiveColor::TRANSPARENT
                                                                            }
                                                                        })
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            focus
                                                                                .activate_repo_modal_item(
                                                                                    store, ed_slot,
                                                                                )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Edit,
                                                                            15.0,
                                                                            "#E2E8F0",
                                                                        )),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .test_id(&format!(
                                                                            "repo-refresh-{rid}"
                                                                        ))
                                                                        .element_ref(&rf_ref)
                                                                        .w(px(36.0))
                                                                        .h(px(36.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(rgb(0x222c42))
                                                                        .border_2()
                                                                        .border_color(move || {
                                                                            if rf_focused() {
                                                                                AdaptiveColor::rgb(
                                                                                    0xffffff,
                                                                                    0xffffff,
                                                                                )
                                                                            } else {
                                                                                AdaptiveColor::TRANSPARENT
                                                                            }
                                                                        })
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            focus
                                                                                .activate_repo_modal_item(
                                                                                    store, rf_slot,
                                                                                )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Refresh,
                                                                            15.0,
                                                                            "#E2E8F0",
                                                                        )),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .test_id(&format!(
                                                                            "repo-delete-{rid}"
                                                                        ))
                                                                        .element_ref(&dl_ref)
                                                                        .w(px(36.0))
                                                                        .h(px(36.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(move || {
                                                                            if dl_focused() {
                                                                                AdaptiveColor::rgb(
                                                                                    0xc81e2b,
                                                                                    0xc81e2b,
                                                                                )
                                                                            } else {
                                                                                AdaptiveColor::rgb(
                                                                                    0x3a1c22,
                                                                                    0x3a1c22,
                                                                                )
                                                                            }
                                                                        })
                                                                        .border_2()
                                                                        .border_color(move || {
                                                                            if dl_focused() {
                                                                                AdaptiveColor::rgb(
                                                                                    0xffffff,
                                                                                    0xffffff,
                                                                                )
                                                                            } else {
                                                                                AdaptiveColor::TRANSPARENT
                                                                            }
                                                                        })
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            focus
                                                                                .activate_repo_modal_item(
                                                                                    store, dl_slot,
                                                                                )
                                                                        })
                                                                        .child(tv_icon(
                                                                            TvIcon::Trash,
                                                                            15.0,
                                                                            "#FFFFFF",
                                                                        )),
                                                                ),
                                                        )
                                                },
                                            ))
                                    }))
                    })),
                            ),
                    )
            }))
    })
}
