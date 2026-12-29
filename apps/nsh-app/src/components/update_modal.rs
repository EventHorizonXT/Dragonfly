//! Cross-platform Liquid Glass In-App Update Modal & reusable 3-route selector
//! shared across Desktop (macOS / Windows / Linux) and Mobile / iPad (iOS / iPadOS / Android).

use core_model::{
    RouteAttemptRecord, UpdateDownloadProgress, UpdateDownloadRoute, UpdateDownloadState,
    UpdatePlatform,
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    hit_slop_touch, is_store_dark, signal_info, signal_live, signal_success, signal_warning,
};
use crate::state::{AppStore, format_update_bytes, format_update_speed};

/// Exact fallback policy description shown under each of the 3 parallel download routes.
pub fn update_route_description(route: UpdateDownloadRoute) -> &'static str {
    match route {
        UpdateDownloadRoute::GhProxyCom => {
            "失败/超时/断流/校验不通过时自动回退 ghproxy.net → GitHub"
        }
        UpdateDownloadRoute::GhProxyNet => {
            "失败/超时/断流/校验不通过时自动回退 gh-proxy.com → GitHub"
        }
        UpdateDownloadRoute::GithubDirect => "仅直连 GitHub，不走任何第三方镜像",
    }
}

/// Canonical test_id suffix for each selectable download route.
pub fn update_route_test_id_suffix(route: UpdateDownloadRoute) -> &'static str {
    match route {
        UpdateDownloadRoute::GhProxyCom => "gh-proxy-com",
        UpdateDownloadRoute::GhProxyNet => "gh-proxy-net",
        UpdateDownloadRoute::GithubDirect => "github-direct",
    }
}

