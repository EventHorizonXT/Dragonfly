//! Mobile Discover view: compact header with site pill, Hero continue-watching card,
//! horizontal category chips, and 2-column portrait poster grid.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, empty_state, skeleton_poster_grid, status_badge,
};
use crate::state::{AppStore, format_duration_ms};

pub fn mobile_discover_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .px_4()
            .pt_4()
            .pb(px(88.0))
            .gap_4()
            .child(
                // Compact top header
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text("发现")
                            .text_size(px(26.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(view().flex_row().items_center().gap_2().child(app_button(
                        "mobile-btn-repo",
                        ButtonVariant::Glass,
                        move || {
                            store
                                .active_repo
                                .with(|r| r.as_ref().map(|x| x.name.clone()))
                                .unwrap_or_else(|| "配置源".to_string())
                        },
                        move || store.repo_modal_open.set(true),
                    ))),
            )
            .child(
                // Horizontal site switcher strip
                dynamic(move || {
                    let sites = store.sites.get();
                    if sites.is_empty() {
                        return None;
                    }
                    let active = store.active_site_key.get();
                    Some(
                        scroll()
                            .horizontal()
                            .child(view().flex_row().gap_2().children(sites.into_iter().map(
                                move |s| {
                                    let key = s.key.clone();
                                    let selected = active.as_deref() == Some(key.as_str());
                                    button()
                                        .test_id(&format!("mobile-site-{key}"))
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || {
                                            if selected {
                                                theme().primary
                                            } else {
                                                theme().secondary
                                            }
                                        })
                                        .on_press(move || store.select_site(key.clone()))
                                        .child(
                                            text(s.name)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if selected {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().secondary_foreground
                                                    }
                                                }),
                                        )
                                },
                            ))),
                    )
                }),
            )
            .child(when(
                move || store.active_repo.with(Option::is_none),
                move || {
                    empty_state(
                        EmptySize::Page,
                        "D",
                        "欢迎使用 Dragonfly（蜻蜓）移动端",
                        Some("导入 TVBox / CatVod 订阅，随时随地畅享点播与直播。"),
                        Some((
                            "mobile-btn-load-demo",
                            "载入测试订阅",
                            Box::new(move || store.load_demo_subscription()),
                        )),
                        Some((
                            "mobile-btn-open-repo",
                            "输入订阅链接",
                            Box::new(move || store.repo_modal_open.set(true)),
                        )),
                    )
                },
            ))
            .child(
                // Full-width Hero Continue-Watching card
                dynamic(move || {
                    if store.active_repo.with(Option::is_none) {
                        return None;
                    }
                    let cfg = GlassConfig::from_store(store);
                    let hist = store.history_items.with(|l| l.first().cloned());
                    if let Some(h) = hist {
                        let sk = h.site_key.clone();
                        let vid = h.vod_id.clone();
                        let card = view()
                            .p_4()
                            .gap_2()
                            .rounded(px(Radius::DOCK))
                            .child(status_badge(StatusBadgeKind::Quality(
                                "继续观看".to_string(),
                            )))
                            .child(
                                text(h.title)
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(format!(
                                    "{} · {}",
                                    h.episode_name,
                                    format_duration_ms(h.position_ms.max(0) as u64)
                                ))
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(app_button(
                                "mobile-hero-resume",
                                ButtonVariant::Primary,
                                "继续播放",
                                move || store.open_detail(sk.clone(), vid.clone()),
                            ));
                        return Some(apply_liquid_glass(card, GlassKind::Panel, cfg));
                    }
                    let vod = store.poster_items.with(|l| l.first().cloned())?;
                    let sk = vod.site_key.clone();
                    let vid = vod.vod_id.clone();
                    let card = view()
                        .p_4()
                        .gap_2()
                        .rounded(px(Radius::DOCK))
                        .child(status_badge(StatusBadgeKind::Quality(
                            "精选推荐".to_string(),
                        )))
                        .child(
                            text(vod.title)
                                .text_size(px(20.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(vod.remarks)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(app_button(
                            "mobile-hero-play",
                            ButtonVariant::Primary,
                            "立即播放",
                            move || store.open_detail(sk.clone(), vid.clone()),
                        ));
                    Some(apply_liquid_glass(card, GlassKind::Panel, cfg))
                }),
            )
            .child(
                // Horizontal Category chips
                dynamic(move || {
                    let cats = store.categories.get();
                    if cats.is_empty() {
                        return None;
                    }
                    let active = store.active_category_id.get();
                    let all_selected = active.is_none();
                    Some(
                        scroll().horizontal().child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(
                                    button()
                                        .test_id("mobile-cat-all")
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || {
                                            if all_selected {
                                                theme().primary
                                            } else {
                                                theme().secondary
                                            }
                                        })
                                        .on_press(move || store.select_category(None))
                                        .child(text("全部").text_xs().text_color(move || {
                                            if all_selected {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        })),
                                )
                                .children(cats.into_iter().map(move |c| {
                                    let tid = c.type_id.clone();
                                    let selected = active.as_deref() == Some(tid.as_str());
                                    button()
                                        .test_id(&format!("mobile-cat-{tid}"))
                                        .px_3()
                                        .py(px(6.0))
                                        .rounded(px(Radius::PILL))
                                        .bg(move || {
                                            if selected {
                                                theme().primary
                                            } else {
                                                theme().secondary
                                            }
                                        })
                                        .on_press(move || store.select_category(Some(tid.clone())))
                                        .child(text(c.type_name).text_xs().text_color(move || {
                                            if selected {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        }))
                                })),
                        ),
                    )
                }),
            )
            .child(
                // 2-Column portrait poster grid
                dynamic(move || {
                    let items = store.poster_items.get();
                    if items.is_empty() {
                        if store.loading.get() && store.active_repo.with(Option::is_some) {
                            return Some(skeleton_poster_grid(4).into_element());
                        }
                        return None;
                    }
                    Some(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_3()
                            .children(items.into_iter().map(move |vod| {
                                let sk = vod.site_key.clone();
                                let vid = vod.vod_id.clone();
                                let tid = format!("mobile-vod-{}", vod.vod_id);
                                let initial = vod.title.chars().next().unwrap_or('影').to_string();
                                view()
                                    .test_id(&tid)
                                    .w(px(172.0))
                                    .rounded(px(Radius::CARD))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .overflow_hidden()
                                    .on_press(move || store.open_detail(sk.clone(), vid.clone()))
                                    .child(
                                        view()
                                            .h(px(196.0))
                                            .p_2()
                                            .justify_between()
                                            .bg_linear_to_b()
                                            .gradient_from(AdaptiveColor::rgb(0x2b2013, 0x2b2013))
                                            .gradient_to(AdaptiveColor::rgb(0x111116, 0x111116))
                                            .child(view())
                                            .child(
                                                view().items_center().child(
                                                    text(initial)
                                                        .text_size(px(36.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(AdaptiveColor::rgb(
                                                            0xf4c76b, 0xf4c76b,
                                                        )),
                                                ),
                                            )
                                            .child(
                                                view()
                                                    .self_start()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded(px(Radius::BADGE))
                                                    .bg(AdaptiveColor::new(
                                                        rgba(0x0c0d11aa),
                                                        rgba(0x0c0d11b8),
                                                    ))
                                                    .child(
                                                        text(vod.remarks)
                                                            .text_xs()
                                                            .number_of_lines(1)
                                                            .text_color(AdaptiveColor::rgb(
                                                                0xf2f2f5, 0xf2f2f5,
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        view().p_3().h(px(52.0)).justify_center().child(
                                            text(vod.title)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .number_of_lines(2)
                                                .text_color(move || theme().card_foreground),
                                        ),
                                    )
                            }))
                            .into_element(),
                    )
                }),
            ),
    )
}
