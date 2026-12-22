//! FongMi TV Site Switcher dialog (`OK` on Home site bar or `点播` tile).
//! Lists all configured VOD sites with protocol badges and active indicator.

use core_model::SiteType;
use nsh_core::prelude::*;

use crate::components::icons::{TvIcon, tv_icon};
use crate::state::AppStore;

use super::focus::{TvFocus, TvZone, tv_focus_ref};

fn site_type_label(st: &SiteType) -> &'static str {
    match st {
        SiteType::Json => "CMS JSON",
        SiteType::Xml => "CMS XML",
        SiteType::Js => "QuickJS",
        SiteType::WebDav => "WebDAV",
        SiteType::NetDisk => "网盘",
        _ => "扩展源",
    }
}

pub fn tv_site_picker_modal(store: AppStore, focus: TvFocus) -> impl IntoElement {
    when(store.tv_site_picker_open, move || {
        view()
            .test_id("tv-site-picker-modal")
            .absolute()
            .inset_0()
            .z_index(70)
            .bg(rgba(0x05070bcc))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(560.0))
                    .max_h(px(560.0))
                    .rounded(px(20.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(rgb(0x131722))
                    .border_1()
                    .border_color(rgb(0x283044))
                    .p(px(24.0))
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
                                    .gap(px(10.0))
                                    .child(tv_icon(TvIcon::Vod, 22.0, "#FBBF24"))
                                    .child(
                                        text("切换点播站源")
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            .child(
                                text("↑/↓ 选择 · OK 确认 · 返回关闭")
                                    .text_xs()
                                    .text_color(rgb(0x94a3b8)),
                            ),
                    )
                    .child(scroll().h(px(320.0)).child(dynamic(move || {
                        let sites = store.sites.get();
                        let active_key = store.active_site_key.get();
                        let total_sites = sites.len();
                        let push_focused = move || focus.is(TvZone::SitePicker, total_sites);
                        let push_ref = tv_focus_ref(push_focused);

                        view()
                            .gap(px(10.0))
                            .children(sites.into_iter().enumerate().map(move |(idx, site)| {
                                let is_active = active_key.as_deref() == Some(site.key.as_str());
                                let is_focused = move || focus.is(TvZone::SitePicker, idx);
                                let row_ref = tv_focus_ref(is_focused);
                                let sk = site.key.clone();
                                let kind_lbl = site_type_label(&site.site_type);

                                view()
                                    .test_id(&format!("tv-site-option-{}", site.key))
                                    .element_ref(&row_ref)
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0x232c40, 0x232c40)
                                        } else if is_active {
                                            AdaptiveColor::rgb(0x1b2131, 0x1b2131)
                                        } else {
                                            AdaptiveColor::rgb(0x161b28, 0x161b28)
                                        }
                                    })
                                    .border_2()
                                    .border_color(move || {
                                        if is_focused() {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else if is_active {
                                            AdaptiveColor::rgb(0xf5a524, 0xf5a524)
                                        } else {
                                            AdaptiveColor::rgb(0x22293b, 0x22293b)
                                        }
                                    })
                                    .on_press(move || {
                                        store.select_site(sk.clone());
                                        focus.close_site_picker(store);
                                    })
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(12.0))
                                            .child(if is_active {
                                                tv_icon(TvIcon::Check, 18.0, "#FBBF24")
                                                    .into_element()
                                            } else {
                                                tv_icon(TvIcon::Folder, 18.0, "#64748B")
                                                    .into_element()
                                            })
                                            .child(
                                                text(site.name)
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xf8fafc)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(0x0f131d))
                                            .child(
                                                text(kind_lbl)
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x94a3b8)),
                                            ),
                                    )
                            }))
                            .child(
                                view()
                                    .test_id("tv-site-picker-push")
                                    .element_ref(&push_ref)
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(10.0))
                                    .mt(px(6.0))
                                    .py(px(13.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(move || {
                                        if push_focused() {
                                            AdaptiveColor::rgb(0xf5a524, 0xf5a524)
                                        } else {
                                            AdaptiveColor::rgb(0x1b2233, 0x1b2233)
                                        }
                                    })
                                    .border_2()
                                    .border_color(move || {
                                        if push_focused() {
                                            AdaptiveColor::rgb(0xffffff, 0xffffff)
                                        } else {
                                            AdaptiveColor::rgb(0x2a334a, 0x2a334a)
                                        }
                                    })
                                    .on_press(move || {
                                        focus.close_site_picker(store);
                                        focus.open_push_modal(store);
                                    })
                                    .child(tv_icon(TvIcon::PushQr, 18.0, "#38BDF8"))
                                    .child(
                                        text("扫码推送新订阅 / 管理接口")
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || {
                                                if push_focused() {
                                                    AdaptiveColor::rgb(0x0b0e14, 0x0b0e14)
                                                } else {
                                                    AdaptiveColor::rgb(0xf1f5f9, 0xf1f5f9)
                                                }
                                            }),
                                    ),
                            )
                    }))),
            )
    })
}