/// Renders the 3 parallel selectable 「安装包下载线路」 option cards.
/// All 3 routes are always visible side-by-side at equal hierarchy with `gh-proxy.com` default.
pub fn update_route_selector(
    store: AppStore,
    test_id_prefix: &'static str,
    disabled: bool,
) -> impl IntoElement {
    dynamic(move || {
        let selected_route = store.update_prefs.with(|p| p.download_route);
        let is_dark = is_store_dark(store);

        view()
            .w_full()
            .gap(px(8.0))
            .children(UpdateDownloadRoute::ALL.into_iter().map(move |route| {
                let active = selected_route == route;
                let tid = format!("{test_id_prefix}-{}", update_route_test_id_suffix(route));
                let label = route.display_name();
                let desc = update_route_description(route);

                button()
                    .test_id(&tid)
                    .accessibility_label(label)
                    .selected(active)
                    .disabled(disabled)
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(Radius::CONTROL))
                    .border_curve(BorderCurve::Continuous)
                    .border_1()
                    .border_color(move || {
                        if active {
                            theme().primary.opacity(0.75)
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if active {
                            theme().accent
                        } else {
                            theme().muted.opacity(0.55)
                        }
                    })
                    .opacity(if disabled && !active { 0.58 } else { 1.0 })
                    .cursor_pointer()
                    .transition_all()
                    .duration(Motion::dur(Motion::DUR_FAST))
                    .ease_bezier(
                        Motion::EASE_OUT_STRONG.0,
                        Motion::EASE_OUT_STRONG.1,
                        Motion::EASE_OUT_STRONG.2,
                        Motion::EASE_OUT_STRONG.3,
                    )
                    .active(|s| s.scale(0.99))
                    .on_press(move || {
                        if !disabled {
                            haptic(Haptic::Selection);
                            store.set_update_download_route(route);
                        }
                    })
                    .child(
                        view()
                            .w(px(20.0))
                            .h(px(20.0))
                            .flex_shrink_0()
                            .rounded(px(Radius::PILL))
                            .border_1()
                            .border_color(move || {
                                if active {
                                    theme().primary
                                } else {
                                    theme().muted_foreground.opacity(0.45)
                                }
                            })
                            .bg(move || {
                                if active {
                                    theme().primary
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .items_center()
                            .justify_center()
                            .child(active.then(|| {
                                app_icon(
                                    AppIcon::Shared(TvIcon::Check),
                                    12.0,
                                    IconColors::primary_fg(is_dark),
                                )
                            })),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                text(label)
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .number_of_lines(1)
                                    .text_color(move || {
                                        if active {
                                            theme().accent_foreground
                                        } else {
                                            theme().foreground
                                        }
                                    }),
                            )
                            .child(
                                text(desc)
                                    .text_xs()
                                    .line_height(px(16.0))
                                    .number_of_lines(2)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
            }))
    })
}

/// Inline Apple HIG Software Update status, release notes, live download progress, and action bar
/// embedded directly inside Desktop & Mobile Settings — so clicking 「检查更新」 never pops up a
/// redundant modal dialog! Automatically hides its duplicate controls while `update_modal_open` is true.
pub fn update_inline_panel(store: AppStore) -> impl IntoElement {
    dynamic(move || {
        if store.update_modal_open.get() {
            return None;
        }
        let checking = store.update_checking.get();
        let check_result = store.update_check_result.get();
        let check_error = store.update_error.get();
        let progress = store.update_download_progress.get();
        if !checking && check_result.is_none() && check_error.is_none() && progress.is_none() {
            return None;
        }

        let is_dark = is_store_dark(store);
        let selected_route = store.update_prefs.with(|p| p.download_route);
        let current_display = store.current_version_display();
        let platform = store.current_update_platform();

        let status_section = build_status_section(
            checking,
            check_error.as_deref(),
            check_result.as_ref(),
            selected_route,
            &current_display,
            is_dark,
        );
        // H05: Mutually exclusive checking / failed / result states — never show stale release
        // notes or download actions alongside an active error or while rechecking!
        let active_result = (!checking && check_error.is_none())
            .then_some(check_result.as_ref())
            .flatten();
        let release_section = build_release_section(active_result);
        let ios_hint = build_ios_sideload_hint(active_result, platform);
        let missing_sha_notice = build_missing_sha_notice(active_result, platform);
        let progress_section = progress
            .as_ref()
            .map(|prog| download_progress_panel(prog, is_dark));
        let has_update = active_result.is_some_and(|r| r.has_update);
        let inline_actions =
            (has_update || progress.is_some() || check_error.is_some()).then(|| {
                build_update_action_row(
                    store,
                    active_result,
                    check_error.as_deref(),
                    progress.as_ref(),
                    checking,
                    platform,
                    false,
                )
            });

        Some(
            view()
                .test_id("update-inline-panel")
                .w_full()
                .gap(px(10.0))
                .child(status_section)
                .child(release_section)
                .child(ios_hint)
                .child(missing_sha_notice)
                .child(progress_section)
                .child(inline_actions),
        )
    })
}

fn build_status_section(
    checking: bool,
    check_error: Option<&str>,
    check_result: Option<&core_model::UpdateCheckResult>,
    selected_route: UpdateDownloadRoute,
    current_display: &str,
    is_dark: bool,
) -> Option<View> {
    if checking {
        Some(
            view()
                .test_id("update-checking-banner")
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().accent)
                .border_1()
                .border_color(move || theme().primary.opacity(0.4))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(app_icon(
                    AppIcon::Shared(TvIcon::Refresh),
                    15.0,
                    IconColors::primary(is_dark),
                ))
                .child(
                    text(format!(
                        "正在通过 {} 检查最新版本...",
                        selected_route.short_name()
                    ))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().accent_foreground),
                ),
        )
    } else if let Some(err) = check_error {
        let err_str = err.to_string();
        Some(
            view()
                .test_id("update-error-banner")
                .w_full()
                .p(px(12.0))
                .gap(px(6.0))
                .rounded(px(Radius::CONTROL))
                .bg(AdaptiveColor::new(rgba(0xef44441a), rgba(0xef444424)))
                .border_1()
                .border_color(signal_live().opacity(0.45))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(app_icon(AppIcon::Alert, 15.0, IconColors::danger(is_dark)))
                        .child(
                            text("检查更新失败")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(signal_live()),
                        ),
                )
                .child(
                    text(err_str)
                        .text_xs()
                        .line_height(px(17.0))
                        .text_color(move || theme().foreground),
                ),
        )
    } else if let Some(res) = check_result
        && !res.has_update
    {
        Some(
            view()
                .test_id("update-uptodate-banner")
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(Radius::CONTROL))
                .bg(AdaptiveColor::new(rgba(0x10b9811a), rgba(0x10b98124)))
                .border_1()
                .border_color(signal_success().opacity(0.45))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(app_icon(
                    AppIcon::Shared(TvIcon::Check),
                    16.0,
                    IconColors::success(is_dark),
                ))
                .child(
                    text(format!(
                        "已是最新版本（{} · 检查线路：{}）",
                        current_display,
                        res.resolved_route.short_name()
                    ))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(signal_success()),
                ),
        )
    } else {
        None
    }
}

