//! Priority Visual Surface #1: Expanded Now Playing Screen matching `ytm-rs` (`07_now_playing_01_expanded.png` & `_04_lyrics.png`):
//! - Full-screen artwork-driven animated ambient backdrop (`ambient_shader_backdrop`)
//! - Desktop (>= 820px): Ultra-clean top bar (`v` collapse top-left, subtle actions top-right),
//!   spacious 2-column split (340px focal artwork + track title/artist + compact actions on left,
//!   large expressive synced karaoke lyrics directly over the ambient canvas on right)
//! - Mobile (< 820px): Single-column focal stack with >= 48dp interactive touch targets
//! - 100% semantic design tokens from `theme.json` and `crate::ui::tokens`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use nsh_base::{button, tab, tabs, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use resonance_contract::{DownloadStatus, LyricSyncKind, RepeatMode, format_duration_ms};

use crate::screens::lyrics::{LyricsScrollMode, update_lyrics_scroll_mode};
use crate::store::{self, AppTab, NowPlayingTab};
use crate::ui::controls::{
    active_state_dot, artwork_box, confirm_destructive, finish_vertical_dismiss_pan,
    last_interaction_was_keyboard, mark_pointer_interaction, open_sleep_timer_sheet,
    open_speed_sheet, secondary_button, seek_slider, setting_switch, sleep_timer_badge_label,
    speed_badge_label, status_card, svg_icon_button, ui_palette_fade_ms, ui_press_ms,
    ui_press_scale, volume_slider,
};
use crate::ui::icons::{IconKind, icon, reactive_icon, volume_icon_kind};
use crate::ui::text_format::quote_term;
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, ambient_accent_color, artwork_outline, color_control,
    color_control_fg, color_liked, color_lyric_active, color_lyric_inactive, color_on_cover,
    color_player_accent, color_sponsor_badge, color_status_ok, cover_gradient_pair,
    frosted_card_surface, glass_hairline, glass_specular_hairline, is_desktop_layout,
    is_narrow_viewport, motion, pill_glass_hover, pill_glass_surface, radius_card, radius_panel,
    radius_pill, radius_tab_inner, sidebar_active_surface,
};

fn np_transition_ms() -> f32 {
    ui_press_ms()
}

fn np_press_scale() -> f32 {
    ui_press_scale()
}

pub fn now_playing_screen() -> impl IntoElement {
    let has_track = move || store::player_snapshot().current_track.is_some();

    view()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .child(
            view().relative().flex_1().min_h(px(0.0)).child(
                when(has_track, || {
                    when(is_desktop_layout, desktop_now_playing).otherwise(mobile_now_playing)
                })
                .otherwise(|| {
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_5()
                        .child(status_card(
                            "Nothing is playing",
                            "Pick a song from Home or Search to begin playback.",
                            Some("Browse Home"),
                            Some(Box::new(|| store::set_tab(AppTab::Home))),
                        ))
                }),
            ),
        )
}

fn top_header_bar(desktop: bool) -> impl IntoElement {
    let btn_box = if desktop {
        36.0
    } else {
        MOBILE_MIN_TOUCH_TARGET
    };

    if desktop {
        return view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(svg_icon_button(
                IconKind::ChevronDown,
                20.0,
                btn_box,
                "Collapse Now Playing",
                true,
                move || theme().foreground,
                store::go_back,
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(svg_icon_button(
                        IconKind::MoreHorizontal,
                        17.0,
                        btn_box,
                        "Track Actions",
                        true,
                        move || theme().foreground,
                        || {
                            if let Some(track) = store::player_snapshot().current_track {
                                store::open_track_sheet(track, None);
                            }
                        },
                    )),
            );
    }

    view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(radius_card)
        .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
        .backdrop_material(BackdropMaterial::Thin)
        .glass_effect(nsh_core::GlassEffect::Regular)
        .bg(frosted_card_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_1()
        .border_color(glass_hairline)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2p5()
                .child(svg_icon_button(
                    IconKind::ChevronDown,
                    18.0,
                    btn_box,
                    "Collapse Now Playing",
                    false,
                    move || theme().foreground,
                    store::go_back,
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            text("Now Playing")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("•")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || {
                                let snap = store::player_snapshot();
                                if snap.offline_mode {
                                    SharedString::from("Offline")
                                } else if snap.current_track.as_ref().is_some_and(|t| {
                                    t.id.starts_with("local:") || t.id.starts_with("local_")
                                }) {
                                    SharedString::from("Local Audio")
                                } else if snap.active_proxy_url.is_some() {
                                    SharedString::from("High Quality")
                                } else {
                                    SharedString::from("Audio")
                                }
                            })
                            .test_id("now-playing-source-badge")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    button()
                        .selected(|| sleep_timer_badge_label().is_some())
                        .accessibility_label("Sleep Timer")
                        .w(px(btn_box))
                        .h(px(btn_box))
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_0p5()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(open_sleep_timer_sheet)
                        .child(icon(IconKind::Moon, 15.0, move || {
                            if sleep_timer_badge_label().is_some() {
                                color_player_accent()
                            } else {
                                theme().foreground
                            }
                        }))
                        .child(active_state_dot(|| sleep_timer_badge_label().is_some())),
                )
                .child(
                    button()
                        .selected(|| speed_badge_label().is_some())
                        .accessibility_label("Playback Speed")
                        .w(px(btn_box))
                        .h(px(btn_box))
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_0p5()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(open_speed_sheet)
                        .child(icon(IconKind::Gauge, 15.0, move || {
                            if speed_badge_label().is_some() {
                                color_player_accent()
                            } else {
                                theme().foreground
                            }
                        }))
                        .child(active_state_dot(|| speed_badge_label().is_some())),
                )
                .child(svg_icon_button(
                    IconKind::MoreHorizontal,
                    16.0,
                    btn_box,
                    "Track Actions",
                    true,
                    move || theme().foreground,
                    || {
                        if let Some(track) = store::player_snapshot().current_track {
                            store::open_track_sheet(track, None);
                        }
                    },
                )),
        )
}

fn focal_artwork(size_px: f32) -> impl IntoElement {
    let has_art_url = move || {
        store::player_snapshot()
            .current_track
            .and_then(|t| t.artwork_url)
            .is_some()
    };

    view()
        .relative()
        .p_1()
        .items_center()
        .justify_center()
        // Soft non-blurred ambient rim glow (avoids an expensive live 18px Gaussian pass over the shader)
        .child(
            view()
                .absolute()
                .inset_0()
                .rounded(radius_panel)
                .bg(move || ambient_accent_color(store::active_ambient_palette()))
                .transition_colors()
                .duration(ui_palette_fade_ms)
                .ease_out()
                .shadow_2xl()
                .opacity(0.24)
                .pointer_events(PointerEvents::None)
                .accessibility_elements_hidden(true),
        )
        .child(
            view()
                .test_id("now-playing-focal-artwork")
                .relative()
                .w(px(size_px))
                .h(px(size_px))
                .rounded(radius_card)
                .shadow_xl()
                .bg_linear_to_br()
                .gradient_from(move || {
                    let seed = store::player_snapshot()
                        .current_track
                        .map(|t| {
                            format!(
                                "{}-{}",
                                t.fallback_monogram(),
                                t.artwork_url.as_deref().unwrap_or("mono")
                            )
                        })
                        .unwrap_or_else(|| "mono".into());
                    cover_gradient_pair(&seed).0
                })
                .gradient_to(move || {
                    let seed = store::player_snapshot()
                        .current_track
                        .map(|t| {
                            format!(
                                "{}-{}",
                                t.fallback_monogram(),
                                t.artwork_url.as_deref().unwrap_or("mono")
                            )
                        })
                        .unwrap_or_else(|| "mono".into());
                    cover_gradient_pair(&seed).1
                })
                .border_1()
                .border_color(artwork_outline)
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(when(has_art_url, || {
                    view()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .pointer_events(PointerEvents::None)
                        .accessibility_elements_hidden(true)
                        .child(
                            text(move || {
                                SharedString::from(
                                    store::player_snapshot()
                                        .current_track
                                        .map(|t| t.fallback_monogram())
                                        .unwrap_or_else(|| "♪".into()),
                                )
                            })
                            .text_4xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(color_on_cover),
                        )
                }))
                .child(
                    when(has_art_url, move || {
                        image(move || {
                            let raw = store::player_snapshot()
                                .current_track
                                .and_then(|t| t.artwork_url);
                            let url = store::resolve_artwork_url_for_size(raw, size_px)
                                .unwrap_or_default();
                            ImageSrc::from(url)
                        })
                        .size(px(size_px))
                        .object_fit(ResizeMode::Cover)
                        .rounded(radius_card)
                        .fade_duration(motion::transition_ms(160.0, store::reduced_motion()))
                    })
                    .otherwise(|| {
                        text(move || {
                            SharedString::from(
                                store::player_snapshot()
                                    .current_track
                                    .map(|t| t.fallback_monogram())
                                    .unwrap_or_else(|| "♪".into()),
                            )
                        })
                        .test_id("now-playing-artwork-monogram")
                        .text_4xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color_on_cover)
                    }),
                ),
        )
}

