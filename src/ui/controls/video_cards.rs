//! High-craft Cinema-first YouTube Video UI controls:
//! - 16:9 `video_card` (thumbnail, duration scrim, inline progress bar, quiet unboxed metadata)
//! - Compact `video_compact_row` (Watch Up-Next, History, Search results)
//! - Circular `channel_avatar` with deterministic gradient fallback
//! - Interactive `video_player_stage` supporting all 9 YouTube-inspired player interactions
//!   (Hold-for-2x HUD, Volume Arrow HUD, ±5s/10s/15s Skip HUD, Storyboard Scrub Preview,
//!   Chapter Breaks & Hover Label, Auto-Resume, Mobile Tap/Double-Tap, Fullscreen & PiP,
//!   300ms Delayed Spinner, SponsorBlock colored segments + Unskip toast, Quality/Speed/CC).
//!
//! Zero raw color literals — strictly uses `nsh_base::theme()` and `crate::ui::tokens`.

use nsh_base::{SliderValue, button, slider, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use resonance_contract::{TouchSide, VideoDetail, VideoSummary, format_video_secs};

use crate::store;
use crate::ui::controls::navigation::{ui_press_ms, ui_press_scale};
use crate::ui::icons::{IconKind, icon, reactive_icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, color_on_cover, cover_gradient_pair, glass_hairline,
    is_desktop_layout, pill_glass_hover, pill_glass_surface, radius_card, radius_inset,
    radius_panel, radius_pill, sidebar_active_surface, sponsor_segment_color, video_scrim,
    video_stage_bg,
};

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn channel_monogram(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "R".to_owned())
}

/// Circular channel avatar with remote artwork or deterministic editorial gradient monogram.
pub fn channel_avatar(name: String, avatar_url: Option<String>, size_px: f32) -> impl IntoElement {
    let resolved = store::resolve_artwork_url_for_size(avatar_url, size_px);
    let seed = name.clone();
    let mono = channel_monogram(&name);

    view()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .rounded_full()
        .overflow_hidden()
        .bg(move || cover_gradient_pair(&seed).0)
        .border_1()
        .border_color(glass_hairline)
        .items_center()
        .justify_center()
        .child(
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .pointer_events(PointerEvents::None)
                .child(
                    text(mono)
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color_on_cover),
                ),
        )
        .when_some(resolved, move |v, url| {
            v.child(
                image(ImageSrc::from(url))
                    .size(px(size_px))
                    .object_fit(ResizeMode::Cover)
                    .rounded_full()
                    .fade_duration(crate::ui::tokens::motion::transition_ms(
                        160.0,
                        store::reduced_motion(),
                    )),
            )
        })
}

/// Crisp 16:9 thumbnail frame with duration badge, LIVE indicator, and bottom watch-progress bar.
pub fn video_thumbnail_frame(
    video: &VideoSummary,
    height_px: f32,
    rounded_radius: f32,
) -> impl IntoElement {
    let resolved =
        store::resolve_artwork_url_for_size(video.thumbnail_url.clone(), height_px * (16.0 / 9.0));
    let seed_from = video.id.clone();
    let seed_to = video.id.clone();
    let duration_label = video.duration_label();
    let is_live = video.is_live;
    let progress = video.progress_ratio();
    let short_tag = video.is_short;
    let title_monogram = channel_monogram(&video.title);

    view()
        .relative()
        .w_full()
        .h(px(height_px))
        .rounded(px(rounded_radius))
        .overflow_hidden()
        .bg(video_stage_bg)
        .bg_linear_to_br()
        .gradient_from(move || cover_gradient_pair(&seed_from).0)
        .gradient_to(move || cover_gradient_pair(&seed_to).1)
        .border_1()
        .border_color(glass_hairline)
        .items_center()
        .justify_center()
        .child(
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .gap_1p5()
                .child(
                    view()
                        .w(px(42.0))
                        .h(px(42.0))
                        .rounded_full()
                        .bg(move || video_scrim(0.45))
                        .border_1()
                        .border_color(glass_hairline)
                        .items_center()
                        .justify_center()
                        .child(icon(IconKind::Play, 18.0, color_on_cover)),
                )
                .child(
                    text(if short_tag {
                        "SHORT".to_owned()
                    } else {
                        title_monogram
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color_on_cover)
                    .opacity(0.68),
                ),
        )
        .when_some(resolved, move |v, url| {
            v.child(
                image(ImageSrc::from(url))
                    .w_full()
                    .h_full()
                    .object_fit(ResizeMode::Cover)
                    .fade_duration(crate::ui::tokens::motion::transition_ms(
                        160.0,
                        store::reduced_motion(),
                    )),
            )
        })
        // Bottom-right duration / LIVE badge over measured dark scrim
        .child(
            view()
                .absolute()
                .right_2()
                .bottom_2()
                .px_1p5()
                .py_0p5()
                .rounded(px(5.0))
                .bg(move || {
                    if is_live {
                        theme().destructive
                    } else {
                        video_scrim(0.84)
                    }
                })
                .child(
                    text(duration_label)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(color_on_cover),
                ),
        )
        // Watch progress bar along bottom edge when partially watched
        .when(progress > 0.02, |v| {
            v.child(
                view()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(3.0))
                    .bg(move || video_scrim(0.55))
                    .child(
                        view()
                            .h_full()
                            .w(percentage(progress))
                            .bg(move || theme().primary),
                    ),
            )
        })
}