fn build_release_section(check_result: Option<&core_model::UpdateCheckResult>) -> Option<View> {
    let res = check_result.filter(|r| r.has_update)?;
    let notes = if res.release_notes.trim().is_empty() {
        "本次发布未提供详细更新说明，可点击「浏览器打开」前往 GitHub Releases 查看完整变更。"
            .to_string()
    } else {
        res.release_notes.clone()
    };

    let asset_meta = res.asset.as_ref().map(|asset| {
        let size_label = if asset.size > 0 {
            format_update_bytes(asset.size)
        } else {
            "大小待获取".to_string()
        };
        let sha_preview = asset
            .sha256
            .as_deref()
            .filter(|s| s.len() >= 16)
            .map(|s| format!("SHA-256: {}…{}", &s[..10], &s[s.len() - 6..]))
            .unwrap_or_else(|| "SHA-256: 未提供".to_string());

        view()
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .gap(px(4.0))
            .rounded(px(Radius::CONTROL))
            .bg(move || theme().muted.opacity(0.65))
            .border_1()
            .border_color(move || theme().border)
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        text(asset.name.clone())
                            .test_id("update-asset-name")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .number_of_lines(1)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(size_label)
                            .text_xs()
                            .tabular_nums()
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                text(format!(
                    "{sha_preview} · 检查来源 {}",
                    res.resolved_route.short_name()
                ))
                .text_xs()
                .tabular_nums()
                .number_of_lines(1)
                .text_color(move || theme().muted_foreground),
            )
    });

    let date_suffix = res
        .published_at
        .as_deref()
        .and_then(|d| d.get(..10))
        .map(|d| format!(" · 发布于 {d}"))
        .unwrap_or_default();

    Some(
        view()
            .w_full()
            .gap(px(8.0))
            .child(
                text(format!("{} 更新日志{date_suffix}", res.latest_tag))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
            )
            .child(
                scroll()
                    .w_full()
                    .max_h(px(136.0))
                    .rounded(px(Radius::CONTROL))
                    .bg(move || theme().muted.opacity(0.5))
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        view().p(px(12.0)).child(
                            text(notes)
                                .test_id("update-release-notes")
                                .text_xs()
                                .line_height(px(18.0))
                                .text_color(move || theme().foreground),
                        ),
                    ),
            )
            .child(asset_meta),
    )
}

fn build_ios_sideload_hint(
    check_result: Option<&core_model::UpdateCheckResult>,
    platform: UpdatePlatform,
) -> Option<View> {
    check_result
        .filter(|r| {
            r.has_update
                && !r.can_direct_download
                && platform == UpdatePlatform::IosUniversal
                && r.asset
                    .as_ref()
                    .and_then(|a| a.sha256.as_deref())
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
        })
        .map(|_| {
            view()
                .test_id("update-ios-sideload-hint")
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .gap(px(4.0))
                .rounded(px(Radius::CONTROL))
                .bg(move || theme().accent.opacity(0.7))
                .border_1()
                .border_color(move || theme().primary.opacity(0.35))
                .child(
                    text("iOS / iPadOS 更新提示")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().accent_foreground),
                )
                .child(
                    text("点击「下载 IPA（当前线路）」将在浏览器中按当前所选线路获取 IPA，随后使用 SideStore / AltStore / TrollStore 侧载覆盖安装即可保留全部本地数据。")
                        .text_xs()
                        .line_height(px(17.0))
                        .text_color(move || theme().muted_foreground),
                )
        })
}

