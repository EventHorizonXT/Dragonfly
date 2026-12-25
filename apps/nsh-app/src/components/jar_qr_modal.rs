//! Centered full-window gray-scrim QR authorization modal for JAR/NetDisk spiders
//! (Quark / UC / Aliyun Drive / 115 / Baidu).
//!
//! Adapts cleanly to BOTH portrait (`390×844`) and compact landscape (`844×390`) via a 2-column
//! horizontal layout on short viewports so the QR code and action buttons NEVER clip off-screen.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::design::{ButtonVariant, Radius, app_button, hit_slop_touch, is_store_dark};
use crate::state::AppStore;

pub fn jar_qr_auth_modal(store: AppStore) -> impl IntoElement {
    when(
        move || store.pending_jar_qr.with(Option::is_some),
        move || {
            dynamic(move || {
                let is_dark = is_store_dark(store);
                let win_w = store.desktop_window_width.get().max(280.0);
                let win_h = store.window_height.get().max(280.0);
                let compact_landscape = win_h < 500.0 && win_w >= 480.0;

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

                let header = view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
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
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                    .child(
                        button()
                            .test_id("jar-qr-auth-close-x")
                            .accessibility_label("关闭扫码弹窗")
                            .hit_slop(hit_slop_touch())
                            .w(px(36.0))
                            .h(px(36.0))
                            .flex_shrink_0()
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().secondary)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || store.dismiss_jar_qr())
                            .child(app_icon(AppIcon::Close, 15.0, IconColors::muted(is_dark))),
                    );

                let qr_box_size = if compact_landscape { 172.0 } else { 216.0 };
                let qr_img_size = qr_box_size - 20.0;
                let qr_box = view()
                    .w(px(qr_box_size))
                    .h(px(qr_box_size))
                    .p(px(10.0))
                    .flex_shrink_0()
                    .rounded(px(Radius::CARD))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0xFFFFFF))
                    .items_center()
                    .justify_center()
                    .child(image(img_src).w(px(qr_img_size)).h(px(qr_img_size)));

                let msg_el = text(message)
                    .text_xs()
                    .text_color(move || theme().muted_foreground);

                let actions = view()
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
                    )));

                let card = if compact_landscape {
                    let card_w = (win_w - 32.0).clamp(340.0, 520.0);
                    view()
                        .test_id("jar-qr-auth-modal-card")
                        .w(px(card_w))
                        .max_h(px((win_h - 24.0).max(200.0)))
                        .p(px(16.0))
                        .flex_row()
                        .items_center()
                        .gap(px(16.0))
                        .rounded(px(Radius::MODAL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(|| {})
                        .child(qr_box)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(10.0))
                                .child(header)
                                .child(msg_el)
                                .child(actions),
                        )
                        .into_element()
                } else {
                    view()
                        .test_id("jar-qr-auth-modal-card")
                        .w(px((win_w - 32.0).clamp(280.0, 344.0)))
                        .max_h(px((win_h - 32.0).max(240.0)))
                        .p(px(20.0))
                        .rounded(px(Radius::MODAL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(|| {})
                        .child(
                            scroll().child(
                                view()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(header)
                                    .child(qr_box)
                                    .child(msg_el)
                                    .child(actions),
                            ),
                        )
                        .into_element()
                };

                view()
                    .test_id("jar-qr-auth-modal-scrim")
                    .absolute()
                    .inset_0()
                    .z_index(96)
                    .bg(rgba(0x0f121ab8))
                    .items_center()
                    .justify_center()
                    .p(px(16.0))
                    .on_press(move || store.dismiss_jar_qr())
                    .child(card)
                    .into_element()
            })
        },
    )
}
