//! Centered full-window gray-scrim QR authorization modal for JAR/NetDisk spiders
//! (Quark / UC / Aliyun Drive / 115 / Baidu).
//!
//! Whenever a TVBox / 影视仓 / 蜂蜜影视 JAR spider invokes an Android `AlertDialog` with a QR
//! `Bitmap`, `JavaHost` captures it and surfaces a crisp PNG over `127.0.0.1:9978/qr/<id>.png`
//! (with `data_uri` fallback). This modal displays it centered over a clear gray scrim above
//! all views (including portrait mini-player & detail views) so it is never clipped inside a small
//! video frame.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{ButtonVariant, Radius, app_button, is_store_dark};
use crate::state::AppStore;

pub fn jar_qr_auth_modal(store: AppStore) -> impl IntoElement {
    when(
        move || store.pending_jar_qr.with(Option::is_some),
        move || {
            let is_dark = is_store_dark(store);
            let qr = store.pending_jar_qr.get();
            let (title, message, img_src) = match qr {
                Some(q) => {
                    let src = if !q.image_url.trim().is_empty() {
                        q.image_url
                    } else {
                        q.data_uri
                    };
                    (q.title, q.message, src)
                }
                None => (
                    "扫码登录网盘".to_string(),
                    "请使用网盘 App 扫描二维码".to_string(),
                    String::new(),
                ),
            };

            view()
                .test_id("jar-qr-auth-modal-scrim")
                .absolute()
                .inset_0()
                .z_index(96)
                .bg(rgba(0x0f121ab8))
                .items_center()
                .justify_center()
                .p(px(24.0))
                .on_press(move || store.dismiss_jar_qr())
                .child(
                    view()
                        .test_id("jar-qr-auth-modal-card")
                        .w(px(340.0))
                        .max_w_full()
                        .p(px(24.0))
                        .gap(px(14.0))
                        .items_center()
                        .rounded(px(Radius::MODAL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(|| {})
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(app_icon(
                                            AppIcon::Shared(TvIcon::PushQr),
                                            18.0,
                                            IconColors::primary(is_dark),
                                        ))
                                        .child(
                                            text(title)
                                                .text_base()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    view()
                                        .test_id("jar-qr-auth-close-x")
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded(px(14.0))
                                        .bg(move || theme().secondary)
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_press(move || store.dismiss_jar_qr())
                                        .child(app_icon(
                                            AppIcon::Close,
                                            14.0,
                                            IconColors::muted(is_dark),
                                        )),
                                ),
                        )
                        .child(
                            view()
                                .w(px(228.0))
                                .h(px(228.0))
                                .p(px(12.0))
                                .rounded(px(Radius::CARD))
                                .border_curve(BorderCurve::Continuous)
                                .bg(rgb(0xFFFFFF))
                                .items_center()
                                .justify_center()
                                .child(image(img_src).w(px(204.0)).h(px(204.0))),
                        )
                        .child(
                            text(message)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .gap(px(10.0))
                                .pt(px(4.0))
                                .child(view().flex_1().child(app_button(
                                    "jar-qr-auth-dismiss",
                                    ButtonVariant::Secondary,
                                    "关闭",
                                    move || store.dismiss_jar_qr(),
                                )))
                                .child(view().flex_1().child(app_button(
                                    "jar-qr-auth-done",
                                    ButtonVariant::Primary,
                                    "已扫码 · 继续",
                                    move || {
                                        store.dismiss_jar_qr();
                                        store.show_toast("已确认网盘扫码授权，请重新点播剧集");
                                    },
                                ))),
                        ),
                )
        },
    )
}
