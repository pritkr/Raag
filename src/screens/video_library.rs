//! Pure Rust NSH Video Library screen:
//! - Segmented subtabs: `History | Watch Later | Downloads | Playlists`
//! - Watch History with inline progress bars & Clear History confirmation (`confirm_destructive`)
//! - Watch Later queue with one-tap play & remove
//! - Offline Video & Audio Downloads with status pill, Pause/Resume, Play Offline, and Delete
//! - Local Video Playlists & Subscribed Channel collections.

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use resonance_contract::{DownloadStatus, VideoDownloadKind, format_video_secs};

use crate::store::{self, VideoLibrarySubTab};
use crate::ui::controls::{
    channel_avatar, confirm_destructive, glass_pill_button, ui_press_ms, ui_press_scale,
    video_compact_row,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::text_format::format_mb;
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, color_status_ok, eyebrow_label, glass_hairline, is_desktop_layout,
    pill_glass_hover, pill_glass_surface, radius_card, radius_inset, radius_pill,
    section_title_label, sidebar_active_surface, video_surface_card,
};

pub fn video_library_screen() -> impl IntoElement {
    let desktop = is_desktop_layout;

    scroll()
        .test_id("screen-video-library")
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
                        .justify_between()
                        .gap_3()
                        .child(section_title_label("Video Library"))
                        .child(when(
                            || {
                                store::video_library_subtab() == VideoLibrarySubTab::History
                                    && !store::video_watch_history().is_empty()
                            },
                            || {
                                glass_pill_button("Clear History", Some(IconKind::Trash), || {
                                    confirm_destructive(
                                        "Clear watch history?",
                                        "All saved watch positions and history entries on this device will be permanently removed.",
                                        "Clear History",
                                        store::clear_video_history,
                                    );
                                })
                            },
                        )),
                )
                // Subtab switcher: History | Watch Later | Downloads
                .child(
                    view()
                        .test_id("video-library-subtabs")
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .children(VideoLibrarySubTab::all().iter().map(|&sub| {
                            let is_sel = move || store::video_library_subtab() == sub;
                            button()
                                .test_id(&format!(
                                    "video-lib-tab-{}",
                                    sub.label().to_ascii_lowercase().replace(' ', "-")
                                ))
                                .accessibility_label(sub.label())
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
                                .on_press(move || store::set_video_library_subtab(sub))
                                .child(
                                    text(sub.label())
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
                // Active subtab body
                .child(dynamic(|| match store::video_library_subtab() {
                    VideoLibrarySubTab::History => {
                        let history = store::video_watch_history();
                        if history.is_empty() {
                            return view()
                                .p_6()
                                .gap_2()
                                .items_center()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(icon(IconKind::Clock, 26.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    text("Your watch history is empty")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Videos you watch automatically resume where you left off.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element();
                        }
                        view()
                            .gap_2()
                            .children(history.into_iter().map(|entry| {
                                let resume_lbl = format!(
                                    "Resume at {} / {}",
                                    format_video_secs(entry.position_secs),
                                    format_video_secs(entry.duration_secs)
                                );
                                view()
                                    .p_2()
                                    .gap_1()
                                    .rounded(radius_card)
                                    .bg(video_surface_card)
                                    .border_1()
                                    .border_color(glass_hairline)
                                    .child(video_compact_row(entry.video))
                                    .child(
                                        text(resume_lbl)
                                            .px_2()
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().primary),
                                    )
                            }))
                            .into_element()
                    }
                    VideoLibrarySubTab::WatchLater => {
                        let list = store::video_watch_later();
                        if list.is_empty() {
                            return view()
                                .p_6()
                                .gap_2()
                                .items_center()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(icon(IconKind::Bookmark, 26.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    text("No videos saved to Watch Later")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .into_element();
                        }
                        view()
                            .gap_2()
                            .children(list.into_iter().map(|vid| {
                                let vid_rm = vid.clone();
                                view()
                                    .p_2()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .rounded(radius_card)
                                    .bg(video_surface_card)
                                    .border_1()
                                    .border_color(glass_hairline)
                                    .child(view().flex_1().min_w(px(0.0)).child(video_compact_row(vid)))
                                    .child(glass_pill_button(
                                        "Remove",
                                        Some(IconKind::Close),
                                        move || store::toggle_watch_later(vid_rm.clone()),
                                    ))
                            }))
                            .into_element()
                    }
                    VideoLibrarySubTab::Downloads => {
                        let downloads = store::video_downloads();
                        if downloads.is_empty() {
                            return view()
                                .p_6()
                                .gap_2()
                                .items_center()
                                .rounded(radius_card)
                                .bg(video_surface_card)
                                .border_1()
                                .border_color(glass_hairline)
                                .child(icon(IconKind::FolderDown, 26.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    text("No offline video or audio downloads yet")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Tap Download Video or Download Audio on any Watch page to save it locally.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element();
                        }
                        view()
                            .gap_2p5()
                            .children(downloads.into_iter().map(|rec| {
                                let vid_open = rec.video_id.clone();
                                let vid_pause = rec.video_id.clone();
                                let vid_del = rec.video_id.clone();
                                let title_del = rec.title.clone();
                                let kind_lbl = match rec.kind {
                                    VideoDownloadKind::AudioOnly => "Audio",
                                    VideoDownloadKind::VideoMuxed => "Video",
                                };
                                let status_lbl = match rec.status {
                                    DownloadStatus::Queued => "Queued",
                                    DownloadStatus::Downloading => "Downloading",
                                    DownloadStatus::Paused => "Paused",
                                    DownloadStatus::Tagging => "Tagging…",
                                    DownloadStatus::Completed => "Completed",
                                    DownloadStatus::Failed => "Failed",
                                    DownloadStatus::Cancelled => "Canceled",
                                };
                                let can_pause_toggle = matches!(
                                    rec.status,
                                    DownloadStatus::Downloading
                                        | DownloadStatus::Queued
                                        | DownloadStatus::Paused
                                );
                                let is_paused = rec.status == DownloadStatus::Paused;
                                let status = rec.status;
                                let show_progress = matches!(
                                    status,
                                    DownloadStatus::Downloading
                                        | DownloadStatus::Queued
                                        | DownloadStatus::Paused
                                        | DownloadStatus::Tagging
                                );
                                let progress_ratio = if rec.total_bytes > 0 {
                                    (rec.bytes_downloaded as f32 / rec.total_bytes as f32)
                                        .clamp(0.0, 1.0)
                                } else if status == DownloadStatus::Completed {
                                    1.0
                                } else {
                                    0.0
                                };
                                let size_lbl = if show_progress && rec.total_bytes > 0 {
                                    format!(
                                        "{} / {} ({}%)",
                                        format_mb(rec.bytes_downloaded),
                                        format_mb(rec.total_bytes),
                                        (progress_ratio * 100.0).round() as u32
                                    )
                                } else if rec.total_bytes > 0 {
                                    format_mb(rec.total_bytes)
                                } else {
                                    format_mb(rec.bytes_downloaded)
                                };
                                let meta = format!(
                                    "· {} · {} · {} · {}",
                                    rec.channel_name, kind_lbl, rec.quality_label, size_lbl
                                );
                                view()
                                    .test_id(&format!("video-download-{}", rec.video_id))
                                    .p_3p5()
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
                                        view()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .gap_1p5()
                                            .child(
                                                text(rec.title)
                                                    .number_of_lines(1)
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        text(status_lbl)
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || match status {
                                                                DownloadStatus::Completed => {
                                                                    color_status_ok()
                                                                }
                                                                DownloadStatus::Downloading
                                                                | DownloadStatus::Queued
                                                                | DownloadStatus::Tagging => {
                                                                    theme().primary
                                                                }
                                                                DownloadStatus::Failed => {
                                                                    theme().destructive
                                                                }
                                                                DownloadStatus::Paused
                                                                | DownloadStatus::Cancelled => {
                                                                    theme().muted_foreground
                                                                }
                                                            }),
                                                    )
                                                    .child(
                                                        text(meta)
                                                            .number_of_lines(1)
                                                            .text_xs()
                                                            .tabular_nums()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            )
                                            .when(show_progress, move |col| {
                                                col.child(
                                                    view()
                                                        .w_full()
                                                        .h(px(3.0))
                                                        .rounded_full()
                                                        .overflow_hidden()
                                                        .bg(move || theme().muted)
                                                        .child(
                                                            view()
                                                                .h_full()
                                                                .rounded_full()
                                                                .w(percentage(
                                                                    progress_ratio.max(0.04),
                                                                ))
                                                                .bg(move || theme().primary),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
                                            .when(can_pause_toggle, move |row| {
                                                row.child(glass_pill_button(
                                                    if is_paused { "Resume" } else { "Pause" },
                                                    Some(if is_paused {
                                                        IconKind::Play
                                                    } else {
                                                        IconKind::Pause
                                                    }),
                                                    move || {
                                                        store::toggle_video_download_pause(
                                                            &vid_pause,
                                                        )
                                                    },
                                                ))
                                            })
                                            .child(glass_pill_button(
                                                "Play Offline",
                                                Some(IconKind::Play),
                                                move || store::open_video(vid_open.clone()),
                                            ))
                                            .child(glass_pill_button(
                                                "Delete",
                                                Some(IconKind::Trash),
                                                move || {
                                                    let id = vid_del.clone();
                                                    confirm_destructive(
                                                        "Delete offline download?",
                                                        format!(
                                                            "Remove \"{}\" from local offline storage?",
                                                            title_del
                                                        ),
                                                        "Delete",
                                                        move || store::delete_video_download(id),
                                                    );
                                                },
                                            )),
                                    )
                            }))
                            .into_element()
                    }
                    VideoLibrarySubTab::Playlists => {
                        let watch_later = store::video_watch_later();
                        let downloads = store::video_downloads();
                        let subs = store::video_subscriptions();
                        let first_wl_id = watch_later.first().map(|v| v.id.clone());
                        let wl_count = watch_later.len();
                        let dl_count = downloads.len();

                        view()
                            .test_id("video-library-playlists")
                            .gap_4()
                            .child(eyebrow_label("Local Video Playlists"))
                            .child(
                                view()
                                    .gap_2p5()
                                    .child(
                                        view()
                                            .p_3p5()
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
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(
                                                        view()
                                                            .w(px(44.0))
                                                            .h(px(44.0))
                                                            .rounded(radius_inset)
                                                            .bg(pill_glass_surface)
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon(
                                                                IconKind::Bookmark,
                                                                18.0,
                                                                move || theme().primary,
                                                            )),
                                                    )
                                                    .child(
                                                        view()
                                                            .gap_0p5()
                                                            .child(
                                                                text("Watch Later")
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text(format!(
                                                                    "{wl_count} saved videos"
                                                                ))
                                                                .text_xs()
                                                                .tabular_nums()
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .when_some(first_wl_id, |r, vid_id| {
                                                        r.child(glass_pill_button(
                                                            "Play First",
                                                            Some(IconKind::Play),
                                                            move || {
                                                                store::open_video(vid_id.clone())
                                                            },
                                                        ))
                                                    })
                                                    .child(glass_pill_button(
                                                        "Open Queue",
                                                        None,
                                                        || {
                                                            store::set_video_library_subtab(
                                                                VideoLibrarySubTab::WatchLater,
                                                            )
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .p_3p5()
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
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(
                                                        view()
                                                            .w(px(44.0))
                                                            .h(px(44.0))
                                                            .rounded(radius_inset)
                                                            .bg(pill_glass_surface)
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon(
                                                                IconKind::FolderDown,
                                                                18.0,
                                                                move || theme().primary,
                                                            )),
                                                    )
                                                    .child(
                                                        view()
                                                            .gap_0p5()
                                                            .child(
                                                                text("Offline Downloads")
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text(format!(
                                                                    "{dl_count} local video & audio files"
                                                                ))
                                                                .text_xs()
                                                                .tabular_nums()
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                            ),
                                                    ),
                                            )
                                            .child(glass_pill_button("Manage", None, || {
                                                store::set_video_library_subtab(
                                                    VideoLibrarySubTab::Downloads,
                                                )
                                            })),
                                    ),
                            )
                            .when(!subs.is_empty(), |v| {
                                v.child(eyebrow_label("Subscribed Channel Collections")).child(
                                    view().gap_2().children(subs.into_iter().map(|sub| {
                                        let ch_open = sub.channel_id.clone();
                                        let ch_name = sub.name.clone();
                                        let ch_sub = sub.subscriber_text.clone();
                                        view()
                                            .p_3()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .rounded(radius_card)
                                            .bg(video_surface_card)
                                            .border_1()
                                            .border_color(glass_hairline)
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_3()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .child(channel_avatar(
                                                        ch_name.clone(),
                                                        sub.avatar_url,
                                                        38.0,
                                                    ))
                                                    .child(
                                                        view()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .gap_0p5()
                                                            .child(
                                                                text(ch_name)
                                                                    .number_of_lines(1)
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text(ch_sub)
                                                                    .number_of_lines(1)
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(glass_pill_button(
                                                "Open Channel",
                                                Some(IconKind::ChevronRight),
                                                move || store::open_channel(ch_open.clone()),
                                            ))
                                    })),
                                )
                            })
                            .into_element()
                    }
                })),
        )
}