fn track_info_and_actions() -> impl IntoElement {
    let is_liked = move || {
        store::player_snapshot()
            .current_track
            .is_some_and(|t| t.is_liked)
    };
    let is_disliked = store::is_current_disliked;

    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(
                    text(move || {
                        SharedString::from(
                            store::player_snapshot()
                                .current_track
                                .map(|t| t.title)
                                .unwrap_or_default(),
                        )
                    })
                    .test_id("now-playing-title")
                    .number_of_lines(2)
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_w(px(0.0))
                        .child(when(
                            || {
                                store::player_snapshot()
                                    .current_track
                                    .is_some_and(|t| t.is_explicit)
                            },
                            || {
                                view()
                                    .px_1p5()
                                    .rounded(px(4.0))
                                    .bg(move || theme().muted)
                                    .child(
                                        text("E")
                                            .test_id("now-playing-explicit")
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                            },
                        ))
                        .child(
                            text(move || {
                                SharedString::from(
                                    store::player_snapshot()
                                        .current_track
                                        .map(|t| t.artist_display())
                                        .unwrap_or_default(),
                                )
                            })
                            .flex_1()
                            .number_of_lines(1)
                            .text_sm()
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    button()
                        .test_id("now-playing-download-btn")
                        .accessibility_label(|| {
                            let Some(track) = store::player_snapshot().current_track else {
                                return Some(SharedString::from("Download Current Track"));
                            };
                            Some(SharedString::from(
                                match store::download_record(&track.id).map(|r| r.status) {
                                    None => "Download Current Track",
                                    Some(
                                        DownloadStatus::Queued
                                        | DownloadStatus::Downloading
                                        | DownloadStatus::Tagging,
                                    ) => "Pause Download",
                                    Some(DownloadStatus::Paused) => "Resume Download",
                                    Some(DownloadStatus::Completed) => "Offline (Remove Download)",
                                    Some(DownloadStatus::Failed | DownloadStatus::Cancelled) => {
                                        "Retry Download"
                                    }
                                },
                            ))
                        })
                        .min_w(px(MOBILE_MIN_TOUCH_TARGET))
                        .h(px(MOBILE_MIN_TOUCH_TARGET))
                        .px_2p5()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale).opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(|| {
                            let Some(track) = store::player_snapshot().current_track else {
                                return;
                            };
                            match store::download_record(&track.id) {
                                None => store::enqueue_download(track),
                                Some(rec) => match rec.status {
                                    DownloadStatus::Queued
                                    | DownloadStatus::Downloading
                                    | DownloadStatus::Tagging => {
                                        store::pause_download(&rec.video_id)
                                    }
                                    DownloadStatus::Paused => store::resume_download(&rec.video_id),
                                    DownloadStatus::Failed | DownloadStatus::Cancelled => {
                                        store::enqueue_download(track)
                                    }
                                    DownloadStatus::Completed => {
                                        let id = rec.video_id.clone();
                                        let title = track.title.clone();
                                        confirm_destructive(
                                            "Remove offline download?",
                                            format!(
                                                "Remove {} from offline downloads on this device?",
                                                quote_term(&title)
                                            ),
                                            "Remove Download",
                                            move || store::delete_download(&id),
                                        );
                                    }
                                },
                            }
                        })
                        .child(reactive_icon(
                            || {
                                let Some(track) = store::player_snapshot().current_track else {
                                    return IconKind::Download;
                                };
                                match store::download_record(&track.id).map(|r| r.status) {
                                    Some(DownloadStatus::Completed) => IconKind::Check,
                                    _ => IconKind::Download,
                                }
                            },
                            16.0,
                            || {
                                let Some(track) = store::player_snapshot().current_track else {
                                    return theme().foreground;
                                };
                                match store::download_record(&track.id).map(|r| r.status) {
                                    Some(DownloadStatus::Completed) => color_status_ok(),
                                    Some(DownloadStatus::Failed | DownloadStatus::Cancelled) => {
                                        theme().destructive
                                    }
                                    _ => theme().foreground,
                                }
                            },
                        ))
                        .child(
                            text(|| {
                                let Some(track) = store::player_snapshot().current_track else {
                                    return SharedString::from("");
                                };
                                match store::download_record(&track.id) {
                                    None => SharedString::from(""),
                                    Some(rec) => match rec.status {
                                        DownloadStatus::Queued => SharedString::from("Queued"),
                                        DownloadStatus::Downloading | DownloadStatus::Tagging => {
                                            let pct = rec
                                                .bytes_downloaded
                                                .saturating_mul(100)
                                                .checked_div(rec.total_bytes.max(1))
                                                .unwrap_or(0)
                                                .min(100);
                                            SharedString::from(format!("{pct}%"))
                                        }
                                        DownloadStatus::Paused => SharedString::from("Paused"),
                                        DownloadStatus::Completed => SharedString::from("Offline"),
                                        DownloadStatus::Failed | DownloadStatus::Cancelled => {
                                            SharedString::from("Retry")
                                        }
                                    },
                                }
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(|| theme().foreground),
                        ),
                )
                .child(
                    button()
                        .test_id("btn-like")
                        .accessibility_label("Toggle Like")
                        .w(px(MOBILE_MIN_TOUCH_TARGET))
                        .h(px(MOBILE_MIN_TOUCH_TARGET))
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale).opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .test_id("np-like-btn")
                        .on_press_down(mark_pointer_interaction)
                        .on_press(store::toggle_like_current)
                        .child(
                            view()
                                .items_center()
                                .justify_center()
                                .transition()
                                .duration(|| {
                                    motion::effective_duration_ms(
                                        motion::ICON_FEEDBACK_MS,
                                        store::reduced_motion(),
                                        last_interaction_was_keyboard(),
                                    )
                                })
                                .ease_out()
                                .scale(move || {
                                    if is_liked() && !store::reduced_motion() {
                                        1.08_f32
                                    } else {
                                        1.0_f32
                                    }
                                })
                                .child(reactive_icon(
                                    move || {
                                        if is_liked() {
                                            IconKind::HeartFilled
                                        } else {
                                            IconKind::Heart
                                        }
                                    },
                                    18.0,
                                    move || {
                                        if is_liked() {
                                            color_liked()
                                        } else {
                                            theme().foreground
                                        }
                                    },
                                )),
                        ),
                )
                .child(
                    button()
                        .selected(is_disliked)
                        .accessibility_label("Dislike")
                        .w(px(MOBILE_MIN_TOUCH_TARGET))
                        .h(px(MOBILE_MIN_TOUCH_TARGET))
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_0p5()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(move || {
                            if is_disliked() {
                                color_player_accent()
                            } else {
                                glass_hairline()
                            }
                        })
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale).opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(store::toggle_dislike_current)
                        .child(icon(IconKind::ThumbsDown, 17.0, move || {
                            if is_disliked() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }))
                        .child(active_state_dot(is_disliked)),
                ),
        )
}