/// B02: Explicit warning banner when a release has a matched installer asset (including iOS IPA)
/// but lacks a trusted official SHA-256 entry in `SHA256SUMS.txt` (only official Releases page is offered).
fn build_missing_sha_notice(
    check_result: Option<&core_model::UpdateCheckResult>,
    _platform: UpdatePlatform,
) -> Option<View> {
    check_result
        .filter(|r| {
            r.has_update
                && !r.can_direct_download
                && r.asset.as_ref().is_some_and(|a| {
                    a.sha256
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                })
        })
        .map(|_| {
            view()
                .test_id("update-missing-sha-notice")
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .gap(px(4.0))
                .rounded(px(Radius::CONTROL))
                .bg(AdaptiveColor::new(rgba(0xf59e0b1a), rgba(0xf59e0b24)))
                .border_1()
                .border_color(signal_warning().opacity(0.45))
                .child(
                    text("缺少官方 SHA-256 校验清单")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(signal_warning()),
                )
                .child(
                    text("为防止未校验安装包自动执行，应用内直装已暂停。请前往 GitHub 官方发布页手动核验后下载。")
                        .text_xs()
                        .line_height(px(17.0))
                        .text_color(move || theme().foreground),
                )
        })
}

/// Centered Liquid Glass In-App Update Modal for Desktop & Mobile/iPad (`z_index(98)`).
/// Shown only when explicitly opened (e.g., from an update banner or 「窗口视图」).
pub fn update_modal(store: AppStore) -> impl IntoElement {
    when(store.update_modal_open, move || {
        dynamic(move || {
            let cfg = GlassConfig::from_store(store);
            let is_dark = cfg.is_dark;
            let win_w = store.desktop_window_width.get().max(280.0);
            let win_h = store.window_height.get().max(280.0);
            let card_w = (win_w - 32.0).clamp(296.0, 560.0);
            let card_max_h = (win_h - 32.0).clamp(260.0, 720.0);

            let checking = store.update_checking.get();
            let check_result = store.update_check_result.get();
            let check_error = store.update_error.get();
            let progress = store.update_download_progress.get();
            let selected_route = store.update_prefs.with(|p| p.download_route);
            let is_downloading = store.is_update_download_active();
            let current_display = store.current_version_display();
            let platform = store.current_update_platform();

            let version_subtitle = match &check_result {
                Some(res) if res.has_update => {
                    let date_suffix = res
                        .published_at
                        .as_deref()
                        .and_then(|d| d.get(..10))
                        .map(|d| format!(" · 发布于 {d}"))
                        .unwrap_or_default();
                    format!("{current_display} → {}{date_suffix}", res.latest_tag)
                }
                Some(res) => format!("当前版本 {current_display}（最新：{}）", res.latest_tag),
                None => format!("当前版本 {current_display}"),
            };

            let header = view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            view()
                                .w(px(38.0))
                                .h(px(38.0))
                                .flex_shrink_0()
                                .rounded(px(Radius::CONTROL))
                                .bg(move || theme().accent)
                                .items_center()
                                .justify_center()
                                .child(app_icon(
                                    AppIcon::Download,
                                    19.0,
                                    IconColors::primary(is_dark),
                                )),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(2.0))
                                .child(
                                    text("应用更新")
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(version_subtitle)
                                        .test_id("update-modal-version-line")
                                        .text_xs()
                                        .tabular_nums()
                                        .number_of_lines(1)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(
                    button()
                        .test_id("btn-update-modal-close")
                        .accessibility_label("关闭应用更新窗口")
                        .hit_slop(hit_slop_touch())
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex_shrink_0()
                        .rounded(px(Radius::PILL))
                        .bg(move || theme().secondary)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_press(move || store.close_update_modal())
                        .child(app_icon(AppIcon::Close, 15.0, IconColors::muted(is_dark))),
                );

            // Status banner (checking / error / up-to-date)
            let status_section = build_status_section(
                checking,
                check_error.as_deref(),
                check_result.as_ref(),
                selected_route,
                &current_display,
                is_dark,
            );

            // 3 Parallel Selectable Download Routes
            let route_section = view()
                .w_full()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            text("安装包下载线路")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(if is_downloading {
                                "下载进行中暂不可切换"
                            } else {
                                "3 线路并行可选 · 即时保存"
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(update_route_selector(
                    store,
                    "update-modal-route",
                    is_downloading,
                ));

            // H05: Mutually exclusive checking / failed / result states
            let active_result = (!checking && check_error.is_none())
                .then_some(check_result.as_ref())
                .flatten();

            // Release notes & matched asset metadata
            let release_section = build_release_section(active_result);

            // iOS Sideload Notice when platform is iOS and update exists
            let ios_hint = build_ios_sideload_hint(active_result, platform);

            // B02: Missing SHA-256 notice when direct download is blocked
            let missing_sha_notice = build_missing_sha_notice(active_result, platform);

            // Live Download Progress Panel
            let progress_section = progress
                .as_ref()
                .map(|prog| download_progress_panel(prog, is_dark));

            // Action Footer
            let footer = build_update_action_row(
                store,
                active_result,
                check_error.as_deref(),
                progress.as_ref(),
                checking,
                platform,
                true,
            );

            let inner = view()
                .test_id("update-modal-card")
                .w(px(card_w))
                .max_h(px(card_max_h))
                .p(px(20.0))
                .rounded(px(Radius::MODAL))
                .border_curve(BorderCurve::Continuous)
                .on_press(|| {})
                .child(
                    scroll().child(
                        view()
                            .w_full()
                            .gap(px(14.0))
                            .child(header)
                            .child(status_section)
                            .child(route_section)
                            .child(release_section)
                            .child(ios_hint)
                            .child(missing_sha_notice)
                            .child(progress_section)
                            .child(footer),
                    ),
                );

            view()
                .test_id("update-modal-scrim")
                .absolute()
                .inset_0()
                .z_index(98)
                .bg(rgba(0x05070bcc))
                .items_center()
                .justify_center()
                .p(px(16.0))
                .on_press(move || store.close_update_modal())
                .child(apply_liquid_glass(inner, GlassKind::Modal, cfg))
                .into_element()
        })
    })
}

fn download_progress_panel(prog: &UpdateDownloadProgress, is_dark: bool) -> impl IntoElement {
    let pct_ratio = if prog.total_bytes > 0 {
        (prog.downloaded_bytes as f32 / prog.total_bytes as f32).clamp(0.0, 1.0)
    } else if prog.state == UpdateDownloadState::Completed {
        1.0
    } else {
        0.0
    };
    let pct_int = (pct_ratio * 100.0).round() as u32;

    let (state_label, state_color) = match prog.state {
        UpdateDownloadState::Queued => ("准备下载", signal_info()),
        UpdateDownloadState::Downloading => ("下载中", signal_info()),
        UpdateDownloadState::Verifying => ("SHA-256 校验中", signal_warning()),
        UpdateDownloadState::SwitchingRoute => ("自动切换线路", signal_warning()),
        UpdateDownloadState::Completed => ("已完成", signal_success()),
        UpdateDownloadState::Failed => ("下载失败", signal_live()),
        UpdateDownloadState::Cancelled => ("已取消", AdaptiveColor::rgb(0x64748b, 0x94a3b8)),
    };

    let bytes_text = if prog.total_bytes > 0 {
        format!(
            "{} / {}",
            format_update_bytes(prog.downloaded_bytes),
            format_update_bytes(prog.total_bytes)
        )
    } else if prog.downloaded_bytes > 0 {
        format_update_bytes(prog.downloaded_bytes)
    } else {
        "连接中...".to_string()
    };

    let speed_text =
        if prog.state == UpdateDownloadState::Downloading && prog.speed_bytes_per_sec > 0 {
            format!(" · {}", format_update_speed(prog.speed_bytes_per_sec))
        } else {
            String::new()
        };

    let attempts = prog.attempts.clone();
    let verified_badge = (prog.state == UpdateDownloadState::Completed).then(|| {
        if prog.verified_sha256.is_some() {
            let label = if prog.cache_hit {
                "SHA-256 校验通过 · 命中本地缓存"
            } else {
                "SHA-256 完整性校验已通过"
            };
            view()
                .test_id("update-verified-badge")
                .self_start()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(Radius::PILL))
                .bg(AdaptiveColor::new(rgba(0x10b98122), rgba(0x10b9812b)))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(app_icon(
                    AppIcon::Shared(TvIcon::Check),
                    13.0,
                    IconColors::success(is_dark),
                ))
                .child(
                    text(label)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(signal_success()),
                )
        } else {
            view()
                .test_id("update-unverified-badge")
                .self_start()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(Radius::PILL))
                .bg(AdaptiveColor::new(rgba(0xf59e0b1f), rgba(0xf59e0b2a)))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(app_icon(AppIcon::Alert, 13.0, IconColors::warning(is_dark)))
                .child(
                    text("缺少官方 SHA-256 清单 · 未执行校验（已禁用自动打开）")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(signal_warning()),
                )
        }
    });

    let err_line = (prog.state == UpdateDownloadState::Failed)
        .then(|| prog.error.clone())
        .flatten()
        .map(|err| {
            text(err)
                .text_xs()
                .line_height(px(17.0))
                .text_color(signal_live())
        });

    view()
        .test_id("update-download-progress-panel")
        .w_full()
        .p(px(12.0))
        .gap(px(8.0))
        .rounded(px(Radius::CONTROL))
        .bg(move || theme().muted.opacity(0.65))
        .border_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            text(state_label)
                                .test_id("update-download-state")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(state_color),
                        )
                        .child(
                            view()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(Radius::PILL))
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text(format!("当前线路：{}", prog.active_route.short_name()))
                                        .test_id("update-active-route-pill")
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                ),
                        ),
                )
                .child(
                    text(format!("{pct_int}%"))
                        .test_id("update-download-percent")
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .tabular_nums()
                        .text_color(move || theme().foreground),
                ),
        )
        // Determinate Progress Bar
        .child(
            view()
                .w_full()
                .h(px(7.0))
                .rounded(px(Radius::PILL))
                .overflow_hidden()
                .bg(move || theme().border)
                .child(
                    view()
                        .h_full()
                        .w(relative(pct_ratio))
                        .rounded(px(Radius::PILL))
                        .bg(if prog.state == UpdateDownloadState::Completed {
                            signal_success()
                        } else if prog.state == UpdateDownloadState::Failed {
                            signal_live()
                        } else {
                            signal_info()
                        }),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    text(prog.status_message.clone())
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .number_of_lines(2)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(format!("{bytes_text}{speed_text}"))
                        .text_xs()
                        .tabular_nums()
                        .flex_shrink_0()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(verified_badge)
        .child(err_line)
        .child((!attempts.is_empty()).then(|| {
            view()
                .w_full()
                .pt(px(4.0))
                .gap(px(4.0))
                .child(
                    text("线路调度记录")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
                .children(
                    attempts
                        .into_iter()
                        .map(move |att| attempt_row(att, is_dark)),
                )
        }))
}

fn attempt_row(att: RouteAttemptRecord, is_dark: bool) -> impl IntoElement {
    let icon = if att.succeeded {
        app_icon(
            AppIcon::Shared(TvIcon::Check),
            12.0,
            IconColors::success(is_dark),
        )
    } else {
        app_icon(AppIcon::Alert, 12.0, IconColors::warning(is_dark))
    };
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(icon)
        .child(
            text(format!("{} · {}", att.route.short_name(), att.message))
                .flex_1()
                .min_w(px(0.0))
                .text_xs()
                .number_of_lines(2)
                .text_color(move || theme().muted_foreground),
        )
}

fn installer_open_button_label(platform: UpdatePlatform) -> &'static str {
    match platform {
        UpdatePlatform::MacosArm64 => "打开安装包 (DMG)",
        UpdatePlatform::WindowsX64Setup => "运行安装程序",
        UpdatePlatform::WindowsX64Portable => "打开安装包 (ZIP)",
        _ => "打开安装包",
    }
}

fn installer_reveal_button_label(platform: UpdatePlatform) -> &'static str {
    match platform {
        UpdatePlatform::MacosArm64 => "在访达中显示",
        _ => "打开所在目录",
    }
}

