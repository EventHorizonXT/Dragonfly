//! FongMi TV LAN Push / Connect Modal with honest service status, stop/background choice
//! (HIG-52, HIG-61), and viewport-clamped 10-foot layout (HIG-71).

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, qr_code_view, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvPushAction, tv_focus_ref, tv_push_actions};
use super::tv_modal_bounds;

pub fn tv_push_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.tv_push_modal_open, move || {
        store.ensure_lan_push_server();

        view()
            .test_id("tv-push-modal")
            .absolute()
            .inset_0()
            .z_index(72)
            .bg(rgba(0x05070bd9))
            .items_center()
            .justify_center()
            .child(dynamic(move || {
                let (card_w, card_h) = tv_modal_bounds(store, 780.0, 560.0);
                let lan_url = store.tv_lan_push_url.get();
                let starting = store.tv_lan_push_starting.get();
                let push_err = store.tv_lan_push_error.get();
                let actions = tv_push_actions(store);

                let (status_badge, status_color, status_bg) = if lan_url.is_some() {
                    ("运行中 · 局域网直连", "#22D3EE", 0x102a2e)
                } else if starting {
                    ("正在启动服务...", "#7CC0FF", 0x132238)
                } else if push_err.is_some() {
                    ("服务启动失败", "#FCA5A5", 0x33161b)
                } else {
                    ("待启动", "#98A4BC", 0x1a2030)
                };

                view()
                    .w(px(card_w))
                    .max_h(px(card_h))
                    .rounded(px(22.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .p(px(26.0))
                    .gap(px(20.0))
                    // Pinned header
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
                                    .child(tv_icon(TvIcon::PushQr, 26.0, "#22D3EE"))
                                    .child(
                                        text("手机扫码推送配置与搜片")
                                            .text_size(px(22.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px_3()
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(status_bg))
                                    .child(tv_icon(TvIcon::Wifi, 15.0, status_color))
                                    .child(
                                        text(status_badge)
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if push_err.is_some() {
                                                rgb(0xfca5a5)
                                            } else if lan_url.is_some() {
                                                rgb(0x22d3ee)
                                            } else {
                                                rgb(0x98a4bc)
                                            }),
                                    ),
                            ),
                    )
                    // Scrollable content body (HIG-71: wraps cleanly on narrow preview windows)
                    .child(
                        scroll().flex_1().child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(24.0))
                                // HIG-52: Never display a fake 127.0.0.1 QR code on real devices!
                                .child(if let Some(ref url) = lan_url {
                                    qr_code_view(url, 212.0).into_element()
                                } else if let Some(ref err) = push_err {
                                    view()
                                        .test_id("tv-push-error-box")
                                        .w(px(212.0))
                                        .h(px(212.0))
                                        .p(px(16.0))
                                        .rounded(px(16.0))
                                        .bg(rgb(0x241217))
                                        .border_1()
                                        .border_color(rgb(0x7f1d1d))
                                        .items_center()
                                        .justify_center()
                                        .gap(px(10.0))
                                        .child(tv_icon(TvIcon::Wifi, 28.0, "#FCA5A5"))
                                        .child(
                                            text(err.clone())
                                                .text_size(px(14.0))
                                                .line_height(px(20.0))
                                                .text_color(rgb(0xfca5a5)),
                                        )
                                        .into_element()
                                } else {
                                    view()
                                        .test_id("tv-push-loading-box")
                                        .w(px(212.0))
                                        .h(px(212.0))
                                        .p(px(16.0))
                                        .rounded(px(16.0))
                                        .bg(rgb(0x0c0f17))
                                        .border_1()
                                        .border_color(rgb(0x222a3d))
                                        .items_center()
                                        .justify_center()
                                        .gap(px(10.0))
                                        .child(tv_icon(TvIcon::Refresh, 28.0, "#4A9EFF"))
                                        .child(
                                            text("正在检测局域网地址...")
                                                .text_size(px(14.0))
                                                .text_color(rgb(0x98a4bc)),
                                        )
                                        .into_element()
                                })
                                .child(
                                    view()
                                        .flex_1()
                                        .gap(px(12.0))
                                        .child(
                                            text("仅向同一局域网 Wi-Fi 开放本地推送端口，扫码即可从手机发送：")
                                                .text_size(px(15.0))
                                                .text_color(rgb(0xcbd5e1)),
                                        )
                                        .child(
                                            view()
                                                .gap(px(8.0))
                                                .child(push_bullet("1", "TVBox / CatVod 订阅接口地址（单仓 / 多仓）"))
                                                .child(push_bullet("2", "中文影片名称（推送后电视自动并发聚合搜片）"))
                                                .child(push_bullet("3", "M3U / TXT 直播源地址（推送后立即进入直播）")),
                                        )
                                        .child(
                                            view()
                                                .p(px(12.0))
                                                .rounded(px(10.0))
                                                .bg(rgb(0x0c0f17))
                                                .border_1()
                                                .border_color(rgb(0x222a3d))
                                                .gap(px(4.0))
                                                .child(
                                                    text("局域网推送地址")
                                                        .text_size(px(14.0))
                                                        .text_color(rgb(0x98a4bc)),
                                                )
                                                .child(
                                                    text(if let Some(url) = lan_url.clone() {
                                                        url
                                                    } else if let Some(err) = push_err.clone() {
                                                        err
                                                    } else {
                                                        "正在启动局域网推送服务...".to_string()
                                                    })
                                                    .test_id("tv-lan-push-url")
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .tabular_nums()
                                                    .text_color(if push_err.is_some() {
                                                        rgb(0xfca5a5)
                                                    } else {
                                                        rgb(0x38bdf8)
                                                    }),
                                                ),
                                        ),
                                ),
                        ),
                    )
                    // Pinned action bar keyed strictly by stable TvPushAction identity (HIG-61, R2-HIG-16, HIG-71)
                    .child(view().flex_row().flex_wrap().gap(px(10.0)).children(
                        actions.into_iter().map(move |act| {
                            let is_focused = move || focus.is_push_modal_action(act);
                            let btn_ref = tv_focus_ref(is_focused);
                            let is_disabled = act == TvPushAction::RetryStart && starting;
                            let (tid, label, icon, primary, destructive) = match act {
                                TvPushAction::RetryStart => (
                                    "tv-push-retry",
                                    if starting { "启动中..." } else { "重试启动" },
                                    Some(TvIcon::Refresh),
                                    !starting,
                                    false,
                                ),
                                TvPushAction::LoadDemo => (
                                    "tv-push-load-demo",
                                    "载入测试订阅",
                                    Some(TvIcon::Sparkles),
                                    false,
                                    false,
                                ),
                                TvPushAction::ManualInput => (
                                    "tv-push-manual-input",
                                    "手动输入地址",
                                    Some(TvIcon::Sliders),
                                    false,
                                    false,
                                ),
                                TvPushAction::StopAndClose => (
                                    "tv-push-stop-close",
                                    if lan_url.is_some() {
                                        "停止服务并返回"
                                    } else if starting {
                                        "取消并关闭"
                                    } else {
                                        "停止并关闭"
                                    },
                                    Some(TvIcon::Trash),
                                    false,
                                    lan_url.is_some(),
                                ),
                                TvPushAction::KeepBgAndClose => (
                                    "tv-push-close",
                                    "后台保持并关闭",
                                    None,
                                    true,
                                    false,
                                ),
                            };
                            view()
                                .test_id(tid)
                                .element_ref(&btn_ref)
                                .flex_1()
                                .min_w(px(120.0))
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .py(px(13.0))
                                .px(px(10.0))
                                .rounded(px(12.0))
                                .opacity(if is_disabled { 0.55 } else { 1.0 })
                                .cursor_pointer()
                                .bg(if destructive {
                                    rgb(0xc81e2b)
                                } else if primary {
                                    rgb(0x4a9eff)
                                } else {
                                    rgb(0x1c2334)
                                })
                                .border_2()
                                .border_color(move || {
                                    if is_focused() {
                                        AdaptiveColor::rgb(0xffffff, 0xffffff)
                                    } else if primary || destructive {
                                        AdaptiveColor::TRANSPARENT
                                    } else {
                                        AdaptiveColor::rgb(0x2c364f, 0x2c364f)
                                    }
                                })
                                .on_press(move || {
                                    if !is_disabled {
                                        focus.activate_push_modal_action(store, act);
                                    }
                                })
                                .child(icon.map(|ic| {
                                    tv_icon(
                                        ic,
                                        17.0,
                                        if primary { "#06111E" } else { "#FFFFFF" },
                                    )
                                }))
                                .child(
                                    text(label)
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::BOLD)
                                        .number_of_lines(1)
                                        .text_color(if primary {
                                            rgb(0x06111e)
                                        } else {
                                            rgb(0xffffff)
                                        }),
                                )
                        }),
                    ))
            }))
    })
}

fn push_bullet(num: &'static str, label: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            view()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgb(0x1c2538))
                .items_center()
                .justify_center()
                .child(
                    text(num)
                        .text_size(px(14.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0x38bdf8)),
                ),
        )
        .child(text(label).text_size(px(15.0)).text_color(rgb(0xe2e8f0)))
}
