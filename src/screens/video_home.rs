//! Pure Rust NSH Video Home & Trending screens for Raag.
//!
//! - `video_home_screen`: Category filter chips (`All`, `Engineering`, `Music & Audio`, ...) +
//!   responsive 1–4 column 16:9 cinema grid with inline watch progress bars and refresh/error controls.
//! - `video_trending_screen`: Dedicated Trending view with `Now | Music | Gaming | Movies` category tabs.

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use resonance_contract::TrendingCategory;

use crate::store::{self, VideoSlice};
use crate::ui::controls::{
    glass_pill_button, mood_chip, skeleton_row, ui_press_ms, ui_press_scale, video_card,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, glass_hairline, is_desktop_layout, pill_glass_hover,
    pill_glass_surface, radius_card, radius_pill, section_title_label, sidebar_active_surface,
    video_grid_columns, video_surface_card,
};

fn responsive_video_grid(items: Vec<resonance_contract::VideoSummary>) -> impl IntoElement {
    let cols = video_grid_columns().max(1);
    let mut rows: Vec<Vec<resonance_contract::VideoSummary>> = Vec::new();
    let mut current: Vec<resonance_contract::VideoSummary> = Vec::new();
    for item in items {
        current.push(item);
        if current.len() == cols {
            rows.push(current);
            current = Vec::new();
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }

    view().gap_5().children(rows.into_iter().map(move |row| {
        let missing = cols.saturating_sub(row.len());
        view()
            .flex_row()
            .items_start()
            .gap_4()
            .children(row.into_iter().map(video_card))
            .children((0..missing).map(|_| view().flex_1().min_w(px(0.0))))
    }))
}

/// Editorial Cinema-first YouTube Home feed screen.
pub fn video_home_screen() -> impl IntoElement {
    let desktop = is_desktop_layout;

    scroll()
        .test_id("screen-video-home")
        .flex_1()
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .style_when(desktop, |s| s.px_6().py_5())
                .style_when(move || !desktop(), |s| s.px_4().py_4())
                .pb_safe_area()
                .gap_5()
                // Header row with title + quick Refresh pill
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            view().gap_0p5().child(section_title_label("Home")).child(
                                text("Recommended videos, live sessions & deep dives")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            ),
                        )
                        .child(glass_pill_button(
                            "Refresh",
                            Some(IconKind::Refresh),
                            store::load_video_home,
                        )),
                )
                // Horizontal category filter chips
                .child(
                    view()
                        .test_id("video-home-categories")
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .children(VideoSlice::home_categories().iter().map(|&cat| {
                            let is_active = move || store::video_home_category() == cat;
                            mood_chip(cat, is_active, move || {
                                store::set_video_home_category(cat);
                            })
                        })),
                )
                // Inline error banner with one-tap Retry
                .child(when(
                    || store::video_snapshot().video_error.is_some(),
                    || {
                        view()
                            .p_4()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .rounded(radius_card)
                            .bg(video_surface_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(
                                text(move || {
                                    SharedString::from(
                                        store::video_snapshot().video_error.unwrap_or_else(|| {
                                            "Unable to refresh video feed".into()
                                        }),
                                    )
                                })
                                .flex_1()
                                .min_w(px(180.0))
                                .text_sm()
                                .text_color(move || theme().foreground),
                            )
                            .child(glass_pill_button(
                                "Retry",
                                Some(IconKind::Refresh),
                                store::load_video_home,
                            ))
                    },
                ))
                // Responsive 1–4 column 16:9 cinema grid
                .child(dynamic(|| {
                    let snap = store::video_snapshot();
                    let videos = store::video_home_videos();
                    if snap.loading_feed && videos.is_empty() {
                        return view()
                            .gap_3()
                            .child(skeleton_row())
                            .child(skeleton_row())
                            .child(skeleton_row())
                            .into_element();
                    }
                    if videos.is_empty() {
                        return view()
                            .p_6()
                            .gap_2()
                            .items_center()
                            .rounded(radius_card)
                            .bg(video_surface_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(icon(IconKind::Video, 28.0, move || {
                                theme().muted_foreground
                            }))
                            .child(
                                text("No videos match this category yet")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(glass_pill_button("Show All Videos", None, || {
                                store::set_video_home_category("All")
                            }))
                            .into_element();
                    }
                    responsive_video_grid(videos).into_element()
                })),
        )
}

/// Dedicated Trending screen with `Now | Music | Gaming | Movies` category tabs.
pub fn video_trending_screen() -> impl IntoElement {
    let desktop = is_desktop_layout;

    scroll()
        .test_id("screen-video-trending")
        .flex_1()
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .style_when(desktop, |s| s.px_6().py_5())
                .style_when(move || !desktop(), |s| s.px_4().py_4())
                .pb_safe_area()
                .gap_5()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .child(icon(IconKind::Flame, 22.0, move || theme().primary))
                        .child(section_title_label("Trending")),
                )
                // Trending category segmented pills
                .child(
                    view()
                        .test_id("video-trending-tabs")
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .children(TrendingCategory::all().iter().map(|&cat| {
                            let is_sel = move || store::video_trending_category() == cat;
                            button()
                                .test_id(&format!(
                                    "trending-cat-{}",
                                    cat.label().to_ascii_lowercase()
                                ))
                                .accessibility_label(cat.label())
                                .selected(is_sel)
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        36.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_4()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if is_sel() {
                                        sidebar_active_surface()
                                    } else {
                                        pill_glass_surface()
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if is_sel() {
                                        theme().primary
                                    } else {
                                        glass_hairline()
                                    }
                                })
                                .transition()
                                .duration(ui_press_ms)
                                .ease_out()
                                .hover(|s| s.bg(pill_glass_hover))
                                .active(|s| s.scale(ui_press_scale))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || store::select_trending_category(cat))
                                .child(
                                    text(cat.label())
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if is_sel() {
                                                theme().foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                        })),
                )
                .child(dynamic(|| {
                    let videos = store::video_trending_videos();
                    if videos.is_empty() {
                        return view()
                            .gap_3()
                            .child(skeleton_row())
                            .child(skeleton_row())
                            .into_element();
                    }
                    responsive_video_grid(videos).into_element()
                })),
        )
}
