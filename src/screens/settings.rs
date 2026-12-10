//! Dedicated Settings Screen matching `ytm-rs` (`06_settings_01_account_1.png` – `06_settings_08_about_2.png`):
//! - Left column (240px on Desktop, wrapping pill nav on Mobile):
//!   Bold `Settings` title, `Search settings` pill input, and 8 exact category tabs:
//!   `Account`, `Playback`, `Lyrics`, `Appearance`, `Connections`, `General`, `Keyboard shortcuts`, `About`
//! - Right column: Category heading + frosted translucent cards (`frosted_settings_card`)

use std::rc::Rc;

use nsh_base::{SliderValue, button, input, slider, theme};
use nsh_core::prelude::*;
use resonance_contract::{
    CredentialBackendKind, PoTokenHealthStatus, VideoSponsorCategory, VideoThemePreset,
};

use crate::screens::settings_updater_card::{UpdaterCardProps, settings_updater_card};
use crate::store::{self, AppearancePreset, SettingsSection, ThemeChoice};
use crate::ui::controls::{
    GLOBAL_SHORTCUT_GROUPS, confirm_destructive, destructive_button, diagnostics_badge,
    glass_pill_button, labeled_input, secondary_button, set_text_input_focused, setting_switch,
    setting_switch_with_description,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::text_format::{format_mb, pluralize, quote_term};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, PROSE_MAX_WIDTH, ambient_preset_preview_pair, color_on_cover,
    color_player_accent, color_status_ok, frosted_settings_card, glass_hairline, is_desktop_layout,
    pill_glass_hover, pill_glass_surface, radius_card, radius_inset, radius_pill,
    sidebar_active_surface, sponsor_segment_color, video_stage_bg,
};

fn backend_badge_label(kind: CredentialBackendKind) -> &'static str {
    match kind {
        CredentialBackendKind::OsKeyring => "OS Keychain",
        CredentialBackendKind::EncryptedFallbackFile => "Encrypted Vault",
        CredentialBackendKind::MemoryOnly => "Session Only",
    }
}

fn glass_card() -> View {
    view()
        .p_5()
        .gap_3p5()
        .rounded(radius_card)
        .bg(frosted_settings_card)
        .border_1()
        .border_color(glass_hairline)
}

