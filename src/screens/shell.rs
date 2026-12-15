//! Adaptive Application Shell for Raag:
//! - Desktop (>= 820px): Collapsible left sidebar (brand, primary nav, scrollable playlists,
//!   settings & shortcut legend) + warm-ambient main canvas with top nav/search/avatar header +
//!   optional frosted right Queue/Lyrics panel + full-width bottom player bar.
//! - Android / Mobile (< 820px): Top safe-area header + main content + Mini-Player strictly
//!   stacked ABOVE the bottom navigation bar + `.pb_safe_area_plus(px(4.0))` (>= 48dp targets).

use std::rc::Rc;
use std::sync::Arc;

use nsh_base::{button, input, popover, tab, tabs, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use resonance_contract::AppMode;
use resonance_core::offline::PinnedCollectionKind;

use crate::screens::{
    album::{AlbumScreenCallbacks, album_screen_with_detail},
    artist::{ArtistScreenCallbacks, artist_screen_with_detail},
    auth_sign_in_sheet::{AuthSignInCallbacks, auth_sign_in_sheet},
    explore, home, library,
    listen_together::{ListenTogetherCallbacks, listen_together_screen},
    lyrics, now_playing, queue, search, settings,
    settings_updater_card::updater_top_banner,
    video_channel, video_home, video_library, video_search, video_shorts, video_subscriptions,
    video_watch,
};
use crate::store::{
    self, AppTab, DesktopSidePanel, EntityRoute, LibraryFilter, SidebarPlaylist, VideoTab,
};
use crate::ui::controls::{
    GLOBAL_SHORTCUT_GROUPS, active_state_dot, add_to_playlist_sheet, ambient_shell_backdrop,
    artwork_box, back_button, cast_picker_sheet, channel_avatar, command_palette_sheet,
    confirm_destructive, desktop_player_bar, last_interaction_was_keyboard,
    live_equalizer_indicator, mark_pointer_interaction, mini_player_bar, modal_sheet_backdrop,
    search_shortcut_badge, setting_switch, sleep_timer_sheet, speed_sheet, svg_icon_button,
    track_action_sheet, ui_palette_fade_ms, ui_press_ms, ui_press_scale, volume_slider,
};
use crate::ui::icons::{
    IconKind, icon, liked_music_tile_svg, raag_brand_icon, reactive_icon, volume_icon_kind,
};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, ambient_progress_color, app_canvas_bg, color_control,
    color_control_fg, color_lyric_inactive, color_on_cover, color_player_accent,
    cover_gradient_pair, eyebrow_label, frosted_bar_surface, frosted_card_surface,
    frosted_drawer_surface, frosted_header_surface, frosted_sidebar_surface, glass_hairline,
    glass_specular_hairline, is_desktop_layout, is_desktop_panel_visible, motion, pill_glass_hover,
    pill_glass_surface, radius_card, radius_inset, radius_panel, radius_pill, radius_tab_inner,
    sidebar_active_surface,
};

fn shell_transition_ms() -> f32 {
    ui_press_ms()
}

fn shell_press_scale() -> f32 {
    ui_press_scale()
}

fn side_panel_queue_artwork(
    track: Memo<Option<resonance_contract::Track>>,
    is_active: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let has_art = move || {
        track.with(|t| {
            t.as_ref()
                .and_then(|x| store::resolve_artwork_url(x.artwork_url.clone()))
                .is_some()
        })
    };

    view()
        .relative()
        .w(px(38.0))
        .h(px(38.0))
        .rounded(px(6.0))
        .bg(move || {
            let seed = track.with(|t| {
                t.as_ref()
                    .map(|x| x.id.clone())
                    .unwrap_or_else(|| "q".into())
            });
            cover_gradient_pair(&seed).0
        })
        .bg_linear_to_br()
        .gradient_from(move || {
            let seed = track.with(|t| {
                t.as_ref()
                    .map(|x| x.id.clone())
                    .unwrap_or_else(|| "q".into())
            });
            cover_gradient_pair(&seed).0
        })
        .gradient_to(move || {
            let seed = track.with(|t| {
                t.as_ref()
                    .map(|x| x.id.clone())
                    .unwrap_or_else(|| "q".into())
            });
            cover_gradient_pair(&seed).1
        })
        .border_1()
        .border_color(glass_hairline)
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            when(has_art, move || {
                image(move || {
                    let raw = track.with(|t| t.as_ref().and_then(|x| x.artwork_url.clone()));
                    ImageSrc::from(
                        store::resolve_artwork_url_for_size(raw, 38.0).unwrap_or_default(),
                    )
                })
                .size(px(38.0))
                .object_fit(ResizeMode::Cover)
                .rounded(px(6.0))
                .fade_duration(motion::transition_ms(160.0, store::reduced_motion()))
            })
            .otherwise(move || {
                text(move || {
                    track.with(|t| {
                        SharedString::from(
                            t.as_ref()
                                .map(|x| x.fallback_monogram())
                                .unwrap_or_else(|| "♪".into()),
                        )
                    })
                })
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(color_on_cover)
            }),
        )
        .child(when(is_active, || {
            view()
                .absolute()
                .inset_0()
                .bg(frosted_bar_surface)
                .opacity(0.76)
                .items_center()
                .justify_center()
                .child(live_equalizer_indicator(
                    || store::player_snapshot().state.is_playing(),
                    16.0,
                ))
        }))
}

fn nav_test_id(tab: AppTab) -> &'static str {
    match tab {
        AppTab::Home => "nav-home",
        AppTab::Explore => "nav-explore",
        AppTab::Library => "nav-library",
        AppTab::ListenTogether => "nav-listen-together",
        AppTab::NowPlaying => "nav-now-playing",
        AppTab::Lyrics => "nav-lyrics",
        AppTab::Queue => "nav-queue",
        AppTab::Search => "nav-search",
        AppTab::Settings => "nav-settings",
    }
}

fn desktop_nav_item(
    tab_kind: AppTab,
    label: &'static str,
    icon_kind: IconKind,
) -> impl IntoElement {
    let selected = move || store::active_tab() == tab_kind;
    let collapsed = store::sidebar_collapsed;

    button()
        .test_id(nav_test_id(tab_kind))
        .selected(selected)
        .accessibility_label(label)
        .on_press(move || store::select_tab(tab_kind))
        .w_full()
        .h(px(40.0))
        .flex_row()
        .items_center()
        .style_when(collapsed, |s| s.justify_center().px_2())
        .style_when(move || !collapsed(), |s| s.gap_3().px_3())
        .rounded(radius_card)
        .style_when(selected, |s| {
            s.bg(sidebar_active_surface)
                .border_1()
                .border_color(glass_hairline)
        })
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(icon_kind, 18.0, move || {
            if selected() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }))
        .child(when(
            move || !collapsed(),
            move || {
                text(label)
                    .flex_1()
                    .number_of_lines(1)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .style_when(selected, |s| s.font_weight(FontWeight::SEMIBOLD))
                    .text_color(move || {
                        if selected() {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    })
            },
        ))
}

fn mobile_nav_item(tab_kind: AppTab, label: &'static str, icon_kind: IconKind) -> impl IntoElement {
    let selected = move || store::active_tab() == tab_kind;

    button()
        .test_id(nav_test_id(tab_kind))
        .selected(selected)
        .accessibility_label(label)
        .on_press(move || store::select_tab(tab_kind))
        .flex_1()
        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
        .min_w(px(MOBILE_MIN_TOUCH_TARGET))
        .items_center()
        .justify_center()
        .gap_0p5()
        .py_1()
        .rounded(radius_card)
        .style_when(selected, |s| s.bg(sidebar_active_surface))
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(icon_kind, 20.0, move || {
            if selected() {
                theme().primary
            } else {
                theme().muted_foreground
            }
        }))
        .child(
            text(label)
                .number_of_lines(1)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if selected() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn video_nav_test_id(tab: VideoTab) -> &'static str {
    match tab {
        VideoTab::VideoHome => "nav-video-home",
        VideoTab::Subscriptions => "nav-video-subscriptions",
        VideoTab::Shorts => "nav-video-shorts",
        VideoTab::Trending => "nav-video-trending",
        VideoTab::Watch => "nav-video-watch",
        VideoTab::Channel => "nav-video-channel",
        VideoTab::VideoSearch => "nav-video-search",
        VideoTab::VideoLibrary => "nav-video-library",
    }
}

