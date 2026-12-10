//! Pure Rust NSH YouTube Video Search screen:
//! - Search bar with live autocomplete suggestions (`set_text_input_focused` + `theme().input`)
//! - Filter chips: Type (`All/Videos/Channels/Playlists`), Upload Date, Duration, Sort
//! - Results sections for Channels, Playlists, and Videos.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;
use resonance_contract::{
    VideoDurationFilter, VideoSearchItemType, VideoSearchSort, VideoUploadDateFilter,
};

use crate::store;
use crate::ui::controls::{
    artwork_box, channel_avatar, primary_button, set_text_input_focused, skeleton_row, ui_press_ms,
    ui_press_scale, video_compact_row,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, eyebrow_label, glass_hairline, is_desktop_layout, pill_glass_hover,
    pill_glass_surface, radius_card, radius_pill, section_title_label, sidebar_active_surface,
    video_surface_card,
};

fn filter_chip(
    label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .selected(selected)
        .min_h(move || {
            px(if is_desktop_layout() {
                32.0
            } else {
                MOBILE_MIN_TOUCH_TARGET
            })
        })
        .px_3()
        .items_center()
        .justify_center()
        .rounded(radius_pill)
        .bg(move || {
            if selected() {
                sidebar_active_surface()
            } else {
                pill_glass_surface()
            }
        })
        .border_1()
        .border_color(move || {
            if selected() {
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
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(on_press)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if selected() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

pub fn video_search_screen() -> impl IntoElement {
    let desktop = is_desktop_layout;

    scroll()
        .test_id("screen-video-search")
        .flex_1()
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .style_when(desktop, |s| s.px_6().py_5())
                .style_when(move || !desktop(), |s| s.px_4().py_4())
                .pb_safe_area()
                .gap_4()
                .child(section_title_label("Video Search"))
                // Search Input Bar
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_3p5()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded(radius_pill)
                                .bg(pill_glass_surface)
                                .border_1()
                                .border_color(move || theme().input)
                                .child(icon(IconKind::Search, 16.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    input()
                                        .test_id("video-search-input")
                                        .label("Search YouTube videos, channels, and playlists")
                                        .value(store::video_search_query)
                                        .on_focus(|| set_text_input_focused(true))
                                        .on_blur(|| set_text_input_focused(false))
                                        .on_change(|txt: &str| store::set_video_search_query(txt))
                                        .on_submit(|txt: &str| {
                                            store::set_video_search_query(txt);
                                            store::submit_video_search();
                                        })
                                        .placeholder("Search YouTube videos, channels, playlists")
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .return_key_type(ReturnKeyType::Search)
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_sm()
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(primary_button("Search", store::submit_video_search)),
                )
                // Live Autocomplete Suggestions
                .child(dynamic(|| {
                    let suggs = store::video_search_suggestions();
                    if suggs.is_empty() {
                        return view().into_element();
                    }
                    view()
                        .test_id("video-search-suggestions")
                        .p_2()
                        .gap_1()
                        .rounded(radius_card)
                        .bg(video_surface_card)
                        .border_1()
                        .border_color(glass_hairline)
                        .children(suggs.into_iter().map(|s| {
                            let s_press = s.clone();
                            button()
                                .accessibility_label(s.clone())
                                .w_full()
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        36.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_3()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded(radius_card)
                                .hover(|st| st.bg(pill_glass_hover))
                                .focus_visible(|st| {
                                    st.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || {
                                    store::set_video_search_query(s_press.clone());
                                    store::submit_video_search();
                                })
                                .child(icon(IconKind::Search, 14.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    text(s)
                                        .number_of_lines(1)
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                )
                        }))
                        .into_element()
                }))
                // Filter Chips: Type, Upload Date, Duration, Sort
                .child(
                    view()
                        .test_id("video-search-filters")
                        .p_3p5()
                        .gap_2p5()
                        .rounded(radius_card)
                        .bg(video_surface_card)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(eyebrow_label("Type"))
                                .children(
                                    [
                                        VideoSearchItemType::All,
                                        VideoSearchItemType::Video,
                                        VideoSearchItemType::Channel,
                                        VideoSearchItemType::Playlist,
                                    ]
                                    .into_iter()
                                    .map(|kind| {
                                        filter_chip(
                                            kind.label(),
                                            move || store::video_search_filter().item_type == kind,
                                            move || {
                                                let mut f = store::video_search_filter();
                                                f.item_type = kind;
                                                store::set_video_search_filter(f);
                                            },
                                        )
                                    }),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(eyebrow_label("Date"))
                                .children(
                                    [
                                        VideoUploadDateFilter::Any,
                                        VideoUploadDateFilter::Today,
                                        VideoUploadDateFilter::ThisWeek,
                                        VideoUploadDateFilter::ThisMonth,
                                    ]
                                    .into_iter()
                                    .map(|dt| {
                                        filter_chip(
                                            dt.label(),
                                            move || store::video_search_filter().upload_date == dt,
                                            move || {
                                                let mut f = store::video_search_filter();
                                                f.upload_date = dt;
                                                store::set_video_search_filter(f);
                                            },
                                        )
                                    }),
                                )
                                .child(eyebrow_label("Duration"))
                                .children(
                                    [
                                        VideoDurationFilter::Any,
                                        VideoDurationFilter::Short,
                                        VideoDurationFilter::Long,
                                    ]
                                    .into_iter()
                                    .map(|dur| {
                                        filter_chip(
                                            dur.label(),
                                            move || store::video_search_filter().duration == dur,
                                            move || {
                                                let mut f = store::video_search_filter();
                                                f.duration = dur;
                                                store::set_video_search_filter(f);
                                            },
                                        )
                                    }),
                                )
                                .child(eyebrow_label("Sort"))
                                .children(
                                    [
                                        VideoSearchSort::Relevance,
                                        VideoSearchSort::UploadDate,
                                        VideoSearchSort::ViewCount,
                                    ]
                                    .into_iter()
                                    .map(|sort| {
                                        filter_chip(
                                            sort.label(),
                                            move || store::video_search_filter().sort_by == sort,
                                            move || {
                                                let mut f = store::video_search_filter();
                                                f.sort_by = sort;
                                                store::set_video_search_filter(f);
                                            },
                                        )
                                    }),
                                ),
                        ),
                )
                // Results list: Channels, Playlists, Videos
                .child(dynamic(|| {
                    let snap = store::video_snapshot();
                    if snap.search_loading {
                        return view()
                            .gap_3()
                            .child(skeleton_row())
                            .child(skeleton_row())
                            .child(skeleton_row())
                            .into_element();
                    }

                    let res = store::video_search_results();
                    let has_any = !res.videos.is_empty()
                        || !res.channels.is_empty()
                        || !res.playlists.is_empty();

                    if !has_any {
                        return view()
                            .p_6()
                            .gap_2()
                            .items_center()
                            .rounded(radius_card)
                            .bg(video_surface_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(icon(IconKind::Search, 26.0, move || {
                                theme().muted_foreground
                            }))
                            .child(
                                text("Search YouTube videos, creators, and playlists")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text("Direct on-device extraction with upload date, duration, and sort filters.")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .into_element();
                    }

                    view()
                        .gap_4()
                        .when(!res.channels.is_empty(), |v| {
                            v.child(eyebrow_label("Channels")).child(
                                view().gap_2().children(res.channels.into_iter().map(|ch| {
                                    let cid = ch.channel_id.clone();
                                    let name = ch.name.clone();
                                    button()
                                        .accessibility_label(format!("Open channel {}", name))
                                        .w_full()
                                        .p_3()
                                        .flex_row()
                                        .items_center()
                                        .gap_3()
                                        .rounded(radius_card)
                                        .bg(video_surface_card)
                                        .border_1()
                                        .border_color(glass_hairline)
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .on_press(move || store::open_channel(cid.clone()))
                                        .child(channel_avatar(name.clone(), ch.avatar_url, 44.0))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap_0p5()
                                                .child(
                                                    text(name)
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    text(ch.subscriber_text)
                                                        .text_xs()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                })),
                            )
                        })
                        .when(!res.playlists.is_empty(), |v| {
                            v.child(eyebrow_label("Playlists")).child(
                                view().gap_2().children(res.playlists.into_iter().map(|pl| {
                                    let mono = pl
                                        .title
                                        .chars()
                                        .find(|c| c.is_alphanumeric())
                                        .map(|c| c.to_uppercase().to_string())
                                        .unwrap_or_else(|| "P".to_owned());
                                    let first_vid = pl.tracks.first().map(|t| t.id.clone());
                                    let pl_title_press = pl.title.clone();
                                    let pl_title_a11y = pl.title.clone();
                                    button()
                                        .test_id(&format!("search-playlist-{}", pl.id))
                                        .accessibility_label(format!(
                                            "Open playlist {}",
                                            pl_title_a11y
                                        ))
                                        .w_full()
                                        .min_h(px(64.0))
                                        .p_3()
                                        .flex_row()
                                        .items_center()
                                        .gap_3()
                                        .rounded(radius_card)
                                        .bg(video_surface_card)
                                        .border_1()
                                        .border_color(glass_hairline)
                                        .transition()
                                        .duration(ui_press_ms)
                                        .ease_out()
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .active(|s| s.scale(ui_press_scale))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || {
                                            if let Some(vid_id) = first_vid.clone() {
                                                store::open_video(vid_id);
                                            } else {
                                                let mut f = store::video_search_filter();
                                                f.item_type = VideoSearchItemType::Video;
                                                store::set_video_search_filter(f);
                                                store::set_video_search_query(
                                                    pl_title_press.clone(),
                                                );
                                                store::submit_video_search();
                                            }
                                        })
                                        .child(artwork_box(pl.artwork_url, mono, 48.0, 8.0))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap_0p5()
                                                .child(
                                                    text(pl.title)
                                                        .number_of_lines(1)
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .child(
                                                    text(
                                                        pl.subtitle
                                                            .unwrap_or_else(|| "Playlist".to_owned()),
                                                    )
                                                    .number_of_lines(1)
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                                ),
                                        )
                                        .child(icon(IconKind::ChevronRight, 16.0, move || {
                                            theme().muted_foreground
                                        }))
                                })),
                            )
                        })
                        .when(!res.videos.is_empty(), |v| {
                            v.child(eyebrow_label("Videos")).child(
                                view()
                                    .gap_1p5()
                                    .children(res.videos.into_iter().map(video_compact_row)),
                            )
                        })
                        .into_element()
                })),
        )
}
