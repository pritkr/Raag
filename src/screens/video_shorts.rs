//! Pure Rust NSH YouTube Shorts vertical 9:16 Cinema feed:
//! - Centered 9:16 vertical stage (`ArrowUp`/`ArrowDown` & `J`/`K` navigation + prev/next buttons)
//! - Bottom-left creator avatar, Subscribe button, title, view count
//! - Right-side vertical rail: Like, Dislike, Comments drawer toggle, Open in Watch.

use nsh_base::{button, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use resonance_contract::LocalSubscription;
use resonance_core::video::fixture::fixture_video_detail;

use crate::store;
use crate::ui::controls::{channel_avatar, glass_pill_button, ui_press_ms, ui_press_scale};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, color_liked, color_on_cover, cover_gradient_pair, glass_hairline,
    is_desktop_layout, pill_glass_hover, pill_glass_surface, radius_card, radius_panel,
    radius_pill, video_scrim, video_stage_bg, video_surface_card,
};

fn shorts_rail_button(
    test_id_str: &'static str,
    a11y: &'static str,
    kind: IconKind,
    label: impl IntoReactive<SharedString>,
    active: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(test_id_str)
        .accessibility_label(a11y)
        .selected(move || active)
        .min_w(px(MOBILE_MIN_TOUCH_TARGET))
        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
        .items_center()
        .justify_center()
        .gap_1()
        .transition()
        .duration(ui_press_ms)
        .ease_out()
        .active(|s| s.scale(ui_press_scale))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(on_press)
        .child(
            view()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_full()
                .bg(move || {
                    if active {
                        theme().primary
                    } else {
                        video_scrim(0.72)
                    }
                })
                .border_1()
                .border_color(glass_hairline)
                .items_center()
                .justify_center()
                .child(icon(kind, 18.0, move || {
                    if active {
                        theme().primary_foreground
                    } else {
                        color_on_cover()
                    }
                })),
        )
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
}

fn shorts_comments_panel(video_id: &str, desktop: bool) -> impl IntoElement {
    let comments = fixture_video_detail(video_id).comments;
    let count = comments.len();
    view()
        .test_id("shorts-comments-drawer")
        .when(desktop, |v| v.w(px(300.0)))
        .when(!desktop, |v| v.w_full().max_w(px(420.0)))
        .p_4()
        .gap_3()
        .rounded(radius_card)
        .bg(video_surface_card)
        .border_1()
        .border_color(glass_hairline)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(format!("Comments · {count}"))
                        .text_sm()
                        .tabular_nums()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .test_id("shorts-comments-close")
                        .accessibility_label("Close comments")
                        .min_w(px(if desktop {
                            32.0
                        } else {
                            MOBILE_MIN_TOUCH_TARGET
                        }))
                        .min_h(px(if desktop {
                            32.0
                        } else {
                            MOBILE_MIN_TOUCH_TARGET
                        }))
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .hover(|s| s.bg(pill_glass_hover))
                        .on_press(store::toggle_shorts_comments)
                        .child(icon(IconKind::Close, 15.0, move || {
                            theme().muted_foreground
                        })),
                ),
        )
        .children(comments.into_iter().take(6).map(|c| {
            view()
                .p_3()
                .gap_1()
                .rounded(radius_card)
                .bg(pill_glass_surface)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .when(c.is_hearted, |r| {
                            r.child(icon(IconKind::HeartFilled, 12.0, color_liked))
                        })
                        .child(
                            text(format!("{} · {}", c.author, c.published_text))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    text(c.text)
                        .number_of_lines(4)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
        }))
}

