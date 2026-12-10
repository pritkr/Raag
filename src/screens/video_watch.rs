//! Pure Rust NSH Video Watch screen:
//! - Cinema-first 16:9 `video_player_stage` (all 9 custom YouTube-inspired interactions)
//! - Channel bar with circular avatar, subscriber count, Subscribe toggle, Like & RYD Dislike,
//!   Watch Later, Audio-Only toggle, Download Video & Download Audio
//! - Expandable description card with clickable `MM:SS` chapter jump chips
//! - Responsive Right Column (Desktop) / Stacked Panel (Mobile) for `Up Next`, `Chapters`,
//!   and collapsible `Comments` (`Top` / `Newest` sort + expandable replies).

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use resonance_contract::{
    CommentSort, LocalSubscription, VideoComment, VideoDetail, VideoDownloadKind,
    format_compact_count, format_video_secs,
};
use resonance_core::video::enrich::extract_description_timestamps;

use crate::store::{self, WatchSidebarTab};
use crate::ui::controls::{
    channel_avatar, glass_pill_button, ui_press_ms, ui_press_scale, video_compact_row,
    video_player_stage,
};
use crate::ui::icons::{IconKind, icon, reactive_icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, PROSE_MAX_WIDTH, color_liked, eyebrow_label, glass_hairline,
    is_desktop_layout, pill_glass_hover, pill_glass_surface, radius_card, radius_inset,
    radius_pill, sidebar_active_surface, video_surface_card,
};