fn step_seek_pill(
    label: &'static str,
    min_size: f32,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .min_h(px(min_size))
        .min_w(px(min_size))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(radius_pill)
        .bg(pill_glass_surface)
        .border_1()
        .border_color(glass_hairline)
        .transition()
        .duration(np_transition_ms)
        .ease_out()
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.scale(np_press_scale).opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || theme().foreground),
        )
}

fn seek_section(mobile: bool) -> impl IntoElement {
    let pill_min = if mobile {
        MOBILE_MIN_TOUCH_TARGET
    } else {
        32.0
    };

    view()
        .w_full()
        .gap_1p5()
        .child(seek_slider(
            || store::player_snapshot().position_ms as f64,
            || store::player_snapshot().duration_ms as f64,
            store::seek_ms,
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(move || {
                        SharedString::from(format_duration_ms(store::player_snapshot().position_ms))
                    })
                    .test_id("player-position")
                    .text_xs()
                    .tabular_nums()
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(step_seek_pill("\u{2212}15s", pill_min, || {
                            let pos = store::player_snapshot().position_ms;
                            store::seek_ms(pos.saturating_sub(15_000));
                        }))
                        .child(step_seek_pill("+15s", pill_min, || {
                            let pos = store::player_snapshot().position_ms;
                            store::seek_ms(pos.saturating_add(15_000));
                        })),
                )
                .child(
                    text(move || {
                        SharedString::from(format_duration_ms(store::player_snapshot().duration_ms))
                    })
                    .text_xs()
                    .tabular_nums()
                    .text_color(move || theme().muted_foreground),
                ),
        )
}

