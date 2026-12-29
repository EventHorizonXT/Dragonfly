//! Native centered Cloud-Drive QR Code Login modal (Quark / UC / Aliyun Drive / 115 / Bilibili).
//!
//! Renders crisp offline vector QR matrices (`qr_code_view`) over a pure-white quiet-zone box,
//! shows live polling state (`等待扫码` -> `已扫码待确认` -> `登录成功已同步` / `已过期`),
//! and adapts cleanly to portrait phones, compact landscape phones (`844×390`), iPad, and Desktop.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::icons::{AppIcon, IconColors, TvIcon, app_icon, qr_code_view};
use crate::components::{QrModalMode, compute_qr_modal_layout, modal_visible_bounds};
use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Radius, app_button, apply_liquid_glass, is_store_dark,
};
use crate::state::{AppStore, CloudQrUiStatus};

pub fn cloud_qr_login_modal(store: AppStore) -> impl IntoElement {
    let copy_feedback = signal(None::<&'static str>);
    when(
        move || store.cloud_qr_modal.with(Option::is_some),
        move || {
            dynamic(move || {
                let Some(modal) = store.cloud_qr_modal.get() else {
                    return view().into_element();
                };
                let cfg = GlassConfig::from_store(store);
                let is_dark = is_store_dark(store);
                // HIG-78: Compute visible rect subtracting OS safe areas AND soft keyboard height.
                // `compute_qr_modal_layout` guarantees a single-frame complete QR + quiet zone for
                // EVERY ultra-short viewport (including 319×140, 320×140, 520×140, and < 88pt height)!
                let bounds = modal_visible_bounds(store, 560.0, 620.0);
                let avail_w = bounds.avail_w;
                let avail_h = bounds.avail_h;
                let qr_lay = compute_qr_modal_layout(avail_w, avail_h, 560.0);
                let body_h = qr_lay.body_h;
                let qr_box_size = qr_lay.qr_box_size;
                let qr_quiet_pad = qr_lay.qr_quiet_pad;
                let qr_inner_size = qr_lay.qr_inner_size;
                let provider = modal.provider;
                let title = format!("{} · 扫码登录", provider.display_name());

                let (status_badge_text, status_bg, status_fg) = match &modal.status {
                    CloudQrUiStatus::Loading => (
                        "获取二维码中...",
                        AdaptiveColor::new(rgba(0x4a9eff22), rgba(0x4a9eff26)),
                        AdaptiveColor::rgb(0x1d6fd6, 0x7cc0ff),
                    ),
                    CloudQrUiStatus::Waiting => (
                        "等待扫码",
                        AdaptiveColor::new(rgba(0x4a9eff22), rgba(0x4a9eff26)),
                        AdaptiveColor::rgb(0x1d6fd6, 0x7cc0ff),
                    ),
                    CloudQrUiStatus::Scanned => (
                        "已扫码 · 请在手机端确认",
                        AdaptiveColor::new(rgba(0xf59e0b26), rgba(0xf59e0b2b)),
                        AdaptiveColor::rgb(0xb45309, 0xfbbf24),
                    ),
                    CloudQrUiStatus::Success => (
                        "登录成功 · 已自动保存",
                        AdaptiveColor::new(rgba(0x10b98126), rgba(0x10b9812b)),
                        AdaptiveColor::rgb(0x047857, 0x34d399),
                    ),
                    CloudQrUiStatus::Expired => (
                        "二维码已失效",
                        AdaptiveColor::new(rgba(0xef444424), rgba(0xef44442b)),
                        AdaptiveColor::rgb(0xb91c1c, 0xf87171),
                    ),
                    CloudQrUiStatus::Error(_) => (
                        "获取失败",
                        AdaptiveColor::new(rgba(0xef444424), rgba(0xef44442b)),
                        AdaptiveColor::rgb(0xb91c1c, 0xf87171),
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
                            .test_id("btn-cloud-qr-close")
                            .accessibility_label("关闭网盘扫码登录")
                            .w(px(44.0))
                            .h(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(Radius::PILL))
                            .bg(move || theme().secondary)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_press(move || {
                                copy_feedback.set(None);
                                store.close_cloud_qr_login();
                            })
                            .child(app_icon(AppIcon::Close, 16.0, IconColors::muted(is_dark))),
                    );

                let qr_box = view()
                    .test_id("cloud-qr-code-box")
                    .w(px(qr_box_size))
                    .h(px(qr_box_size))
                    .p(px(qr_quiet_pad))
                    .flex_shrink_0()
                    .rounded(px(Radius::CARD))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0xFFFFFF))
                    .items_center()
                    .justify_center()
                    .child(match modal.qr_content.as_deref() {
                        Some(content) if !content.trim().is_empty() => {
                            qr_code_view(content, qr_inner_size)
                        }
                        _ => view()
                            .items_center()
                            .justify_center()
                            .gap(px(8.0))
                            .child(app_icon(AppIcon::Shared(TvIcon::PushQr), 34.0, "#64748B"))
                            .child(
                                text(match &modal.status {
                                    CloudQrUiStatus::Error(_) => "生成失败",
                                    _ => "加载中...",
                                })
                                .text_xs()
                                .text_color(rgb(0x475569)),
                            )
                            .into_element(),
                    });

                let status_pill = view()
                    .self_start()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(Radius::PILL))
                    .bg(status_bg)
                    .child(
                        text(status_badge_text)
                            .test_id("cloud-qr-status")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(status_fg),
                    );

                let msg_el = text(modal.message.clone())
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(move || theme().muted_foreground);

                let hint_el = text(format!(
                    "扫码成功后将自动写入加密本地配置并同步至爬虫，无需手动复制 {}。",
                    provider.credential_label()
                ))
                .text_xs()
                .line_height(px(17.0))
                .text_color(move || theme().muted_foreground.opacity(0.85));

                let qr_for_copy = modal.qr_content.clone();
                let actions = view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(app_button(
                        "btn-cloud-qr-refresh",
                        if matches!(
                            modal.status,
                            CloudQrUiStatus::Expired | CloudQrUiStatus::Error(_)
                        ) {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        "刷新二维码",
                        move || store.refresh_cloud_qr_login(),
                    ))
                    .child(qr_for_copy.map(|copy_val| {
                        // HIG-67: Await clipboard result and show inline button feedback instead of claiming success early.
                        app_button(
                            "btn-cloud-qr-copy",
                            ButtonVariant::Secondary,
                            move || copy_feedback.get().unwrap_or("复制链接").to_string(),
                            move || {
                                let val = copy_val.clone();
                                copy_feedback.set(Some("复制中..."));
                                spawn(async move {
                                    // HIG-67: Distinguish Written vs Requested vs Failed honestly
                                    match set_clipboard_text(val).await {
                                        nsh_core::element::ClipboardWrite::Written => {
                                            copy_feedback.set(Some("已复制"));
                                            store.show_toast("已复制扫码登录链接");
                                            set_timeout(
                                                std::time::Duration::from_secs(2),
                                                move || {
                                                    copy_feedback.set(None);
                                                },
                                            );
                                        }
                                        nsh_core::element::ClipboardWrite::Requested => {
                                            copy_feedback.set(Some("已请求复制"));
                                            store.show_toast(
                                                "已请求复制链接，如未生效请改用其他设备扫码",
                                            );
                                            set_timeout(
                                                std::time::Duration::from_secs(3),
                                                move || {
                                                    copy_feedback.set(None);
                                                },
                                            );
                                        }
                                        nsh_core::element::ClipboardWrite::Failed => {
                                            copy_feedback.set(Some("复制失败"));
                                            store.show_toast("复制失败，请刷新或使用其他设备扫码");
                                        }
                                    }
                                });
                            },
                        )
                    }))
                    .child(app_button(
                        "btn-cloud-qr-cancel",
                        ButtonVariant::Secondary,
                        "关闭",
                        move || {
                            copy_feedback.set(None);
                            store.close_cloud_qr_login();
                        },
                    ));

                // HIG-78: UltraShortRow covers ALL `avail_h < 200` viewports (319×140, 320×140,
                // 520×140, and <88pt height) keeping the complete QR + quiet zone intact in ONE frame!
                let card = match qr_lay.mode {
                    QrModalMode::UltraShortRow => {
                        let inner = view()
                            .test_id("cloud-qr-modal-card")
                            .w(px(qr_lay.card_w))
                            .max_h(px(avail_h))
                            .p(px(qr_lay.card_pad))
                            .flex_row()
                            .items_center()
                            .gap(px(qr_lay.gap))
                            .overflow_hidden()
                            .rounded(px(Radius::MODAL))
                            .border_curve(BorderCurve::Continuous)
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
                                            .child(status_pill)
                                            .child(msg_el)
                                            .child(actions),
                                    ),
                            );
                        apply_liquid_glass(inner, GlassKind::Modal, cfg).into_element()
                    }
                    QrModalMode::SideBySide => {
                        let card_w = qr_lay.card_w;
                        let inner = view()
                            .test_id("cloud-qr-modal-card")
                            .w(px(card_w))
                            .max_h(px(avail_h))
                            .p(px(14.0))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .rounded(px(Radius::MODAL))
                            .border_curve(BorderCurve::Continuous)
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
                                        scroll().flex_1().min_w(px(0.0)).max_h(px(body_h)).child(
                                            view()
                                                .w_full()
                                                .gap(px(8.0))
                                                .child(status_pill)
                                                .child(msg_el)
                                                .child(hint_el)
                                                .child(actions),
                                        ),
                                    ),
                            );
                        apply_liquid_glass(inner, GlassKind::Modal, cfg).into_element()
                    }
                    QrModalMode::StandardVertical => {
                        let pad_outer = qr_lay.card_pad;
                        let scroll_h = (avail_h - pad_outer * 2.0 - 44.0 - 10.0).max(0.0);
                        let inner = view()
                            .test_id("cloud-qr-modal-card")
                            .w(px(avail_w.min(420.0)))
                            .max_h(px(avail_h))
                            .p(px(pad_outer))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .rounded(px(Radius::MODAL))
                            .border_curve(BorderCurve::Continuous)
                            .on_press(|| {})
                            .child(header)
                            .child(
                                scroll().max_h(px(scroll_h)).child(
                                    view()
                                        .items_center()
                                        .gap(px(12.0))
                                        .child(qr_box)
                                        .child(status_pill)
                                        .child(msg_el)
                                        .child(hint_el)
                                        .child(actions),
                                ),
                            );
                        apply_liquid_glass(inner, GlassKind::Modal, cfg).into_element()
                    }
                };

                view()
                    .test_id("cloud-qr-modal-scrim")
                    .absolute()
                    .inset_0()
                    .z_index(97)
                    .bg(rgba(0x05070bcc))
                    .items_center()
                    .justify_center()
                    .pt(px(bounds.pad_top))
                    .pb(px(bounds.pad_bottom))
                    .pl(px(bounds.pad_left))
                    .pr(px(bounds.pad_right))
                    .on_press(move || store.close_cloud_qr_login())
                    .child(card)
                    .into_element()
            })
        },
    )
}