pub fn video_shorts_screen() -> impl IntoElement {
    let short_paused = signal(false);

    scroll()
        .test_id("screen-video-shorts")
        .flex_1()
        .min_h(px(0.0))
        .child(dynamic(move || {
            let shorts = store::video_shorts();
            if shorts.is_empty() {
                return view()
                    .p_6()
                    .pb_safe_area()
                    .gap_3()
                    .items_center()
                    .child(icon(IconKind::Zap, 28.0, move || theme().primary))
                    .child(
                        text("No Shorts loaded yet")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(glass_pill_button(
                        "Load Shorts",
                        Some(IconKind::Refresh),
                        store::load_shorts,
                    ))
                    .into_element();
            }

            let idx = store::active_short_index().min(shorts.len().saturating_sub(1));
            let active = shorts[idx].clone();
            let total = shorts.len();
            let desktop = is_desktop_layout();

            let vid_open = active.id.clone();
            let vid_like = active.id.clone();
            let vid_dislike = active.id.clone();
            let is_liked = store::is_video_liked(&active.id);
            let is_disliked = store::is_video_disliked(&active.id);
            let short_for_music = active.clone();
            let vid_comments_desktop = active.id.clone();
            let vid_comments_mobile = active.id.clone();
            let ch_open = active.channel_id.clone();
            let ch_sub_check = active.channel_id.clone();
            let is_sub = move || store::is_channel_subscribed(&ch_sub_check);
            let is_sub_bg = is_sub.clone();
            let is_sub_text = is_sub.clone();
            let sub_rec = LocalSubscription {
                channel_id: active.channel_id.clone(),
                name: active.channel_name.clone(),
                avatar_url: active.channel_avatar_url.clone(),
                subscriber_text: "Short Creator".to_owned(),
                subscribed_at_unix_secs: resonance_core::unix_secs(),
            };
            let thumb_url =
                store::resolve_artwork_url_for_size(active.thumbnail_url.clone(), 320.0);
            let seed_from = active.id.clone();
            let seed_to = active.id.clone();
            let comments_open = store::shorts_comments_open();

            view()
                .w_full()
                .py_5()
                .px_4()
                .pb_safe_area()
                .items_center()
                .gap_4()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_4()
                        // Vertical 9:16 Cinema Frame
                        .child(
                            view()
                                .test_id("shorts-active-stage")
                                .relative()
                                .w(px(if desktop { 360.0 } else { 320.0 }))
                                .h(px(if desktop { 620.0 } else { 540.0 }))
                                .rounded(radius_panel)
                                .overflow_hidden()
                                .bg(video_stage_bg)
                                .bg_linear_to_br()
                                .gradient_from(move || cover_gradient_pair(&seed_from).0)
                                .gradient_to(move || cover_gradient_pair(&seed_to).1)
                                .border_1()
                                .border_color(glass_hairline)
                                .when_some(thumb_url, |v, url| {
                                    v.child(
                                        image(ImageSrc::from(url))
                                            .w_full()
                                            .h_full()
                                            .object_fit(ResizeMode::Cover)
                                            .fade_duration(
                                                crate::ui::tokens::motion::transition_ms(
                                                    160.0,
                                                    store::reduced_motion(),
                                                ),
                                            ),
                                    )
                                })
                                // Tap-to-pause / play Short surface
                                .child(
                                    button()
                                        .test_id("shorts-stage-tap-target")
                                        .accessibility_label("Play or pause Short")
                                        .absolute()
                                        .inset_0()
                                        .items_center()
                                        .justify_center()
                                        .on_press(move || {
                                            short_paused.set(!short_paused.get_untracked());
                                        })
                                        .child(when(
                                            move || short_paused.get(),
                                            || {
                                                view()
                                                    .w(px(58.0))
                                                    .h(px(58.0))
                                                    .rounded_full()
                                                    .bg(move || video_scrim(0.76))
                                                    .border_1()
                                                    .border_color(glass_hairline)
                                                    .items_center()
                                                    .justify_center()
                                                    .child(icon(
                                                        IconKind::Play,
                                                        24.0,
                                                        color_on_cover,
                                                    ))
                                            },
                                        )),
                                )
                                // Top Short index indicator
                                .child(
                                    view()
                                        .absolute()
                                        .top_3()
                                        .left_3()
                                        .px_2p5()
                                        .py_1()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .rounded(radius_pill)
                                        .bg(move || video_scrim(0.72))
                                        .child(icon(IconKind::Zap, 13.0, move || theme().primary))
                                        .child(
                                            text(format!("Shorts · {} / {total}", idx + 1))
                                                .text_xs()
                                                .tabular_nums()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color_on_cover),
                                        ),
                                )
                                // Bottom metadata scrim: Creator + Subscribe + Title + Views
                                .child(
                                    view()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .p_4()
                                        .gap_2p5()
                                        .bg_linear_to_b()
                                        .gradient_from(move || video_scrim(0.0))
                                        .gradient_to(move || video_scrim(0.88))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2p5()
                                                .child(
                                                    button()
                                                        .accessibility_label(format!(
                                                            "Open channel {}",
                                                            active.channel_name
                                                        ))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .on_press(move || {
                                                            store::open_channel(ch_open.clone())
                                                        })
                                                        .child(channel_avatar(
                                                            active.channel_name.clone(),
                                                            active.channel_avatar_url.clone(),
                                                            34.0,
                                                        ))
                                                        .child(
                                                            text(active.channel_name.clone())
                                                                .text_xs()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(color_on_cover),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .test_id("shorts-subscribe-btn")
                                                        .accessibility_label("Subscribe to creator")
                                                        .min_h(px(if desktop {
                                                            32.0
                                                        } else {
                                                            MOBILE_MIN_TOUCH_TARGET
                                                        }))
                                                        .px_3p5()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(radius_pill)
                                                        .bg(move || {
                                                            if is_sub_bg() {
                                                                video_scrim(0.75)
                                                            } else {
                                                                theme().primary
                                                            }
                                                        })
                                                        .on_press(move || {
                                                            store::toggle_subscribe_channel(
                                                                sub_rec.clone(),
                                                            )
                                                        })
                                                        .child(
                                                            text(move || {
                                                                if is_sub_text() {
                                                                    SharedString::from("Subscribed")
                                                                } else {
                                                                    SharedString::from("Subscribe")
                                                                }
                                                            })
                                                            .text_xs()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(move || {
                                                                if is_sub() {
                                                                    color_on_cover()
                                                                } else {
                                                                    theme().primary_foreground
                                                                }
                                                            }),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            text(active.title.clone())
                                                .number_of_lines(2)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color_on_cover),
                                        )
                                        .child(
                                            text(format!(
                                                "{} · {}",
                                                active.views_label(),
                                                active.published_text
                                            ))
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(color_on_cover)
                                            .opacity(0.82),
                                        ),
                                ),
                        )
                        // Right Vertical Action Rail + Prev/Next controls
                        .child(
                            view()
                                .gap_2p5()
                                .items_center()
                                .child(shorts_rail_button(
                                    "shorts-prev-btn",
                                    "Previous Short (K / Up)",
                                    IconKind::ChevronUp,
                                    "Prev",
                                    false,
                                    move || {
                                        short_paused.set(false);
                                        store::step_short(-1);
                                    },
                                ))
                                .child(shorts_rail_button(
                                    "shorts-like-btn",
                                    "Like Short",
                                    IconKind::ThumbsUp,
                                    if is_liked { "Liked" } else { "Like" },
                                    is_liked,
                                    move || store::toggle_video_like_for(vid_like.clone()),
                                ))
                                .child(shorts_rail_button(
                                    "shorts-dislike-btn",
                                    "Dislike Short",
                                    IconKind::ThumbsDown,
                                    "Dislike",
                                    is_disliked,
                                    move || store::toggle_video_dislike_for(vid_dislike.clone()),
                                ))
                                .child(shorts_rail_button(
                                    "shorts-comments-btn",
                                    "Toggle Short Comments",
                                    IconKind::MessageSquare,
                                    "Comments",
                                    comments_open,
                                    store::toggle_shorts_comments,
                                ))
                                .child(shorts_rail_button(
                                    "shorts-open-watch-btn",
                                    "Open in Watch Player",
                                    IconKind::Play,
                                    "Watch",
                                    false,
                                    move || store::open_video(vid_open.clone()),
                                ))
                                .child(shorts_rail_button(
                                    "shorts-open-music-btn",
                                    "Open Short in Music Mode",
                                    IconKind::Headphones,
                                    "Music",
                                    false,
                                    move || {
                                        store::open_video_summary_in_music_mode(
                                            short_for_music.clone(),
                                        )
                                    },
                                ))
                                .child(shorts_rail_button(
                                    "shorts-next-btn",
                                    "Next Short (J / Down)",
                                    IconKind::ChevronDown,
                                    "Next",
                                    false,
                                    move || {
                                        short_paused.set(false);
                                        store::step_short(1);
                                    },
                                )),
                        )
                        // Desktop side comments drawer when open
                        .when(desktop && comments_open, move |v| {
                            v.child(shorts_comments_panel(&vid_comments_desktop, true))
                        }),
                )
                // Mobile bottom comments drawer when open
                .when(!desktop && comments_open, move |v| {
                    v.child(shorts_comments_panel(&vid_comments_mobile, false))
                })
                .child(
                    text("Use ↑ / ↓ or J / K to step through Shorts")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .into_element()
        }))
}