fn setting_info_row(
    title: &'static str,
    description: &'static str,
    value: &'static str,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_0p5()
                .child(
                    text(title)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(description)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            text(value)
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
}

fn shortcut_row(action: &'static str, keys: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            text(action)
                .flex_1()
                .text_sm()
                .text_color(move || theme().foreground),
        )
        .child(
            view()
                .px_2p5()
                .py_1()
                .rounded(move || theme().radius)
                .bg(pill_glass_surface)
                .border_1()
                .border_color(glass_hairline)
                .child(
                    text(keys)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        )
}

// ── 1. Account Section ──────────────────────────────────────────────────────

fn account_card(cookie_draft: Signal<String>) -> impl IntoElement {
    let show_cookie_fallback = signal(false);
    glass_card()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(200.0))
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(move || {
                                        let (signed_in, acct) = store::auth_info();
                                        if signed_in {
                                            SharedString::from(
                                                acct.unwrap_or_else(|| "Google Account".into()),
                                            )
                                        } else {
                                            SharedString::from("YouTube Music Account")
                                        }
                                    })
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                )
                                .child(
                                    view()
                                        .flex_shrink_0()
                                        .min_w(px(88.0))
                                        .px_2p5()
                                        .py_0p5()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(pill_glass_surface)
                                        .child(
                                            text(move || {
                                                if store::auth_info().0 {
                                                    if store::account_profile()
                                                        .is_some_and(|p| p.is_premium)
                                                    {
                                                        SharedString::from("Premium")
                                                    } else {
                                                        SharedString::from("Connected")
                                                    }
                                                } else {
                                                    SharedString::from("Anonymous")
                                                }
                                            })
                                            .number_of_lines(1)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if store::auth_info().0 {
                                                    color_status_ok()
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                        ),
                                ),
                        )
                        .child(
                            text(move || {
                                let (signed_in, _) = store::auth_info();
                                let status = store::auth_backend_status();
                                if signed_in {
                                    SharedString::from(format!(
                                        "Signed in with Google. Your home feed, library, and likes come from this account. Saved in {}.",
                                        backend_badge_label(status.backend)
                                    ))
                                } else {
                                    SharedString::from(
                                        "Sign in with YouTube TV Device Code or browser cookies to sync playlists, likes, and Premium audio.",
                                    )
                                }
                            })
                            .max_w(px(PROSE_MAX_WIDTH))
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    when(
                        || !store::auth_info().0,
                        move || {
                            button()
                                .test_id("open-auth-sheet-btn")
                                .on_press(store::open_auth_sheet)
                                .min_h(px(40.0))
                                .px_4()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .rounded(radius_pill)
                                .bg(move || theme().primary)
                                .hover(|s| s.opacity(0.92))
                                .active(|s| s.opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text("Sign in")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                )
                        },
                    )
                    .otherwise(move || {
                        button()
                            .test_id("desktop-signout-btn")
                            .on_press(move || {
                                confirm_destructive(
                                    "Sign out of YouTube Music?",
                                    "Your saved credentials will be removed from this device and you will return to anonymous mode.",
                                    "Sign out",
                                    move || {
                                        cookie_draft.set(String::new());
                                        store::sign_out();
                                    },
                                );
                            })
                            .min_h(px(40.0))
                            .px_4()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .rounded(radius_pill)
                            .bg(pill_glass_surface)
                            .border_1()
                            .border_color(glass_hairline)
                            .hover(|s| s.bg(pill_glass_hover))
                            .active(|s| s.opacity(0.8))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(icon(IconKind::LogOut, 15.0, move || theme().foreground))
                            .child(
                                text("Sign out")
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            )
                    }),
                ),
        )
        .child(when(
            || !store::auth_info().0,
            move || {
                view()
                    .pt_2()
                    .border_t_1()
                    .border_color(glass_hairline)
                    .gap_2p5()
                    .child(glass_pill_button(
                        move || {
                            if show_cookie_fallback.get() {
                                SharedString::from("Hide advanced cookie paste")
                            } else {
                                SharedString::from("Advanced: Paste browser cookie")
                            }
                        },
                        None,
                        move || show_cookie_fallback.set(!show_cookie_fallback.get_untracked()),
                    ))
                    .child(when(
                        move || show_cookie_fallback.get(),
                        move || {
                            view()
                                .gap_2()
                                .child(labeled_input(
                                    "Browser Cookie Header",
                                    "desktop-cookie-input",
                                    "Paste Cookie header (SAPISID=…; __Secure-3PAPISID=…)",
                                    move || cookie_draft.get(),
                                    move |v: &str| cookie_draft.set(v.to_owned()),
                                ))
                                .child(
                                    button()
                                        .test_id("desktop-signin-btn")
                                        .on_press(move || {
                                            let raw = cookie_draft.get_untracked();
                                            cookie_draft.set(String::new());
                                            store::sign_in_with_cookies(&raw);
                                        })
                                        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                        .px_5()
                                        .items_center()
                                        .justify_center()
                                        .rounded(radius_pill)
                                        .bg(pill_glass_surface)
                                        .border_1()
                                        .border_color(glass_hairline)
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .active(|s| s.opacity(0.8))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(
                                            text("Sign In with Cookies")
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                        },
                    ))
            },
        ))
}

// ── 2. Playback Section ─────────────────────────────────────────────────────

fn playback_section() -> impl IntoElement {
    let crossfade_enabled = move || store::dsp_config().crossfade_ms > 0;
    let crossfade_secs = move || (store::dsp_config().crossfade_ms / 1000).clamp(1, 12) as f64;

    view()
        .gap_4()
        .child(
            glass_card()
                .child(
                    text("Queue & Transitions")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_switch(
                    "Autoplay similar songs",
                    || store::player_snapshot().queue.autoplay_radio,
                    store::set_autoplay_radio,
                ))
                .child(setting_switch("Crossfade songs", crossfade_enabled, |on| {
                    if on {
                        let cur = store::dsp_config().crossfade_ms;
                        store::set_crossfade_ms(if cur == 0 { 4_000 } else { cur });
                    } else {
                        store::set_crossfade_ms(0);
                    }
                }))
                .child(
                    view()
                        .test_id("settings-crossfade-length")
                        .px_4()
                        .py_3()
                        .gap_2()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    text("Crossfade length")
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(move || {
                                        let ms = store::dsp_config().crossfade_ms;
                                        if ms == 0 {
                                            SharedString::from("Off")
                                        } else {
                                            SharedString::from(format!("{}s", ms / 1000))
                                        }
                                    })
                                    .test_id("settings-crossfade-readout")
                                    .text_xs()
                                    .tabular_nums()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color_player_accent),
                                ),
                        )
                        .child(
                            slider()
                                .test_id("settings-crossfade-slider")
                                .accessibility_label("Crossfade length in seconds")
                                .min(1.0)
                                .max(12.0)
                                .step(1.0)
                                .value(move || Some(SliderValue::Single(crossfade_secs())))
                                .on_change(|v: &SliderValue| {
                                    let clamped = v.start().round().clamp(1.0, 12.0) as u32;
                                    store::set_crossfade_ms(clamped * 1000);
                                })
                                .track_class("w-full h-6 justify-center")
                                .indicator_class("w-full h-1.5 rounded-full bg-muted")
                                .range_class("h-1.5 rounded-full bg-primary")
                                .thumb_class("size-4 rounded-full bg-primary"),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .child(
                                    text("1s")
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text("6s")
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text("12s")
                                        .text_xs()
                                        .tabular_nums()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(setting_switch(
                    "Skip silence at the end of tracks",
                    || store::dsp_config().silence_skip_enabled,
                    store::set_silence_skip,
                ))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            text("Playback speed")
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view().flex_row().flex_wrap().gap_1p5().children(
                                [
                                    (0.75_f32, "0.75x"),
                                    (1.0, "1x"),
                                    (1.25, "1.25x"),
                                    (1.5, "1.5x"),
                                ]
                                .into_iter()
                                .map(|(spd, lbl)| {
                                    let is_sel = move || {
                                        (store::playback_speed_config().speed - spd).abs() < 0.03
                                    };
                                    button()
                                        .accessibility_label(lbl)
                                        .selected(is_sel)
                                        .min_h(px(34.0))
                                        .px_3()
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
                                        .border_color(glass_hairline)
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || store::set_playback_speed(spd))
                                        .child(
                                            text(lbl)
                                                .text_xs()
                                                .tabular_nums()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                }),
                            ),
                        ),
                )
                .child(setting_switch_with_description(
                    "SponsorBlock",
                    "Automatically skip non-music segments.",
                    || store::player_snapshot().sponsorblock_enabled,
                    store::set_sponsorblock_enabled,
                ))
                .child(setting_switch_with_description(
                    "Offline Mode",
                    "Play only from your local chunk cache.",
                    || store::player_snapshot().offline_mode,
                    store::set_offline_mode,
                )),
        )
        .child(
            glass_card()
                .test_id("settings-video-playback-card")
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text("Video Playback")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || {
                                SharedString::from(store::video_snapshot().backend_status)
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().primary),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            text("Preferred video quality")
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_row().flex_wrap().gap_1p5().children(
                            [
                                "Auto",
                                "2160p",
                                "1440p",
                                "1080p",
                                "720p",
                                "480p",
                                "360p",
                                "Audio Only",
                            ]
                            .into_iter()
                            .map(|q| {
                                let is_sel = move || store::preferred_video_quality() == q;
                                button()
                                    .test_id(&format!(
                                        "video-quality-pref-{}",
                                        q.to_ascii_lowercase().replace(' ', "-")
                                    ))
                                    .accessibility_label(q)
                                    .selected(is_sel)
                                    .min_h(px(34.0))
                                    .px_3()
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
                                    .on_press(move || store::set_preferred_video_quality(q))
                                    .child(
                                        text(q)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                            }),
                        )),
                )
                .child(setting_switch_with_description(
                    "Background Audio Playback",
                    "Keep video audio playing smoothly when browsing or switching to Music mode.",
                    store::background_video_audio,
                    store::set_background_video_audio,
                ))
                .child(setting_switch_with_description(
                    "Return YouTube Dislike",
                    "Show community dislike counts alongside likes on Watch pages.",
                    store::ryd_enabled,
                    store::set_ryd_enabled,
                ))
                .child(
                    view()
                        .test_id("settings-default-captions-row")
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            view()
                                .gap_0p5()
                                .child(
                                    text("Default Captions")
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Auto-enable matching subtitle tracks when opening a video.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(view().flex_row().flex_wrap().gap_1p5().children(
                            [
                                (None, "Off"),
                                (Some("en"), "English"),
                                (Some("es"), "Spanish"),
                                (Some("ja"), "Japanese"),
                                (Some("hi"), "Hindi"),
                            ]
                            .into_iter()
                            .map(|(code, label)| {
                                let is_sel =
                                    move || store::default_captions_lang().as_deref() == code;
                                button()
                                    .test_id(&format!(
                                        "video-caption-pref-{}",
                                        code.unwrap_or("off")
                                    ))
                                    .accessibility_label(format!("Default captions {label}"))
                                    .selected(is_sel)
                                    .min_h(move || {
                                        px(if is_desktop_layout() {
                                            34.0
                                        } else {
                                            MOBILE_MIN_TOUCH_TARGET
                                        })
                                    })
                                    .px_3()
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
                                    .on_press(move || {
                                        store::set_default_captions_lang(
                                            code.map(str::to_owned),
                                        )
                                    })
                                    .child(
                                        text(label)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                            }),
                        )),
                )
                .child(
                    view()
                        .test_id("settings-video-sponsorblock-categories")
                        .gap_2()
                        .px_4()
                        .py_3()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            view()
                                .gap_0p5()
                                .child(
                                    text("SponsorBlock Skip Categories")
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Choose which marked timeline segments auto-skip during video playback.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(view().flex_row().flex_wrap().gap_1p5().children(
                            VideoSponsorCategory::all().iter().copied().map(|cat| {
                                let is_on = move || store::is_sponsorblock_category_enabled(cat);
                                button()
                                    .test_id(&format!("sb-cat-{}", cat.api_name()))
                                    .accessibility_label(format!(
                                        "Toggle SponsorBlock {}",
                                        cat.label()
                                    ))
                                    .selected(is_on)
                                    .min_h(move || {
                                        px(if is_desktop_layout() {
                                            34.0
                                        } else {
                                            MOBILE_MIN_TOUCH_TARGET
                                        })
                                    })
                                    .px_3()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .rounded(radius_pill)
                                    .bg(move || {
                                        if is_on() {
                                            sidebar_active_surface()
                                        } else {
                                            pill_glass_surface()
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if is_on() {
                                            theme().primary
                                        } else {
                                            glass_hairline()
                                        }
                                    })
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || store::toggle_sponsorblock_category(cat))
                                    .child(
                                        view()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded_full()
                                            .bg(move || sponsor_segment_color(cat)),
                                    )
                                    .child(
                                        text(cat.label())
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if is_on() {
                                                    theme().foreground
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    )
                            }),
                        )),
                ),
        )
        .child(crate::screens::settings_dsp_card::dsp_settings_section())
}

// ── 3. Lyrics Section ───────────────────────────────────────────────────────

fn lyrics_section() -> impl IntoElement {
    view()
        .gap_4()
        .child(
            glass_card()
                .child(
                    text("Language & Translation")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_switch_with_description(
                    "Romanization",
                    "Show Latin script beneath non-Latin lyrics.",
                    || store::settings_snapshot().lyrics_romanization,
                    store::set_lyrics_romanization,
                ))
                .child(setting_switch_with_description(
                    "Translation",
                    "Display translated lines below the original.",
                    || store::settings_snapshot().lyrics_translation,
                    store::set_lyrics_translation,
                ))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            text("Translate into")
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_row().flex_wrap().gap_1p5().children(
                            ["English", "Hindi", "Spanish", "Japanese"].into_iter().map(
                                move |lang| {
                                    let is_sel = move || {
                                        store::settings_snapshot().lyrics_target_lang == lang
                                    };
                                    button()
                                        .accessibility_label(lang)
                                        .selected(is_sel)
                                        .min_h(px(34.0))
                                        .px_3()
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
                                        .border_color(glass_hairline)
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || {
                                            store::set_lyrics_target_lang(lang.to_owned())
                                        })
                                        .child(
                                            text(lang)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                },
                            ),
                        )),
                ),
        )
        .child(
            glass_card()
                .child(
                    text("Lyrics Appearance")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_switch_with_description(
                    "Focus Blur",
                    "Softly blur inactive lyrics lines for karaoke depth.",
                    store::lyrics_blur_inactive,
                    store::set_lyrics_blur_inactive,
                ))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            text("Lyrics style")
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view().flex_row().gap_1p5().children(
                                ["Karaoke", "Compact", "Classic"]
                                    .into_iter()
                                    .map(move |st| {
                                        let is_sel =
                                            move || store::settings_snapshot().lyrics_style == st;
                                        button()
                                            .accessibility_label(st)
                                            .selected(is_sel)
                                            .min_h(px(34.0))
                                            .px_3()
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
                                            .border_color(glass_hairline)
                                            .hover(|s| s.bg(pill_glass_hover))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || {
                                                store::set_lyrics_style(st.to_owned())
                                            })
                                            .child(
                                                text(st)
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().foreground),
                                            )
                                    }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            text("Text size")
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(glass_pill_button("−", None, || {
                                    let cur = store::settings_snapshot().lyrics_text_size_pct;
                                    store::set_lyrics_text_size_pct(cur.saturating_sub(10));
                                }))
                                .child(
                                    text(move || {
                                        SharedString::from(format!(
                                            "{}%",
                                            store::settings_snapshot().lyrics_text_size_pct
                                        ))
                                    })
                                    .text_xs()
                                    .tabular_nums()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                )
                                .child(glass_pill_button("+", None, || {
                                    let cur = store::settings_snapshot().lyrics_text_size_pct;
                                    store::set_lyrics_text_size_pct(cur.saturating_add(10));
                                })),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            text("Line weight")
                                .text_sm()
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_row().gap_1p5().children(
                            ["Regular", "Semibold", "Bold"].into_iter().map(move |w| {
                                let is_sel =
                                    move || store::settings_snapshot().lyrics_line_weight == w;
                                button()
                                    .accessibility_label(w)
                                    .selected(is_sel)
                                    .min_h(px(34.0))
                                    .px_3()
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
                                    .border_color(glass_hairline)
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || store::set_lyrics_line_weight(w.to_owned()))
                                    .child(
                                        text(w)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                            }),
                        )),
                ),
        )
}

