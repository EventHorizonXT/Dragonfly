//! Desktop Discover view: EmptyState onboarding, Cinema Hero Continue-Watching / Featured
//! spotlight banner, category tabs, skeleton loading grid (zero CLS), and 2:3 poster wall.

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::components::poster_card;
use crate::design::{
    ButtonVariant, EmptySize, GlassConfig, GlassKind, Motion, Radius, StatusBadgeKind, app_button,
    apply_liquid_glass, empty_state, skeleton_poster_grid, status_badge,
};
use crate::state::{AppStore, format_duration_ms};

pub fn discover_view(store: AppStore) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(when(
                move || store.active_repo.with(Option::is_none),
                move || {
                    empty_state(
                        EmptySize::Page,
                        "D",
                        "欢迎使用 Dragonfly（蜻蜓）桌面端",
                        Some("导入 TVBox / CatVod 订阅配置，或一键载入内置测试订阅体验完整点播、聚合搜索与直播流程。"),
                        Some((
                            "btn-empty-load-demo",
                            "载入内置测试订阅",
                            Box::new(move || store.load_demo_subscription()),
                        )),
                        Some((
                            "btn-empty-open-repo",
                            "输入订阅链接",
                            Box::new(move || store.repo_modal_open.set(true)),
                        )),
                    )
                },
            ))
            .child(
                // Cinema Hero Spotlight (latest watch history or first featured VOD)
                dynamic(move || {
                    if store.active_repo.with(Option::is_none) {
                        return None;
                    }
                    let cfg = GlassConfig::from_store(store);
                    let resume_item = store.history_items.with(|list| list.first().cloned());
                    let featured_vod = store.poster_items.with(|list| list.first().cloned());

                    if let Some(hist) = resume_item {
                        let site_key = hist.site_key.clone();
                        let vod_id = hist.vod_id.clone();
                        let pos_label = format_duration_ms(hist.position_ms.max(0) as u64);
                        let dur_label = format_duration_ms(hist.duration_ms.max(0) as u64);
                        let hero = view()
                            .p_5()
                            .rounded(px(Radius::DOCK))
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                view()
                                    .flex_1()
                                    .gap_2()
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(status_badge(StatusBadgeKind::Quality(
                                                "继续观看".to_string(),
                                            )))
                                            .child(
                                                text(format!(
                                                    "{} · {} ({pos_label} / {dur_label})",
                                                    hist.play_flag, hist.episode_name
                                                ))
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        text(hist.title)
                                            .text_size(px(22.0))
                                            .font_weight(FontWeight::BOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(app_button(
                                "btn-hero-resume",
                                ButtonVariant::Primary,
                                "继续播放",
                                move || store.open_detail(site_key.clone(), vod_id.clone()),
                            ));
                        return Some(apply_liquid_glass(hero, GlassKind::Panel, cfg));
                    }

                    let vod = featured_vod?;
                    let site_key = vod.site_key.clone();
                    let vod_id = vod.vod_id.clone();
                    let subtitle = [
                        vod.year.clone().unwrap_or_default(),
                        vod.remarks.clone(),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let hero = view()
                        .p_5()
                        .rounded(px(Radius::DOCK))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(status_badge(StatusBadgeKind::Quality(
                                            "今日放映".to_string(),
                                        )))
                                        .child(
                                            text(subtitle)
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(
                                    text(vod.title)
                                        .text_size(px(22.0))
                                        .font_weight(FontWeight::BOLD)
                                        .number_of_lines(1)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(app_button(
                            "btn-hero-play",
                            ButtonVariant::Primary,
                            "立即播放",
                            move || store.open_detail(site_key.clone(), vod_id.clone()),
                        ));
                    Some(apply_liquid_glass(hero, GlassKind::Panel, cfg))
                }),
            )
            .child(
                // Category tabs
                dynamic(move || {
                    let cats = store.categories.get();
                    if cats.is_empty() {
                        return None;
                    }
                    let active_cat = store.active_category_id.get();
                    let all_active = active_cat.is_none();
                    Some(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .child(category_chip("cat-tab-all", "全部推荐", all_active, move || {
                                store.select_category(None);
                            }))
                            .children(cats.into_iter().map(move |cat| {
                                let tid_val = cat.type_id.clone();
                                let label = cat.type_name.clone();
                                let selected = active_cat.as_deref() == Some(tid_val.as_str());
                                let test_id = format!("cat-tab-{tid_val}");
                                category_chip(&test_id, label, selected, move || {
                                    store.select_category(Some(tid_val.clone()));
                                })
                            })),
                    )
                }),
            )
            .child(
                // Skeleton loading grid (Kubai 017) or 2:3 Poster grid
                dynamic(move || {
                    let items = store.poster_items.get();
                    if items.is_empty() {
                        if store.loading.get() && store.active_repo.with(Option::is_some) {
                            return Some(skeleton_poster_grid(8).into_element());
                        }
                        return None;
                    }
                    let reduce_tx = store.reduce_transparency.get();
                    Some(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_4()
                            .children(items.into_iter().map(move |vod| {
                                let tid = format!("vod-card-{}", vod.vod_id);
                                poster_card(
                                    vod,
                                    tid,
                                    false,
                                    reduce_tx,
                                    move |site_key, vod_id| {
                                        store.open_detail(site_key, vod_id);
                                    },
                                )
                            }))
                            .into_element(),
                    )
                }),
            ),
    )
}

fn category_chip<L: IntoReactive<SharedString>, F: Fn() + 'static>(
    tid: &str,
    label: L,
    selected: bool,
    on_press: F,
) -> impl IntoElement + use<L, F> {
    button()
        .test_id(tid)
        .px_3()
        .py(px(6.0))
        .rounded(px(Radius::PILL))
        .border_1()
        .border_color(move || {
            if selected {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if selected {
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
        .hover(|s| {
            s.bg(move || {
                if selected {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .on_press(on_press)
        .child(
            text(label)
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
}