/// Editorial YouTube 16:9 video card: thumbnail + circular avatar + crisp title + quiet unboxed metadata.
pub fn video_card(video: VideoSummary) -> impl IntoElement {
    let vid_open = video.id.clone();
    let ch_open = video.channel_id.clone();
    let ch_name = video.channel_name.clone();
    let ch_avatar = video.channel_avatar_url.clone();
    let title = video.title.clone();
    let a11y_title = video.title.clone();
    let meta = format!(
        "{} · {} · {}",
        video.channel_name,
        video.views_label(),
        video.published_text
    );
    let thumb_h = if is_desktop_layout() { 184.0 } else { 204.0 };

    view()
        .test_id(&format!("video-card-{}", video.id))
        .flex_1()
        .min_w(px(0.0))
        .gap_2p5()
        .child(
            button()
                .accessibility_label(a11y_title)
                .w_full()
                .rounded(radius_card)
                .transition()
                .duration(ui_press_ms)
                .ease_out()
                .hover(|s| s.opacity(0.94))
                .active(|s| s.scale(ui_press_scale))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .on_press(move || store::open_video(vid_open.clone()))
                .child(video_thumbnail_frame(&video, thumb_h, 12.0)),
        )
        .child(
            view()
                .flex_row()
                .items_start()
                .gap_2p5()
                .px_0p5()
                .child(
                    button()
                        .accessibility_label(format!("Open channel {}", ch_name))
                        .rounded_full()
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(move || store::open_channel(ch_open.clone()))
                        .child(channel_avatar(ch_name, ch_avatar, 36.0)),
                )
                .child(
                    button()
                        .accessibility_label(title.clone())
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .items_start()
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press({
                            let vid2 = video.id.clone();
                            move || store::open_video(vid2.clone())
                        })
                        .child(
                            text(title)
                                .number_of_lines(2)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(meta)
                                .number_of_lines(1)
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
}

/// Compact horizontal video row for Watch Up-Next sidebar, Watch History, and Search results.
pub fn video_compact_row(video: VideoSummary) -> impl IntoElement {
    let vid_open = video.id.clone();
    let title = video.title.clone();
    let meta = format!(
        "{} · {} · {}",
        video.channel_name,
        video.views_label(),
        video.published_text
    );

    button()
        .test_id(&format!("video-row-{}", video.id))
        .accessibility_label(title.clone())
        .w_full()
        .min_h(px(88.0))
        .p_1p5()
        .flex_row()
        .items_start()
        .gap_3()
        .rounded(radius_card)
        .transition()
        .duration(ui_press_ms)
        .ease_out()
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.scale(ui_press_scale))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(move || store::open_video(vid_open.clone()))
        .child(
            view()
                .flex_shrink_0()
                .w(px(152.0))
                .child(video_thumbnail_frame(&video, 86.0, 8.0)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .py_0p5()
                .child(
                    text(title)
                        .number_of_lines(2)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(meta)
                        .number_of_lines(2)
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

/// Full 16:9 Cinema Video Player Stage wired to all 9 custom YouTube-inspired interactions.
pub fn video_player_stage(detail: VideoDetail) -> impl IntoElement {
    let stage_height = move || {
        let player = store::video_player_snapshot();
        if player.is_fullscreen {
            if is_desktop_layout() { 600.0 } else { 320.0 }
        } else if is_desktop_layout() {
            460.0
        } else {
            232.0
        }
    };

    let thumb_url =
        store::resolve_artwork_url_for_size(detail.summary.thumbnail_url.clone(), 400.0);
    let poster_url = thumb_url.clone().unwrap_or_default();
    let detail_for_source = detail.clone();
    // The detail request is asynchronous: the Watch screen first renders a
    // placeholder with no stream URLs. Mounting the native <video> element
    // with an empty source makes MediaPlayer/AVPlayer fail with ENOENT and the
    // error handler replaces the whole stage. Gate the element on a real URL
    // so it mounts only once the detail (and its HLS manifest) has arrived.
    let has_native_source = detail
        .native_video_url(&store::video_player_snapshot().active_quality)
        .is_some();
    let video_surface = element_ref();
    store::register_native_video_surface(video_surface);
    let seed_from = detail.summary.id.clone();
    let seed_to = detail.summary.id.clone();
    let title_for_stage = detail.summary.title.clone();
    let channel_for_stage = detail.summary.channel_name.clone();
    let qualities = detail.quality_labels();
    let captions = detail.captions.clone();
    let chapters = detail.chapters.clone();
    let sponsor_segments = detail.sponsor_segments.clone();
    let duration_secs = detail.summary.duration_secs.max(1);

    let chapters_for_label = chapters.clone();
    let chapters_for_markers = chapters.clone();
    let chapters_for_captions = chapters.clone();

    view()
        .test_id("video-player-stage")
        .relative()
        .w_full()
        .h(move || px(stage_height()))
        .rounded(move || {
            if store::video_player_snapshot().is_fullscreen || !is_desktop_layout() {
                px(0.0)
            } else {
                radius_card()
            }
        })
        .overflow_hidden()
        .bg(video_stage_bg)
        .border_1()
        .border_color(glass_hairline)
        // Video frame / Audio-Only canvas surface
        .child(
            view()
                .absolute()
                .inset_0()
                .bg_linear_to_br()
                .gradient_from(move || cover_gradient_pair(&seed_from).0)
                .gradient_to(move || cover_gradient_pair(&seed_to).1)
                .opacity(move || {
                    if store::video_player_snapshot().audio_only {
                        0.42
                    } else {
                        0.72_f32
                    }
                })
                .child(if let Some(url) = thumb_url {
                    image(ImageSrc::from(url))
                        .w_full()
                        .h_full()
                        .object_fit(ResizeMode::Cover)
                        .fade_duration(crate::ui::tokens::motion::transition_ms(
                            160.0,
                            store::reduced_motion(),
                        ))
                        .into_element()
                } else {
                    view().flex_1().into_element()
                }),
        )
        // Native NSH <video> surface (AVPlayerLayer / MediaPlayer / GStreamer).
        // The logical backend mirrors transport state; this element is the player.
        .child(if has_native_source {
            video(move || {
                let quality = store::video_player_snapshot().active_quality;
                detail_for_source
                    .native_video_url(&quality)
                    .unwrap_or_default()
            })
            .poster(poster_url)
            .paused(move || !store::video_player_snapshot().is_playing)
            .muted(move || store::video_player_snapshot().muted)
            .volume(move || {
                let p = store::video_player_snapshot();
                if p.muted { 0.0 } else { p.volume }
            })
            .rate(move || store::video_player_snapshot().effective_rate())
            .controls(false)
            .progress_interval(250.0)
            .on_load(move |info: &nsh_core::element::VideoInfo| {
                store::video_native_loaded(info.duration);
                let target_ms = store::video_player_snapshot().position_ms;
                if target_ms > 1_500 {
                    video_surface.seek(target_ms as f64 / 1000.0);
                }
            })
            .on_progress(move |p: &nsh_core::element::VideoProgress| {
                store::video_native_progress(p.current_time, p.duration);
            })
            .on_buffer(|buffering: &bool| store::video_native_buffer(*buffering))
            .on_end(|| store::video_native_ended())
            .on_error(|message: &str| store::video_native_error(message))
            .absolute()
            .inset_0()
            .w_full()
            .h_full()
            .opacity(move || {
                if store::video_player_snapshot().audio_only {
                    0.0_f32
                } else {
                    1.0_f32
                }
            })
            .element_ref(&video_surface)
            .into_element()
        } else {
            view().absolute().inset_0().into_element()
        })
        // Center cinema vignette & tap/hold surface
        .child(
            button()
                .test_id("video-surface-tap-target")
                .accessibility_label("Toggle video playback or hold for 2x speed")
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .bg(move || video_scrim(0.28))
                .on_press_down(|| store::video_hold_2x_start(now_epoch_ms()))
                .on_press(|| {
                    if is_desktop_layout() {
                        store::video_hold_2x_end(now_epoch_ms(), true);
                    } else {
                        store::video_mobile_tap(TouchSide::Center, now_epoch_ms());
                    }
                })
                .child(when(
                    || store::video_player_snapshot().audio_only,
                    move || {
                        view()
                            .px_5()
                            .py_3()
                            .rounded(radius_panel)
                            .bg(move || video_scrim(0.72))
                            .border_1()
                            .border_color(glass_hairline)
                            .items_center()
                            .gap_1p5()
                            .child(icon(IconKind::Headphones, 24.0, move || theme().primary))
                            .child(
                                text("Audio-Only Mode")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color_on_cover),
                            )
                            .child(
                                text(format!("{title_for_stage} · {channel_for_stage}"))
                                    .number_of_lines(1)
                                    .max_w(px(360.0))
                                    .text_xs()
                                    .text_color(color_on_cover)
                                    .opacity(0.78),
                            )
                    },
                )),
        )
        // Feature 1 HUD: Hold-for-2x Speed indicator pill
        .child(when(
            || store::video_player_snapshot().is_holding_2x,
            || {
                view()
                    .test_id("video-hud-2x")
                    .absolute()
                    .top_4()
                    .left_0()
                    .right_0()
                    .items_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px_3p5()
                            .py_1p5()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .rounded(radius_pill)
                            .bg(move || video_scrim(0.84))
                            .border_1()
                            .border_color(glass_hairline)
                            .child(
                                text("2× Speed")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .tabular_nums()
                                    .text_color(color_on_cover),
                            )
                            .child(icon(IconKind::FastForward, 14.0, move || theme().primary)),
                    )
            },
        ))
        // Feature 2 HUD: On-screen Volume Bar (Arrow Up / Down 5% increments)
        .child(when(
            || store::video_player_snapshot().is_volume_hud_visible(now_epoch_ms()),
            || {
                view()
                    .test_id("video-hud-volume")
                    .absolute()
                    .top(px(56.0))
                    .left_0()
                    .right_0()
                    .items_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .w(px(188.0))
                            .px_3p5()
                            .py_2()
                            .gap_1p5()
                            .rounded(radius_card)
                            .bg(move || video_scrim(0.84))
                            .border_1()
                            .border_color(glass_hairline)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(reactive_icon(
                                        || {
                                            let p = store::video_player_snapshot();
                                            if p.muted || p.volume <= 0.01 {
                                                IconKind::VolumeMute
                                            } else {
                                                IconKind::VolumeHigh
                                            }
                                        },
                                        15.0,
                                        color_on_cover,
                                    ))
                                    .child(
                                        text(move || {
                                            let p = store::video_player_snapshot();
                                            let pct = if p.muted {
                                                0
                                            } else {
                                                (p.volume * 100.0).round() as u32
                                            };
                                            SharedString::from(format!("{pct}%"))
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .tabular_nums()
                                        .text_color(color_on_cover),
                                    ),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .bg(move || video_scrim(0.5))
                                    .child(
                                        view()
                                            .h_full()
                                            .rounded_full()
                                            .w(move || {
                                                let p = store::video_player_snapshot();
                                                let r = if p.muted { 0.0 } else { p.volume };
                                                percentage(r.clamp(0.0, 1.0))
                                            })
                                            .bg(move || theme().primary),
                                    ),
                            ),
                    )
            },
        ))
        // Feature 3 HUD: Cumulative Arrow Skip Badge (±5s / ±10s / ±15s)
        .child(when(
            || store::video_player_snapshot().is_skip_hud_visible(now_epoch_ms()),
            || {
                view()
                    .test_id("video-hud-skip")
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px_4()
                            .py_2()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .rounded(radius_pill)
                            .bg(move || video_scrim(0.84))
                            .border_1()
                            .border_color(glass_hairline)
                            .child(reactive_icon(
                                || {
                                    if store::video_player_snapshot().skip_accum_secs >= 0 {
                                        IconKind::FastForward
                                    } else {
                                        IconKind::Rewind
                                    }
                                },
                                16.0,
                                move || theme().primary,
                            ))
                            .child(
                                text(move || {
                                    let secs = store::video_player_snapshot().skip_accum_secs;
                                    if secs > 0 {
                                        SharedString::from(format!("+{secs}s"))
                                    } else {
                                        SharedString::from(format!("{secs}s"))
                                    }
                                })
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .tabular_nums()
                                .text_color(color_on_cover),
                            ),
                    )
            },
        ))
        // Feature 7 HUD: Mobile Double-Tap Left/Right ±10s Ripple Badge
        .child(when(
            || {
                let p = store::video_player_snapshot();
                p.touch_skip_accum_secs != 0 && now_epoch_ms() < p.touch_skip_until_ms
            },
            || {
                view()
                    .test_id("video-hud-touch-skip")
                    .absolute()
                    .inset_0()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_8()
                    .pointer_events(PointerEvents::None)
                    .child(when(
                        || store::video_player_snapshot().touch_skip_side == Some(TouchSide::Left),
                        || {
                            view()
                                .px_4()
                                .py_3()
                                .rounded_full()
                                .bg(move || video_scrim(0.76))
                                .items_center()
                                .child(
                                    text(move || {
                                        SharedString::from(format!(
                                            "{}s",
                                            store::video_player_snapshot().touch_skip_accum_secs
                                        ))
                                    })
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .tabular_nums()
                                    .text_color(color_on_cover),
                                )
                        },
                    ))
                    .child(when(
                        || store::video_player_snapshot().touch_skip_side == Some(TouchSide::Right),
                        || {
                            view()
                                .px_4()
                                .py_3()
                                .rounded_full()
                                .bg(move || video_scrim(0.76))
                                .items_center()
                                .child(
                                    text(move || {
                                        SharedString::from(format!(
                                            "+{}s",
                                            store::video_player_snapshot().touch_skip_accum_secs
                                        ))
                                    })
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .tabular_nums()
                                    .text_color(color_on_cover),
                                )
                        },
                    ))
            },
        ))
        // Feature 9 HUD: Delayed Loading Spinner (ONLY when loading > 300ms)
        .child(when(
            || store::video_player_snapshot().should_show_spinner(now_epoch_ms()),
            || {
                view()
                    .test_id("video-loading-spinner")
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px_4()
                            .py_2p5()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .rounded(radius_pill)
                            .bg(move || video_scrim(0.84))
                            .border_1()
                            .border_color(glass_hairline)
                            .child(icon(IconKind::Refresh, 16.0, move || theme().primary))
                            .child(
                                text("Buffering…")
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color_on_cover),
                            ),
                    )
            },
        ))
        // Active Caption Subtitle Line
        .child(when(
            || store::video_player_snapshot().active_caption_lang.is_some(),
            move || {
                let caption_chapters = chapters_for_captions.clone();
                view()
                    .test_id("video-caption-overlay")
                    .absolute()
                    .bottom(px(86.0))
                    .left_6()
                    .right_6()
                    .items_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px_3()
                            .py_1p5()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(move || video_scrim(0.84))
                            .child(
                                text(move || {
                                    let lang = store::video_player_snapshot()
                                        .active_caption_lang
                                        .unwrap_or_else(|| "en".to_owned());
                                    SharedString::from(lang.to_uppercase())
                                })
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().primary),
                            )
                            .child(
                                text(move || {
                                    let p = store::video_player_snapshot();
                                    let pos_secs = p.position_ms / 1000;
                                    let active_chapter = caption_chapters
                                        .iter()
                                        .rev()
                                        .find(|ch| pos_secs >= ch.start_secs)
                                        .map(|ch| ch.title.as_str());
                                    match active_chapter {
                                        Some(ch) if !ch.is_empty() => SharedString::from(format!(
                                            "{ch} · {}",
                                            format_video_secs(pos_secs)
                                        )),
                                        _ => SharedString::from(format!(
                                            "Subtitles active · {}",
                                            format_video_secs(pos_secs)
                                        )),
                                    }
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .tabular_nums()
                                .text_color(color_on_cover),
                            ),
                    )
            },
        ))
        // Feature 6 HUD: Auto-Resume Pill ("Resumed at MM:SS · Restart")
        .child(when(
            || store::video_player_snapshot().resumed_from_secs.is_some(),
            || {
                view()
                    .test_id("video-resume-toast")
                    .absolute()
                    .top_3()
                    .left_4()
                    .z_index(25)
                    .px_3()
                    .py_1p5()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .rounded(radius_pill)
                    .bg(move || video_scrim(0.86))
                    .border_1()
                    .border_color(glass_hairline)
                    .child(
                        text(move || {
                            let secs = store::video_player_snapshot()
                                .resumed_from_secs
                                .unwrap_or(0);
                            SharedString::from(format!("Resumed at {}", format_video_secs(secs)))
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(color_on_cover),
                    )
                    .child(
                        button()
                            .test_id("video-resume-restart-btn")
                            .accessibility_label("Restart video from beginning")
                            .min_h(move || {
                                px(if is_desktop_layout() {
                                    26.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .px_3()
                            .items_center()
                            .justify_center()
                            .rounded(radius_pill)
                            .bg(move || theme().primary)
                            .on_press(store::video_restart_from_beginning)
                            .child(
                                text("Restart")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    )
                    .child(
                        button()
                            .accessibility_label("Dismiss resume notice")
                            .min_w(move || {
                                px(if is_desktop_layout() {
                                    28.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .min_h(move || {
                                px(if is_desktop_layout() {
                                    28.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .on_press(store::video_dismiss_resume_toast)
                            .child(icon(IconKind::Close, 13.0, color_on_cover)),
                    )
            },
        ))
        // SponsorBlock Skip Toast with Unskip button
        .child(when(
            || {
                store::video_player_snapshot()
                    .skipped_sponsor_label
                    .is_some()
            },
            || {
                view()
                    .test_id("video-sponsorblock-toast")
                    .absolute()
                    .left_4()
                    .bottom(px(82.0))
                    .z_index(25)
                    .px_3()
                    .py_1p5()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .rounded(radius_pill)
                    .bg(move || video_scrim(0.88))
                    .border_1()
                    .border_color(glass_hairline)
                    .child(
                        text(move || {
                            SharedString::from(
                                store::video_player_snapshot()
                                    .skipped_sponsor_label
                                    .unwrap_or_default(),
                            )
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color_on_cover),
                    )
                    .child(
                        button()
                            .test_id("video-sponsorblock-unskip")
                            .accessibility_label("Unskip segment")
                            .min_h(move || {
                                px(if is_desktop_layout() {
                                    26.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .px_3()
                            .items_center()
                            .justify_center()
                            .rounded(radius_pill)
                            .bg(move || theme().primary)
                            .on_press(store::video_unskip_sponsor)
                            .child(
                                text("Unskip")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    )
                    .child(
                        button()
                            .accessibility_label("Dismiss SponsorBlock notice")
                            .min_w(move || {
                                px(if is_desktop_layout() {
                                    28.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .min_h(move || {
                                px(if is_desktop_layout() {
                                    28.0
                                } else {
                                    MOBILE_MIN_TOUCH_TARGET
                                })
                            })
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .on_press(store::video_dismiss_sponsor_toast)
                            .child(icon(IconKind::Close, 13.0, color_on_cover)),
                    )
            },
        ))
        // Feature 4 & 5: Storyboard Frame Preview + "MM:SS · Chapter Title" Floating Scrub Card
        .child(when(
            || store::video_player_snapshot().scrub_hover_ms.is_some(),
            || {
                view()
                    .test_id("video-scrub-preview")
                    .absolute()
                    .bottom(px(76.0))
                    .left(move || {
                        let p = store::video_player_snapshot();
                        let dur = p.duration_ms.max(1) as f32;
                        let ratio = (p.scrub_hover_ms.unwrap_or(0) as f32 / dur).clamp(0.0, 1.0);
                        percentage((ratio - 0.14).clamp(0.02, 0.70))
                    })
                    .z_index(26)
                    .w(px(196.0))
                    .p_1p5()
                    .gap_1()
                    .rounded(radius_inset)
                    .bg(move || video_scrim(0.92))
                    .border_1()
                    .border_color(glass_hairline)
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .w_full()
                            .h(px(94.0))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(video_stage_bg)
                            .items_center()
                            .justify_center()
                            .child(dynamic(|| {
                                let p = store::video_player_snapshot();
                                if let Some(frame) = p.scrub_frame {
                                    image(ImageSrc::from(frame.sheet_url))
                                        .w_full()
                                        .h_full()
                                        .object_fit(ResizeMode::Cover)
                                        .into_element()
                                } else {
                                    text("Preview Frame")
                                        .text_xs()
                                        .text_color(color_on_cover)
                                        .opacity(0.75)
                                        .into_element()
                                }
                            })),
                    )
                    .child(
                        text(move || {
                            let p = store::video_player_snapshot();
                            let ts = format_video_secs(p.scrub_hover_ms.unwrap_or(0) / 1000);
                            match p.scrub_chapter_title {
                                Some(ch) if !ch.is_empty() => {
                                    SharedString::from(format!("{ts} · {ch}"))
                                }
                                _ => SharedString::from(ts),
                            }
                        })
                        .number_of_lines(1)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(color_on_cover),
                    )
            },
        ))
        // Popover Menus: Quality / Speed / Captions
        .child(when(
            || store::video_snapshot().quality_menu_open,
            move || {
                let items = qualities.clone();
                view()
                    .test_id("video-quality-menu")
                    .absolute()
                    .right_4()
                    .bottom(px(64.0))
                    .z_index(30)
                    .w(px(164.0))
                    .p_1p5()
                    .gap_0p5()
                    .rounded(radius_card)
                    .bg(move || video_scrim(0.92))
                    .border_1()
                    .border_color(glass_hairline)
                    .children(items.into_iter().map(|q| {
                        let q_check = q.clone();
                        let q_press = q.clone();
                        let is_active =
                            move || store::video_player_snapshot().active_quality == q_check;
                        button()
                            .accessibility_label(format!("Quality {q}"))
                            .w_full()
                            .min_h(px(34.0))
                            .px_2p5()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .rounded(radius_inset)
                            .style_when(is_active.clone(), |s| s.bg(sidebar_active_surface))
                            .hover(|s| s.bg(pill_glass_hover))
                            .on_press(move || store::video_set_quality(q_press.clone()))
                            .child(
                                text(q)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color_on_cover),
                            )
                            .child(when(is_active, || {
                                icon(IconKind::Check, 13.0, move || theme().primary)
                            }))
                    }))
            },
        ))
        .child(when(
            || store::video_snapshot().speed_menu_open,
            || {
                let speeds = [0.25_f32, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5];
                view()
                    .test_id("video-speed-menu")
                    .absolute()
                    .right_4()
                    .bottom(px(64.0))
                    .z_index(30)
                    .w(px(140.0))
                    .p_1p5()
                    .gap_0p5()
                    .rounded(radius_card)
                    .bg(move || video_scrim(0.92))
                    .border_1()
                    .border_color(glass_hairline)
                    .children(speeds.into_iter().map(|spd| {
                        let is_active =
                            move || (store::video_player_snapshot().base_rate - spd).abs() < 0.03;
                        let lbl = if (spd - 1.0).abs() < 0.01 {
                            "1.0x (Normal)".to_owned()
                        } else {
                            format!("{spd}x")
                        };
                        button()
                            .accessibility_label(lbl.clone())
                            .w_full()
                            .min_h(px(32.0))
                            .px_2p5()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .rounded(radius_inset)
                            .style_when(is_active, |s| s.bg(sidebar_active_surface))
                            .hover(|s| s.bg(pill_glass_hover))
                            .on_press(move || store::video_set_rate(spd))
                            .child(
                                text(lbl)
                                    .text_xs()
                                    .tabular_nums()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color_on_cover),
                            )
                            .child(when(is_active, || {
                                icon(IconKind::Check, 13.0, move || theme().primary)
                            }))
                    }))
            },
        ))
        .child(when(
            || store::video_snapshot().caption_menu_open,
            move || {
                let tracks = captions.clone();
                view()
                    .test_id("video-caption-menu")
                    .absolute()
                    .right_4()
                    .bottom(px(64.0))
                    .z_index(30)
                    .w(px(184.0))
                    .p_1p5()
                    .gap_0p5()
                    .rounded(radius_card)
                    .bg(move || video_scrim(0.92))
                    .border_1()
                    .border_color(glass_hairline)
                    .child(
                        button()
                            .accessibility_label("Captions Off")
                            .w_full()
                            .min_h(px(34.0))
                            .px_2p5()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .rounded(radius_inset)
                            .hover(|s| s.bg(pill_glass_hover))
                            .on_press(|| store::video_set_caption(None))
                            .child(
                                text("Off")
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color_on_cover),
                            )
                            .child(when(
                                || store::video_player_snapshot().active_caption_lang.is_none(),
                                || icon(IconKind::Check, 13.0, move || theme().primary),
                            )),
                    )
                    .children(tracks.into_iter().map(|cap| {
                        let code_check = cap.lang_code.clone();
                        let code_press = cap.lang_code.clone();
                        let is_active = move || {
                            store::video_player_snapshot()
                                .active_caption_lang
                                .as_deref()
                                == Some(code_check.as_str())
                        };
                        button()
                            .accessibility_label(cap.label.clone())
                            .w_full()
                            .min_h(px(34.0))
                            .px_2p5()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .rounded(radius_inset)
                            .style_when(is_active.clone(), |s| s.bg(sidebar_active_surface))
                            .hover(|s| s.bg(pill_glass_hover))
                            .on_press(move || store::video_set_caption(Some(code_press.clone())))
                            .child(
                                text(cap.label)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color_on_cover),
                            )
                            .child(when(is_active, || {
                                icon(IconKind::Check, 13.0, move || theme().primary)
                            }))
                    }))
            },
        ))
        // Bottom Controls Overlay Bar
        .child(when(
            || store::video_player_snapshot().controls_visible,
            move || {
                let segs = sponsor_segments.clone();
                let ch_markers = chapters_for_markers.clone();
                let ch_label_src = chapters_for_label.clone();

                view()
                    .test_id("video-controls-bar")
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .z_index(20)
                    .px_3()
                    .pt_4()
                    .pb_2p5()
                    .gap_1p5()
                    .bg_linear_to_b()
                    .gradient_from(move || video_scrim(0.0))
                    .gradient_to(move || video_scrim(0.88))
                    // Seek timeline with SponsorBlock colored segments + chapter markers
                    .child(
                        view()
                            .test_id("video-seek-bar")
                            .relative()
                            .w_full()
                            .h(px(22.0))
                            .justify_center()
                            // Buffered track fill behind active progress
                            .child(
                                view()
                                    .test_id("video-buffered-track")
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .pointer_events(PointerEvents::None)
                                    .child(
                                        view()
                                            .h_full()
                                            .rounded_full()
                                            .w(move || {
                                                let p = store::video_player_snapshot();
                                                let dur = p.duration_ms.max(1) as f32;
                                                let buf = p
                                                    .buffered_ms
                                                    .max(p.position_ms)
                                                    .min(p.duration_ms)
                                                    as f32;
                                                percentage((buf / dur).clamp(0.0, 1.0))
                                            })
                                            .bg(move || color_on_cover().opacity(0.32)),
                                    ),
                            )
                            // SponsorBlock segment overlay track
                            .child(
                                view()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .pointer_events(PointerEvents::None)
                                    .children(segs.into_iter().map(move |seg| {
                                        let left_pct = ((seg.start_secs / duration_secs as f64)
                                            .clamp(0.0, 1.0))
                                            as f32;
                                        let width_pct = (((seg.end_secs - seg.start_secs)
                                            / duration_secs as f64)
                                            .clamp(0.008, 1.0 - f64::from(left_pct)))
                                            as f32;
                                        let cat = seg.category;
                                        view()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left(percentage(left_pct))
                                            .w(percentage(width_pct))
                                            .bg(move || sponsor_segment_color(cat))
                                    })),
                            )
                            // Chapter break notches along timeline
                            .child(
                                view()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .h(px(6.0))
                                    .pointer_events(PointerEvents::None)
                                    .children(ch_markers.into_iter().skip(1).map(move |ch| {
                                        let pos = (ch.start_secs as f32 / duration_secs as f32)
                                            .clamp(0.0, 1.0);
                                        view()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left(percentage(pos))
                                            .w(px(2.0))
                                            .bg(video_stage_bg)
                                    })),
                            )
                            .child(
                                slider()
                                    .test_id("video-seek-slider")
                                    .accessibility_label("Video seek timeline")
                                    .min(0.0)
                                    .max(move || {
                                        store::video_player_snapshot().duration_ms.max(1000) as f64
                                    })
                                    .step(1000.0)
                                    .value(move || {
                                        Some(SliderValue::Single(
                                            store::video_player_snapshot().position_ms as f64,
                                        ))
                                    })
                                    .on_change(|val: &SliderValue| {
                                        store::video_seek_ms(val.start().max(0.0).round() as u64);
                                    })
                                    .track_class("w-full h-5 justify-center")
                                    .indicator_class("w-full h-1 rounded-full bg-muted")
                                    .range_class("h-1 rounded-full bg-primary")
                                    .thumb_class("size-3.5 rounded-full bg-primary"),
                            ),
                    )
                    // Transport + Utility controls row
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            // Left transport cluster. It is not flex_1 so that at
                            // phone widths the utility cluster can wrap to its
                            // own row instead of overlapping (and covering) the
                            // transport buttons.
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        button()
                                            .test_id("video-play-pause-btn")
                                            .accessibility_label("Play or Pause video")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    36.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    36.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(store::video_toggle_play_pause)
                                            .child(reactive_icon(
                                                || {
                                                    if store::video_player_snapshot().is_playing {
                                                        IconKind::Pause
                                                    } else {
                                                        IconKind::Play
                                                    }
                                                },
                                                18.0,
                                                color_on_cover,
                                            )),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-skip-back-btn")
                                            .accessibility_label("Rewind 5 seconds")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(|| {
                                                store::video_arrow_skip(false, now_epoch_ms())
                                            })
                                            .child(icon(IconKind::Rewind, 15.0, color_on_cover)),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-skip-forward-btn")
                                            .accessibility_label("Forward 5 seconds")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(|| {
                                                store::video_arrow_skip(true, now_epoch_ms())
                                            })
                                            .child(icon(
                                                IconKind::FastForward,
                                                15.0,
                                                color_on_cover,
                                            )),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-mute-btn")
                                            .accessibility_label("Mute or Unmute")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_mute)
                                            .child(reactive_icon(
                                                || {
                                                    let p = store::video_player_snapshot();
                                                    if p.muted || p.volume <= 0.01 {
                                                        IconKind::VolumeMute
                                                    } else {
                                                        IconKind::VolumeHigh
                                                    }
                                                },
                                                16.0,
                                                color_on_cover,
                                            )),
                                    )
                                    .child(
                                        text(move || {
                                            let p = store::video_player_snapshot();
                                            let pos_secs = p.position_ms / 1000;
                                            let dur_secs = p.duration_ms / 1000;
                                            let active_ch = ch_label_src
                                                .iter()
                                                .rfind(|c| pos_secs >= c.start_secs)
                                                .map(|c| c.title.as_str());
                                            if let Some(ch) = active_ch
                                                && is_desktop_layout()
                                            {
                                                SharedString::from(format!(
                                                    "{} / {}  ·  {ch}",
                                                    format_video_secs(pos_secs),
                                                    format_video_secs(dur_secs)
                                                ))
                                            } else {
                                                SharedString::from(format!(
                                                    "{} / {}",
                                                    format_video_secs(pos_secs),
                                                    format_video_secs(dur_secs)
                                                ))
                                            }
                                        })
                                        .flex_1()
                                        .number_of_lines(1)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(color_on_cover),
                                    ),
                            )
                            // Right utility cluster: CC, Speed, Quality, Audio-Only, PiP, Fullscreen
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        button()
                                            .test_id("video-captions-btn")
                                            .accessibility_label("Captions")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .px_1p5()
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_inset)
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_caption_menu)
                                            .child(icon(IconKind::Subtitles, 16.0, move || {
                                                if store::video_player_snapshot()
                                                    .active_caption_lang
                                                    .is_some()
                                                {
                                                    theme().primary
                                                } else {
                                                    color_on_cover()
                                                }
                                            })),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-speed-btn")
                                            .accessibility_label("Playback speed")
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .px_2()
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_inset)
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_speed_menu)
                                            .child(
                                                text(move || {
                                                    let rate = store::video_player_snapshot()
                                                        .effective_rate();
                                                    SharedString::from(format!("{rate:.2}x"))
                                                })
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(color_on_cover),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-quality-btn")
                                            .accessibility_label("Video quality")
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .px_2()
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_inset)
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_quality_menu)
                                            .child(
                                                text(move || {
                                                    SharedString::from(
                                                        store::video_player_snapshot()
                                                            .active_quality,
                                                    )
                                                })
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color_on_cover),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-pip-btn")
                                            .accessibility_label("Picture-in-Picture (i)")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_inset)
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_pip)
                                            .child(icon(IconKind::Pip, 16.0, move || {
                                                if store::video_player_snapshot().is_pip {
                                                    theme().primary
                                                } else {
                                                    color_on_cover()
                                                }
                                            })),
                                    )
                                    .child(
                                        button()
                                            .test_id("video-fullscreen-btn")
                                            .accessibility_label("Fullscreen (f)")
                                            .min_w(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .min_h(move || {
                                                px(if is_desktop_layout() {
                                                    32.0
                                                } else {
                                                    MOBILE_MIN_TOUCH_TARGET
                                                })
                                            })
                                            .items_center()
                                            .justify_center()
                                            .rounded(radius_inset)
                                            .hover(|s| s.bg(move || video_scrim(0.5)))
                                            .on_press(store::video_toggle_fullscreen)
                                            .child(reactive_icon(
                                                || {
                                                    if store::video_player_snapshot().is_fullscreen
                                                    {
                                                        IconKind::Minimize
                                                    } else {
                                                        IconKind::Maximize
                                                    }
                                                },
                                                16.0,
                                                color_on_cover,
                                            )),
                                    ),
                            ),
                    )
            },
        ))
}