// ── 4. Appearance Section ───────────────────────────────────────────────────

fn theme_gallery_card(preset: AppearancePreset) -> impl IntoElement {
    let is_selected = move || store::appearance_preset() == preset;

    button()
        .test_id(&format!("theme-preset-{}", preset.id()))
        .accessibility_label(preset.label())
        .selected(is_selected)
        .flex_1()
        .min_w(px(210.0))
        .p_3()
        .gap_2p5()
        .rounded(radius_card)
        .bg(move || {
            if is_selected() {
                sidebar_active_surface()
            } else {
                pill_glass_surface()
            }
        })
        .border_1()
        .border_color(move || {
            if is_selected() {
                color_player_accent()
            } else {
                glass_hairline()
            }
        })
        .transition()
        .duration(crate::ui::controls::ui_press_ms)
        .ease_out()
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.scale(crate::ui::controls::ui_press_scale).opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(move || store::set_appearance_preset(preset))
        // Mini-app visual preview tinted live by the currently playing song's extracted OKLab palette
        .child(
            view()
                .w_full()
                .h(px(76.0))
                .p_2()
                .gap_1p5()
                .rounded(move || theme().radius)
                .bg_linear_to_br()
                .gradient_from(move || {
                    ambient_preset_preview_pair(store::active_ambient_palette(), preset).0
                })
                .gradient_to(move || {
                    ambient_preset_preview_pair(store::active_ambient_palette(), preset).1
                })
                .border_1()
                .border_color(glass_hairline)
                .overflow_hidden()
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .gap_1p5()
                        // Mini sidebar strip
                        .child(
                            view()
                                .w(px(26.0))
                                .h_full()
                                .p_1()
                                .gap_1()
                                .rounded(px(4.0))
                                .bg(frosted_settings_card)
                                .child(
                                    view()
                                        .w_full()
                                        .h(px(4.0))
                                        .rounded_full()
                                        .bg(color_on_cover)
                                        .opacity(0.75),
                                )
                                .child(
                                    view()
                                        .w(percentage(0.7))
                                        .h(px(4.0))
                                        .rounded_full()
                                        .bg(color_on_cover)
                                        .opacity(0.4),
                                ),
                        )
                        // Mini content canvas with cards
                        .child(
                            view()
                                .flex_1()
                                .gap_1()
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_1()
                                        .child(
                                            view()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(4.0))
                                                .bg(frosted_settings_card)
                                                .border_1()
                                                .border_color(glass_hairline),
                                        )
                                        .child(
                                            view()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(4.0))
                                                .bg(frosted_settings_card)
                                                .border_1()
                                                .border_color(glass_hairline),
                                        )
                                        .child(
                                            view()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(4.0))
                                                .bg(frosted_settings_card)
                                                .border_1()
                                                .border_color(glass_hairline),
                                        ),
                                )
                                .child(
                                    view()
                                        .w(percentage(0.62))
                                        .h(px(5.0))
                                        .rounded_full()
                                        .bg(color_on_cover)
                                        .opacity(0.82),
                                ),
                        ),
                )
                // Mini bottom player hairline
                .child(
                    view()
                        .w_full()
                        .h(px(12.0))
                        .px_1p5()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .rounded(px(4.0))
                        .bg(frosted_settings_card)
                        .child(
                            view()
                                .w(px(26.0))
                                .h(px(3.0))
                                .rounded_full()
                                .bg(color_on_cover)
                                .opacity(0.75),
                        )
                        .child(
                            view()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .bg(color_on_cover),
                        ),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_0p5()
                        .child(
                            text(preset.label())
                                .number_of_lines(1)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(preset.tagline())
                                .number_of_lines(1)
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(when(is_selected, || {
                    icon(IconKind::CheckCircle, 16.0, color_player_accent)
                })),
        )
}