fn build_update_action_row(
    store: AppStore,
    check_result: Option<&core_model::UpdateCheckResult>,
    check_error: Option<&str>,
    progress: Option<&UpdateDownloadProgress>,
    checking: bool,
    platform: UpdatePlatform,
    in_modal: bool,
) -> impl IntoElement {
    let mut row = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .gap(px(8.0))
        .pt(px(4.0));

    let dl_state = progress.map(|p| p.state);
    let dl_active = matches!(
        dl_state,
        Some(
            UpdateDownloadState::Queued
                | UpdateDownloadState::Downloading
                | UpdateDownloadState::Verifying
                | UpdateDownloadState::SwitchingRoute
        )
    );
    let dl_completed = matches!(dl_state, Some(UpdateDownloadState::Completed));
    let dl_verified = progress.is_some_and(|p| p.verified_sha256.is_some());

    if dl_active {
        if in_modal {
            row = row.child(app_button(
                "update-background-btn",
                ButtonVariant::Secondary,
                "后台继续下载",
                move || store.close_update_modal(),
            ));
        }
        row = row.child(app_button(
            "update-cancel-btn",
            ButtonVariant::Destructive,
            "取消下载",
            move || store.cancel_update_download(),
        ));
    } else if dl_completed {
        row = row
            .child(app_button(
                "update-browser-btn",
                if dl_verified {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Primary
                },
                if dl_verified {
                    "浏览器打开"
                } else {
                    "前往 GitHub Releases"
                },
                move || store.open_update_release_page(),
            ))
            .child(app_button(
                "update-reveal-btn",
                ButtonVariant::Secondary,
                installer_reveal_button_label(platform),
                move || store.reveal_downloaded_update(),
            ));
        if dl_verified {
            row = row.child(app_button(
                "update-open-installer-btn",
                ButtonVariant::Primary,
                installer_open_button_label(platform),
                move || store.open_downloaded_update(),
            ));
        }
    } else if check_error.is_some() {
        // H05: Prioritize retry after failure without exposing stale release actions.
        row = row
            .child(app_button(
                "update-browser-btn",
                ButtonVariant::Secondary,
                "前往 GitHub Releases",
                move || store.open_update_release_page(),
            ))
            .child(app_button(
                "update-recheck-btn",
                ButtonVariant::Primary,
                if checking {
                    "检查中..."
                } else {
                    "重试检查"
                },
                move || {
                    if !store.update_checking.get_untracked() {
                        store.check_for_updates(true);
                    }
                },
            ));
    } else if let Some(res) = check_result
        && res.has_update
    {
        if res.can_direct_download && res.asset.is_some() {
            let dl_label = if matches!(dl_state, Some(UpdateDownloadState::Failed)) {
                "重试下载"
            } else {
                "立即下载更新"
            };
            row = row
                .child(app_button(
                    "update-browser-btn",
                    ButtonVariant::Secondary,
                    "浏览器打开",
                    move || store.open_update_release_page(),
                ))
                .child(app_button(
                    "update-skip-btn",
                    ButtonVariant::Secondary,
                    "跳过此版本",
                    move || store.skip_latest_update_version(),
                ))
                .child(app_button(
                    "update-download-btn",
                    ButtonVariant::Primary,
                    dl_label,
                    move || store.start_update_download(),
                ));
        } else if platform == UpdatePlatform::IosUniversal
            && res
                .asset
                .as_ref()
                .and_then(|a| a.sha256.as_deref())
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
        {
            row = row
                .child(app_button(
                    "update-skip-btn",
                    ButtonVariant::Secondary,
                    "跳过此版本",
                    move || store.skip_latest_update_version(),
                ))
                .child(app_button(
                    "update-browser-btn",
                    ButtonVariant::Secondary,
                    "前往 GitHub Releases",
                    move || store.open_update_release_page(),
                ))
                .child(app_button(
                    "update-download-ipa-btn",
                    ButtonVariant::Primary,
                    "下载 IPA（当前线路）",
                    move || store.open_update_routed_download(),
                ));
        } else {
            row = row
                .child(app_button(
                    "update-skip-btn",
                    ButtonVariant::Secondary,
                    "跳过此版本",
                    move || store.skip_latest_update_version(),
                ))
                .child(app_button(
                    "update-browser-btn",
                    ButtonVariant::Primary,
                    "前往 GitHub Releases",
                    move || store.open_update_release_page(),
                ));
        }
    } else if in_modal {
        row = row
            .child(app_button(
                "update-browser-btn",
                ButtonVariant::Secondary,
                "GitHub Releases",
                move || store.open_update_release_page(),
            ))
            .child(app_button(
                "update-close-btn",
                ButtonVariant::Secondary,
                "关闭",
                move || store.close_update_modal(),
            ))
            .child(app_button(
                "update-recheck-btn",
                ButtonVariant::Primary,
                if checking {
                    "检查中..."
                } else {
                    "重新检查"
                },
                move || {
                    if !store.update_checking.get_untracked() {
                        store.check_for_updates(true);
                    }
                },
            ));
    }

    row
}
