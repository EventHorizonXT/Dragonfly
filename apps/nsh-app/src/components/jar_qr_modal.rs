//! Centered full-window gray-scrim QR authorization modal for JAR/NetDisk spiders
//! (Quark / UC / Aliyun Drive / 115 / Baidu).
//!
//! Adapts cleanly to BOTH portrait (`390×844`) and compact landscape (`844×390`) via a 2-column
//! horizontal layout on short viewports so the QR code and action buttons NEVER clip off-screen.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon};
use crate::components::{QrModalMode, compute_qr_modal_layout, modal_visible_bounds};
use crate::design::{ButtonVariant, Radius, app_button, is_store_dark};
use crate::state::AppStore;

pub fn jar_qr_auth_modal(store: AppStore) -> impl IntoElement {
    when(
        move || store.pending_jar_qr.with(Option::is_some),
        move || {
            dynamic(move || {
                let is_dark = is_store_dark(store);
                // HIG-78: Subtract OS safe areas AND soft keyboard height via shared `compute_qr_modal_layout`
                // so EVERY short viewport (319×140, 320×140, 520×140, <88pt) keeps the QR intact in ONE frame!
                let bounds = modal_visible_bounds(store, 520.0, 560.0);
                let avail_w = bounds.avail_w;
                let avail_h = bounds.avail_h;
                let qr_lay = compute_qr_modal_layout(avail_w, avail_h, 520.0);
                let body_h = qr_lay.body_h;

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
                            .w(px(44.0))
                            .h(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().secondary)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || store.dismiss_jar_qr())
                            .child(app_icon(AppIcon::Close, 16.0, IconColors::muted(is_dark))),
                    );

                let qr_box_size = qr_lay.qr_box_size;
                let qr_quiet_pad = qr_lay.qr_quiet_pad;
                let qr_img_size = qr_lay.qr_inner_size;
                let qr_box = view()
                    .w(px(qr_box_size))
                    .h(px(qr_box_size))
                    .p(px(qr_quiet_pad))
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
                        "关闭并重试",
                        move || {
                            // HIG-63 + R2-HIG-05: Clear pending_jar_qr first and replay the exact recorded auth request.
                            let retried = store.dismiss_and_retry_jar_qr();
                            if !retried {
                                store.show_toast("已关闭扫码窗口，请重新点播尝试");
                            }
                        },
                    )));

                // HIG-78: UltraShortRow covers ALL `avail_h < 200` viewports (319×140, 320×140, 520×140, <88pt)
                let card = match qr_lay.mode {
                    QrModalMode::UltraShortRow => view()
                        .test_id("jar-qr-auth-modal-card")
                        .w(px(qr_lay.card_w))
                        .max_h(px(avail_h))
                        .p(px(qr_lay.card_pad))
                        .flex_row()
                        .items_center()
                        .gap(px(qr_lay.gap))
                        .overflow_hidden()
                        .rounded(px(Radius::MODAL))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .on_press(|| {})
                        .child(qr_box)
                        .child(
                            scroll()
                                .flex_1()
                                .min_w(px(0.0))
                                .max_h(px(qr_lay.body_h))
                                .child(
                                    view()
                                        .w_full()
                                        .gap(px(6.0))
                                        .child(header)
                                        .child(msg_el)
                                        .child(actions),
                                ),
                        )
                        .into_element(),
                    QrModalMode::SideBySide => {
                        let card_w = qr_lay.card_w;
                        view()
                            .test_id("jar-qr-auth-modal-card")
                            .w(px(card_w))
                            .max_h(px(avail_h))
                            .p(px(14.0))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .rounded(px(Radius::MODAL))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .on_press(|| {})
                            .child(header)
                            .child(
                                view()
                                    .flex_1()
                                .min_h(px(0.0))
                                .flex_row()
                                .items_center()
                                .gap(px(14.0))
                                .child(qr_box)
                                .child(
                                    scroll()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .max_h(px(body_h))
                                        .child(
                                            view()
                                                .w_full()
                                                .gap(px(10.0))
                                                .child(msg_el)
                                                .child(actions),
                                        ),
                                ),
                        )
                        .into_element()
                    }
                    QrModalMode::StandardVertical => {
                        let pad_outer = qr_lay.card_pad;
                        let scroll_h = (avail_h - pad_outer * 2.0 - 44.0 - 10.0).max(0.0);
                        view()
                            .test_id("jar-qr-auth-modal-card")
                            .w(px(avail_w.min(380.0)))
                            .max_h(px(avail_h))
                            .p(px(pad_outer))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .rounded(px(Radius::MODAL))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .on_press(|| {})
                            .child(header)
                            .child(
                                scroll().max_h(px(scroll_h)).child(
                                    view()
                                        .items_center()
                                        .gap(px(12.0))
                                        .child(qr_box)
                                        .child(msg_el)
                                        .child(actions),
                                ),
                            )
                            .into_element()
                    }
                };

                view()
                    .test_id("jar-qr-auth-modal-scrim")
                    .absolute()
                    .inset_0()
                    .z_index(96)
                    .bg(rgba(0x0f121ab8))
                    .items_center()
                    .justify_center()
                    .pt(px(bounds.pad_top))
                    .pb(px(bounds.pad_bottom))
                    .pl(px(bounds.pad_left))
                    .pr(px(bounds.pad_right))
                    .on_press(move || store.dismiss_jar_qr())
                    .child(card)
                    .into_element()
            })
        },
    )
}