fn watch_action_pill(
    test_id_str: &'static str,
    label: impl IntoReactive<SharedString>,
    kind: IconKind,
    active: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let active_bg = active.clone();
    let active_border = active.clone();
    let active_icon = active.clone();
    button()
        .test_id(test_id_str)
        .selected(active)
        .min_h(move || {
            px(if is_desktop_layout() {
                36.0
            } else {
                MOBILE_MIN_TOUCH_TARGET
            })
        })
        .px_3p5()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(radius_pill)
        .bg(move || {
            if active_bg() {
                sidebar_active_surface()
            } else {
                pill_glass_surface()
            }
        })
        .border_1()
        .border_color(move || {
            if active_border() {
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
        .child(icon(kind, 15.0, move || {
            if active_icon() {
                color_liked()
            } else {
                theme().foreground
            }
        }))
        .child(
            text(label)
                .number_of_lines(1)
                .text_xs()
                .tabular_nums()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
}

fn comment_card(comment: VideoComment, depth: usize) -> AnyElement {
    let cid = comment.id.clone();
    let cid_toggle = comment.id.clone();
    let has_replies = !comment.replies.is_empty() || comment.reply_count > 0;
    let reply_count = comment.reply_count.max(comment.replies.len() as u32);
    let replies = comment.replies.clone();
    let author = comment.author.clone();
    let avatar = comment.author_avatar_url.clone();
    let likes_txt = format_compact_count(comment.likes, "");
    let is_pinned = comment.is_pinned;
    let is_hearted = comment.is_hearted;

    view()
        .gap_2()
        .when(depth > 0, |v| {
            v.pl_4().border_l_1().border_color(glass_hairline)
        })
        .child(
            view()
                .flex_row()
                .items_start()
                .gap_2p5()
                .child(channel_avatar(
                    author.clone(),
                    avatar,
                    if depth == 0 { 32.0 } else { 24.0 },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    text(author)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(comment.published_text)
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .when(is_pinned, |v| {
                                    v.child(
                                        text("Pinned")
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().primary),
                                    )
                                })
                                .when(is_hearted, |v| {
                                    v.child(icon(IconKind::HeartFilled, 12.0, color_liked))
                                }),
                        )
                        .child(
                            text(comment.text)
                                .max_w(px(PROSE_MAX_WIDTH))
                                .text_xs()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .pt_0p5()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(icon(IconKind::ThumbsUp, 12.0, move || {
                                            theme().muted_foreground
                                        }))
                                        .child(
                                            text(likes_txt)
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .when(has_replies && depth == 0, |v| {
                                    let cid_chk = cid.clone();
                                    let cid_btn = cid_toggle.clone();
                                    v.child(
                                        button()
                                            .accessibility_label("Toggle comment replies")
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    28.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .px_2p5()
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_pill)
                                            .hover(|s| s.bg(pill_glass_surface))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || {
                                                store::toggle_comment_replies(cid_btn.clone())
                                            })
                                            .child(
                                                text(move || {
                                                    if store::is_comment_expanded(&cid_chk) {
                                                        SharedString::from("Hide replies")
                                                    } else {
                                                        SharedString::from(format!(
                                                            "{reply_count} replies"
                                                        ))
                                                    }
                                                })
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().primary),
                                            ),
                                    )
                                }),
                        ),
                ),
        )
        .when(depth == 0 && !replies.is_empty(), |v| {
            let cid_exp = cid.clone();
            v.child(when(
                move || store::is_comment_expanded(&cid_exp),
                move || {
                    view().gap_2p5().children(
                        replies
                            .clone()
                            .into_iter()
                            .map(|reply| comment_card(reply, 1)),
                    )
                },
            ))
        })
        .into_element()
}

fn watch_sidebar_panel(detail: VideoDetail) -> impl IntoElement {
    let is_up_next = move || store::video_snapshot().watch_sidebar_tab == WatchSidebarTab::UpNext;
    let is_chapters =
        move || store::video_snapshot().watch_sidebar_tab == WatchSidebarTab::Chapters;
    let is_comments =
        move || store::video_snapshot().watch_sidebar_tab == WatchSidebarTab::Comments;

    let related = detail.related_videos.clone();
    let chapters = detail.chapters.clone();
    let comments = detail.comments.clone();
    let comment_count = detail.comment_count_text.clone();

    view()
        .test_id("video-watch-sidebar")
        .gap_3()
        // Segmented sidebar tab bar: Up Next | Chapters | Comments
        .child(
            view()
                .flex_row()
                .gap_1()
                .p_1()
                .rounded(radius_card)
                .bg(pill_glass_surface)
                .border_1()
                .border_color(glass_hairline)
                .children(
                    [
                        (WatchSidebarTab::UpNext, "Up Next", "watch-tab-upnext"),
                        (WatchSidebarTab::Chapters, "Chapters", "watch-tab-chapters"),
                        (WatchSidebarTab::Comments, "Comments", "watch-tab-comments"),
                    ]
                    .into_iter()
                    .map(|(tab_kind, lbl, tid)| {
                        let selected =
                            move || store::video_snapshot().watch_sidebar_tab == tab_kind;
                        button()
                            .test_id(tid)
                            .accessibility_label(lbl)
                            .selected(selected)
                            .flex_1()
                            .min_h(move || {
                                px(if is_desktop_layout() {
                                    34.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .items_center()
                            .justify_center()
                            .rounded(radius_inset)
                            .style_when(selected, |s| s.bg(sidebar_active_surface))
                            .hover(|s| s.bg(pill_glass_hover))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || store::video_set_sidebar_tab(tab_kind))
                            .child(
                                text(lbl)
                                    .number_of_lines(1)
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
                    }),
                ),
        )
        // Tab 1: Up Next related videos
        .child(when(is_up_next, move || {
            view()
                .gap_1p5()
                .children(related.clone().into_iter().map(video_compact_row))
        }))
        // Tab 2: Clickable Chapters list
        .child(when(is_chapters, move || {
            let list = chapters.clone();
            if list.is_empty() {
                return view()
                    .p_4()
                    .rounded(radius_card)
                    .bg(video_surface_card)
                    .border_1()
                    .border_color(glass_hairline)
                    .child(
                        text("No chapters in this video.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    );
            }
            view()
                .p_2()
                .gap_1()
                .rounded(radius_card)
                .bg(video_surface_card)
                .border_1()
                .border_color(glass_hairline)
                .children(list.into_iter().enumerate().map(|(idx, ch)| {
                    let start_ms = ch.start_secs.saturating_mul(1000);
                    let ts_lbl = format_video_secs(ch.start_secs);
                    let title = ch.title.clone();
                    button()
                        .test_id(&format!("watch-chapter-{idx}"))
                        .accessibility_label(format!("Jump to {ts_lbl} {title}"))
                        .w_full()
                        .min_h(move || {
                            px(if is_desktop_layout() {
                                44.0
                            } else {
                                MOBILE_MIN_TOUCH_TARGET
                            })
                        })
                        .px_3()
                        .py_2()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .rounded(radius_inset)
                        .hover(|s| s.bg(pill_glass_hover))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(move || store::video_seek_ms(start_ms))
                        .child(
                            text(title)
                                .flex_1()
                                .number_of_lines(1)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(ts_lbl)
                                .text_xs()
                                .tabular_nums()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().primary),
                        )
                }))
        }))
        // Tab 3: Comments with Top / Newest sort & expandable replies
        .child(when(is_comments, move || {
            let mut sorted = comments.clone();
            if store::video_snapshot().comment_sort == CommentSort::Newest {
                sorted.reverse();
            }
            let count_lbl = comment_count.clone();
            let is_top = move || store::video_snapshot().comment_sort == CommentSort::Top;
            let is_newest = move || store::video_snapshot().comment_sort == CommentSort::Newest;

            view()
                .p_3p5()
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
                        .gap_2()
                        .child(
                            text(format!("Comments · {count_lbl}"))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_1()
                                .child(
                                    button()
                                        .test_id("comments-sort-top")
                                        .accessibility_label("Sort comments by Top")
                                        .selected(is_top)
                                        .min_h(move || {
                                            px(if is_desktop_layout() {
                                                30.0
                                            } else {
                                                MOBILE_MIN_TOUCH_TARGET
                                            })
                                        })
                                        .px_3()
                                        .items_center()
                                        .justify_center()
                                        .rounded(radius_pill)
                                        .style_when(is_top, |s| s.bg(sidebar_active_surface))
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(|| {
                                            store::video_set_comment_sort(CommentSort::Top)
                                        })
                                        .child(
                                            text("Top")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .test_id("comments-sort-newest")
                                        .accessibility_label("Sort comments by Newest")
                                        .selected(is_newest)
                                        .min_h(move || {
                                            px(if is_desktop_layout() {
                                                30.0
                                            } else {
                                                MOBILE_MIN_TOUCH_TARGET
                                            })
                                        })
                                        .px_3()
                                        .items_center()
                                        .justify_center()
                                        .rounded(radius_pill)
                                        .style_when(is_newest, |s| s.bg(sidebar_active_surface))
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(|| {
                                            store::video_set_comment_sort(CommentSort::Newest)
                                        })
                                        .child(
                                            text("Newest")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                ),
                        ),
                )
                .children(sorted.into_iter().map(|c| comment_card(c, 0)))
        }))
}

fn watch_metadata_column(detail: VideoDetail) -> impl IntoElement {
    let summary = detail.summary.clone();
    let ch_id = summary.channel_id.clone();
    let ch_id_sub = summary.channel_id.clone();
    let ch_name = summary.channel_name.clone();
    let ch_avatar = summary.channel_avatar_url.clone();
    let sub_count = detail.subscriber_count_text.clone();
    let sub_record = LocalSubscription {
        channel_id: summary.channel_id.clone(),
        name: summary.channel_name.clone(),
        avatar_url: summary.channel_avatar_url.clone(),
        subscriber_text: detail.subscriber_count_text.clone(),
        subscribed_at_unix_secs: resonance_core::unix_secs(),
    };
    let is_sub = move || store::is_channel_subscribed(&ch_id_sub);
    let is_sub_label = is_sub.clone();
    let is_sub_selected = is_sub.clone();
    let is_sub_bg = is_sub.clone();
    let is_sub_text = is_sub.clone();

    let vid_id_wl = summary.id.clone();
    let vid_id_dl_vid = summary.id.clone();
    let vid_id_dl_vid_lbl = summary.id.clone();
    let vid_id_dl_vid_icon = summary.id.clone();
    let vid_id_dl_aud = summary.id.clone();
    let vid_id_dl_aud_lbl = summary.id.clone();
    let vid_id_dl_aud_icon = summary.id.clone();
    let summary_wl = summary.clone();
    let summary_dl_vid = summary.clone();
    let summary_dl_aud = summary.clone();

    let base_likes = detail.likes;
    let base_dislikes = detail.dislikes;
    let views_published = format!("{} · {}", summary.views_label(), summary.published_text);
    let description = detail.description.clone();
    let parsed_timestamps = extract_description_timestamps(&description, summary.duration_secs);
    let timestamp_chips = if !parsed_timestamps.is_empty() {
        parsed_timestamps
    } else {
        detail.chapters.clone()
    };

    view()
        .gap_3p5()
        // Cinema title
        .child(
            text(summary.title)
                .text_xl()
                .font_weight(FontWeight::BOLD)
                .text_color(move || theme().foreground),
        )
        // Channel strip + Subscribe button + Action pills
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                // Channel avatar + name + Subscribe pill
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(
                            button()
                                .test_id("watch-open-channel")
                                .accessibility_label(format!("Open channel {}", ch_name))
                                .flex_row()
                                .items_center()
                                .gap_2p5()
                                .rounded(radius_card)
                                .hover(|s| s.opacity(0.9))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || store::open_channel(ch_id.clone()))
                                .child(channel_avatar(ch_name.clone(), ch_avatar, 42.0))
                                .child(
                                    view()
                                        .gap_0p5()
                                        .child(
                                            text(ch_name)
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(sub_count)
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                ),
                        )
                        .child(
                            button()
                                .test_id("watch-subscribe-btn")
                                .accessibility_label(move || {
                                    Some(SharedString::from(if is_sub_label() {
                                        "Unsubscribe"
                                    } else {
                                        "Subscribe"
                                    }))
                                })
                                .selected(is_sub_selected)
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        38.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_4()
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
                                    .text_xs()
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
                // Action pill row: Split Like/Dislike (RYD ratio), Watch Later, Audio-Only, Download Video/Audio
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        // Segmented Like + Dislike pill with subtle RYD ratio bar underneath
                        .child(
                            view()
                                .test_id("watch-like-dislike-pill")
                                .gap_1()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .rounded(radius_pill)
                                        .bg(pill_glass_surface)
                                        .border_1()
                                        .border_color(glass_hairline)
                                        .overflow_hidden()
                                        .child(
                                            button()
                                                .test_id("watch-like-btn")
                                                .accessibility_label("Like video")
                                                .selected(|| {
                                                    store::video_snapshot().active_video_liked
                                                })
                                                .min_h(move || {
                                                    px(if is_desktop_layout() {
                                                        36.0
                                                    } else {
                                                        MOBILE_MIN_TOUCH_TARGET
                                                    })
                                                })
                                                .px_3p5()
                                                .flex_row()
                                                .items_center()
                                                .gap_1p5()
                                                .style_when(
                                                    || store::video_snapshot().active_video_liked,
                                                    |s| s.bg(sidebar_active_surface),
                                                )
                                                .transition()
                                                .duration(ui_press_ms)
                                                .ease_out()
                                                .hover(|s| s.bg(pill_glass_hover))
                                                .active(|s| s.scale(ui_press_scale))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .on_press(store::video_toggle_like)
                                                .child(icon(IconKind::ThumbsUp, 15.0, move || {
                                                    if store::video_snapshot().active_video_liked {
                                                        theme().primary
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }))
                                                .child(
                                                    text(move || {
                                                        let count = base_likes
                                                            + u64::from(
                                                                store::video_snapshot()
                                                                    .active_video_liked,
                                                            );
                                                        SharedString::from(format_compact_count(
                                                            count, "",
                                                        ))
                                                    })
                                                    .text_xs()
                                                    .tabular_nums()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                                ),
                                        )
                                        .child(view().w(px(1.0)).h(px(18.0)).bg(glass_hairline))
                                        .child(
                                            button()
                                                .test_id("watch-dislike-btn")
                                                .accessibility_label("Dislike video")
                                                .selected(|| {
                                                    store::video_snapshot().active_video_disliked
                                                })
                                                .min_h(move || {
                                                    px(if is_desktop_layout() {
                                                        36.0
                                                    } else {
                                                        MOBILE_MIN_TOUCH_TARGET
                                                    })
                                                })
                                                .px_3p5()
                                                .flex_row()
                                                .items_center()
                                                .gap_1p5()
                                                .style_when(
                                                    || {
                                                        store::video_snapshot()
                                                            .active_video_disliked
                                                    },
                                                    |s| s.bg(sidebar_active_surface),
                                                )
                                                .transition()
                                                .duration(ui_press_ms)
                                                .ease_out()
                                                .hover(|s| s.bg(pill_glass_hover))
                                                .active(|s| s.scale(ui_press_scale))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .on_press(store::video_toggle_dislike)
                                                .child(icon(
                                                    IconKind::ThumbsDown,
                                                    15.0,
                                                    move || {
                                                        if store::video_snapshot()
                                                            .active_video_disliked
                                                        {
                                                            theme().primary
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    },
                                                ))
                                                .child(
                                                    text(move || {
                                                        if !store::ryd_enabled() {
                                                            return SharedString::from("Dislike");
                                                        }
                                                        let count = base_dislikes.unwrap_or(0)
                                                            + u64::from(
                                                                store::video_snapshot()
                                                                    .active_video_disliked,
                                                            );
                                                        SharedString::from(format_compact_count(
                                                            count, "",
                                                        ))
                                                    })
                                                    .text_xs()
                                                    .tabular_nums()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                                ),
                                        ),
                                )
                                .child(when(
                                    move || store::ryd_enabled() && base_dislikes.is_some(),
                                    move || {
                                        view()
                                            .test_id("watch-ryd-ratio-bar")
                                            .w_full()
                                            .h(px(2.0))
                                            .px_2()
                                            .child(
                                                view()
                                                    .w_full()
                                                    .h_full()
                                                    .rounded_full()
                                                    .overflow_hidden()
                                                    .bg(move || theme().muted)
                                                    .child(
                                                        view()
                                                            .h_full()
                                                            .rounded_full()
                                                            .w(move || {
                                                                let snap = store::video_snapshot();
                                                                let likes = base_likes
                                                                    + u64::from(
                                                                        snap.active_video_liked,
                                                                    );
                                                                let dislikes = base_dislikes
                                                                    .unwrap_or(0)
                                                                    + u64::from(
                                                                        snap.active_video_disliked,
                                                                    );
                                                                let total =
                                                                    (likes + dislikes).max(1);
                                                                percentage(
                                                                    (likes as f32 / total as f32)
                                                                        .clamp(0.05, 1.0),
                                                                )
                                                            })
                                                            .bg(move || theme().primary),
                                                    ),
                                            )
                                    },
                                )),
                        )
                        .child(watch_action_pill(
                            "watch-later-btn",
                            move || {
                                if store::is_in_watch_later(&vid_id_wl) {
                                    SharedString::from("Saved")
                                } else {
                                    SharedString::from("Watch Later")
                                }
                            },
                            IconKind::Bookmark,
                            {
                                let vid_chk = summary.id.clone();
                                move || store::is_in_watch_later(&vid_chk)
                            },
                            move || store::toggle_watch_later(summary_wl.clone()),
                        ))
                        .child(watch_action_pill(
                            "watch-audio-only-btn",
                            move || {
                                if store::video_player_snapshot().audio_only {
                                    SharedString::from("Audio Active")
                                } else {
                                    SharedString::from("Audio Only")
                                }
                            },
                            IconKind::Headphones,
                            || store::video_player_snapshot().audio_only,
                            store::video_toggle_audio_only,
                        ))
                        .child(
                            button()
                                .test_id("watch-download-video-btn")
                                .accessibility_label("Download video for offline playback")
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        36.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_3p5()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if store::is_video_downloaded(
                                        &vid_id_dl_vid,
                                        VideoDownloadKind::VideoMuxed,
                                    ) {
                                        sidebar_active_surface()
                                    } else {
                                        pill_glass_surface()
                                    }
                                })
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
                                    store::enqueue_video_download(
                                        summary_dl_vid.clone(),
                                        VideoDownloadKind::VideoMuxed,
                                    );
                                })
                                .child(reactive_icon(
                                    move || {
                                        if store::is_video_downloaded(
                                            &vid_id_dl_vid_icon,
                                            VideoDownloadKind::VideoMuxed,
                                        ) {
                                            IconKind::Check
                                        } else {
                                            IconKind::Download
                                        }
                                    },
                                    15.0,
                                    move || theme().foreground,
                                ))
                                .child(
                                    text(move || {
                                        if store::is_video_downloaded(
                                            &vid_id_dl_vid_lbl,
                                            VideoDownloadKind::VideoMuxed,
                                        ) {
                                            SharedString::from("Video Saved")
                                        } else {
                                            SharedString::from("Download Video")
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            button()
                                .test_id("watch-download-audio-btn")
                                .accessibility_label("Download audio for offline playback")
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        36.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_3p5()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if store::is_video_downloaded(
                                        &vid_id_dl_aud,
                                        VideoDownloadKind::AudioOnly,
                                    ) {
                                        sidebar_active_surface()
                                    } else {
                                        pill_glass_surface()
                                    }
                                })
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
                                    store::enqueue_video_download(
                                        summary_dl_aud.clone(),
                                        VideoDownloadKind::AudioOnly,
                                    );
                                })
                                .child(reactive_icon(
                                    move || {
                                        if store::is_video_downloaded(
                                            &vid_id_dl_aud_icon,
                                            VideoDownloadKind::AudioOnly,
                                        ) {
                                            IconKind::Check
                                        } else {
                                            IconKind::FolderDown
                                        }
                                    },
                                    15.0,
                                    move || theme().foreground,
                                ))
                                .child(
                                    text(move || {
                                        if store::is_video_downloaded(
                                            &vid_id_dl_aud_lbl,
                                            VideoDownloadKind::AudioOnly,
                                        ) {
                                            SharedString::from("Audio Saved")
                                        } else {
                                            SharedString::from("Download Audio")
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        ),
                ),
        )
        // Expandable Description + Clickable Chapter Timestamps
        .child(
            view()
                .test_id("watch-description-card")
                .p_4()
                .gap_2p5()
                .rounded(radius_card)
                .bg(video_surface_card)
                .border_1()
                .border_color(glass_hairline)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text(views_published)
                                .text_xs()
                                .tabular_nums()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            button()
                                .test_id("watch-description-toggle")
                                .accessibility_label("Toggle video description")
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        30.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_3()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .hover(|s| s.bg(pill_glass_hover))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::video_toggle_description)
                                .child(
                                    text(move || {
                                        if store::video_snapshot().description_expanded {
                                            SharedString::from("Show less")
                                        } else {
                                            SharedString::from("Show more")
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary),
                                ),
                        ),
                )
                .child(dynamic(move || {
                    let expanded = store::video_snapshot().description_expanded;
                    text(description.clone())
                        .max_w(px(PROSE_MAX_WIDTH))
                        .when(!expanded, |t| t.number_of_lines(3))
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                        .into_element()
                }))
                .when(!timestamp_chips.is_empty(), |v| {
                    v.child(eyebrow_label("Timestamps")).child(
                        view().flex_row().flex_wrap().gap_1p5().children(
                            timestamp_chips.into_iter().map(|ch| {
                                let start_ms = ch.start_secs.saturating_mul(1000);
                                let lbl =
                                    format!("{} · {}", format_video_secs(ch.start_secs), ch.title);
                                button()
                                    .accessibility_label(lbl.clone())
                                    .min_h(move || {
                                        px(if is_desktop_layout() {
                                            30.0
                                        } else {
                                            MOBILE_MIN_TOUCH_TARGET
                                        })
                                    })
                                    .px_3()
                                    .items_center()
                                    .justify_center()
                                    .rounded(radius_pill)
                                    .bg(pill_glass_surface)
                                    .border_1()
                                    .border_color(glass_hairline)
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || store::video_seek_ms(start_ms))
                                    .child(
                                        text(lbl)
                                            .text_xs()
                                            .tabular_nums()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                            }),
                        ),
                    )
                }),
        )
}

/// Complete Cinema-first YouTube Watch screen.
pub fn video_watch_screen() -> impl IntoElement {
    scroll()
        .test_id("screen-video-watch")
        .flex_1()
        .min_h(px(0.0))
        .child(dynamic(|| {
            let snap = store::video_snapshot();
            if let Some(err) = snap.watch_error.clone() {
                let retry_id = snap.active_video.as_ref().map(|d| d.summary.id.clone());
                return view()
                    .p_6()
                    .pb_safe_area()
                    .gap_3()
                    .items_center()
                    .child(
                        text("Couldn't load this video")
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(err)
                            .text_sm()
                            .max_w(px(440.0))
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .child(glass_pill_button("Retry", None, move || {
                                if let Some(id) = retry_id.clone() {
                                    store::open_video(id);
                                }
                            }))
                            .child(glass_pill_button("Back to Home", None, || {
                                store::set_video_tab(store::VideoTab::VideoHome)
                            })),
                    )
                    .into_element();
            }
            if snap.loading_watch {
                return view()
                    .p_6()
                    .pb_safe_area()
                    .gap_3()
                    .items_center()
                    .child(
                        text("Loading video…")
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    )
                    .into_element();
            }
            let Some(detail) = snap.active_video else {
                return view()
                    .p_6()
                    .pb_safe_area()
                    .gap_3()
                    .items_center()
                    .child(
                        text("Select a video to start watching.")
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(glass_pill_button("Back to Home", None, || {
                        store::set_video_tab(store::VideoTab::VideoHome)
                    }))
                    .into_element();
            };

            let desktop = is_desktop_layout();
            let detail_stage = detail.clone();
            let detail_meta = detail.clone();
            let detail_side = detail;

            if desktop {
                view()
                    .w_full()
                    .px_6()
                    .py_5()
                    .pb_safe_area()
                    .flex_row()
                    .items_start()
                    .gap_6()
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_4()
                            .child(video_player_stage(detail_stage))
                            .child(watch_metadata_column(detail_meta)),
                    )
                    .child(
                        view()
                            .flex_shrink_0()
                            .w(px(372.0))
                            .child(watch_sidebar_panel(detail_side)),
                    )
                    .into_element()
            } else {
                view()
                    .w_full()
                    .pb_6()
                    .pb_safe_area()
                    .gap_4()
                    .child(video_player_stage(detail_stage))
                    .child(
                        view()
                            .px_4()
                            .gap_4()
                            .child(watch_metadata_column(detail_meta))
                            .child(watch_sidebar_panel(detail_side)),
                    )
                    .into_element()
            }
        }))
}
