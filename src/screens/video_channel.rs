//! Pure Rust NSH YouTube Channel page:
//! - Editorial banner, circular avatar, verified indicator, handle, subscriber count, Subscribe pill
//! - Segmented tabs: `Videos | Shorts | Playlists | About`.

use nsh_base::{button, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use resonance_contract::{ChannelTab, LocalSubscription};

use crate::store;
use crate::ui::controls::{
    artwork_box, channel_avatar, glass_pill_button, ui_press_ms, ui_press_scale, video_card,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, PROSE_MAX_WIDTH, cover_gradient_pair, glass_hairline,
    is_desktop_layout, pill_glass_hover, pill_glass_surface, radius_card, radius_pill,
    sidebar_active_surface, video_grid_columns, video_surface_card,
};

fn channel_video_grid(items: Vec<resonance_contract::VideoSummary>) -> impl IntoElement {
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

pub fn video_channel_screen() -> impl IntoElement {
    scroll()
        .test_id("screen-video-channel")
        .flex_1()
        .min_h(px(0.0))
        .child(dynamic(|| {
            let Some(channel) = store::active_channel_detail() else {
                return view()
                    .p_6()
                    .pb_safe_area()
                    .gap_3()
                    .items_center()
                    .child(
                        text("Select a channel from any video card to inspect uploads and playlists.")
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(glass_pill_button("Back to Home", None, || {
                        store::set_video_tab(store::VideoTab::VideoHome)
                    }))
                    .into_element();
            };

            let desktop = is_desktop_layout();
            let banner_url =
                store::resolve_artwork_url_for_size(channel.banner_url.clone(), 400.0);
            let fallback_video_id = channel.videos.first().map(|v| v.id.clone());
            let seed_from = channel.id.clone();
            let seed_to = channel.id.clone();
            let ch_id_check = channel.id.clone();
            let is_sub = move || store::is_channel_subscribed(&ch_id_check);
            let is_sub_label = is_sub.clone();
            let is_sub_selected = is_sub.clone();
            let is_sub_bg = is_sub.clone();
            let is_sub_text = is_sub.clone();
            let sub_record = LocalSubscription {
                channel_id: channel.id.clone(),
                name: channel.name.clone(),
                avatar_url: channel.avatar_url.clone(),
                subscriber_text: channel.subscriber_count_text.clone(),
                subscribed_at_unix_secs: resonance_core::unix_secs(),
            };
            let active_tab = store::video_snapshot().channel_tab;

            view()
                .w_full()
                .style_when(move || desktop, |s| s.px_6().py_5())
                .style_when(move || !desktop, |s| s.px_4().py_4())
                .pb_safe_area()
                .gap_5()
                // Editorial Channel Banner
                .child(
                    view()
                        .w_full()
                        .h(px(if desktop { 172.0 } else { 118.0 }))
                        .rounded(radius_card)
                        .overflow_hidden()
                        .bg_linear_to_br()
                        .gradient_from(move || cover_gradient_pair(&seed_from).0)
                        .gradient_to(move || cover_gradient_pair(&seed_to).1)
                        .border_1()
                        .border_color(glass_hairline)
                        .when_some(banner_url, |v, url| {
                            v.child(
                                image(ImageSrc::from(url))
                                    .w_full()
                                    .h_full()
                                    .object_fit(ResizeMode::Cover)
                                    .fade_duration(crate::ui::tokens::motion::transition_ms(160.0, store::reduced_motion())),
                            )
                        }),
                )
                // Channel identity row
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_4()
                                .child(channel_avatar(
                                    channel.name.clone(),
                                    channel.avatar_url.clone(),
                                    if desktop { 72.0 } else { 56.0 },
                                ))
                                .child(
                                    view()
                                        .gap_1()
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    text(channel.name.clone())
                                                        .text_xl()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .when(channel.verified, |v| {
                                                    v.child(icon(
                                                        IconKind::CheckCircle,
                                                        16.0,
                                                        move || theme().primary,
                                                    ))
                                                }),
                                        )
                                        .child(
                                            text(format!(
                                                "{} · {}",
                                                channel.handle, channel.subscriber_count_text
                                            ))
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                        ),
                                ),
                        )
                        .child(
                            button()
                                .test_id("channel-subscribe-btn")
                                .accessibility_label(move || {
                                    Some(SharedString::from(if is_sub_label() {
                                        "Unsubscribe"
                                    } else {
                                        "Subscribe"
                                    }))
                                })
                                .selected(is_sub_selected)
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_5()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if is_sub_bg() {
                                        pill_glass_surface()
                                    } else {
                                        theme().primary
                                    }
                                })
                                .border_1()
                                .border_color(glass_hairline)
                                .transition()
                                .duration(ui_press_ms)
                                .ease_out()
                                .hover(|s| s.opacity(0.92))
                                .active(|s| s.scale(ui_press_scale))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || {
                                    store::toggle_subscribe_channel(sub_record.clone())
                                })
                                .child(
                                    text(move || {
                                        if is_sub_text() {
                                            SharedString::from("Subscribed")
                                        } else {
                                            SharedString::from("Subscribe")
                                        }
                                    })
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || {
                                        if is_sub() {
                                            theme().foreground
                                        } else {
                                            theme().primary_foreground
                                        }
                                    }),
                                ),
                        ),
                )
                // Channel Tabs: Videos | Shorts | Playlists | About
                .child(
                    view()
                        .test_id("channel-tabs")
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .children(ChannelTab::all().iter().map(|&tab_kind| {
                            let is_sel = move || store::video_snapshot().channel_tab == tab_kind;
                            button()
                                .test_id(&format!(
                                    "channel-tab-{}",
                                    tab_kind.label().to_ascii_lowercase()
                                ))
                                .accessibility_label(tab_kind.label())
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
                                .hover(|s| s.bg(pill_glass_hover))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || store::set_channel_tab(tab_kind))
                                .child(
                                    text(tab_kind.label())
                                        .text_xs()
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
                // Tab content
                .child(match active_tab {
                    ChannelTab::Videos => {
                        if channel.videos.is_empty() {
                            view()
                                .p_5()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(
                                    text("No videos published on this channel yet.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            channel_video_grid(channel.videos).into_element()
                        }
                    }
                    ChannelTab::Shorts => {
                        if channel.shorts.is_empty() {
                            view()
                                .p_5()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(
                                    text("No Shorts published on this channel yet.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            channel_video_grid(channel.shorts).into_element()
                        }
                    }
                    ChannelTab::Playlists => {
                        if channel.playlists.is_empty() {
                            view()
                                .p_5()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(
                                    text("No public playlists on this channel.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element()
                        } else {
                            view()
                                .gap_2p5()
                                .children(channel.playlists.into_iter().map(move |pl| {
                                    let mono = pl
                                        .title
                                        .chars()
                                        .find(|c| c.is_alphanumeric())
                                        .map(|c| c.to_uppercase().to_string())
                                        .unwrap_or_else(|| "P".to_owned());
                                    let first_vid = pl
                                        .tracks
                                        .first()
                                        .map(|t| t.id.clone())
                                        .or_else(|| fallback_video_id.clone());
                                    let pl_title_press = pl.title.clone();
                                    let pl_title_a11y = pl.title.clone();
                                    button()
                                        .test_id(&format!("channel-playlist-{}", pl.id))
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
                                                store::set_video_search_query(
                                                    pl_title_press.clone(),
                                                );
                                                store::set_video_tab(store::VideoTab::VideoSearch);
                                                store::submit_video_search();
                                            }
                                        })
                                        .child(artwork_box(pl.artwork_url, mono, 54.0, 8.0))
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
                                }))
                                .into_element()
                        }
                    }
                    ChannelTab::About => view()
                        .p_5()
                        .gap_3()
                        .rounded(radius_card)
                        .bg(video_surface_card)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            text("About")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(channel.description)
                                .max_w(px(PROSE_MAX_WIDTH))
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element(),
                })
                .into_element()
        }))
}