fn mode_switcher_segmented(compact: bool) -> impl IntoElement {
    let is_video = move || store::app_mode() == AppMode::Video;
    let is_music = move || store::app_mode() == AppMode::Music;

    view()
        .test_id("mode-switcher")
        .flex_row()
        .items_center()
        .gap_1()
        .p_1()
        .rounded(radius_card)
        .bg(pill_glass_surface)
        .border_1()
        .border_color(glass_hairline)
        .child(
            button()
                .test_id("mode-switch-video")
                .accessibility_label("Switch to Video mode")
                .selected(is_video)
                .flex_1()
                .min_h(px(if compact {
                    MOBILE_MIN_TOUCH_TARGET
                } else {
                    34.0
                }))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1p5()
                .rounded(radius_inset)
                .style_when(is_video, |s| s.bg(sidebar_active_surface))
                .hover(|s| s.bg(pill_glass_hover))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .on_press(|| store::set_app_mode(AppMode::Video))
                .child(icon(IconKind::Video, 14.0, move || {
                    if is_video() {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(
                    text("Video")
                        .number_of_lines(1)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if is_video() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            button()
                .test_id("mode-switch-music")
                .accessibility_label("Switch to Music mode")
                .selected(is_music)
                .flex_1()
                .min_h(px(if compact {
                    MOBILE_MIN_TOUCH_TARGET
                } else {
                    34.0
                }))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1p5()
                .rounded(radius_inset)
                .style_when(is_music, |s| s.bg(sidebar_active_surface))
                .hover(|s| s.bg(pill_glass_hover))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .on_press(|| store::set_app_mode(AppMode::Music))
                .child(icon(IconKind::Headphones, 14.0, move || {
                    if is_music() {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(
                    text("Music")
                        .number_of_lines(1)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if is_music() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
}

fn desktop_video_nav_item(
    tab_kind: VideoTab,
    label: &'static str,
    icon_kind: IconKind,
) -> impl IntoElement {
    let selected =
        move || store::active_tab() != AppTab::Settings && store::active_video_tab() == tab_kind;
    let collapsed = store::sidebar_collapsed;

    button()
        .test_id(video_nav_test_id(tab_kind))
        .selected(selected)
        .accessibility_label(label)
        .on_press(move || store::set_video_tab(tab_kind))
        .w_full()
        .h(px(40.0))
        .flex_row()
        .items_center()
        .style_when(collapsed, |s| s.justify_center().px_2())
        .style_when(move || !collapsed(), |s| s.gap_3().px_3())
        .rounded(radius_card)
        .style_when(selected, |s| {
            s.bg(sidebar_active_surface)
                .border_1()
                .border_color(glass_hairline)
        })
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(icon_kind, 18.0, move || {
            if selected() {
                theme().primary
            } else {
                theme().muted_foreground
            }
        }))
        .child(when(
            move || !collapsed(),
            move || {
                text(label)
                    .flex_1()
                    .number_of_lines(1)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .style_when(selected, |s| s.font_weight(FontWeight::SEMIBOLD))
                    .text_color(move || {
                        if selected() {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    })
            },
        ))
}

fn mobile_video_nav_item(
    tab_kind: VideoTab,
    label: &'static str,
    icon_kind: IconKind,
) -> impl IntoElement {
    let selected =
        move || store::active_tab() != AppTab::Settings && store::active_video_tab() == tab_kind;

    button()
        .test_id(video_nav_test_id(tab_kind))
        .selected(selected)
        .accessibility_label(label)
        .on_press(move || store::set_video_tab(tab_kind))
        .flex_1()
        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
        .min_w(px(MOBILE_MIN_TOUCH_TARGET))
        .items_center()
        .justify_center()
        .gap_0p5()
        .py_1()
        .rounded(radius_card)
        .style_when(selected, |s| s.bg(sidebar_active_surface))
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(icon_kind, 20.0, move || {
            if selected() {
                theme().primary
            } else {
                theme().muted_foreground
            }
        }))
        .child(
            text(label)
                .number_of_lines(1)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if selected() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn video_background_mini_bar() -> impl IntoElement {
    let show = move || {
        if !store::background_video_audio() || store::active_video_detail().is_none() {
            return false;
        }
        let vp = store::video_player_snapshot();
        if store::app_mode() == AppMode::Video {
            store::active_tab() != AppTab::Settings
                && store::active_video_tab() != VideoTab::Watch
                && (vp.is_playing || vp.position_ms > 0)
        } else {
            store::active_tab() != AppTab::NowPlaying
                && vp.is_playing
                && !store::player_snapshot().state.is_playing()
        }
    };
    let is_playing = move || store::video_player_snapshot().is_playing;

    when(show, move || {
        view()
            .test_id("video-background-mini-bar")
            .w_full()
            .flex_shrink_0()
            .backdrop_blur(px(motion::GLASS_BLUR_BAR))
            .bg(frosted_bar_surface)
            .border_t_1()
            .border_color(glass_hairline)
            .child(
                view().w_full().h(px(2.0)).bg(move || theme().muted).child(
                    view()
                        .h_full()
                        .w(move || {
                            let vp = store::video_player_snapshot();
                            let ratio = if vp.duration_ms > 0 {
                                (vp.position_ms as f32 / vp.duration_ms as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            percentage(ratio)
                        })
                        .bg(move || theme().primary),
                ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2p5()
                    .px_4()
                    .py_2()
                    .child(
                        button()
                            .accessibility_label("Return to active video")
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(40.0))
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .on_press(|| store::set_video_tab(VideoTab::Watch))
                            .child(icon(IconKind::Video, 18.0, move || theme().primary))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_0p5()
                                    .child(
                                        text(move || {
                                            SharedString::from(
                                                store::active_video_detail()
                                                    .map(|d| d.summary.title)
                                                    .unwrap_or_default(),
                                            )
                                        })
                                        .number_of_lines(1)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || {
                                            let p = store::video_player_snapshot();
                                            let ch = store::active_video_detail()
                                                .map(|d| d.summary.channel_name)
                                                .unwrap_or_default();
                                            let badge = if store::app_mode() == AppMode::Music {
                                                "Video Audio · "
                                            } else {
                                                ""
                                            };
                                            SharedString::from(format!(
                                                "{badge}{ch} · {} / {}",
                                                resonance_contract::format_video_secs(
                                                    p.position_ms / 1000
                                                ),
                                                resonance_contract::format_video_secs(
                                                    p.duration_ms / 1000
                                                )
                                            ))
                                        })
                                        .number_of_lines(1)
                                        .text_xs()
                                        .tabular_nums()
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
                                    .test_id("video-mini-play-pause")
                                    .accessibility_label(move || {
                                        Some(SharedString::from(if is_playing() {
                                            "Pause"
                                        } else {
                                            "Play"
                                        }))
                                    })
                                    .w(px(MOBILE_MIN_TOUCH_TARGET))
                                    .h(px(MOBILE_MIN_TOUCH_TARGET))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(color_control)
                                    .on_press(store::video_toggle_play_pause)
                                    .child(reactive_icon(
                                        move || {
                                            if is_playing() {
                                                IconKind::Pause
                                            } else {
                                                IconKind::Play
                                            }
                                        },
                                        16.0,
                                        color_control_fg,
                                    )),
                            )
                            .child(
                                button()
                                    .test_id("video-mini-close")
                                    .accessibility_label("Stop background video playback")
                                    .w(px(MOBILE_MIN_TOUCH_TARGET))
                                    .h(px(MOBILE_MIN_TOUCH_TARGET))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .on_press(store::video_stop_background_playback)
                                    .child(icon(IconKind::Close, 16.0, move || {
                                        theme().muted_foreground
                                    })),
                            ),
                    ),
            )
    })
}

fn has_active_entity_screen() -> bool {
    store::current_entity_route().is_some()
}

fn entity_loading_or_error_view(
    kind_label: &'static str,
    id: String,
    is_album: bool,
) -> AnyElement {
    let err = store::entity_error();
    let id_retry = id.clone();
    view()
        .flex_1()
        .p_6()
        .gap_4()
        .child(view().self_start().child(back_button(store::go_back)))
        .child(if let Some(err_msg) = err {
            view()
                .p_5()
                .gap_3()
                .rounded(radius_card)
                .bg(move || theme().card)
                .border_1()
                .border_color(glass_hairline)
                .child(
                    text(format!("Could not load {kind_label}"))
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(err_msg)
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    button()
                        .self_start()
                        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                        .px_5()
                        .rounded_full()
                        .bg(move || theme().primary)
                        .transition()
                        .duration(shell_transition_ms)
                        .ease_out()
                        .hover(|s| s.opacity(0.92))
                        .active(|s| s.scale(shell_press_scale))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press(move || {
                            if is_album {
                                store::open_album_entity(id_retry.clone());
                            } else {
                                store::open_artist_entity(id_retry.clone());
                            }
                        })
                        .child(
                            text("Retry")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().primary_foreground),
                        ),
                )
                .into_element()
        } else {
            view()
                .gap_3()
                .child(
                    text(format!("Loading {kind_label}…"))
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
                .child(crate::ui::controls::skeleton_row())
                .child(crate::ui::controls::skeleton_row())
                .child(crate::ui::controls::skeleton_row())
                .into_element()
        })
        .into_element()
}

fn render_active_entity_screen() -> AnyElement {
    match store::current_entity_route() {
        Some(EntityRoute::Album { browse_id }) => {
            if let Some((album, progress)) = store::active_album_detail()
                && !store::entity_loading()
            {
                return album_screen_with_detail(
                    album,
                    progress,
                    AlbumScreenCallbacks {
                        on_back: Arc::new(store::go_back),
                        on_play_album: Arc::new(|tracks| {
                            store::play_queue(tracks, 0);
                        }),
                        on_shuffle_album: Arc::new(store::play_all_shuffled),
                        on_start_radio: Arc::new(|album| {
                            store::set_autoplay_radio(true);
                            store::play_queue(album.tracks, 0);
                        }),
                        on_toggle_pin_offline: Arc::new(|album| {
                            let is_pinned = store::pinned_collections()
                                .iter()
                                .any(|c| c.id == album.browse_id);
                            if is_pinned {
                                store::unpin_collection(&album.browse_id);
                            } else {
                                store::pin_collection(
                                    album.browse_id,
                                    PinnedCollectionKind::Album,
                                    album.title,
                                    album.release_year,
                                    album.artwork_url,
                                    album.tracks,
                                );
                            }
                        }),
                        on_add_album_to_playlist: Arc::new(|album| {
                            if let Some(first) = album.tracks.first().cloned() {
                                store::open_add_to_playlist_sheet(first);
                            }
                        }),
                        on_open_artist: Arc::new(store::open_artist_entity),
                        on_open_album: Arc::new(store::open_album_entity),
                        on_play_track: Arc::new(store::play_track),
                        on_play_next: Arc::new(store::play_next),
                    },
                )
                .into_element();
            }
            return entity_loading_or_error_view("album", browse_id, true);
        }
        Some(EntityRoute::Artist { channel_id }) => {
            if let Some(artist) = store::active_artist_detail()
                && !store::entity_loading()
            {
                return artist_screen_with_detail(
                    artist,
                    ArtistScreenCallbacks {
                        on_back: Arc::new(store::go_back),
                        on_play_top_songs: Arc::new(|tracks| {
                            store::play_queue(tracks, 0);
                        }),
                        on_start_radio: Arc::new(|artist| {
                            store::set_autoplay_radio(true);
                            store::play_queue(artist.top_songs, 0);
                        }),
                        on_shuffle: Arc::new(store::play_all_shuffled),
                        on_toggle_subscribe: Arc::new(store::toggle_subscribe_artist),
                        on_play_track: Arc::new(store::play_track),
                        on_play_next: Arc::new(store::play_next),
                        on_open_album: Arc::new(store::open_album_entity),
                        on_open_artist: Arc::new(store::open_artist_entity),
                    },
                )
                .into_element();
            }
            return entity_loading_or_error_view("artist", channel_id, false);
        }
        None => {}
    }
    view().into_element()
}

fn wired_listen_together_screen() -> impl IntoElement {
    listen_together_screen(
        store::synced_signal(store::active_room_snapshot),
        store::synced_signal(store::rooms_local_track_warning),
        ListenTogetherCallbacks {
            on_create_room: Arc::new(store::create_listen_room),
            on_join_room: Arc::new(store::join_listen_room),
            on_leave_room: Arc::new(store::leave_listen_room),
            on_start_local_radio: Arc::new(store::start_local_radio_mix),
            on_vote_skip: Arc::new(store::vote_skip_room),
            on_send_reaction: Arc::new(store::send_room_reaction),
            on_kick_participant: Arc::new(store::kick_room_participant),
            on_transfer_host: Arc::new(store::transfer_room_host),
            on_copy_invite: Arc::new(|code| {
                store::copy_text_to_clipboard("room code", &code);
            }),
            on_suggest_current_track: Arc::new(store::suggest_current_track_to_room),
            on_remove_queue_track: Arc::new(store::remove_room_queue_track),
            on_move_queue_track: Arc::new(store::move_room_queue_track),
            on_set_queue_permission: Arc::new(store::set_room_queue_permission),
        },
    )
}

fn active_screen() -> impl IntoElement {
    let is_settings = move || store::active_tab() == AppTab::Settings;
    let is_video_mode = move || store::app_mode() == AppMode::Video;

    view()
        .flex_1()
        .min_h(px(0.0))
        .child(
            when(is_settings, settings::settings_screen).otherwise(move || {
                when(is_video_mode, || {
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::VideoHome,
                            video_home::video_home_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::Subscriptions,
                            video_subscriptions::video_subscriptions_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::Shorts,
                            video_shorts::video_shorts_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::Trending,
                            video_home::video_trending_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::Watch,
                            video_watch::video_watch_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::Channel,
                            video_channel::video_channel_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::VideoSearch,
                            video_search::video_search_screen,
                        ))
                        .child(when(
                            move || store::active_video_tab() == VideoTab::VideoLibrary,
                            video_library::video_library_screen,
                        ))
                })
                .otherwise(|| {
                    when(has_active_entity_screen, || {
                        dynamic(render_active_entity_screen)
                    })
                    .otherwise(|| {
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .child(when(
                                move || store::active_tab() == AppTab::Home,
                                home::home_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::Explore,
                                explore::explore_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::Search,
                                search::search_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::Queue,
                                queue::queue_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::NowPlaying,
                                now_playing::now_playing_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::Lyrics,
                                lyrics::lyrics_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::Library,
                                library::library_screen,
                            ))
                            .child(when(
                                move || store::active_tab() == AppTab::ListenTogether,
                                wired_listen_together_screen,
                            ))
                    })
                })
            }),
        )
}

/// Floating Sonner-style interruptible notification toast (zero layout shift).
fn status_toast() -> impl IntoElement {
    let desktop = is_desktop_layout;
    view()
        .test_id("global-status-region")
        .absolute()
        .z_index(60)
        .style_when(
            || store::status_banner().is_none(),
            |s| s.pointer_events(PointerEvents::None),
        )
        .style_when(desktop, |s| s.right_5().bottom(px(86.0)).max_w(px(400.0)))
        .style_when(
            move || !desktop(),
            |s| s.left_3().right_3().bottom(px(134.0)),
        )
        .child(when(
            || store::status_banner().is_some(),
            || {
                let reduced = store::reduced_motion();
                let enter_opacity = animated_value(0.0);
                let enter_y = animated_value(if reduced { 0.0 } else { 10.0 });
                let enter_scale = animated_value(if reduced { 1.0 } else { 0.98 });
                enter_opacity.timing(
                    1.0,
                    motion::crossfade_ms(motion::TOAST_ENTER_MS, reduced),
                    Easing::EaseOut,
                );
                if !reduced {
                    enter_y.timing(0.0, motion::TOAST_ENTER_MS, Easing::EaseOut);
                    enter_scale.timing(1.0, motion::TOAST_ENTER_MS, Easing::EaseOut);
                }

                view()
                    .test_id("global-status-toast")
                    .bind_opacity(&enter_opacity)
                    .bind_translate_y(&enter_y)
                    .bind_scale(&enter_scale)
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2p5()
                    .pl_4()
                    .pr_2()
                    .py_2()
                    .rounded(radius_panel)
                    .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
                    .backdrop_material(BackdropMaterial::Regular)
                    .bg(frosted_card_surface)
                    .transition_colors()
                    .duration(ui_palette_fade_ms)
                    .ease_out()
                    .border_1()
                    .border_color(glass_hairline)
                    .border_t_color(glass_specular_hairline)
                    .shadow_2xl()
                    .child(
                        text(move || {
                            SharedString::from(store::status_banner().unwrap_or_default())
                        })
                        .flex_1()
                        .number_of_lines(3)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                    )
                    .child(when(
                        || store::status_banner_action_label().is_some(),
                        || {
                            button()
                                .test_id("toast-action-btn")
                                .accessibility_label(move || {
                                    store::status_banner_action_label().map(SharedString::from)
                                })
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
                                .bg(move || theme().primary)
                                .transition()
                                .duration(shell_transition_ms)
                                .ease_out()
                                .hover(|s| s.opacity(0.92))
                                .active(|s| s.scale(shell_press_scale))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press_down(mark_pointer_interaction)
                                .on_press(store::invoke_status_banner_action)
                                .child(
                                    text(move || {
                                        SharedString::from(
                                            store::status_banner_action_label().unwrap_or_default(),
                                        )
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary_foreground),
                                )
                        },
                    ))
                    .child(
                        button()
                            .test_id("dismiss-toast")
                            .accessibility_label("Dismiss notification")
                            .min_w(px(MOBILE_MIN_TOUCH_TARGET))
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .transition()
                            .duration(shell_transition_ms)
                            .ease_out()
                            .hover(|s| s.bg(pill_glass_hover))
                            .active(|s| s.scale(shell_press_scale))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press_down(mark_pointer_interaction)
                            .on_press(store::dismiss_banner)
                            .child(icon(IconKind::Close, 16.0, move || {
                                theme().muted_foreground
                            })),
                    )
            },
        ))
}

fn persistent_mini_player() -> impl IntoElement {
    let show = move || {
        let tab = store::active_tab();
        tab != AppTab::NowPlaying && store::player_snapshot().current_track.is_some()
    };

    when(show, || {
        mini_player_bar(
            || {
                SharedString::from(
                    store::player_snapshot()
                        .current_track
                        .map(|t| t.title)
                        .unwrap_or_else(|| "Nothing playing".into()),
                )
            },
            || {
                SharedString::from(
                    store::player_snapshot()
                        .current_track
                        .map(|t| t.artist_display())
                        .unwrap_or_default(),
                )
            },
            || {
                SharedString::from(
                    store::player_snapshot()
                        .current_track
                        .map(|t| t.fallback_monogram())
                        .unwrap_or_else(|| "♪".into()),
                )
            },
            || SharedString::from(store::player_snapshot().state.name()),
            || {
                let snap = store::player_snapshot();
                if snap.duration_ms > 0 {
                    (snap.position_ms as f32 / snap.duration_ms as f32) * 100.0
                } else {
                    0.0
                }
            },
            || store::player_snapshot().state.is_playing(),
            || store::set_tab(AppTab::NowPlaying),
            store::toggle_play_pause,
            store::next_track,
        )
    })
}

fn playlist_monogram(title: &str) -> String {
    title
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "♫".into())
}

fn sidebar_playlist_row(pl: SidebarPlaylist, collapsed: bool) -> impl IntoElement {
    let is_liked = pl.is_liked_auto;
    let id = pl.id.clone();
    let title_str = pl.title.clone();
    let subtitle_str = pl.subtitle.clone();
    let art_url = pl.artwork_url.clone();
    let mono = playlist_monogram(&title_str);

    button()
        .accessibility_label(title_str.clone())
        .w_full()
        .min_h(px(48.0))
        .flex_row()
        .items_center()
        .when(collapsed, |b| b.justify_center().px_2().py_1())
        .when(!collapsed, |b| b.gap_2p5().px_2().py_1p5())
        .rounded(radius_card)
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.76))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(move || {
            if is_liked {
                store::set_library_filter(LibraryFilter::LikedSongs);
                store::set_tab(AppTab::Library);
            } else {
                store::open_collection(
                    id.clone(),
                    title_str.clone(),
                    subtitle_str.clone(),
                    art_url.clone(),
                );
            }
        })
        .child(
            view()
                .w(px(36.0))
                .h(px(36.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .when(is_liked, |v| v.child(liked_music_tile_svg(36.0)))
                .when(!is_liked, |v| {
                    v.child(artwork_box(pl.artwork_url, mono, 36.0, 6.0))
                }),
        )
        .when(!collapsed, |b| {
            b.child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(
                        text(pl.title)
                            .number_of_lines(1)
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(pl.subtitle)
                            .number_of_lines(1)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    ),
            )
        })
}

fn shortcut_legend_row(keys: &'static str, action: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            text(action)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .px_2()
                .py_0p5()
                .rounded(px(6.0))
                .bg(pill_glass_surface)
                .border_1()
                .border_color(glass_hairline)
                .child(
                    text(keys)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(move || theme().foreground),
                ),
        )
}

fn keyboard_shortcuts_popover() -> impl IntoElement {
    popover()
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(8.0))
        .margin(px(12.0))
        .popup_style(|s| {
            s.rounded(radius_panel)
                .backdrop_blur(px(motion::GLASS_BLUR_OVERLAY))
                .bg(frosted_card_surface)
                .transition_colors()
                .duration(ui_palette_fade_ms)
                .ease_out()
                .border_1()
                .border_color(glass_hairline)
                .border_t_color(glass_specular_hairline)
                .shadow_2xl()
        })
        .trigger(
            button()
                .test_id("shortcuts-help-btn")
                .accessibility_label("Keyboard Shortcuts")
                .w(px(34.0))
                .h(px(34.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(pill_glass_surface)
                .border_1()
                .border_color(glass_hairline)
                .transition()
                .duration(shell_transition_ms)
                .ease_out()
                .hover(|s| s.bg(pill_glass_hover))
                .active(|s| s.scale(shell_press_scale))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon(IconKind::HelpCircle, 16.0, move || theme().foreground)),
        )
        .child(
            view()
                .test_id("shortcuts-popover")
                .w(px(288.0))
                .p_3p5()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(icon(IconKind::HelpCircle, 15.0, move || theme().primary))
                        .child(
                            text("Keyboard Shortcuts")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .children(GLOBAL_SHORTCUT_GROUPS.iter().map(|group| {
                    view()
                        .gap_1p5()
                        .child(view().h(px(1.0)).w_full().bg(glass_hairline))
                        .child(eyebrow_label(group.title))
                        .children(
                            group
                                .items
                                .iter()
                                .map(|(keys, action)| shortcut_legend_row(keys, action)),
                        )
                })),
        )
}

fn desktop_sidebar() -> impl IntoElement {
    let collapsed = store::sidebar_collapsed;
    let playlists_memo = computed(store::sidebar_playlists);

    view()
        .test_id("desktop-sidebar")
        .w(move || if collapsed() { px(72.0) } else { px(236.0) })
        .h_full()
        .p_3()
        .when(cfg!(target_os = "macos"), |v| v.pt(px(40.0)))
        .gap_1()
        .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
        .backdrop_material(BackdropMaterial::Thin)
        .glass_effect(nsh_core::GlassEffect::Regular)
        .bg(frosted_sidebar_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_r_1()
        .border_color(glass_hairline)
        // Top header row: Hamburger menu toggle + Raag emblem + "Raag" wordmark
        .child(
            view()
                .flex_row()
                .items_center()
                .py_1p5()
                .mb_2()
                .style_when(collapsed, |s| s.justify_center())
                .style_when(move || !collapsed(), |s| s.gap_2p5().px_1())
                .child(
                    button()
                        .test_id("sidebar-toggle")
                        .accessibility_label("Toggle Sidebar")
                        .w(px(36.0))
                        .h(px(36.0))
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .transition()
                        .duration(shell_transition_ms)
                        .ease_out()
                        .hover(|s| s.bg(pill_glass_hover))
                        .active(|s| s.scale(shell_press_scale))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .on_press_down(mark_pointer_interaction)
                        .on_press(store::toggle_sidebar)
                        .child(icon(IconKind::Menu, 18.0, move || theme().foreground)),
                )
                .child(when(
                    move || !collapsed(),
                    || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(raag_brand_icon(24.0))
                            .child(
                                text("Raag")
                                    .min_w(px(64.0))
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                    },
                )),
        )
        // Mode Switcher (`Video | Music`)
        .child(
            when(
                move || !collapsed(),
                || view().mb_2().child(mode_switcher_segmented(false)),
            )
            .otherwise(|| {
                button()
                    .test_id("mode-switch-compact")
                    .accessibility_label("Switch Video or Music mode")
                    .w_full()
                    .h(px(36.0))
                    .mb_2()
                    .items_center()
                    .justify_center()
                    .rounded(radius_card)
                    .bg(pill_glass_surface)
                    .border_1()
                    .border_color(glass_hairline)
                    .hover(|s| s.bg(pill_glass_hover))
                    .on_press(|| {
                        let next = if store::app_mode() == AppMode::Video {
                            AppMode::Music
                        } else {
                            AppMode::Video
                        };
                        store::set_app_mode(next);
                    })
                    .child(reactive_icon(
                        || {
                            if store::app_mode() == AppMode::Video {
                                IconKind::Video
                            } else {
                                IconKind::Headphones
                            }
                        },
                        16.0,
                        move || theme().primary,
                    ))
            }),
        )
        // Mode-aware primary navigation
        .child(
            when(
                || store::app_mode() == AppMode::Video,
                || {
                    view()
                        .gap_1()
                        .child(desktop_video_nav_item(
                            VideoTab::VideoHome,
                            "Home",
                            IconKind::Home,
                        ))
                        .child(desktop_video_nav_item(
                            VideoTab::Subscriptions,
                            "Subscriptions",
                            IconKind::Tv,
                        ))
                        .child(desktop_video_nav_item(
                            VideoTab::Shorts,
                            "Shorts",
                            IconKind::Zap,
                        ))
                        .child(desktop_video_nav_item(
                            VideoTab::Trending,
                            "Trending",
                            IconKind::Flame,
                        ))
                        .child(desktop_video_nav_item(
                            VideoTab::VideoLibrary,
                            "Library",
                            IconKind::Library,
                        ))
                },
            )
            .otherwise(|| {
                view()
                    .gap_1()
                    .child(desktop_nav_item(AppTab::Home, "Home", IconKind::Home))
                    .child(desktop_nav_item(
                        AppTab::Explore,
                        "Explore",
                        IconKind::Explore,
                    ))
                    .child(desktop_nav_item(
                        AppTab::Library,
                        "Library",
                        IconKind::Library,
                    ))
                    .child(desktop_nav_item(
                        AppTab::ListenTogether,
                        "Listen together",
                        IconKind::ListenTogether,
                    ))
            }),
        )
        // Divider + Subscriptions (Video mode) or Playlists (Music mode)
        .child(view().h(px(1.0)).w_full().bg(glass_hairline).my_2())
        .child(when(
            move || !collapsed(),
            || {
                view().px_3().pb_1().child(eyebrow_label(move || {
                    if store::app_mode() == AppMode::Video {
                        SharedString::from("Subscriptions")
                    } else {
                        SharedString::from("Playlists")
                    }
                }))
            },
        ))
        // Independently scrollable Subscriptions / Playlists list
        .child(scroll().flex_1().min_h(px(0.0)).child(dynamic(move || {
            let is_collapsed = collapsed();
            if store::app_mode() == AppMode::Video {
                let subs = store::video_subscriptions();
                return view()
                    .gap_0p5()
                    .children(subs.into_iter().map(move |sub| {
                        let cid = sub.channel_id.clone();
                        let name = sub.name.clone();
                        button()
                            .accessibility_label(format!("Open channel {}", name))
                            .w_full()
                            .min_h(px(44.0))
                            .flex_row()
                            .items_center()
                            .when(is_collapsed, |b| b.justify_center().px_2().py_1())
                            .when(!is_collapsed, |b| b.gap_2p5().px_2().py_1p5())
                            .rounded(radius_card)
                            .hover(|s| s.bg(pill_glass_surface))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || store::open_channel(cid.clone()))
                            .child(channel_avatar(name.clone(), sub.avatar_url, 30.0))
                            .when(!is_collapsed, |b| {
                                b.child(
                                    text(name)
                                        .flex_1()
                                        .number_of_lines(1)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                            })
                    }))
                    .into_element();
            }
            let list = playlists_memo.get();
            view()
                .gap_0p5()
                .children(
                    list.into_iter()
                        .map(move |pl| sidebar_playlist_row(pl, is_collapsed)),
                )
                .into_element()
        })))
        // Bottom-pinned Settings item
        .child(view().h(px(1.0)).w_full().bg(glass_hairline).my_1())
        .child(
            button()
                .test_id("nav-settings")
                .selected(move || store::active_tab() == AppTab::Settings)
                .accessibility_label("Settings")
                .on_press(store::open_settings_from_any_mode)
                .w_full()
                .h(px(40.0))
                .flex_row()
                .items_center()
                .style_when(collapsed, |s| s.justify_center().px_2())
                .style_when(move || !collapsed(), |s| s.gap_3().px_3())
                .rounded(radius_card)
                .style_when(
                    move || store::active_tab() == AppTab::Settings,
                    |s| {
                        s.bg(sidebar_active_surface)
                            .border_1()
                            .border_color(glass_hairline)
                    },
                )
                .hover(|s| s.bg(pill_glass_surface))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon(IconKind::Settings, 18.0, move || {
                    if store::active_tab() == AppTab::Settings {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(when(
                    move || !collapsed(),
                    || {
                        text("Settings")
                            .flex_1()
                            .number_of_lines(1)
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if store::active_tab() == AppTab::Settings {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            })
                    },
                )),
        )
}

fn search_suggestions_dropdown(header_query: Signal<String>) -> impl IntoElement {
    let show_dropdown = move || store::search_dropdown_open();

    when(show_dropdown, move || {
        view()
            .test_id("search-suggestions-dropdown")
            .absolute()
            .top(px(46.0))
            .left_0()
            .right_0()
            .z_index(40)
            .p_2()
            .gap_1()
            .rounded(radius_panel)
            .backdrop_blur(px(motion::GLASS_BLUR_OVERLAY))
            .backdrop_material(BackdropMaterial::Regular)
            .bg(move || theme().popover)
            .border_1()
            .border_color(glass_hairline)
            .border_t_color(glass_specular_hairline)
            .shadow_2xl()
            .child(dynamic(move || {
                let q = header_query.get();
                let trimmed = q.trim();
                let live_suggs = store::search_suggestions();

                let mut items: Vec<String> = if !live_suggs.is_empty() {
                    live_suggs
                } else if trimmed.is_empty() {
                    vec![
                        "Midnight Raga".to_owned(),
                        "A.R. Rahman".to_owned(),
                        "Monsoon Synth".to_owned(),
                        "Lo-Fi Chill Beats".to_owned(),
                        "Indian Indie Acoustics".to_owned(),
                    ]
                } else {
                    let ql = trimmed.to_lowercase();
                    let mut matches: Vec<String> = store::all_library_songs()
                        .into_iter()
                        .filter_map(|t| {
                            if t.title.to_lowercase().contains(&ql) {
                                Some(t.title)
                            } else if t.artist_display().to_lowercase().contains(&ql) {
                                Some(t.artist_display())
                            } else {
                                None
                            }
                        })
                        .collect();
                    matches.sort();
                    matches.dedup();
                    if matches.is_empty() {
                        matches.push(trimmed.to_owned());
                    }
                    matches.into_iter().take(6).collect()
                };

                if items.is_empty() {
                    items.push("Midnight Raga".to_owned());
                }

                let ql = trimmed.to_lowercase();
                let entity_tracks: Vec<resonance_contract::Track> = store::all_library_songs()
                    .into_iter()
                    .filter(|t| {
                        ql.is_empty()
                            || t.title.to_lowercase().contains(&ql)
                            || t.artist_display().to_lowercase().contains(&ql)
                    })
                    .take(3)
                    .collect();

                let mut list_col =
                    view()
                        .gap_0p5()
                        .children(items.into_iter().take(5).map(move |suggestion| {
                            let s_click = suggestion.clone();
                            let s_label = suggestion.clone();
                            button()
                                .accessibility_label(s_label)
                                .w_full()
                                .min_h(px(36.0))
                                .px_3()
                                .flex_row()
                                .items_center()
                                .gap_2p5()
                                .rounded(radius_card)
                                .hover(|s| s.bg(pill_glass_hover))
                                .active(|s| s.opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || {
                                    header_query.set(s_click.clone());
                                    store::set_search_dropdown_open(false);
                                    store::run_search(&s_click);
                                    store::set_tab(AppTab::Search);
                                })
                                .child(icon(IconKind::Search, 14.0, move || {
                                    theme().muted_foreground
                                }))
                                .child(
                                    text(suggestion)
                                        .flex_1()
                                        .number_of_lines(1)
                                        .text_sm()
                                        .text_color(move || theme().foreground),
                                )
                        }));

                if !entity_tracks.is_empty() {
                    list_col = list_col
                        .child(view().h(px(1.0)).w_full().bg(glass_hairline).my_1())
                        .children(entity_tracks.into_iter().enumerate().map(|(idx, track)| {
                            let is_artist_row = idx == 0 && !track.artists.is_empty();
                            let artist_name = track.artist_display();
                            let artist_id = track
                                .artists
                                .first()
                                .and_then(|a| a.id.clone())
                                .unwrap_or_else(|| format!("UC_{artist_name}"));
                            let mono = if is_artist_row {
                                artist_name
                                    .chars()
                                    .find(|c| c.is_alphanumeric())
                                    .map(|c| c.to_uppercase().to_string())
                                    .unwrap_or_else(|| "♪".into())
                            } else {
                                track.fallback_monogram()
                            };
                            let art_url = track.artwork_url.clone();
                            let title = if is_artist_row {
                                artist_name.clone()
                            } else {
                                track.title.clone()
                            };
                            let subtitle = if is_artist_row {
                                "Artist".to_owned()
                            } else {
                                format!("Song • {artist_name}")
                            };
                            let t_play = track.clone();
                            let a11y = title.clone();

                            button()
                                .accessibility_label(a11y)
                                .w_full()
                                .min_h(px(46.0))
                                .px_2p5()
                                .py_1()
                                .flex_row()
                                .items_center()
                                .gap_2p5()
                                .rounded(radius_card)
                                .hover(|s| s.bg(pill_glass_hover))
                                .active(|s| s.opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(move || {
                                    store::set_search_dropdown_open(false);
                                    if is_artist_row {
                                        store::open_artist_entity(artist_id.clone());
                                    } else {
                                        store::play_track(t_play.clone());
                                    }
                                })
                                .child(artwork_box(
                                    art_url,
                                    mono,
                                    34.0,
                                    if is_artist_row { 17.0 } else { 6.0 },
                                ))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .gap_0p5()
                                        .child(
                                            text(title)
                                                .number_of_lines(1)
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(subtitle)
                                                .number_of_lines(1)
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                        }));
                }

                list_col.into_element()
            }))
    })
}

fn desktop_top_header() -> impl IntoElement {
    let header_query = signal(store::search_query());
    effect(move || {
        let store_q = store::search_query();
        if header_query.get_untracked().trim() != store_q {
            header_query.set(store_q);
        }
    });

    when(
        move || store::active_tab() != AppTab::NowPlaying,
        move || {
            view()
                .sticky()
                .top_0()
                .z_index(20)
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .px_6()
                .py_3()
                .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
                .backdrop_material(BackdropMaterial::Thin)
                .glass_effect(nsh_core::GlassEffect::Regular)
                .bg(frosted_header_surface)
                .transition_colors()
                .duration(ui_palette_fade_ms)
                .ease_out()
                // Left: Back / Forward / Refresh circular ghost buttons
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            button()
                                .accessibility_label("Go Back")
                                .w(px(34.0))
                                .h(px(34.0))
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .transition()
                                .duration(shell_transition_ms)
                                .ease_out()
                                .hover(|s| s.bg(pill_glass_hover))
                                .active(|s| s.scale(shell_press_scale).opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::go_back)
                                .child(icon(IconKind::ChevronLeft, 18.0, move || {
                                    if store::can_go_back() {
                                        theme().foreground
                                    } else {
                                        theme().muted_foreground
                                    }
                                })),
                        )
                        .child(
                            button()
                                .accessibility_label("Go Forward")
                                .w(px(34.0))
                                .h(px(34.0))
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .transition()
                                .duration(shell_transition_ms)
                                .ease_out()
                                .hover(|s| s.bg(pill_glass_hover))
                                .active(|s| s.scale(shell_press_scale).opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::go_forward)
                                .child(icon(IconKind::ChevronRight, 18.0, move || {
                                    if store::can_go_forward() {
                                        theme().foreground
                                    } else {
                                        theme().muted_foreground
                                    }
                                })),
                        )
                        .child(svg_icon_button(
                            IconKind::Refresh,
                            16.0,
                            34.0,
                            "Refresh Home",
                            true,
                            move || theme().muted_foreground,
                            || {
                                if store::app_mode() == AppMode::Video {
                                    store::load_video_home();
                                } else {
                                    store::refresh_home();
                                }
                            },
                        )),
                )
                // Center: Pill-shaped search bar + floating live suggestions dropdown
                .child(
                    view().flex_1().min_w(px(0.0)).items_center().child(
                        view()
                            .relative()
                            .w_full()
                            .max_w(px(520.0))
                            .child(
                                view()
                                    .w_full()
                                    .h(px(40.0))
                                    .px_3()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .rounded(radius_pill)
                                    .bg(move || {
                                        if store::search_dropdown_open() {
                                            pill_glass_hover()
                                        } else {
                                            pill_glass_surface()
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .child(
                                        button()
                                            .test_id("nav-search")
                                            .accessibility_label("Open Search")
                                            .w(px(28.0))
                                            .h(px(28.0))
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .transition()
                                            .duration(shell_transition_ms)
                                            .ease_out()
                                            .hover(|s| s.bg(pill_glass_hover))
                                            .active(|s| s.scale(shell_press_scale))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || {
                                                store::set_search_dropdown_open(false);
                                                let q = header_query.get_untracked();
                                                if store::app_mode() == AppMode::Video {
                                                    store::set_video_search_query(q);
                                                    store::submit_video_search();
                                                } else {
                                                    store::run_search(&q);
                                                    store::set_tab(AppTab::Search);
                                                }
                                            })
                                            .child(icon(IconKind::Search, 16.0, move || {
                                                theme().muted_foreground
                                            })),
                                    )
                                    .child(
                                        input()
                                            .test_id("header-search-input")
                                            .value(move || header_query.get())
                                            .on_focus(|| {
                                                crate::ui::controls::set_text_input_focused(true);
                                                if store::app_mode() == AppMode::Music {
                                                    store::set_search_dropdown_open(true);
                                                }
                                            })
                                            .on_blur(|| {
                                                crate::ui::controls::set_text_input_focused(false);
                                            })
                                            .on_change(move |txt: &str| {
                                                header_query.set(txt.to_owned());
                                                if store::app_mode() == AppMode::Video {
                                                    store::set_video_search_query(txt);
                                                    if !txt.trim().is_empty()
                                                        && store::active_video_tab()
                                                            != VideoTab::VideoSearch
                                                    {
                                                        store::set_video_tab(VideoTab::VideoSearch);
                                                    }
                                                } else {
                                                    store::fetch_search_suggestions(txt);
                                                    store::set_search_dropdown_open(true);
                                                    store::run_search(txt);
                                                    if !txt.trim().is_empty()
                                                        && store::active_tab() != AppTab::Search
                                                    {
                                                        store::set_tab(AppTab::Search);
                                                    }
                                                }
                                            })
                                            .on_submit(move |txt: &str| {
                                                header_query.set(txt.to_owned());
                                                store::set_search_dropdown_open(false);
                                                if store::app_mode() == AppMode::Video {
                                                    store::set_video_search_query(txt);
                                                    store::submit_video_search();
                                                } else {
                                                    store::run_search(txt);
                                                    store::set_tab(AppTab::Search);
                                                }
                                            })
                                            .placeholder("Search videos, songs, channels, artists")
                                            .placeholder_color(|| color(theme().muted_foreground))
                                            .caret_color(|| color(theme().primary))
                                            .return_key_type(ReturnKeyType::Search)
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_sm()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(when(
                                        move || !header_query.get().trim().is_empty(),
                                        move || {
                                            svg_icon_button(
                                                IconKind::Close,
                                                15.0,
                                                28.0,
                                                "Clear Search",
                                                true,
                                                move || theme().muted_foreground,
                                                move || {
                                                    header_query.set(String::new());
                                                    store::set_search_dropdown_open(false);
                                                    if store::app_mode() == AppMode::Video {
                                                        store::set_video_search_query("");
                                                    } else {
                                                        store::run_search("");
                                                    }
                                                },
                                            )
                                        },
                                    ))
                                    .child(when(
                                        move || header_query.get().trim().is_empty(),
                                        || {
                                            view()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(5.0))
                                                .bg(pill_glass_surface)
                                                .border_1()
                                                .border_color(glass_hairline)
                                                .accessibility_elements_hidden(true)
                                                .child(
                                                    text(search_shortcut_badge())
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                )
                                        },
                                    )),
                            )
                            .child(search_suggestions_dropdown(header_query)),
                    ),
                )
                // Right: Keyboard Shortcuts `?` Popover + Circular User Profile Avatar -> Settings > Account
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(keyboard_shortcuts_popover())
                        .child(
                            button()
                                .test_id("nav-account-avatar")
                                .accessibility_label("Account & Settings")
                                .rounded_full()
                                .transition()
                                .duration(shell_transition_ms)
                                .ease_out()
                                .hover(|s| s.opacity(0.88))
                                .active(|s| s.scale(shell_press_scale).opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::open_settings_account)
                                .child(
                                    view()
                                        .w(px(34.0))
                                        .h(px(34.0))
                                        .rounded_full()
                                        .bg(move || theme().primary)
                                        .border_1()
                                        .border_color(glass_hairline)
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .child(
                                            text(move || {
                                                let (signed_in, acct) = store::auth_info();
                                                let source = if signed_in {
                                                    acct.unwrap_or_else(|| "Raag User".into())
                                                } else {
                                                    "Raag".into()
                                                };
                                                let mut chars =
                                                    source.chars().filter(|c| c.is_alphanumeric());
                                                let initials: String = chars
                                                    .by_ref()
                                                    .take(1)
                                                    .flat_map(|c| c.to_uppercase())
                                                    .collect();
                                                SharedString::from(if initials.is_empty() {
                                                    "R".to_owned()
                                                } else {
                                                    initials
                                                })
                                            })
                                            .number_of_lines(1)
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(color_on_cover),
                                        ),
                                ),
                        ),
                )
        },
    )
}

fn desktop_side_panel() -> impl IntoElement {
    // Allow right-hand `Up next` drawer to open on Home/Explore/Library/NowPlaying (matching 07_now_playing_02_queue.png!)
    let show_panel = move || {
        is_desktop_panel_visible()
            && store::desktop_side_panel_open()
            && !matches!(store::active_tab(), AppTab::Queue | AppTab::Lyrics)
    };
    let is_queue = move || store::desktop_side_panel() == DesktopSidePanel::Queue;
    let is_lyrics = move || store::desktop_side_panel() == DesktopSidePanel::Lyrics;
    let is_related = move || store::desktop_side_panel() == DesktopSidePanel::Related;

    when(show_panel, move || {
        let reduced = store::reduced_motion();
        let from_keyboard = last_interaction_was_keyboard();
        let enter_opacity = animated_value(if from_keyboard { 1.0 } else { 0.0 });
        let enter_x = animated_value(if reduced || from_keyboard { 0.0 } else { 14.0 });
        if !from_keyboard {
            enter_opacity.timing(
                1.0,
                motion::crossfade_ms(motion::PANEL_ENTER_MS, reduced),
                Easing::EaseOut,
            );
            if !reduced {
                enter_x.timing(0.0, motion::PANEL_ENTER_MS, Easing::EaseOut);
            }
        }

        view()
            .test_id("desktop-side-panel")
            .bind_opacity(&enter_opacity)
            .bind_translate_x(&enter_x)
            .z_index(30)
            .w(px(344.0))
            .h_full()
            .p_3()
            .gap_3()
            .backdrop_blur(px(motion::GLASS_BLUR_OVERLAY))
            .backdrop_material(BackdropMaterial::Regular)
            .glass_effect(nsh_core::GlassEffect::Regular)
            .bg(frosted_drawer_surface)
            .transition_colors()
            .duration(ui_palette_fade_ms)
            .ease_out()
            .border_l_1()
            .border_color(glass_hairline)
            // Top bar: "Up next" title + Save to Playlist, Clear Queue, Close buttons
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_1()
                    .gap_2()
                    .child(
                        text(move || match store::desktop_side_panel() {
                            DesktopSidePanel::Queue => SharedString::from("Up Next"),
                            DesktopSidePanel::Lyrics => SharedString::from("Lyrics"),
                            DesktopSidePanel::Related => SharedString::from("Related"),
                        })
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(svg_icon_button(
                                IconKind::ListPlus,
                                15.0,
                                32.0,
                                "Save queue to playlist",
                                true,
                                move || theme().muted_foreground,
                                || {
                                    if let Some(track) = store::player_snapshot().current_track {
                                        store::open_add_to_playlist_sheet(track);
                                    }
                                },
                            ))
                            .child(svg_icon_button(
                                IconKind::Trash,
                                15.0,
                                32.0,
                                "Clear Up Next",
                                true,
                                move || theme().muted_foreground,
                                || {
                                    confirm_destructive(
                                        "Clear upcoming tracks?",
                                        "Remove all upcoming tracks from Up Next while keeping the current song playing.",
                                        "Clear Up Next",
                                        store::clear_up_next,
                                    );
                                },
                            ))
                            .child(svg_icon_button(
                                IconKind::Close,
                                15.0,
                                32.0,
                                "Close Side Panel",
                                true,
                                move || theme().muted_foreground,
                                move || {
                                    store::toggle_desktop_side_panel(store::desktop_side_panel());
                                },
                            )),
                    ),
            )
            // Compact segmented switcher (`Up Next` / `Synced Lyrics` / `Related`)
            .child(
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
                            .bg(sidebar_active_surface)
                    })
                    .accessibility_label("Side panel sections")
                    .child(
                        tab()
                            .test_id("side-panel-tab-queue")
                            .selected(is_queue)
                            .on_press(|| store::set_desktop_side_panel(DesktopSidePanel::Queue))
                            .flex_1()
                            .min_h(px(32.0))
                            .px_1()
                            .items_center()
                            .justify_center()
                            .rounded(radius_tab_inner)
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text("Up Next")
                                    .number_of_lines(1)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        if is_queue() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        tab()
                            .test_id("side-panel-tab-lyrics")
                            .selected(is_lyrics)
                            .on_press(|| store::set_desktop_side_panel(DesktopSidePanel::Lyrics))
                            .flex_1()
                            .min_h(px(32.0))
                            .px_1()
                            .items_center()
                            .justify_center()
                            .rounded(radius_tab_inner)
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text("Lyrics")
                                    .number_of_lines(1)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        if is_lyrics() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        tab()
                            .test_id("side-panel-tab-related")
                            .selected(is_related)
                            .on_press(|| store::set_desktop_side_panel(DesktopSidePanel::Related))
                            .flex_1()
                            .min_h(px(32.0))
                            .px_1()
                            .items_center()
                            .justify_center()
                            .rounded(radius_tab_inner)
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text("Related")
                                    .number_of_lines(1)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        if is_related() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    ),
            )
            // Body: Queue (with Autoplay similar songs toggle + duration column), Synced Lyrics, or Related
            .child(
                when(is_queue, || {
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .gap_2()
                        .child(setting_switch(
                            "Autoplay similar songs",
                            || store::player_snapshot().queue.autoplay_radio,
                            store::set_autoplay_radio,
                        ))
                        .child(
                            list(store::queue_len, move |at| {
                                let track = computed(move || store::queue_track_at(at.index()));
                                let active = move || {
                                    store::player_snapshot().queue.current_index == Some(at.index())
                                };
                                button()
                                    .w_full()
                                    .min_h(px(50.0))
                                    .px_2()
                                    .py_1p5()
                                    .rounded(radius_card)
                                    .style_when(active, |s| s.bg(sidebar_active_surface))
                                    .hover(|s| s.bg(pill_glass_surface))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || store::jump_queue(at.index()))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2p5()
                                            .w_full()
                                            .min_w(px(0.0))
                                            .child(side_panel_queue_artwork(track, active))
                                            .child(
                                                view()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .gap_0p5()
                                                    .child(
                                                        text(move || {
                                                            track.with(|t| {
                                                                SharedString::from(
                                                                    t.as_ref()
                                                                        .map(|x| x.title.clone())
                                                                        .unwrap_or_default(),
                                                                )
                                                            })
                                                        })
                                                        .number_of_lines(1)
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || {
                                                            if active() {
                                                                theme().primary
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        }),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            track.with(|t| {
                                                                SharedString::from(
                                                                    t.as_ref()
                                                                        .map(|x| x.artist_display())
                                                                        .unwrap_or_default(),
                                                                )
                                                            })
                                                        })
                                                        .number_of_lines(1)
                                                        .text_xs()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                text(move || {
                                                    track.with(|t| {
                                                        SharedString::from(
                                                            t.as_ref()
                                                                .map(|x| {
                                                                    resonance_contract::format_duration_ms(
                                                                        x.duration_ms,
                                                                    )
                                                                })
                                                                .unwrap_or_default(),
                                                        )
                                                    })
                                                })
                                                .text_xs()
                                                .tabular_nums()
                                                .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                            })
                            .keys(store::queue_ids)
                            .estimated_item_size(px(54.0))
                            .flex_1(),
                        )
                })
                .otherwise(move || {
                    when(is_lyrics, || {
                        list(
                            || store::current_lyrics().map(|d| d.lines.len()).unwrap_or(0),
                            move |at| {
                                let line = computed(move || {
                                    store::current_lyrics()
                                        .and_then(|d| d.lines.get(at.index()).cloned())
                                });
                                let active = move || {
                                    let pos = store::player_snapshot().position_ms;
                                    store::current_lyrics().and_then(|d| d.active_line_index(pos))
                                        == Some(at.index())
                                };
                                button()
                                    .w_full()
                                    .min_h(px(40.0))
                                    .px_3()
                                    .py_1p5()
                                    .rounded(radius_card)
                                    .style_when(active, |s| s.bg(sidebar_active_surface))
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || {
                                        if let Some(l) = line.get_untracked()
                                            && l.end_ms > 0
                                        {
                                            store::seek_ms(l.start_ms);
                                        }
                                    })
                                    .child(
                                        text(move || {
                                            line.with(|l| {
                                                SharedString::from(
                                                    l.as_ref()
                                                        .map(|x| x.text.clone())
                                                        .unwrap_or_default(),
                                                )
                                            })
                                        })
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if active() {
                                                theme().foreground
                                            } else {
                                                color_lyric_inactive()
                                            }
                                        }),
                                    )
                            },
                        )
                        .keys(|| {
                            store::current_lyrics()
                                .map(|d| {
                                    (0..d.lines.len())
                                        .map(|i| SharedString::from(format!("side-lyric-{i}")))
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default()
                        })
                        .estimated_item_size(px(44.0))
                        .flex_1()
                    })
                    .otherwise(|| {
                        scroll().flex_1().min_h(px(0.0)).child(dynamic(|| {
                            let items = store::related_tracks();
                            if items.is_empty() {
                                return view()
                                    .p_4()
                                    .gap_2()
                                    .child(
                                        text("You might also like")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text("Play a track to see similar songs and mixes.")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .into_element();
                            }
                            view()
                                .gap_1()
                                .child(
                                    text("You might also like")
                                        .px_2()
                                        .pb_1()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .children(items.into_iter().map(|t| {
                                    let t_play = t.clone();
                                    let t_next = t.clone();
                                    let mono = t.fallback_monogram();
                                    let art_url = t.artwork_url.clone();
                                    let title = t.title.clone();
                                    let artist = t.artist_display();
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .px_2()
                                        .py_1p5()
                                        .rounded(radius_card)
                                        .hover(|s| s.bg(pill_glass_surface))
                                        .child(
                                            button()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .min_h(px(44.0))
                                                .flex_row()
                                                .items_center()
                                                .gap_2p5()
                                                .rounded(move || theme().radius)
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .on_press(move || store::play_track(t_play.clone()))
                                                .child(artwork_box(art_url, mono, 38.0, 6.0))
                                                .child(
                                                    view()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .gap_0p5()
                                                        .child(
                                                            text(title)
                                                                .number_of_lines(1)
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                        )
                                                        .child(
                                                            text(artist)
                                                                .number_of_lines(1)
                                                                .text_xs()
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        ),
                                                ),
                                        )
                                        .child(svg_icon_button(
                                            IconKind::Plus,
                                            14.0,
                                            32.0,
                                            "Play Next",
                                            true,
                                            move || theme().muted_foreground,
                                            move || store::play_next(t_next.clone()),
                                        ))
                                }))
                                .into_element()
                        }))
                    })
                }),
            )
    })
}

fn mobile_top_header() -> impl IntoElement {
    when(
        move || store::active_tab() != AppTab::NowPlaying,
        || {
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px_4()
                .py_1p5()
                .backdrop_blur(px(motion::GLASS_BLUR_SIDEBAR))
                .bg(frosted_header_surface)
                .transition_colors()
                .duration(ui_palette_fade_ms)
                .ease_out()
                .border_b_1()
                .border_color(glass_hairline)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_2()
                        .child(raag_brand_icon(22.0))
                        .child(
                            text("Raag")
                                .number_of_lines(1)
                                .min_w(px(56.0))
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(mode_switcher_segmented(true))
                        .child(when(
                            || store::app_mode() == AppMode::Video,
                            || {
                                button()
                                    .test_id("nav-video-search-top")
                                    .accessibility_label("Search Videos")
                                    .w(px(MOBILE_MIN_TOUCH_TARGET))
                                    .h(px(MOBILE_MIN_TOUCH_TARGET))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(|| store::set_video_tab(VideoTab::VideoSearch))
                                    .child(icon(IconKind::Search, 20.0, move || theme().foreground))
                            },
                        ))
                        .child(when(
                            || store::app_mode() == AppMode::Music,
                            || {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        button()
                                            .test_id("nav-rooms")
                                            .selected(move || {
                                                store::active_tab() == AppTab::ListenTogether
                                            })
                                            .accessibility_label("Listen together")
                                            .w(px(MOBILE_MIN_TOUCH_TARGET))
                                            .h(px(MOBILE_MIN_TOUCH_TARGET))
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap_0p5()
                                            .rounded_full()
                                            .style_when(
                                                move || {
                                                    store::active_tab() == AppTab::ListenTogether
                                                },
                                                |s| s.bg(sidebar_active_surface),
                                            )
                                            .hover(|s| s.bg(pill_glass_hover))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(|| store::set_tab(AppTab::ListenTogether))
                                            .child(icon(
                                                IconKind::ListenTogether,
                                                20.0,
                                                move || {
                                                    if store::active_tab() == AppTab::ListenTogether
                                                    {
                                                        theme().primary
                                                    } else {
                                                        theme().foreground
                                                    }
                                                },
                                            ))
                                            .child(active_state_dot(move || {
                                                store::active_tab() == AppTab::ListenTogether
                                            })),
                                    )
                                    .child(
                                        button()
                                            .test_id("nav-queue")
                                            .selected(move || store::active_tab() == AppTab::Queue)
                                            .accessibility_label("Queue")
                                            .w(px(MOBILE_MIN_TOUCH_TARGET))
                                            .h(px(MOBILE_MIN_TOUCH_TARGET))
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap_0p5()
                                            .rounded_full()
                                            .style_when(
                                                move || store::active_tab() == AppTab::Queue,
                                                |s| s.bg(sidebar_active_surface),
                                            )
                                            .hover(|s| s.bg(pill_glass_hover))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(|| store::set_tab(AppTab::Queue))
                                            .child(icon(IconKind::Queue, 20.0, move || {
                                                if store::active_tab() == AppTab::Queue {
                                                    theme().primary
                                                } else {
                                                    theme().foreground
                                                }
                                            }))
                                            .child(active_state_dot(move || {
                                                store::active_tab() == AppTab::Queue
                                            })),
                                    )
                            },
                        ))
                        .child(
                            button()
                                .test_id("nav-settings")
                                .selected(move || store::active_tab() == AppTab::Settings)
                                .accessibility_label("Settings")
                                .w(px(MOBILE_MIN_TOUCH_TARGET))
                                .h(px(MOBILE_MIN_TOUCH_TARGET))
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap_0p5()
                                .rounded_full()
                                .style_when(
                                    move || store::active_tab() == AppTab::Settings,
                                    |s| s.bg(sidebar_active_surface),
                                )
                                .hover(|s| s.bg(pill_glass_hover))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::open_settings_from_any_mode)
                                .child(icon(IconKind::Settings, 20.0, move || {
                                    if store::active_tab() == AppTab::Settings {
                                        theme().primary
                                    } else {
                                        theme().foreground
                                    }
                                }))
                                .child(active_state_dot(move || {
                                    store::active_tab() == AppTab::Settings
                                })),
                        ),
                )
        },
    )
}

fn mobile_bottom_nav() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_around()
        .px_2()
        .pt_1()
        .pb_safe_area_plus(px(4.0))
        .backdrop_blur(px(motion::GLASS_BLUR_BAR))
        .backdrop_material(BackdropMaterial::Chrome)
        .bg(frosted_bar_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_t_1()
        .border_color(glass_hairline)
        .child(
            when(
                || store::app_mode() == AppMode::Video,
                || {
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .justify_around()
                        .child(mobile_video_nav_item(
                            VideoTab::VideoHome,
                            "Home",
                            IconKind::Home,
                        ))
                        .child(mobile_video_nav_item(
                            VideoTab::Subscriptions,
                            "Subs",
                            IconKind::Tv,
                        ))
                        .child(mobile_video_nav_item(
                            VideoTab::Shorts,
                            "Shorts",
                            IconKind::Zap,
                        ))
                        .child(mobile_video_nav_item(
                            VideoTab::Trending,
                            "Trend",
                            IconKind::Flame,
                        ))
                        .child(mobile_video_nav_item(
                            VideoTab::VideoLibrary,
                            "Library",
                            IconKind::Library,
                        ))
                },
            )
            .otherwise(|| {
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .justify_around()
                    .child(mobile_nav_item(AppTab::Home, "Home", IconKind::Home))
                    .child(mobile_nav_item(
                        AppTab::Explore,
                        "Explore",
                        IconKind::Explore,
                    ))
                    .child(mobile_nav_item(AppTab::Search, "Search", IconKind::Search))
                    .child(mobile_nav_item(
                        AppTab::Library,
                        "Library",
                        IconKind::Library,
                    ))
            }),
        )
}

fn floating_miniplayer_overlay() -> impl IntoElement {
    let show = move || is_desktop_layout() && store::miniplayer_open();
    let is_playing = move || store::player_snapshot().state.is_playing();

    when(show, move || {
        view()
            .test_id("floating-miniplayer")
            .absolute()
            .right_5()
            .bottom(px(86.0))
            .z_index(45)
            .w(px(340.0))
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
            .shadow_2xl()
            .overflow_hidden()
            .child(
                view().w_full().h(px(2.0)).bg(move || theme().muted).child(
                    view()
                        .test_id("floating-miniplayer-progress-fill")
                        .h_full()
                        .w(move || {
                            let snap = store::player_snapshot();
                            let ratio = if snap.duration_ms > 0 {
                                (snap.position_ms as f32 / snap.duration_ms as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            percentage(ratio)
                        })
                        .bg(|| ambient_progress_color(store::active_ambient_palette()))
                        .transition_colors()
                        .duration(ui_palette_fade_ms)
                        .ease_out(),
                ),
            )
            .child(
                view()
                    .p_3()
                    .gap_2p5()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(dynamic(|| {
                                let snap = store::player_snapshot();
                                let art = snap
                                    .current_track
                                    .as_ref()
                                    .and_then(|t| t.artwork_url.clone());
                                let mono = snap
                                    .current_track
                                    .as_ref()
                                    .map(|t| t.fallback_monogram())
                                    .unwrap_or_else(|| "♪".into());
                                artwork_box(art, mono, 54.0, 8.0).into_element()
                            }))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_0p5()
                                    .child(
                                        text(move || {
                                            SharedString::from(
                                                store::player_snapshot()
                                                    .current_track
                                                    .map(|t| t.title)
                                                    .unwrap_or_else(|| "Nothing playing".into()),
                                            )
                                        })
                                        .number_of_lines(1)
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || {
                                            SharedString::from(
                                                store::player_snapshot()
                                                    .current_track
                                                    .map(|t| t.artist_display())
                                                    .unwrap_or_else(|| "Choose a track".into()),
                                            )
                                        })
                                        .number_of_lines(1)
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(svg_icon_button(
                                IconKind::ChevronUp,
                                15.0,
                                32.0,
                                "Expand Miniplayer",
                                true,
                                move || theme().muted_foreground,
                                || {
                                    store::set_miniplayer_open(false);
                                    store::set_tab(AppTab::NowPlaying);
                                },
                            ))
                            .child(svg_icon_button(
                                IconKind::Close,
                                15.0,
                                32.0,
                                "Close Miniplayer",
                                true,
                                move || theme().muted_foreground,
                                || store::set_miniplayer_open(false),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .pt_1()
                            .child(
                                text(move || {
                                    let snap = store::player_snapshot();
                                    SharedString::from(format!(
                                        "{} / {}",
                                        resonance_contract::format_duration_ms(snap.position_ms),
                                        resonance_contract::format_duration_ms(snap.duration_ms),
                                    ))
                                })
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(svg_icon_button(
                                        IconKind::SkipBack,
                                        16.0,
                                        32.0,
                                        "Previous Track",
                                        true,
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
                                            .w(px(36.0))
                                            .h(px(36.0))
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .bg(color_control)
                                            .transition()
                                            .duration(shell_transition_ms)
                                            .ease_out()
                                            .hover(|s| s.opacity(0.92))
                                            .active(|s| s.scale(shell_press_scale))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(store::toggle_play_pause)
                                            .child(reactive_icon(
                                                move || {
                                                    if is_playing() {
                                                        IconKind::Pause
                                                    } else {
                                                        IconKind::Play
                                                    }
                                                },
                                                16.0,
                                                color_control_fg,
                                            )),
                                    )
                                    .child(svg_icon_button(
                                        IconKind::SkipForward,
                                        16.0,
                                        32.0,
                                        "Next Track",
                                        true,
                                        move || theme().foreground,
                                        store::next_track,
                                    )),
                            ),
                    ),
            )
    })
}

fn desktop_volume_popover() -> impl IntoElement {
    let show = move || is_desktop_layout() && store::volume_popover_open();
    let is_muted = move || store::player_snapshot().volume <= 0.01;

    when(show, move || {
        view()
            .test_id("volume-popover")
            .absolute()
            .right(px(142.0))
            .bottom(px(78.0))
            .z_index(46)
            .w(px(224.0))
            .px_3()
            .py_2p5()
            .flex_row()
            .items_center()
            .gap_2p5()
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
            .shadow_2xl()
            .child(
                button()
                    .accessibility_label(move || {
                        Some(SharedString::from(if is_muted() {
                            "Unmute"
                        } else {
                            "Mute"
                        }))
                    })
                    .w(px(32.0))
                    .h(px(32.0))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(|s| s.bg(pill_glass_hover))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .on_press(store::toggle_mute)
                    .child(reactive_icon(
                        move || volume_icon_kind(store::player_snapshot().volume),
                        15.0,
                        move || {
                            if store::player_snapshot().volume > 1.0 {
                                color_player_accent()
                            } else {
                                theme().foreground
                            }
                        },
                    )),
            )
            .child(view().flex_1().child(volume_slider(
                || f64::from(store::player_snapshot().volume),
                store::set_volume,
            )))
            .child(
                text(move || {
                    let pct = (store::player_snapshot().volume * 100.0).round() as u32;
                    SharedString::from(format!("{pct}%"))
                })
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
    })
}

fn any_modal_open() -> bool {
    store::command_palette_open()
        || store::active_track_sheet().is_some()
        || store::add_to_playlist_track().is_some()
        || store::is_sleep_timer_sheet_open()
        || store::is_speed_sheet_open()
        || store::auth_sheet_open()
        || store::cast_sheet_open()
}

pub fn app_shell() -> impl IntoElement {
    let desktop = is_desktop_layout;

    view()
        .relative()
        .flex_1()
        .overflow_hidden()
        .bg(app_canvas_bg)
        // Full-window dynamic moving blurred-glass ambient backdrop (outside all virtual lists)
        .child(ambient_shell_backdrop())
        .child(
            view()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .accessibility_elements_hidden(any_modal_open)
                .child(
                    when(desktop, || {
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .flex_row()
                                    // Full-window Now Playing slides over the left sidebar (matching ytm-rs)
                                    .child(when(
                                        move || {
                                            store::app_mode() == AppMode::Video
                                                || store::active_tab() != AppTab::NowPlaying
                                        },
                                        desktop_sidebar,
                                    ))
                                    .child(
                                        view()
                                            .relative()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .min_h(px(0.0))
                                            .child(desktop_top_header())
                                            .child(dynamic(move || {
                                                updater_top_banner(
                                                    store::updater_available(),
                                                    Rc::new(store::open_settings_from_any_mode),
                                                    Rc::new(store::dismiss_updater_banner),
                                                )
                                                .into_element()
                                            }))
                                            .child(active_screen()),
                                    )
                                    .child(when(
                                        || store::app_mode() == AppMode::Music,
                                        desktop_side_panel,
                                    )),
                            )
                            .child(video_background_mini_bar())
                            .child(when(
                                || store::app_mode() == AppMode::Music,
                                desktop_player_bar,
                            ))
                    })
                    .otherwise(|| {
                        view()
                            .flex_1()
                            .pt_safe_area()
                            .child(mobile_top_header())
                            .child(active_screen())
                            .child(video_background_mini_bar())
                            .child(when(
                                || store::app_mode() == AppMode::Music,
                                persistent_mini_player,
                            ))
                            .child(mobile_bottom_nav())
                    }),
                ),
        )
        .child(status_toast())
        .child(floating_miniplayer_overlay())
        .child(desktop_volume_popover())
        .child(track_action_sheet())
        .child(add_to_playlist_sheet())
        .child(sleep_timer_sheet())
        .child(speed_sheet())
        .child(command_palette_sheet())
        .child(auth_sign_in_sheet(
            store::synced_signal(store::auth_sheet_open),
            store::synced_signal(|| store::settings_snapshot().tv_oauth_user_code),
            store::synced_signal(|| store::settings_snapshot().tv_oauth_verification_url),
            store::synced_signal(|| store::settings_snapshot().tv_oauth_expires_in_secs),
            AuthSignInCallbacks {
                on_close: Arc::new(store::close_auth_sheet),
                on_start_tv_oauth: Arc::new(store::start_tv_oauth),
                on_cancel_tv_oauth: Arc::new(store::cancel_tv_oauth),
                on_submit_cookies: Arc::new(|raw| {
                    store::sign_in_with_cookies(&raw);
                    store::close_auth_sheet();
                }),
            },
        ))
        .child(when(store::cast_sheet_open, || {
            modal_sheet_backdrop(
                "cast-picker-overlay",
                || store::set_cast_sheet_open(false),
                view().w_full().max_w(px(420.0)).child(dynamic(|| {
                    cast_picker_sheet(
                        store::cast_devices(),
                        store::cast_session(),
                        store::select_cast_device,
                        store::disconnect_cast,
                        store::set_cast_volume,
                        || store::set_cast_sheet_open(false),
                    )
                    .into_element()
                })),
            )
        }))
        .child(crate::platform::desktop_potoken::desktop_potoken_webview_host())
}