fn video_theme_preset_card(preset: VideoThemePreset) -> impl IntoElement {
    let is_selected = move || store::video_theme_preset() == preset;
    let swatch = match preset {
        VideoThemePreset::CinemaAmber => view()
            .w_full()
            .h(px(28.0))
            .px_2p5()
            .flex_row()
            .items_center()
            .justify_between()
            .rounded(radius_inset)
            .bg(video_stage_bg)
            .border_1()
            .border_color(glass_hairline)
            .child(
                view()
                    .w(px(44.0))
                    .h(px(5.0))
                    .rounded_full()
                    .bg(move || theme().primary),
            )
            .child(
                view()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(move || theme().primary),
            ),
        VideoThemePreset::MaterialBlack => view()
            .w_full()
            .h(px(28.0))
            .px_2p5()
            .flex_row()
            .items_center()
            .justify_between()
            .rounded(radius_inset)
            .bg(move || theme().color("oled-canvas").unwrap_or(theme().background))
            .border_1()
            .border_color(glass_hairline)
            .child(
                view()
                    .w(px(48.0))
                    .h(px(5.0))
                    .rounded_full()
                    .bg(move || theme().muted),
            )
            .child(
                view()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(color_on_cover),
            ),
        VideoThemePreset::MaterialLight => view()
            .w_full()
            .h(px(28.0))
            .px_2p5()
            .flex_row()
            .items_center()
            .justify_between()
            .rounded(radius_inset)
            .bg(color_on_cover)
            .border_1()
            .border_color(glass_hairline)
            .child(
                view()
                    .w(px(48.0))
                    .h(px(5.0))
                    .rounded_full()
                    .bg(move || theme().muted),
            )
            .child(
                view()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(move || theme().primary),
            ),
        VideoThemePreset::RaagAmbient => view()
            .w_full()
            .h(px(28.0))
            .px_2p5()
            .flex_row()
            .items_center()
            .justify_between()
            .rounded(radius_inset)
            .bg_linear_to_r()
            .gradient_from(move || {
                ambient_preset_preview_pair(
                    store::active_ambient_palette(),
                    AppearancePreset::RaagAmbient,
                )
                .0
            })
            .gradient_to(move || {
                ambient_preset_preview_pair(
                    store::active_ambient_palette(),
                    AppearancePreset::RaagAmbient,
                )
                .1
            })
            .border_1()
            .border_color(glass_hairline)
            .child(
                view()
                    .w(px(48.0))
                    .h(px(5.0))
                    .rounded_full()
                    .bg(color_on_cover),
            )
            .child(
                view()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(move || theme().primary),
            ),
    };

    button()
        .test_id(&format!("video-theme-preset-{}", preset.key()))
        .accessibility_label(preset.label())
        .selected(is_selected)
        .flex_1()
        .min_w(px(210.0))
        .p_3p5()
        .gap_2()
        .rounded(radius_card)
        .bg(move || {
            if is_selected() {
                sidebar_active_surface()
            } else {
                pill_glass_surface()
            }
        })
        .border_1()
        .border_color(move || {
            if is_selected() {
                color_player_accent()
            } else {
                glass_hairline()
            }
        })
        .transition()
        .duration(crate::ui::controls::ui_press_ms)
        .ease_out()
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.scale(crate::ui::controls::ui_press_scale).opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(move || store::set_video_theme_preset(preset))
        .child(swatch)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(preset.label())
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(when(is_selected, || {
                    icon(IconKind::CheckCircle, 16.0, color_player_accent)
                })),
        )
        .child(
            text(preset.description())
                .number_of_lines(2)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

fn appearance_section() -> impl IntoElement {
    let presets = AppearancePreset::all();

    view()
        .gap_4()
        .child(
            glass_card()
                .test_id("settings-video-themes-card")
                .child(
                    view()
                        .gap_0p5()
                        .child(
                            text("Theme Presets (Video & Music)")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("One-tap switch between Cinema Amber, Material Pitch Black (OLED), Material Clean Light, and Raag Ambient.")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap_2p5()
                        .children(VideoThemePreset::all().iter().copied().map(video_theme_preset_card)),
                ),
        )
        .child(
            glass_card()
                .child(
                    view()
                        .gap_2()
                        .child(
                            view()
                                .gap_0p5()
                                .child(
                                    text("Color Scheme & Background")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Switch between System, Dark, or Light — or turn off the dynamic background for clean solid surfaces.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .test_id("settings-color-scheme-row")
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .child(secondary_button(
                                    move || {
                                        if store::theme_choice() == ThemeChoice::System {
                                            SharedString::from("✓ System")
                                        } else {
                                            SharedString::from("System")
                                        }
                                    },
                                    || store::set_theme_choice(ThemeChoice::System),
                                ))
                                .child(secondary_button(
                                    move || {
                                        if store::theme_choice() == ThemeChoice::Dark {
                                            SharedString::from("✓ Dark")
                                        } else {
                                            SharedString::from("Dark")
                                        }
                                    },
                                    || store::set_theme_choice(ThemeChoice::Dark),
                                ))
                                .child(secondary_button(
                                    move || {
                                        if store::theme_choice() == ThemeChoice::Light {
                                            SharedString::from("✓ Light")
                                        } else {
                                            SharedString::from("Light")
                                        }
                                    },
                                    || store::set_theme_choice(ThemeChoice::Light),
                                )),
                        ),
                )
                .child(
                    view()
                        .test_id("settings-dynamic-bg-row")
                        .child(setting_switch_with_description(
                            "Dynamic Background",
                            "Moving cover-art aurora and translucent glass chrome.",
                            store::dynamic_background,
                            store::set_dynamic_background,
                        )),
                )
                .child(
                    view()
                        .test_id("settings-simple-schemes-row")
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(160.0))
                                .gap_0p5()
                                .child(
                                    text("Simple Schemes (No Dynamic Background)")
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Clean, solid obsidian dark or warm porcelain light surfaces.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .child(secondary_button(
                                    move || {
                                        if !store::dynamic_background()
                                            && store::theme_choice() == ThemeChoice::Dark
                                        {
                                            SharedString::from("✓ Simple Dark")
                                        } else {
                                            SharedString::from("Simple Dark")
                                        }
                                    },
                                    || store::apply_simple_scheme(ThemeChoice::Dark),
                                ))
                                .child(secondary_button(
                                    move || {
                                        if !store::dynamic_background()
                                            && store::theme_choice() == ThemeChoice::Light
                                        {
                                            SharedString::from("✓ Simple Light")
                                        } else {
                                            SharedString::from("Simple Light")
                                        }
                                    },
                                    || store::apply_simple_scheme(ThemeChoice::Light),
                                )),
                        ),
                )
                .child(setting_switch_with_description(
                    "Reduce Motion",
                    "Pause ambient drift and UI spring animations.",
                    store::reduced_motion,
                    store::set_reduced_motion,
                )),
        )
        .child(
            glass_card()
                .child(
                    view()
                        .gap_0p5()
                        .child(
                            text("Dynamic Theme Gallery")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || {
                                if store::dynamic_background() {
                                    SharedString::from(
                                        "Choose an ambient glass style — live background colors adapt immediately.",
                                    )
                                } else {
                                    SharedString::from(
                                        "Dynamic background is currently off. Selecting a style below turns it back on.",
                                    )
                                }
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .test_id("settings-theme-gallery")
                        .w_full()
                        .gap_3()
                        .children(presets.chunks(2).map(|pair| {
                            let mut row = view().w_full().flex_row().flex_wrap().gap_3();
                            for &preset in pair {
                                row = row.child(theme_gallery_card(preset));
                            }
                            row
                        })),
                ),
        )
}

// ── 5. Connections Section ──────────────────────────────────────────────────

fn connections_section() -> impl IntoElement {
    view()
        .gap_4()
        .child(
            glass_card()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            view()
                                .flex_1()
                                .gap_0p5()
                                .child(
                                    text("Cast & Audio Devices")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Stream to Chromecast, AirPlay, or DLNA speakers on your network.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(glass_pill_button(
                            "Cast to Device",
                            Some(IconKind::Cast),
                            || store::set_cast_sheet_open(true),
                        )),
                )
                .child(setting_switch_with_description(
                    "Stream Deck Bridge",
                    "Local WebSocket transport control on this device.",
                    || store::settings_snapshot().stream_deck_enabled,
                    store::set_stream_deck_enabled,
                )),
        )
        .child(
            glass_card()
                .child(
                    text("Scrobbling & Rich Presence")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_switch(
                    "Last.fm scrobbling",
                    || store::settings_snapshot().lastfm_connected,
                    store::set_lastfm_connected,
                ))
                .child(setting_switch(
                    "ListenBrainz scrobbling",
                    || store::settings_snapshot().listenbrainz_connected,
                    store::set_listenbrainz_connected,
                ))
                .child(when(
                    || store::settings_snapshot().listenbrainz_connected,
                    move || {
                        labeled_input(
                            "ListenBrainz User Token",
                            "settings-listenbrainz-token",
                            "Paste your ListenBrainz user token",
                            || store::settings_snapshot().listenbrainz_token,
                            |v: &str| store::set_listenbrainz_token(v.to_owned()),
                        )
                    },
                ))
                .child(setting_switch_with_description(
                    "Discord Rich Presence",
                    "Show the current song on your Discord profile.",
                    || store::settings_snapshot().discord_rpc_enabled,
                    store::set_discord_rpc_enabled,
                )),
        )
}

// ── 6. General & Cache Section ──────────────────────────────────────────────

fn cache_card() -> impl IntoElement {
    glass_card()
        .child(
            text("Offline & Local Cache")
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            view()
                .w_full()
                .h(px(6.0))
                .rounded_full()
                .bg(move || theme().muted)
                .overflow_hidden()
                .child(
                    view()
                        .test_id("cache-usage-bar")
                        .h_full()
                        .w(move || {
                            let s = store::cache_stats();
                            let frac = if s.max_audio_bytes > 0 {
                                s.audio_chunk_bytes as f32 / s.max_audio_bytes as f32
                            } else {
                                0.0
                            };
                            percentage(frac.clamp(0.0, 1.0))
                        })
                        .bg(move || theme().primary),
                ),
        )
        .child(
            text(move || {
                let s = store::cache_stats();
                SharedString::from(format!(
                    "Audio chunks: {} ({}) • Artwork: {} • Metadata: {}",
                    format_mb(s.audio_chunk_bytes),
                    pluralize(s.audio_chunk_count as usize, "chunk", "chunks"),
                    format_mb(s.artwork_bytes),
                    pluralize(s.metadata_entries as usize, "row", "rows")
                ))
            })
            .test_id("cache-stats-readout")
            .text_xs()
            .tabular_nums()
            .text_color(move || theme().muted_foreground),
        )
        .child(destructive_button("Clear Cache", || {
            confirm_destructive(
                "Clear offline cache?",
                "Remove cached audio chunks, artwork, and metadata from disk? Pinned downloads stay intact.",
                "Clear Cache",
                store::clear_caches,
            );
        }))
}

fn general_section() -> impl IntoElement {
    view()
        .gap_4()
        .child(
            glass_card()
                .child(
                    text("Language & Region")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_info_row(
                    "App language",
                    "Interface text and date formatting.",
                    "English (US)",
                ))
                .child(setting_info_row(
                    "Song info language & country",
                    "Regional charts, localized titles, and catalog recommendations.",
                    "Auto (System)",
                )),
        )
        .child(
            glass_card()
                .child(
                    text("Startup & Window Behavior")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .rounded(radius_card)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            text("Open on startup")
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view().flex_row().flex_wrap().gap_1p5().children(
                                ["Home", "Explore", "Library", "Listen together"]
                                    .into_iter()
                                    .map(|scr| {
                                        let is_sel = move || {
                                            store::settings_snapshot().startup_screen == scr
                                        };
                                        button()
                                            .accessibility_label(scr)
                                            .selected(is_sel)
                                            .min_h(px(34.0))
                                            .px_3()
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
                                            .border_color(glass_hairline)
                                            .hover(|s| s.bg(pill_glass_hover))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .on_press(move || {
                                                store::set_startup_screen(scr.to_owned())
                                            })
                                            .child(
                                                text(scr)
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().foreground),
                                            )
                                    }),
                            ),
                        ),
                ),
        )
        .child(backup_restore_card())
        .child(cache_card())
}

fn backup_restore_card() -> impl IntoElement {
    let restore_open = signal(false);
    let restore_draft = signal(String::new());

    glass_card()
        .child(
            text("Local Backup & Restore")
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text("Export settings and pinned collections as SHA-256 verified JSON to move across devices. Account cookies and auth tokens are never included.")
                .max_w(px(PROSE_MAX_WIDTH))
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(secondary_button(
                    "Export Backup JSON",
                    store::export_local_backup_to_clipboard,
                ))
                .child(secondary_button("Restore Backup", move || {
                    restore_open.set(!restore_open.get_untracked());
                })),
        )
        .child(when(
            move || restore_open.get(),
            move || {
                view()
                    .p_3()
                    .gap_2()
                    .rounded(radius_card)
                    .bg(pill_glass_surface)
                    .border_1()
                    .border_color(glass_hairline)
                    .child(
                        text("Paste a Raag LocalBackupV1 JSON bundle to verify its SHA-256 digest and restore preferences and pinned collections.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        input()
                            .test_id("settings-backup-restore-input")
                            .value(move || restore_draft.get())
                            .on_change(move |v: &str| restore_draft.set(v.to_owned()))
                            .on_focus(|| set_text_input_focused(true))
                            .on_blur(|| set_text_input_focused(false))
                            .placeholder("{\"schema_version\": 1, ...}")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .w_full()
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .px_3()
                            .text_xs()
                            .text_color(move || theme().foreground)
                            .bg(move || theme().card)
                            .rounded(move || theme().radius)
                            .border_1()
                            .border_color(move || theme().input)
                            .focus(|s| s.border_color(move || theme().ring)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(secondary_button("Apply Backup", move || {
                                let raw = restore_draft.get_untracked();
                                match store::import_local_backup_json(&raw) {
                                    Ok(_) => {
                                        restore_draft.set(String::new());
                                        restore_open.set(false);
                                    }
                                    Err(msg) => {
                                        store::set_status_banner(format!(
                                            "Backup restore failed: {msg}"
                                        ));
                                    }
                                }
                            }))
                            .child(secondary_button("Cancel", move || {
                                restore_draft.set(String::new());
                                restore_open.set(false);
                            })),
                    )
            },
        ))
}

// ── 7. Keyboard Shortcuts Section ───────────────────────────────────────────

fn shortcuts_section() -> impl IntoElement {
    view()
        .gap_4()
        .child(
            glass_card()
                .child(
                    text("System-wide media keys")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_info_row(
                    "Hardware media keys",
                    "Automatically handled via MPRIS on Linux, Now Playing on macOS, and MediaSession on Android.",
                    "Active",
                )),
        )
        .child(
            glass_card()
                .child(
                    text("In-app keyboard shortcuts")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .children(GLOBAL_SHORTCUT_GROUPS.iter().flat_map(|group| {
                    group
                        .items
                        .iter()
                        .map(|(keys, action)| shortcut_row(action, keys))
                })),
        )
}

// ── 8. About & Diagnostics Section ──────────────────────────────────────────

fn format_po_provider_label(provider: &str) -> &str {
    match provider {
        "desktop-webview-botguard" => "Desktop WebView (Zero-Setup)",
        "android-webview-botguard" => "Android WebView (Zero-Setup)",
        "bgutil" | "bgutil-http" | "sidecar" => "Local Sidecar (bgutil)",
        "rustypipe-botguard" => "rustypipe-botguard",
        "quickjs-vm-fallback" => "QuickJS VM Fallback",
        other => other,
    }
}

fn stream_diagnostics_card() -> impl IntoElement {
    let expanded = signal(true);

    glass_card()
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
                        .gap_0p5()
                        .child(
                            text("Stream Acquisition & PO Token")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("Zero-setup WebView attestation, resolver status & signed config")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(diagnostics_badge(
                    move || {
                        let diag = store::po_token_diagnostics();
                        match diag.status {
                            PoTokenHealthStatus::Healthy => SharedString::from("PO Token: Healthy"),
                            PoTokenHealthStatus::DegradedColdStart => {
                                SharedString::from("Degraded Fallback")
                            }
                            PoTokenHealthStatus::Unconfigured => {
                                SharedString::from("Fallback Matrix")
                            }
                        }
                    },
                    || store::po_token_diagnostics().status == PoTokenHealthStatus::Healthy,
                    || {
                        store::po_token_diagnostics().status
                            == PoTokenHealthStatus::DegradedColdStart
                    },
                )),
        )
        .child(when(
            move || expanded.get(),
            move || {
                view()
                    .pt_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(glass_hairline)
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                text(move || {
                                    let diag = store::po_token_diagnostics();
                                    let label = format_po_provider_label(&diag.active_provider);
                                    SharedString::from(format!("{label} • {}", diag.detail))
                                })
                                .test_id("po-token-diagnostics-detail")
                                .flex_1()
                                .min_w(px(180.0))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(secondary_button("Refresh Token", store::refresh_po_token)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                text(move || {
                                    let rc = store::remote_config_status();
                                    let sig = if rc.signature_verified {
                                        "Ed25519 verified"
                                    } else {
                                        "Embedded fallback"
                                    };
                                    SharedString::from(format!(
                                        "Remote Config rev {} ({}) • Solver {} • {}",
                                        rc.matrix_revision,
                                        rc.matrix_source,
                                        rc.solver_bundle_version,
                                        sig
                                    ))
                                })
                                .test_id("remote-config-status-detail")
                                .flex_1()
                                .min_w(px(180.0))
                                .text_xs()
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            )
                            .child(secondary_button(
                                "Sync Config",
                                store::refresh_remote_config,
                            )),
                    )
            },
        ))
}

fn updater_card() -> impl IntoElement {
    let current_version = store::updater_state().current_version;
    settings_updater_card(UpdaterCardProps {
        current_version,
        channel: store::synced_signal(store::updater_channel),
        auto_check: store::synced_signal(store::updater_auto_check),
        phase: store::synced_signal(store::updater_phase),
        is_playing: store::synced_signal(|| {
            store::player_snapshot().state == resonance_contract::PlayerState::Playing
        }),
        on_check_now: Rc::new(store::check_for_updates_now),
        on_toggle_auto_check: Rc::new(store::set_updater_auto_check),
        on_select_channel: Rc::new(store::set_updater_channel),
        on_download: Rc::new(store::download_update),
        on_open_release: Rc::new(store::open_release_url),
        on_skip_version: Rc::new(store::skip_updater_version),
        on_install_on_quit: Rc::new(store::install_update_on_quit),
        on_restart_now: Rc::new(store::restart_to_install_update),
    })
}

fn about_section() -> impl IntoElement {
    view()
        .gap_4()
        .child(updater_card())
        .child(
            glass_card()
                .child(
                    text("About Raag")
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(setting_info_row(
                    "Client",
                    "Pure Rust YouTube Music desktop & Android player built on NSH.",
                    "Raag",
                ))
                .child(setting_info_row(
                    "Lyrics providers",
                    "Synced karaoke & fallback plain lyrics pipeline.",
                    "LRCLIB • InnerTube",
                ))
                .child(setting_info_row(
                    "License",
                    "Free and open-source software.",
                    "GPL-3.0-or-later",
                )),
        )
        .child(stream_diagnostics_card())
}

fn render_section_content(section: SettingsSection, cookie_draft: Signal<String>) -> AnyElement {
    match section {
        SettingsSection::Account => account_card(cookie_draft).into_element(),
        SettingsSection::Playback => playback_section().into_element(),
        SettingsSection::Lyrics => lyrics_section().into_element(),
        SettingsSection::Appearance => appearance_section().into_element(),
        SettingsSection::Connections => connections_section().into_element(),
        SettingsSection::General => general_section().into_element(),
        SettingsSection::KeyboardShortcuts => shortcuts_section().into_element(),
        SettingsSection::About => about_section().into_element(),
    }
}

fn settings_nav_item(section: SettingsSection) -> impl IntoElement {
    let active = move || store::settings_section() == section;
    button()
        .test_id(section.test_id())
        .accessibility_label(section.label())
        .selected(active)
        .w_full()
        .min_h(px(40.0))
        .px_3p5()
        .justify_center()
        .rounded(move || theme().radius)
        .style_when(active, |s| s.bg(sidebar_active_surface))
        .hover(|s| s.bg(pill_glass_surface))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(move || {
            store::set_settings_search_query(String::new());
            store::set_settings_section(section);
        })
        .child(
            text(section.label())
                .number_of_lines(1)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn settings_search_results(query: &str, cookie_draft: Signal<String>) -> AnyElement {
    let q = query.trim().to_lowercase();
    let sections_keywords: &[(SettingsSection, &str)] = &[
        (
            SettingsSection::Account,
            "account google sign in sign out cookie keyring premium profile",
        ),
        (
            SettingsSection::Playback,
            "playback autoplay shuffle gapless crossfade silence loudness eq equalizer dsp sponsorblock offline",
        ),
        (
            SettingsSection::Lyrics,
            "lyrics romanization translation translate karaoke text size weight offset timing sync",
        ),
        (
            SettingsSection::Appearance,
            "appearance theme dark light system dynamic ambient background reduce motion",
        ),
        (
            SettingsSection::Connections,
            "connections cast chromecast airplay dlna stream deck lastfm listenbrainz discord rpc",
        ),
        (
            SettingsSection::General,
            "general language country region startup tray cache storage clear backup restore export import json",
        ),
        (
            SettingsSection::KeyboardShortcuts,
            "keyboard shortcuts hotkeys media keys mpris space play pause seek command palette",
        ),
        (
            SettingsSection::About,
            "about updates version raag license gpl diagnostics po token remote config",
        ),
    ];

    let matched: Vec<SettingsSection> = sections_keywords
        .iter()
        .filter(|(sec, kw)| sec.label().to_lowercase().contains(&q) || kw.contains(&q))
        .map(|(sec, _)| *sec)
        .collect();

    if matched.is_empty() {
        return glass_card()
            .items_center()
            .child(
                text(format!("No settings match {}", quote_term(query)))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
            )
            .child(glass_pill_button("Clear search", None, || {
                store::set_settings_search_query(String::new());
            }))
            .into_element();
    }

    view()
        .gap_6()
        .children(matched.into_iter().map(move |sec| {
            view()
                .gap_3()
                .child(
                    text(sec.label())
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(render_section_content(sec, cookie_draft))
        }))
        .into_element()
}

/// Reusable Settings sections (used by Settings screen).
pub fn settings_sections() -> impl IntoElement {
    let cookie_draft = signal(String::new());
    let desktop_memo = computed(is_desktop_layout);

    dynamic(move || {
        let desktop = desktop_memo.get();
        let search_q = store::settings_search_query();

        let search_box = view()
            .w_full()
            .min_h(px(if desktop {
                38.0
            } else {
                MOBILE_MIN_TOUCH_TARGET
            }))
            .flex_row()
            .items_center()
            .gap_2()
            .px_3p5()
            .rounded(radius_pill)
            .bg(pill_glass_surface)
            .border_1()
            .border_color(glass_hairline)
            .child(icon(IconKind::Search, 14.0, move || {
                theme().muted_foreground
            }))
            .child(
                input()
                    .test_id("settings-search-input")
                    .value(store::settings_search_query)
                    .on_change(|v: &str| store::set_settings_search_query(v.to_owned()))
                    .on_focus(|| set_text_input_focused(true))
                    .on_blur(|| set_text_input_focused(false))
                    .placeholder("Search settings")
                    .placeholder_color(|| color(theme().muted_foreground))
                    .caret_color(|| color(theme().primary))
                    .flex_1()
                    .min_w(px(0.0))
                    .text_xs()
                    .text_color(move || theme().foreground)
                    .border_color(move || theme().input),
            );

        if desktop {
            let active_sec = store::settings_section();
            view()
                .w_full()
                .flex_row()
                .items_start()
                .gap_8()
                // Left column: Settings title, Search settings pill, 8 category tabs
                .child(
                    view()
                        .w(px(230.0))
                        .gap_4()
                        .child(
                            text("Settings")
                                .text_3xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(search_box)
                        .child(
                            view().gap_1().children(
                                SettingsSection::all()
                                    .iter()
                                    .copied()
                                    .map(settings_nav_item),
                            ),
                        ),
                )
                // Right column: Selected category heading + translucent glass cards
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .max_w(px(720.0))
                        .gap_4()
                        .when(search_q.trim().is_empty(), move |col| {
                            col.child(
                                text(active_sec.label())
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(render_section_content(active_sec, cookie_draft))
                        })
                        .when(!search_q.trim().is_empty(), move |col| {
                            col.child(settings_search_results(&search_q, cookie_draft))
                        }),
                )
                .into_element()
        } else {
            let active_sec = store::settings_section();
            view()
                .w_full()
                .gap_4()
                .child(
                    text("Settings")
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(search_box)
                .child(view().flex_row().flex_wrap().gap_2().children(
                    SettingsSection::all().iter().copied().map(|sec| {
                        let is_sel = move || store::settings_section() == sec;
                        button()
                            .test_id(sec.test_id())
                            .accessibility_label(sec.label())
                            .selected(is_sel)
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .px_3p5()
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
                            .border_color(glass_hairline)
                            .hover(|s| s.bg(pill_glass_hover))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .on_press(move || {
                                store::set_settings_search_query(String::new());
                                store::set_settings_section(sec);
                            })
                            .child(
                                text(sec.label())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                    }),
                ))
                .when(search_q.trim().is_empty(), move |col| {
                    col.child(
                        text(active_sec.label())
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(render_section_content(active_sec, cookie_draft))
                })
                .when(!search_q.trim().is_empty(), move |col| {
                    col.child(settings_search_results(&search_q, cookie_draft))
                })
                .into_element()
        }
    })
}

/// Dedicated Settings screen for `AppTab::Settings`.
pub fn settings_screen() -> impl IntoElement {
    scroll().flex_1().min_h(px(0.0)).pb_safe_area().child(
        view()
            .w_full()
            .p_4()
            .style_when(is_desktop_layout, |s| s.px_8().py_6())
            .pb_8()
            .child(settings_sections()),
    )
}
