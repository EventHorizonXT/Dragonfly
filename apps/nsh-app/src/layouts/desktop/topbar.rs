//! Floating Atelier Liquid Glass desktop top bar:
//! global search pill (`⌘K`), local file/M3U picker, repo trigger,
//! and horizontally scrollable site switcher chip strip with engine type tags.

use core_model::SiteType;
use nsh_base::{button, input, theme};
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, GlassConfig, GlassKind, Motion, Radius, app_button, apply_liquid_glass,
    inner_radius,
};
use crate::state::AppStore;

fn site_type_tag(site_type: SiteType) -> &'static str {
    match site_type {
        SiteType::Json => "JSON",
        SiteType::Xml => "XML",
        SiteType::Js => "JS",
        SiteType::WebDav => "DAV",
        SiteType::NetDisk => "盘",
        _ => "源",
    }
}

pub fn desktop_topbar(store: AppStore) -> impl IntoElement {
    let open_local_picker = move || {
        let picked = pick_paths(
            OpenDialog::files()
                .multiple(false)
                .filter(FileFilter::new(
                    "视频或直播源",
                    [
                        "mp4", "mkv", "mov", "flv", "ts", "webm", "m3u", "m3u8", "txt",
                    ],
                ))
                .button_label("打开"),
        );
        spawn(async move {
            if let Ok(Some(paths)) = picked.await
                && let Some(first) = paths.into_iter().next()
            {
                store.open_local_file(first);
            }
        });
    };

    view().px_4().pt_3().pb_2().child(dynamic(move || {
        let cfg = GlassConfig::from_store(store);
        let chrome_r = Radius::CARD;
        let pad = 12.0;
        let inner_r = inner_radius(chrome_r, 4.0);

        let bar = view()
            .p(px(pad))
            .gap_3()
            .rounded(px(chrome_r))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        // Global search input shell with subtle `⌘K` badge
                        view()
                            .flex_1()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                view()
                                    .flex_1()
                                    .flex_row()
                                    .items_center()
                                    .px_3()
                                    .gap_2()
                                    .rounded(px(inner_r))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().muted.opacity(0.85))
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .child(
                                        input()
                                            .test_id("input-global-search")
                                            .flex_1()
                                            .value(store.search_query)
                                            .on_change(move |val: &str| {
                                                store.search_query.set(val.to_string())
                                            })
                                            .on_submit(move |val: &str| {
                                                store.run_aggregate_search(val.to_string());
                                            })
                                            .placeholder("全局聚合搜索影片（Enter 搜索）...")
                                            .py_2()
                                            .text_sm()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        view()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(6.0))
                                            .bg(move || theme().card)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                text("⌘K")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    ),
                            )
                            .child(app_button(
                                "btn-global-search",
                                ButtonVariant::Primary,
                                "搜索",
                                move || {
                                    let kw = store.search_query.get_untracked();
                                    store.run_aggregate_search(kw);
                                },
                            )),
                    )
                    .child(app_button(
                        "btn-open-local-file",
                        ButtonVariant::Secondary,
                        "本地文件/M3U",
                        open_local_picker,
                    ))
                    .child(app_button(
                        "btn-topbar-repo",
                        ButtonVariant::Secondary,
                        move || {
                            store
                                .active_repo
                                .with(|r| r.as_ref().map(|repo| format!("仓库：{}", repo.name)))
                                .unwrap_or_else(|| "未配置订阅仓".to_string())
                        },
                        move || store.repo_modal_open.set(true),
                    )),
            )
            .child(
                // Horizontally scrollable site switcher strip with engine type tag
                dynamic(move || {
                    let sites = store.sites.get();
                    if sites.is_empty() {
                        return None;
                    }
                    let active_key = store.active_site_key.get();
                    Some(
                        scroll().horizontal().child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("当前源")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .children(
                                    sites
                                        .into_iter()
                                        .filter(|s| {
                                            matches!(
                                                s.site_type,
                                                SiteType::Json
                                                    | SiteType::Xml
                                                    | SiteType::Js
                                                    | SiteType::WebDav
                                                    | SiteType::NetDisk
                                            )
                                        })
                                        .map(move |site| {
                                            let key = site.key.clone();
                                            let name = site.name.clone();
                                            let tag = site_type_tag(site.site_type);
                                            let is_active =
                                                active_key.as_deref() == Some(key.as_str());
                                            let tid = format!("site-chip-{key}");
                                            button()
                                                .test_id(&tid)
                                                .px_3()
                                                .py(px(5.0))
                                                .gap(px(6.0))
                                                .flex_row()
                                                .items_center()
                                                .rounded(px(Radius::PILL))
                                                .border_1()
                                                .border_color(move || {
                                                    if is_active {
                                                        theme().primary
                                                    } else {
                                                        theme().border
                                                    }
                                                })
                                                .bg(move || {
                                                    if is_active {
                                                        theme().primary
                                                    } else {
                                                        theme().secondary
                                                    }
                                                })
                                                .cursor_pointer()
                                                .transition_colors()
                                                .duration(Motion::DUR_FAST)
                                                .ease_bezier(
                                                    Motion::EASE_OUT_STRONG.0,
                                                    Motion::EASE_OUT_STRONG.1,
                                                    Motion::EASE_OUT_STRONG.2,
                                                    Motion::EASE_OUT_STRONG.3,
                                                )
                                                .on_press(move || store.select_site(key.clone()))
                                                .child(
                                                    text(name)
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || {
                                                            if is_active {
                                                                theme().primary_foreground
                                                            } else {
                                                                theme().secondary_foreground
                                                            }
                                                        }),
                                                )
                                                .child(text(tag).text_xs().text_color(move || {
                                                    if is_active {
                                                        theme().primary_foreground.opacity(0.78)
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                }))
                                        }),
                                ),
                        ),
                    )
                }),
            );

        apply_liquid_glass(bar, GlassKind::Chrome, cfg)
    }))
}