fn transport_bar() -> impl IntoElement {
    let is_playing = move || store::player_snapshot().state.is_playing();
    let is_shuffle = move || store::player_snapshot().queue.shuffle;

    view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            button()
                .selected(is_shuffle)
                .accessibility_label(move || {
                    Some(SharedString::from(if is_shuffle() {
                        "Shuffle (On)"
                    } else {
                        "Shuffle"
                    }))
                })
                .w(px(MOBILE_MIN_TOUCH_TARGET))
                .h(px(MOBILE_MIN_TOUCH_TARGET))
                .flex_col()
                .items_center()
                .justify_center()
                .gap_0p5()
                .rounded_full()
                .style_when(is_shuffle, |s| s.bg(pill_glass_surface))
                .transition()
                .duration(np_transition_ms)
                .ease_out()
                .hover(|s| s.bg(pill_glass_hover))
                .active(|s| s.scale(np_press_scale).opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .on_press(store::toggle_shuffle)
                .child(icon(IconKind::Shuffle, 18.0, move || {
                    if is_shuffle() {
                        color_player_accent()
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(active_state_dot(is_shuffle)),
        )
        .child(svg_icon_button(
            IconKind::SkipBack,
            21.0,
            MOBILE_MIN_TOUCH_TARGET,
            "Previous Track",
            false,
            move || theme().foreground,
            store::previous_track,
        ))
        .child(
            button()
                .accessibility_label(move || {
                    Some(SharedString::from(if is_playing() {
                        "Pause"
                    } else {
                        "Play"
                    }))
                })
                .w(px(56.0))
                .h(px(56.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(color_control)
                .shadow_lg()
                .transition()
                .duration(np_transition_ms)
                .ease_out()
                .hover(|s| s.opacity(0.92))
                .active(|s| s.scale(np_press_scale).opacity(0.86))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .test_id("np-play-btn")
                .on_press_down(mark_pointer_interaction)
                .on_press(store::toggle_play_pause)
                .child(
                    view()
                        .items_center()
                        .justify_center()
                        .transition()
                        .duration(|| {
                            motion::crossfade_ms(motion::ICON_FEEDBACK_MS, store::reduced_motion())
                        })
                        .ease_out()
                        .child(reactive_icon(
                            move || {
                                if is_playing() {
                                    IconKind::Pause
                                } else {
                                    IconKind::Play
                                }
                            },
                            22.0,
                            color_control_fg,
                        )),
                ),
        )
        .child(svg_icon_button(
            IconKind::SkipForward,
            21.0,
            MOBILE_MIN_TOUCH_TARGET,
            "Next Track",
            false,
            move || theme().foreground,
            store::next_track,
        ))
        .child(
            button()
                .selected(|| store::player_snapshot().queue.repeat != RepeatMode::None)
                .accessibility_label(move || {
                    Some(SharedString::from(
                        match store::player_snapshot().queue.repeat {
                            RepeatMode::None => "Repeat Mode",
                            RepeatMode::All => "Repeat Mode (All)",
                            RepeatMode::One => "Repeat Mode (One)",
                        },
                    ))
                })
                .w(px(MOBILE_MIN_TOUCH_TARGET))
                .h(px(MOBILE_MIN_TOUCH_TARGET))
                .flex_col()
                .items_center()
                .justify_center()
                .gap_0p5()
                .rounded_full()
                .style_when(
                    || store::player_snapshot().queue.repeat != RepeatMode::None,
                    |s| s.bg(pill_glass_surface),
                )
                .transition()
                .duration(np_transition_ms)
                .ease_out()
                .hover(|s| s.bg(pill_glass_hover))
                .active(|s| s.scale(np_press_scale).opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .on_press(store::cycle_repeat)
                .child(reactive_icon(
                    move || match store::player_snapshot().queue.repeat {
                        RepeatMode::One => IconKind::RepeatOne,
                        _ => IconKind::Repeat,
                    },
                    18.0,
                    move || {
                        if store::player_snapshot().queue.repeat == RepeatMode::None {
                            theme().muted_foreground
                        } else {
                            color_player_accent()
                        }
                    },
                ))
                .child(active_state_dot(|| {
                    store::player_snapshot().queue.repeat != RepeatMode::None
                })),
        )
}

fn volume_step_button(
    glyph: &'static str,
    a11y_label: &'static str,
    box_px: f32,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .w(px(box_px))
        .h(px(box_px))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(pill_glass_surface)
        .transition()
        .duration(np_transition_ms)
        .ease_out()
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.scale(np_press_scale).opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(glyph)
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(move || theme().foreground),
        )
}

fn volume_strip(desktop: bool) -> impl IntoElement {
    let btn_box = if desktop {
        32.0
    } else {
        MOBILE_MIN_TOUCH_TARGET
    };
    let is_muted = move || store::player_snapshot().volume <= 0.01;

    view()
        .w_full()
        .gap_1p5()
        .px_1()
        .py_0p5()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    button()
                        .accessibility_label(move || {
                            Some(SharedString::from(if is_muted() {
                                "Unmute"
                            } else {
                                "Mute"
                            }))
                        })
                        .w(px(btn_box))
                        .h(px(btn_box))
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(pill_glass_surface)
                        .transition()
                        .duration(np_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(np_press_scale).opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(store::toggle_mute)
                        .child(reactive_icon(
                            move || volume_icon_kind(store::player_snapshot().volume),
                            16.0,
                            move || {
                                if store::player_snapshot().volume > 1.0 {
                                    color_player_accent()
                                } else {
                                    theme().foreground
                                }
                            },
                        )),
                )
                .when(desktop, |v| {
                    v.child(volume_slider(
                        || f64::from(store::player_snapshot().volume),
                        store::set_volume,
                    ))
                })
                .child(
                    text(move || {
                        let pct = (store::player_snapshot().volume * 100.0).round() as u32;
                        SharedString::from(format!("Volume {pct}%"))
                    })
                    .test_id("volume-readout")
                    .text_xs()
                    .tabular_nums()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if store::player_snapshot().volume > 1.0 {
                            color_player_accent()
                        } else {
                            theme().foreground
                        }
                    }),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(volume_step_button(
                            "−",
                            "Decrease Volume",
                            btn_box,
                            || store::adjust_volume(-0.1),
                        ))
                        .child(volume_step_button("+", "Increase Volume", btn_box, || {
                            store::adjust_volume(0.1)
                        })),
                ),
        )
        .when(!desktop, |v| {
            v.child(view().w_full().items_center().child(volume_slider(
                || f64::from(store::player_snapshot().volume),
                store::set_volume,
            )))
        })
}

/// Frosted glass control dock grouping seek, transport, and volume controls.
fn now_playing_control_dock(desktop: bool) -> impl IntoElement {
    view()
        .test_id("now-playing-control-dock")
        .w_full()
        .p_3p5()
        .gap_3()
        .rounded(radius_panel)
        .backdrop_blur(px(motion::GLASS_BLUR_OVERLAY))
        .backdrop_material(BackdropMaterial::Regular)
        .glass_effect(nsh_core::GlassEffect::Regular)
        .bg(frosted_card_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_1()
        .border_color(glass_hairline)
        .border_t_color(glass_specular_hairline)
        .child(seek_section(!desktop))
        .child(transport_bar())
        .child(volume_strip(desktop))
}

fn sponsorblock_badge() -> impl IntoElement {
    when(
        || store::player_snapshot().sponsorblock_enabled,
        || {
            view()
                .px_3()
                .py_1()
                .rounded(radius_pill)
                .bg(pill_glass_surface)
                .border_1()
                .border_color(color_sponsor_badge)
                .child(
                    text("SponsorBlock active")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color_sponsor_badge),
                )
        },
    )
}

fn now_playing_tab_bar() -> impl IntoElement {
    let is_up_next = move || store::now_playing_tab() == NowPlayingTab::UpNext;
    let is_lyrics = move || store::now_playing_tab() == NowPlayingTab::Lyrics;
    let is_related = move || store::now_playing_tab() == NowPlayingTab::Related;

    tabs()
        .w_full()
        .flex_row()
        .gap_1()
        .p_1()
        .rounded(radius_card)
        .bg(pill_glass_surface)
        .indicator_style(|s| {
            s.top_1()
                .bottom_1()
                .rounded(radius_tab_inner)
                .bg(move || theme().primary)
        })
        .accessibility_label("Now Playing panels")
        .child(
            tab()
                .test_id("now-playing-tab-lyrics")
                .selected(is_lyrics)
                .on_press(|| store::set_now_playing_tab(NowPlayingTab::Lyrics))
                .flex_1()
                .min_h(px(36.0))
                .items_center()
                .justify_center()
                .rounded(radius_tab_inner)
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("Lyrics")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if is_lyrics() {
                                theme().primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            tab()
                .test_id("now-playing-tab-up-next")
                .selected(is_up_next)
                .on_press(|| store::set_now_playing_tab(NowPlayingTab::UpNext))
                .flex_1()
                .min_h(px(36.0))
                .items_center()
                .justify_center()
                .rounded(radius_tab_inner)
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("Up Next")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if is_up_next() {
                                theme().primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            tab()
                .test_id("now-playing-tab-related")
                .selected(is_related)
                .on_press(|| store::set_now_playing_tab(NowPlayingTab::Related))
                .flex_1()
                .min_h(px(36.0))
                .items_center()
                .justify_center()
                .rounded(radius_tab_inner)
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text("Related")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if is_related() {
                                theme().primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
}

/// Clean desktop left-column track title + artist caption directly under focal artwork
/// (matching `07_now_playing_01_expanded.png` & `11_dynamic_background_ui_video.mp4`).
fn desktop_track_info() -> impl IntoElement {
    view()
        .w(px(380.0))
        .gap_1()
        .child(
            text(move || {
                SharedString::from(
                    store::player_snapshot()
                        .current_track
                        .map(|t| t.title)
                        .unwrap_or_default(),
                )
            })
            .test_id("now-playing-title")
            .number_of_lines(2)
            .text_size(px(22.0))
            .letter_spacing(px(-0.4))
            .font_weight(FontWeight::BOLD)
            .text_color(move || theme().foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w(px(0.0))
                .child(when(
                    || {
                        store::player_snapshot()
                            .current_track
                            .is_some_and(|t| t.is_explicit)
                    },
                    || {
                        view()
                            .px_1p5()
                            .rounded(px(4.0))
                            .bg(move || theme().muted)
                            .child(
                                text("E")
                                    .test_id("now-playing-explicit")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                ))
                .child(
                    text(move || {
                        SharedString::from(
                            store::player_snapshot()
                                .current_track
                                .map(|t| t.artist_display())
                                .unwrap_or_default(),
                        )
                    })
                    .flex_1()
                    .number_of_lines(1)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().muted_foreground),
                ),
        )
}

fn lyrics_now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, PartialEq, Eq)]
struct PreparedLyricLine {
    start_ms: u64,
    end_ms: u64,
    display_text: String,
    words: Vec<String>,
    total_chars: usize,
    roman_sub: Option<String>,
    trans_sub: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct PreparedLyricsDoc {
    lines: Vec<PreparedLyricLine>,
    sync_kind: LyricSyncKind,
    provider: String,
}

/// Large expressive synced karaoke lyrics rendered directly over the single ambient canvas:
/// - Pre-memoizes romanization/translation per `(doc, settings)` — zero 5×/sec full-tree rebuilds
/// - Real `list` + `element_ref` auto-scroll keeps the active line centered at 38% height
/// - Manual scroll pauses autoscroll with 5s hysteresis + `"Resume autoscroll"` frosted pill
/// - Whole-word karaoke highlighting preserves Devanagari/Indic shaping and kerning
/// - Zero backdrop blur inside virtualized rows (`AGENTS.md` invariant)
fn now_playing_lyrics_body() -> impl IntoElement {
    let list_ref = element_ref();
    let scroll_mode = signal(LyricsScrollMode::AutoFollow);
    let last_scrolled_line = Rc::new(Cell::new(None::<usize>));
    let last_prog_scroll_ms = Rc::new(Cell::new(0u64));

    // Memoize enriched lines keyed ONLY on lyrics doc + enrichment settings (never on position_ms).
    let prepared_doc = computed(|| {
        let doc = store::current_lyrics()?;
        let settings = store::settings_snapshot();
        let show_roman = settings.lyrics_romanization;
        let show_trans = settings.lyrics_translation;
        let target_lang = settings.lyrics_target_lang;

        let lines = doc
            .lines
            .iter()
            .map(|line| {
                let trimmed = line.text.trim();
                let is_instrumental = line.is_instrumental
                    || trimmed.is_empty()
                    || trimmed == "♪"
                    || trimmed.eq_ignore_ascii_case("[instrumental]")
                    || trimmed.eq_ignore_ascii_case("(instrumental)");
                let display_text = if is_instrumental {
                    "♪".to_owned()
                } else {
                    trimmed.to_owned()
                };
                let words: Vec<String> = if is_instrumental {
                    vec!["♪".to_owned()]
                } else {
                    trimmed.split_whitespace().map(str::to_owned).collect()
                };
                let total_chars = words
                    .iter()
                    .map(|w| w.chars().count())
                    .sum::<usize>()
                    .max(1);
                let roman_sub = if show_roman && !is_instrumental {
                    resonance_core::lyrics_enrich::romanize_line(trimmed)
                } else {
                    None
                };
                let trans_sub = if show_trans && !is_instrumental {
                    resonance_core::lyrics_enrich::translate_line(trimmed, &target_lang)
                } else {
                    None
                };
                PreparedLyricLine {
                    start_ms: line.start_ms,
                    end_ms: line.end_ms,
                    display_text,
                    words,
                    total_chars,
                    roman_sub,
                    trans_sub,
                }
            })
            .collect();

        Some(Arc::new(PreparedLyricsDoc {
            lines,
            sync_kind: doc.sync_kind,
            provider: doc.provider,
        }))
    });

    let active_line_idx = computed(|| {
        let pos_ms = store::player_snapshot().position_ms;
        store::current_lyrics().and_then(|d| d.active_line_index(pos_ms))
    });

    // Smooth auto-follow effect: centers active line at 38% viewport height with user-scroll guard.
    let list_ref_eff = list_ref;
    let last_line_eff = last_scrolled_line.clone();
    let last_prog_eff = last_prog_scroll_ms.clone();
    effect(move || {
        let active_idx = active_line_idx.get();
        let now = lyrics_now_unix_ms();
        let mode =
            update_lyrics_scroll_mode(scroll_mode.get(), now, last_prog_eff.get(), false, false);
        if mode != scroll_mode.get_untracked() {
            scroll_mode.set(mode);
        }
        if mode == LyricsScrollMode::AutoFollow
            && let Some(idx) = active_idx
            && last_line_eff.get() != Some(idx)
        {
            last_line_eff.set(Some(idx));
            last_prog_eff.set(now);
            list_ref_eff.scroll_to_index(
                idx as u32,
                percentage(0.38),
                px(0.0),
                !store::reduced_motion(),
            );
        }
    });

    let has_lines = move || prepared_doc.get().is_some_and(|d| !d.lines.is_empty());

    view()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .gap_3()
        .child(when(
            move || {
                has_lines() && matches!(scroll_mode.get(), LyricsScrollMode::UserBrowsing { .. })
            },
            {
                let list_sync = list_ref;
                let last_prog_sync = last_prog_scroll_ms.clone();
                let last_line_sync = last_scrolled_line.clone();
                move || {
                    let list_sync = list_sync;
                    let last_prog_sync = last_prog_sync.clone();
                    let last_line_sync = last_line_sync.clone();
                    view().absolute().top_2().right_2().z_index(10).child(
                        button()
                            .test_id("lyrics-resume-autoscroll")
                            .accessibility_label("Resume autoscroll")
                            .px_3p5()
                            .py_1p5()
                            .rounded(radius_pill)
                            .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
                            .glass_effect(nsh_core::GlassEffect::Regular)
                            .bg(frosted_card_surface)
                            .border_1()
                            .border_color(glass_hairline)
                            .hover(|s| s.bg(pill_glass_hover))
                            .active(|s| s.scale(np_press_scale))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || {
                                scroll_mode.set(LyricsScrollMode::AutoFollow);
                                if let Some(idx) = active_line_idx.get_untracked() {
                                    last_line_sync.set(Some(idx));
                                    last_prog_sync.set(lyrics_now_unix_ms());
                                    list_sync.scroll_to_index(
                                        idx as u32,
                                        percentage(0.38),
                                        px(0.0),
                                        !store::reduced_motion(),
                                    );
                                }
                            })
                            .child(
                                text("Resume autoscroll")
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                }
            },
        ))
        .child(
            when(has_lines, {
                let last_prog_scroll_ms = last_prog_scroll_ms.clone();
                let last_scrolled_line = last_scrolled_line.clone();
                move || {
                    let list_ref_list = list_ref;
                    let last_prog_scroll = last_prog_scroll_ms.clone();
                    let last_line_click = last_scrolled_line.clone();
                    let last_prog_click = last_prog_scroll_ms.clone();
                    let list_ref_click = list_ref;

                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .gap_2()
                        .child(
                            list(
                                move || prepared_doc.get().map(|d| d.lines.len()).unwrap_or(0),
                                move |at| {
                                    let idx = at.index();
                                    let is_active = move || active_line_idx.get() == Some(idx);
                                    let list_seek = list_ref_click;
                                    let last_line_seek = last_line_click.clone();
                                    let last_prog_seek = last_prog_click.clone();

                                    // Zero backdrop_blur inside list rows.
                                    dynamic(move || {
                                        let Some(doc) = prepared_doc.get() else {
                                            return view().into_element();
                                        };
                                        let Some(line) = doc.lines.get(idx).cloned() else {
                                            return view().into_element();
                                        };
                                        let active_now = is_active();
                                        let active_ref = active_line_idx.get();
                                        let settings = store::settings_snapshot();
                                        let blur_inactive = settings.lyrics_blur_inactive;
                                        let text_scale = (settings.lyrics_text_size_pct as f32
                                            / 100.0)
                                            .clamp(0.75, 1.60);
                                        let active_font_px = (30.0 * text_scale).round();
                                        let inactive_font_px = (24.0 * text_scale).round();
                                        let sub_font_px = (14.0 * text_scale).round().max(12.0);
                                        let base_weight = match settings.lyrics_line_weight.as_str()
                                        {
                                            "Regular" => FontWeight::MEDIUM,
                                            "Bold" => FontWeight::EXTRA_BOLD,
                                            _ => FontWeight::BOLD,
                                        };
                                        let is_compact =
                                            settings.lyrics_style.eq_ignore_ascii_case("Compact");
                                        let is_centered =
                                            settings.lyrics_style.eq_ignore_ascii_case("Centered")
                                                || settings
                                                    .lyrics_style
                                                    .eq_ignore_ascii_case("Classic");

                                        let start_ms = line.start_ms;
                                        let end_ms = line.end_ms;
                                        let py_pad = if is_compact { px(4.0) } else { px(9.0) };

                                        let list_seek_btn = list_seek;
                                        let last_line_btn = last_line_seek.clone();
                                        let last_prog_btn = last_prog_seek.clone();

                                        if active_now {
                                            // Only the single active line reads fine-grained position_ms.
                                            let words = line.words.clone();
                                            let total_chars = line.total_chars;
                                            let roman_sub = line.roman_sub.clone();
                                            let trans_sub = line.trans_sub.clone();

                                            let word_stage = dynamic(move || {
                                                let pos_ms = store::player_snapshot().position_ms;
                                                let duration =
                                                    end_ms.saturating_sub(start_ms).max(1) as f32;
                                                let elapsed =
                                                    pos_ms.saturating_sub(start_ms) as f32;
                                                let progress = (elapsed / duration).clamp(0.0, 1.0);
                                                let lit_chars = ((progress * total_chars as f32)
                                                    .ceil()
                                                    as usize)
                                                    .clamp(1, total_chars);

                                                let mut word_row = view()
                                                    .w_full()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .gap_x_2()
                                                    .gap_y_1();
                                                if is_centered {
                                                    word_row = word_row.justify_center();
                                                }

                                                // Whole-word highlight preserves Devanagari/Indic matra
                                                // and conjunct shaping & uniform bold kerning.
                                                let mut seen_chars = 0usize;
                                                for word in &words {
                                                    let w_len = word.chars().count().max(1);
                                                    let word_mid = seen_chars + (w_len / 2);
                                                    seen_chars += w_len;
                                                    let word_lit = lit_chars > word_mid
                                                        || (seen_chars == w_len && lit_chars >= 1);
                                                    word_row = word_row.child(
                                                        text(word.clone())
                                                            .text_size(px(active_font_px))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(color_lyric_active)
                                                            .opacity(if word_lit {
                                                                1.0
                                                            } else {
                                                                0.42
                                                            }),
                                                    );
                                                }
                                                word_row.into_element()
                                            });

                                            let mut line_stack = view().w_full().gap_1();
                                            if is_centered {
                                                line_stack = line_stack.items_center();
                                            }
                                            line_stack = line_stack.child(word_stage);
                                            if let Some(rom) = roman_sub {
                                                line_stack = line_stack.child(
                                                    text(rom)
                                                        .text_size(px(sub_font_px))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(color_lyric_active)
                                                        .opacity(0.84),
                                                );
                                            }
                                            if let Some(tr) = trans_sub {
                                                line_stack = line_stack.child(
                                                    text(tr)
                                                        .text_size(px(sub_font_px))
                                                        .italic()
                                                        .text_color(color_lyric_active)
                                                        .opacity(0.80),
                                                );
                                            }

                                            return button()
                                                .test_id(&format!("np-lyric-active-{idx}"))
                                                .accessibility_label(line.display_text)
                                                .w_full()
                                                .px_2()
                                                .py(py_pad)
                                                .rounded(radius_card)
                                                .transition()
                                                .duration(|| {
                                                    motion::crossfade_ms(
                                                        motion::LYRIC_MS,
                                                        store::reduced_motion(),
                                                    )
                                                })
                                                .ease_out()
                                                .hover(|s| s.bg(pill_glass_surface))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .on_press(move || {
                                                    scroll_mode.set(LyricsScrollMode::AutoFollow);
                                                    if end_ms > 0 {
                                                        store::seek_ms(start_ms);
                                                    }
                                                })
                                                .child(line_stack)
                                                .into_element();
                                        }

                                        let dist = active_ref.map(|a| idx.abs_diff(a)).unwrap_or(1);
                                        let inactive_opacity = match dist {
                                            0 => 1.0,
                                            1 => 0.62,
                                            2 => 0.44,
                                            _ => 0.30,
                                        };
                                        let label_text = line.display_text;
                                        let mut btn = button()
                                            .accessibility_label(label_text.clone())
                                            .w_full()
                                            .px_2()
                                            .py(py_pad)
                                            .rounded(radius_card)
                                            .opacity(inactive_opacity)
                                            .transition()
                                            .duration(|| {
                                                motion::crossfade_ms(
                                                    motion::LYRIC_MS,
                                                    store::reduced_motion(),
                                                )
                                            })
                                            .ease_out()
                                            .hover(|s| s.opacity(0.95).bg(pill_glass_surface))
                                            .active(|s| s.opacity(0.85))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || {
                                                scroll_mode.set(LyricsScrollMode::AutoFollow);
                                                last_line_btn.set(Some(idx));
                                                last_prog_btn.set(lyrics_now_unix_ms());
                                                if end_ms > 0 {
                                                    store::seek_ms(start_ms);
                                                }
                                                list_seek_btn.scroll_to_index(
                                                    idx as u32,
                                                    percentage(0.38),
                                                    px(0.0),
                                                    !store::reduced_motion(),
                                                );
                                            });
                                        if blur_inactive {
                                            btn = btn.test_id(&format!("np-lyric-inactive-{idx}"));
                                        }
                                        let mut line_stack = view().w_full().gap_0p5();
                                        if is_centered {
                                            line_stack = line_stack.items_center();
                                        }
                                        line_stack = line_stack.child(
                                            text(label_text)
                                                .text_size(px(inactive_font_px))
                                                .font_weight(base_weight)
                                                .text_color(color_lyric_inactive),
                                        );
                                        if let Some(rom) = line.roman_sub {
                                            line_stack = line_stack.child(
                                                text(rom)
                                                    .text_size(px(sub_font_px))
                                                    .text_color(color_lyric_inactive)
                                                    .opacity(0.75),
                                            );
                                        }
                                        if let Some(tr) = line.trans_sub {
                                            line_stack = line_stack.child(
                                                text(tr)
                                                    .text_size(px(sub_font_px))
                                                    .italic()
                                                    .text_color(color_lyric_inactive)
                                                    .opacity(0.70),
                                            );
                                        }
                                        btn.child(line_stack).into_element()
                                    })
                                },
                            )
                            .element_ref(&list_ref_list)
                            .on_scroll(move |_: &ScrollEvent| {
                                let now = lyrics_now_unix_ms();
                                let next = update_lyrics_scroll_mode(
                                    scroll_mode.get_untracked(),
                                    now,
                                    last_prog_scroll.get(),
                                    true,
                                    false,
                                );
                                if next != scroll_mode.get_untracked() {
                                    scroll_mode.set(next);
                                }
                            })
                            .keys(move || {
                                prepared_doc
                                    .get()
                                    .map(|d| {
                                        (0..d.lines.len())
                                            .map(|i| SharedString::from(format!("np-lyric-{i}")))
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default()
                            })
                            .estimated_item_size(px(64.0))
                            .flex_1(),
                        )
                        .child(
                            view()
                                .w_full()
                                .pt_2()
                                .pb_2()
                                .px_2()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    text(move || {
                                        let provider = prepared_doc
                                            .get()
                                            .map(|d| {
                                                if d.sync_kind != LyricSyncKind::Plain {
                                                    format!("Synced lyrics • {}", d.provider)
                                                } else {
                                                    format!("Lyrics • {}", d.provider)
                                                }
                                            })
                                            .unwrap_or_default();
                                        let artist = store::player_snapshot()
                                            .current_track
                                            .as_ref()
                                            .map(|t| t.artist_display())
                                            .unwrap_or_else(|| "Raag".to_owned());
                                        SharedString::from(format!(
                                            "Performed by {artist} • {provider}"
                                        ))
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .text_color(move || theme().muted_foreground),
                                )
                                .child(sponsorblock_badge()),
                        )
                }
            })
            .otherwise(move || {
                view().flex_1().items_center().justify_center().p_8().child(
                    text(move || {
                        if store::current_lyrics().is_some() {
                            SharedString::from("Instrumental — sit back and enjoy the music ♪")
                        } else {
                            SharedString::from(
                                "Lyrics will appear here when available for the active track.",
                            )
                        }
                    })
                    .text_base()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().muted_foreground),
                )
            }),
        )
}

fn desktop_now_playing_right_panel() -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .h_full()
        .px_4()
        .py_2()
        .child(now_playing_lyrics_body())
}

fn desktop_now_playing() -> impl IntoElement {
    view()
        .test_id("desktop-now-playing-stage")
        .flex_1()
        .min_h(px(0.0))
        .px_10()
        .pb_5()
        .when(cfg!(target_os = "macos"), |v| v.pt(px(44.0)))
        .when(!cfg!(target_os = "macos"), |v| v.pt_5())
        .gap_4()
        .items_center()
        .child(
            view()
                .w_full()
                .max_w(px(1240.0))
                .child(top_header_bar(true)),
        )
        .child(
            view()
                .w_full()
                .max_w(px(1240.0))
                .flex_1()
                .min_h(px(0.0))
                .flex_row()
                .items_center()
                .gap_12()
                .child(
                    view()
                        .w(px(400.0))
                        .h_full()
                        .justify_center()
                        .items_center()
                        .gap_5()
                        .pb_4()
                        .child(focal_artwork(380.0))
                        .child(desktop_track_info()),
                )
                .child(desktop_now_playing_right_panel()),
        )
}

fn mobile_now_playing_tabs_card() -> impl IntoElement {
    view()
        .w_full()
        .p_3()
        .gap_3()
        .rounded(radius_panel)
        .backdrop_blur(px(motion::GLASS_BLUR_OVERLAY))
        .backdrop_material(BackdropMaterial::Regular)
        .glass_effect(nsh_core::GlassEffect::Regular)
        .bg(frosted_card_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_1()
        .border_color(glass_hairline)
        .child(now_playing_tab_bar())
        .child(dynamic(|| match store::now_playing_tab() {
            NowPlayingTab::UpNext => {
                let snap = store::player_snapshot();
                let cur_idx = snap.queue.current_index;
                let items = snap.queue.items;
                view()
                    .gap_2()
                    .child(setting_switch(
                        "Autoplay similar songs",
                        || store::player_snapshot().queue.autoplay_radio,
                        store::set_autoplay_radio,
                    ))
                    .children(items.into_iter().enumerate().take(6).map(|(idx, t)| {
                        let active = cur_idx == Some(idx);
                        let title = t.title.clone();
                        let artist = t.artist_display();
                        let dur = format_duration_ms(t.duration_ms);
                        button()
                            .w_full()
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .px_2p5()
                            .py_1p5()
                            .rounded(radius_card)
                            .when(active, |b| b.bg(sidebar_active_surface))
                            .hover(|s| s.bg(pill_glass_hover))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || store::jump_queue(idx))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .child(
                                                text(title)
                                                    .number_of_lines(1)
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || {
                                                        if active {
                                                            color_player_accent()
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                            .child(
                                                text(artist)
                                                    .number_of_lines(1)
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        text(dur)
                                            .text_xs()
                                            .tabular_nums()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                    }))
                    .into_element()
            }
            NowPlayingTab::Lyrics => {
                let doc = store::current_lyrics();
                let Some(doc) = doc.filter(|d| !d.lines.is_empty()) else {
                    return text("Lyrics will appear here when available for the active track.")
                        .text_sm()
                        .text_color(move || theme().muted_foreground)
                        .into_element();
                };
                let settings = store::settings_snapshot();
                let show_roman = settings.lyrics_romanization;
                let show_trans = settings.lyrics_translation;
                let target_lang = settings.lyrics_target_lang;
                let is_centered = settings.lyrics_style.eq_ignore_ascii_case("Centered")
                    || settings.lyrics_style.eq_ignore_ascii_case("Center");
                let pos_ms = store::player_snapshot().position_ms;
                let active_idx = doc.active_line_index(pos_ms);

                scroll()
                    .max_h(px(340.0))
                    .child(view().w_full().gap_1p5().children(
                        doc.lines.into_iter().enumerate().map(move |(idx, line)| {
                            let is_active = active_idx == Some(idx);
                            let dist = active_idx.map(|a| idx.abs_diff(a)).unwrap_or(1);
                            let row_opacity = match dist {
                                0 => 1.0_f32,
                                1 => 0.68_f32,
                                2 => 0.48_f32,
                                _ => 0.34_f32,
                            };
                            let start_ms = line.start_ms;
                            let end_ms = line.end_ms;
                            let trimmed = line.text.trim().to_owned();
                            let display_text = if line.is_instrumental || trimmed.is_empty() {
                                "♪".to_owned()
                            } else {
                                trimmed.clone()
                            };
                            let roman_sub =
                                if show_roman && !line.is_instrumental && !trimmed.is_empty() {
                                    resonance_core::lyrics_enrich::romanize_line(&trimmed)
                                } else {
                                    None
                                };
                            let trans_sub =
                                if show_trans && !line.is_instrumental && !trimmed.is_empty() {
                                    resonance_core::lyrics_enrich::translate_line(
                                        &trimmed,
                                        &target_lang,
                                    )
                                } else {
                                    None
                                };

                            let mut line_stack = view().w_full().gap_0p5();
                            if is_centered {
                                line_stack = line_stack.items_center();
                            }
                            line_stack = line_stack.child(
                                text(display_text.clone())
                                    .when(is_active, |t| {
                                        t.text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(color_lyric_active)
                                    })
                                    .when(!is_active, |t| {
                                        t.text_base()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(color_lyric_inactive)
                                    }),
                            );
                            if let Some(rom) = roman_sub {
                                line_stack = line_stack.child(
                                    text(rom)
                                        .text_xs()
                                        .text_color(color_lyric_inactive)
                                        .opacity(0.80),
                                );
                            }
                            if let Some(tr) = trans_sub {
                                line_stack = line_stack.child(
                                    text(tr)
                                        .text_xs()
                                        .italic()
                                        .text_color(color_lyric_inactive)
                                        .opacity(0.75),
                                );
                            }

                            button()
                                .accessibility_label(display_text)
                                .w_full()
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_2()
                                .py_1p5()
                                .rounded(radius_card)
                                .opacity(if is_active { 1.0 } else { row_opacity })
                                .hover(|s| s.opacity(0.96).bg(pill_glass_surface))
                                .active(|s| s.scale(np_press_scale).opacity(0.85))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || {
                                    if end_ms > 0 {
                                        store::seek_ms(start_ms);
                                    }
                                })
                                .child(line_stack)
                        }),
                    ))
                    .into_element()
            }
            NowPlayingTab::Related => {
                let items = store::related_tracks();
                if items.is_empty() {
                    return text("Similar songs appear here once loaded for the active track.")
                        .text_sm()
                        .text_color(move || theme().muted_foreground)
                        .into_element();
                }
                view()
                    .gap_1p5()
                    .children(items.into_iter().take(6).map(|t| {
                        let t_play = t.clone();
                        let mono = t.fallback_monogram();
                        let art_url = t.artwork_url.clone();
                        let title = t.title.clone();
                        let artist = t.artist_display();
                        button()
                            .w_full()
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .px_2()
                            .py_1p5()
                            .rounded(radius_card)
                            .hover(|s| s.bg(pill_glass_hover))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || store::play_track(t_play.clone()))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(artwork_box(art_url, mono, 40.0, 6.0))
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .child(
                                                text(title)
                                                    .number_of_lines(1)
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                text(artist)
                                                    .number_of_lines(1)
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    ),
                            )
                    }))
                    .into_element()
            }
        }))
}

fn mobile_now_playing() -> impl IntoElement {
    let art_size = if is_narrow_viewport() { 236.0 } else { 268.0 };
    let reduced = store::reduced_motion();
    let enter_opacity = animated_value(0.0);
    let enter_y = animated_value(if reduced { 0.0 } else { 28.0 });
    let drag_y = animated_value(0.0);

    enter_opacity.timing(
        1.0,
        motion::crossfade_ms(motion::PLAYER_ENTER_MS, reduced),
        Easing::EaseOut,
    );
    if !reduced {
        enter_y.timing(0.0, motion::PLAYER_ENTER_MS, Easing::EaseOut);
    }

    let swipe_collapse_header = view()
        .w_full()
        .px_4()
        .pt_2()
        .pb_2()
        .gap_2()
        .items_center()
        .pan_values(None, Some(&drag_y))
        .on_pan_end(move |e: &PanEvent| {
            finish_vertical_dismiss_pan(
                drag_y,
                e,
                motion::PLAYER_DISMISS_DISTANCE,
                motion::PLAYER_DISMISS_VELOCITY,
                &store::go_back,
            );
        })
        .child(
            view()
                .w_full()
                .items_center()
                .py_0p5()
                .accessibility_elements_hidden(true)
                .child(
                    view()
                        .w(px(36.0))
                        .h(px(4.0))
                        .rounded_full()
                        .bg(move || theme().muted_foreground.opacity(0.42)),
                ),
        )
        .child(top_header_bar(false));

    view()
        .flex_1()
        .min_h(px(0.0))
        .bind_opacity(&enter_opacity)
        .bind_translate_y(&enter_y)
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .bind_translate_y(&drag_y.interpolate(&[-32.0, 0.0, 460.0], &[-6.0, 0.0, 460.0]))
                .when(!reduced, move |v| {
                    v.bind_scale(&drag_y.interpolate(&[0.0, 360.0], &[1.0, 0.96]))
                })
                .bind_opacity(&drag_y.interpolate(&[0.0, 320.0], &[1.0, 0.80]))
                .child(swipe_collapse_header)
                .child(
                    scroll().flex_1().child(
                        view()
                            .w_full()
                            .px_4()
                            .pt_2()
                            .gap_4()
                            .items_center()
                            .pb_safe_area_plus(px(16.0))
                            .child(focal_artwork(art_size))
                            .child(track_info_and_actions())
                            .child(now_playing_control_dock(false))
                            .child(sponsorblock_badge())
                            .child(mobile_now_playing_tabs_card())
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .justify_center()
                                    .gap_3()
                                    .child(secondary_button("Open Lyrics", || {
                                        store::set_tab(AppTab::Lyrics)
                                    }))
                                    .child(secondary_button("Up Next Queue", || {
                                        store::set_tab(AppTab::Queue)
                                    })),
                            ),
                    ),
                ),
        )
}
