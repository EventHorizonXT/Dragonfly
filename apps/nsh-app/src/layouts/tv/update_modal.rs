//! Flat 10-foot TV Leanback In-App Update Modal (strictly zero blur, zero shadow,
//! 100% D-Pad navigable across the 3 parallel download routes and action buttons).

use core_model::{UpdateDownloadRoute, UpdateDownloadState, UpdatePlatform};
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::components::update_modal::{update_route_description, update_route_test_id_suffix};
use crate::state::{AppStore, format_update_bytes, format_update_speed};

use super::focus::{TvFocus, TvZone, tv_focus_ref};
use super::tv_modal_bounds;

pub fn tv_update_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.update_modal_open, move || {
        let route_refs = [
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 0)),
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 1)),
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 2)),
        ];
        let act_refs = [
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 3)),
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 4)),
            tv_focus_ref(move || focus.is(TvZone::UpdateModal, 5)),
        ];

        view()
            .test_id("tv-update-modal")
            .absolute()
            .inset_0()
            .z_index(74)
            .bg(rgba(0x05070be0))
            .items_center()
            .justify_center()
            .child(dynamic(move || {
                let checking = store.update_checking.get();
                let check_result = store.update_check_result.get();
                let check_error = store.update_error.get();
                let progress = store.update_download_progress.get();
                let selected_route = store.update_prefs.with(|p| p.download_route);
                let is_downloading = store.is_update_download_active();
                let current_ver = store.current_version_display();
                let platform = store.current_update_platform();

                let version_badge = match &check_result {
                    Some(res) if res.has_update => format!("{current_ver} → {}", res.latest_tag),
                    Some(_) => format!("{current_ver}（已是最新）"),
                    None => current_ver.clone(),
                };

                let has_update = check_error.is_none()
                    && check_result.as_ref().is_some_and(|r| r.has_update);
                let can_direct = check_error.is_none()
                    && check_result.as_ref().is_some_and(|r| {
                        r.has_update && r.can_direct_download && r.asset.is_some()
                    });
                let dl_state = progress.as_ref().map(|p| p.state);
                let dl_verified = progress
                    .as_ref()
                    .is_some_and(|p| p.verified_sha256.is_some());

                let primary_label = match dl_state {
                    Some(
                        UpdateDownloadState::Queued
                        | UpdateDownloadState::Downloading
                        | UpdateDownloadState::Verifying
                        | UpdateDownloadState::SwitchingRoute,
                    ) => "取消下载",
                    Some(UpdateDownloadState::Completed) if dl_verified => "打开安装包",
                    Some(UpdateDownloadState::Completed) => "前往 GitHub Releases",
                    _ if check_error.is_some() => "重试检查",
                    _ if can_direct => "立即下载更新",
                    _ if has_update => "前往 GitHub Releases",
                    _ if checking => "正在检查...",
                    _ => "重新检查",
                };

                let secondary_label = match dl_state {
                    Some(
                        UpdateDownloadState::Queued
                        | UpdateDownloadState::Downloading
                        | UpdateDownloadState::Verifying
                        | UpdateDownloadState::SwitchingRoute,
                    ) => "后台继续下载",
                    Some(UpdateDownloadState::Completed) => {
                        if platform == UpdatePlatform::MacosArm64 {
                            "在访达中显示"
                        } else {
                            "打开所在目录"
                        }
                    }
                    _ if has_update => "跳过此版本",
                    _ => "GitHub Releases",
                };

                let status_block = if checking {
                    view()
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x111a2c))
                        .border_1()
                        .border_color(rgb(0x28436e))
                        .child(
                            text(format!(
                                "正在通过 {} 检查最新版本...",
                                selected_route.short_name()
                            ))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x7cc0ff)),
                        )
                        .into_element()
                } else if let Some(err) = check_error.clone() {
                    let friendly = AppStore::humanize_error_message(&err);
                    view()
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x261217))
                        .border_1()
                        .border_color(rgb(0x7f1d1d))
                        .child(
                            text(format!("检查更新失败：{friendly}"))
                                .text_size(px(15.0))
                                .text_color(rgb(0xfca5a5)),
                        )
                        .into_element()
                } else if let Some(ref res) = check_result
                    && res.has_update
                {
                    let notes = if res.release_notes.trim().is_empty() {
                        "此版本未附带更新说明。".to_string()
                    } else {
                        res.release_notes.clone()
                    };
                    let asset_line = res
                        .asset
                        .as_ref()
                        .map(|a| {
                            let sz = if a.size > 0 {
                                format!(" · {}", format_update_bytes(a.size))
                            } else {
                                String::new()
                            };
                            format!(
                                "安装包：{}{}（检查线路：{}）",
                                a.name,
                                sz,
                                res.resolved_route.short_name()
                            )
                        })
                        .unwrap_or_else(|| {
                            "未匹配到当前设备安装包，可前往 Releases 查看".to_string()
                        });
                    view()
                        .p(px(14.0))
                        .gap(px(6.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x0c0f17))
                        .border_1()
                        .border_color(rgb(0x222a3d))
                        .child(
                            text(notes)
                                .text_xs()
                                .line_height(px(19.0))
                                .number_of_lines(5)
                                .text_color(rgb(0xe2e8f0)),
                        )
                        .child(
                            text(asset_line)
                                .text_xs()
                                .tabular_nums()
                                .number_of_lines(1)
                                .text_color(rgb(0x94a3b8)),
                        )
                        .into_element()
                } else if let Some(ref res) = check_result {
                    view()
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x0e241f))
                        .border_1()
                        .border_color(rgb(0x1f5c4e))
                        .child(
                            text(format!(
                                "当前已是最新版本 {}（检查线路：{}）",
                                current_ver,
                                res.resolved_route.short_name()
                            ))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x38d9c0)),
                        )
                        .into_element()
                } else {
                    view().into_element()
                };

                let progress_block = progress.as_ref().map(|prog| {
                    let pct = if prog.total_bytes > 0 {
                        (prog.downloaded_bytes as f32 / prog.total_bytes as f32).clamp(0.0, 1.0)
                    } else if prog.state == UpdateDownloadState::Completed {
                        1.0
                    } else {
                        0.0
                    };
                    let pct_int = (pct * 100.0).round() as u32;
                    let spd = if prog.state == UpdateDownloadState::Downloading
                        && prog.speed_bytes_per_sec > 0
                    {
                        format!(" · {}", format_update_speed(prog.speed_bytes_per_sec))
                    } else {
                        String::new()
                    };
                    let bar_color = match prog.state {
                        UpdateDownloadState::Completed => rgb(0x38d9c0),
                        UpdateDownloadState::Failed => rgb(0xf0545c),
                        _ => rgb(0x4a9eff),
                    };

                    view()
                        .p(px(14.0))
                        .gap(px(8.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x0c0f17))
                        .border_1()
                        .border_color(rgb(0x222a3d))
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(
                                    text(format!(
                                        "{}（当前线路：{}）",
                                        if prog.state == UpdateDownloadState::Failed {
                                            AppStore::humanize_error_message(&prog.status_message)
                                        } else {
                                            prog.status_message.clone()
                                        },
                                        prog.active_route.short_name()
                                    ))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(rgb(0xf8fafc)),
                                )
                                .child(
                                    text(format!("{pct_int}%{spd}"))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .tabular_nums()
                                        .text_color(rgb(0x7cc0ff)),
                                ),
                        )
                        .child(
                            view()
                                .w_full()
                                .h(px(8.0))
                                .rounded(px(4.0))
                                .overflow_hidden()
                                .bg(rgb(0x1f2738))
                                .child(view().h_full().w(relative(pct)).bg(bar_color)),
                        )
                        .child(
                            (prog.state == UpdateDownloadState::Completed
                                && prog.verified_sha256.is_some())
                            .then(|| {
                                text("SHA-256 完整性校验已通过")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0x38d9c0))
                            }),
                        )
                });

                let (card_w, card_h) = tv_modal_bounds(store, 780.0, 620.0);

                view()
                    .w(px(card_w))
                    .max_h(px(card_h))
                    .rounded(px(22.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .p(px(26.0))
                    .gap(px(16.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(tv_icon(TvIcon::Download, 24.0, "#4A9EFF"))
                                    .child(
                                        text("应用更新")
                                            .text_size(px(22.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                view()
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(0x1b2436))
                                    .child(
                                        text(version_badge)
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .tabular_nums()
                                            .text_color(rgb(0x7cc0ff)),
                                    ),
                            ),
                    )
                    // Scrollable body keeps action buttons pinned even on compact TV viewports (HIG-71)
                    .child(
                        scroll().flex_1().child(
                            view()
                                .gap(px(14.0))
                                .child(status_block)
                                // 3 Parallel Selectable Download Routes (D-Pad row 0: indices 0, 1, 2)
                                .child(
                        view()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        text("安装包下载线路（方向键左右切换 · 即时保存）")
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xcbd5e1)),
                                    )
                                    .child(is_downloading.then(|| {
                                        text("下载中暂不可切换")
                                            .text_size(px(14.0))
                                            .text_color(rgb(0xf5b841))
                                    })),
                            )
                            .child(view().flex_row().flex_wrap().gap(px(10.0)).children(
                                UpdateDownloadRoute::ALL.into_iter().enumerate().map(
                                    move |(idx, route)| {
                                        let active = selected_route == route;
                                        let is_focused = move || focus.is(TvZone::UpdateModal, idx);
                                        let tid = format!(
                                            "tv-update-modal-route-{}",
                                            update_route_test_id_suffix(route)
                                        );
                                        view()
                                            .test_id(&tid)
                                            .element_ref(&route_refs[idx])
                                            .flex_1()
                                            .min_w(px(140.0))
                                            .p(px(12.0))
                                            .gap(px(4.0))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(move || {
                                                if is_focused() {
                                                    AdaptiveColor::rgb(0x222c42, 0x222c42)
                                                } else if active {
                                                    AdaptiveColor::rgb(0x17243a, 0x17243a)
                                                } else {
                                                    AdaptiveColor::rgb(0x0d1018, 0x0d1018)
                                                }
                                            })
                                            .border_2()
                                            .border_color(move || {
                                                if is_focused() {
                                                    AdaptiveColor::rgb(0xffffff, 0xffffff)
                                                } else if active {
                                                    AdaptiveColor::rgb(0x4a9eff, 0x4a9eff)
                                                } else {
                                                    AdaptiveColor::rgb(0x22293b, 0x22293b)
                                                }
                                            })
                                            .on_press(move || {
                                                focus.update_modal_idx.set(idx);
                                                if !store.is_update_download_active() {
                                                    store.set_update_download_route(route);
                                                }
                                            })
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        text(route.display_name())
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .text_size(px(14.0))
                                                            .font_weight(FontWeight::BOLD)
                                                            .number_of_lines(1)
                                                            .text_color(if active {
                                                                rgb(0x7cc0ff)
                                                            } else {
                                                                rgb(0xf8fafc)
                                                            }),
                                                    )
                                                    .child(active.then(|| {
                                                        tv_icon(TvIcon::Check, 14.0, "#4A9EFF")
                                                    })),
                                            )
                                            .child(
                                                text(update_route_description(route))
                                                    .text_size(px(13.0))
                                                    .line_height(px(18.0))
                                                    .number_of_lines(2)
                                                    .text_color(rgb(0x98a4bc)),
                                            )
                                    },
                                ),
                            )),
                    )
                                .child(progress_block),
                        ),
                    )
                    // Action buttons row (D-Pad row 1: indices 3, 4, 5; wraps on narrow preview windows per HIG-71)
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .test_id("tv-update-modal-primary")
                                    .element_ref(&act_refs[0])
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .items_center()
                                    .justify_center()
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(if is_downloading {
                                        rgb(0xc81e2b)
                                    } else {
                                        rgb(0x4a9eff)
                                    })
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::UpdateModal, 3) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .on_press(move || {
                                        focus.update_modal_idx.set(3);
                                        focus.activate_update_modal_item(store, 3);
                                    })
                                    .child(
                                        text(primary_label)
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if is_downloading {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(0x06111e)
                                            }),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("tv-update-modal-secondary")
                                    .element_ref(&act_refs[1])
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(rgb(0x1c2334))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::UpdateModal, 4) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2c364f, 0x2c364f)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.update_modal_idx.set(4);
                                        focus.activate_update_modal_item(store, 4);
                                    })
                                    .child(
                                        text(secondary_label)
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xf1f5f9)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("tv-update-modal-close")
                                    .element_ref(&act_refs[2])
                                    .w(px(130.0))
                                    .items_center()
                                    .justify_center()
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(rgb(0x181d2b))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::UpdateModal, 5) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x273045, 0x273045)
                                        }
                                    })
                                    .on_press(move || focus.close_update_modal(store))
                                    .child(
                                        text("关闭")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xcbd5e1)),
                                    ),
                            ),
                    )
            }))
    })
}
