//! FongMi TV LAN Push / Connect Modal with real scannable QR code.
//!
//! Starts the built-in local HTTP server (`http://<lan_ip>:9978`), renders a genuine scannable
//! vector QR code via `qr_code_view`, and lets users push subscriptions, search terms, or live
//! playlists from their phone browser without typing on a TV remote.

use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, qr_code_view, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};

pub fn tv_push_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.tv_push_modal_open, move || {
        store.ensure_lan_push_server();
        let ref0 = tv_focus_ref(move || focus.is(TvZone::PushModal, 0));
        let ref1 = tv_focus_ref(move || focus.is(TvZone::PushModal, 1));
        let ref2 = tv_focus_ref(move || focus.is(TvZone::PushModal, 2));

        view()
            .test_id("tv-push-modal")
            .absolute()
            .inset_0()
            .z_index(72)
            .bg(rgba(0x05070bd9))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(740.0))
                    .rounded(px(22.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283147))
                    .p(px(30.0))
                    .gap(px(24.0))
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
                                    .bg(rgb(0x102a2e))
                                    .child(tv_icon(TvIcon::Wifi, 15.0, "#22D3EE"))
                                    .child(
                                        text("局域网直连")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x22d3ee)),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(28.0))
                            .child(dynamic(move || {
                                let url = store
                                    .tv_lan_push_url
                                    .get()
                                    .unwrap_or_else(|| "http://127.0.0.1:9978".to_string());
                                qr_code_view(&url, 224.0)
                            }))
                            .child(
                                view()
                                    .flex_1()
                                    .gap(px(14.0))
                                    .child(
                                        text("使用同一 Wi-Fi 下的手机微信或浏览器扫描左侧二维码，即可在手机端粘贴：")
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
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0x94a3b8)),
                                            )
                                            .child(
                                                text(move || {
                                                    store.tv_lan_push_url.get().unwrap_or_else(|| {
                                                        "正在启动局域网推送服务...".to_string()
                                                    })
                                                })
                                                .test_id("tv-lan-push-url")
                                                .text_size(px(17.0))
                                                .font_weight(FontWeight::BOLD)
                                                .tabular_nums()
                                                .text_color(rgb(0x38bdf8)),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap(px(14.0))
                            .child(
                                view()
                                    .test_id("tv-push-load-demo")
                                    .element_ref(&ref0)
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(rgb(0x4a9eff))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::PushModal, 0) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::TRANSPARENT
                                        }
                                    })
                                    .on_press(move || {
                                        focus.close_push_modal(store);
                                        store.load_demo_subscription();
                                    })
                                    .child(tv_icon(TvIcon::Sparkles, 18.0, "#06111E"))
                                    .child(
                                        text("载入测试订阅")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0x06111e)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("tv-push-manual-input")
                                    .element_ref(&ref1)
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(rgb(0x1c2334))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::PushModal, 1) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2c364f, 0x2c364f)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.close_push_modal(store);
                                        focus.open_repo_modal(store);
                                    })
                                    .child(tv_icon(TvIcon::Sliders, 17.0, "#E2E8F0"))
                                    .child(
                                        text("手动输入地址")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xf1f5f9)),
                                    ),
                            )
                            .child(
                                view()
                                    .test_id("tv-push-close")
                                    .element_ref(&ref2)
                                    .w(px(120.0))
                                    .items_center()
                                    .justify_center()
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(rgb(0x181d2b))
                                    .border_2()
                                    .border_color(move || {
                                        if focus.is(TvZone::PushModal, 2) {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x273045, 0x273045)
                                        }
                                    })
                                    .on_press(move || focus.close_push_modal(store))
                                    .child(
                                        text("关闭")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xcbd5e1)),
                                    ),
                            ),
                    ),
            )
    })
}

fn push_bullet(num: &'static str, label: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            view()
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(6.0))
                .bg(rgb(0x1c2538))
                .items_center()
                .justify_center()
                .child(
                    text(num)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0x38bdf8)),
                ),
        )
        .child(text(label).text_size(px(14.0)).text_color(rgb(0xe2e8f0)))
}
