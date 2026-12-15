//! Desktop Command Palette (`⌘P` / `Ctrl+P` / `Ctrl+Shift+P`).
//!
//! Searchable quick-action launcher for playback, navigation, lyrics sync,
//! queue export, local backup, casting, and theme controls.
//! Zero raw color literals — 100% semantic `theme.json` & `src/ui/tokens` tokens.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::store::{self, AppTab, ThemeChoice};
use crate::ui::controls::{
    modal_panel_container, modal_sheet_backdrop, open_sleep_timer_sheet, open_speed_sheet,
    set_text_input_focused,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, glass_hairline, pill_glass_hover, pill_glass_surface, radius_card,
    radius_pill,
};
use resonance_contract::AppMode;

struct PaletteAction {
    id: &'static str,
    title: &'static str,
    category: &'static str,
    shortcut: &'static str,
    icon_kind: IconKind,
    run: fn(),
}

fn switch_to_music_tab(tab: AppTab) {
    if store::app_mode() != AppMode::Music {
        store::set_app_mode(AppMode::Music);
    }
    store::select_tab(tab);
}

fn palette_actions() -> &'static [PaletteAction] {
    &[
        PaletteAction {
            id: "play-pause",
            title: "Play / Pause",
            category: "Playback",
            shortcut: "Space",
            icon_kind: IconKind::Play,
            run: || {
                if store::app_mode() == AppMode::Video && store::active_tab() != AppTab::Settings {
                    store::video_toggle_play_pause();
                } else {
                    store::toggle_play_pause();
                }
            },
        },
        PaletteAction {
            id: "next-track",
            title: "Next Track",
            category: "Playback",
            shortcut: "N",
            icon_kind: IconKind::SkipForward,
            run: || {
                // Music queue commands stay out of Video mode so they never
                // silently change background music while watching.
                if store::app_mode() != AppMode::Video {
                    store::next_track();
                }
            },
        },
        PaletteAction {
            id: "prev-track",
            title: "Previous Track",
            category: "Playback",
            shortcut: "P",
            icon_kind: IconKind::SkipBack,
            run: || {
                if store::app_mode() != AppMode::Video {
                    store::previous_track();
                }
            },
        },
        PaletteAction {
            id: "toggle-shuffle",
            title: "Toggle Shuffle",
            category: "Playback",
            shortcut: "S",
            icon_kind: IconKind::Shuffle,
            run: store::toggle_shuffle,
        },
        PaletteAction {
            id: "cycle-repeat",
            title: "Cycle Repeat Mode",
            category: "Playback",
            shortcut: "R",
            icon_kind: IconKind::Repeat,
            run: store::cycle_repeat,
        },
        PaletteAction {
            id: "toggle-like",
            title: "Like / Unlike Current Track",
            category: "Playback",
            shortcut: "L",
            icon_kind: IconKind::Heart,
            run: store::toggle_like_current,
        },
        PaletteAction {
            id: "open-speed",
            title: "Playback Speed & Pitch",
            category: "Playback",
            shortcut: "",
            icon_kind: IconKind::Gauge,
            run: open_speed_sheet,
        },
        PaletteAction {
            id: "open-sleep-timer",
            title: "Sleep Timer",
            category: "Playback",
            shortcut: "",
            icon_kind: IconKind::Moon,
            run: open_sleep_timer_sheet,
        },
        PaletteAction {
            id: "mode-video",
            title: "Switch to Video Mode",
            category: "Mode",
            shortcut: "",
            icon_kind: IconKind::Video,
            run: || store::set_app_mode(AppMode::Video),
        },
        PaletteAction {
            id: "mode-music",
            title: "Switch to Music Mode",
            category: "Mode",
            shortcut: "",
            icon_kind: IconKind::Headphones,
            run: || store::set_app_mode(AppMode::Music),
        },
        PaletteAction {
            id: "nav-home",
            title: "Go to Home",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Home,
            run: || switch_to_music_tab(AppTab::Home),
        },
        PaletteAction {
            id: "nav-explore",
            title: "Go to Explore",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Explore,
            run: || switch_to_music_tab(AppTab::Explore),
        },
        PaletteAction {
            id: "nav-search",
            title: "Go to Search",
            category: "Navigation",
            shortcut: "/",
            icon_kind: IconKind::Search,
            run: || switch_to_music_tab(AppTab::Search),
        },
        PaletteAction {
            id: "nav-queue",
            title: "Go to Queue",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Queue,
            run: || switch_to_music_tab(AppTab::Queue),
        },
        PaletteAction {
            id: "nav-lyrics",
            title: "Go to Synced Lyrics",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Lyrics,
            run: || switch_to_music_tab(AppTab::Lyrics),
        },
        PaletteAction {
            id: "nav-library",
            title: "Go to Library",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Library,
            run: || switch_to_music_tab(AppTab::Library),
        },
        PaletteAction {
            id: "nav-listen-together",
            title: "Go to Listen Together",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::ListenTogether,
            run: || switch_to_music_tab(AppTab::ListenTogether),
        },
        PaletteAction {
            id: "nav-settings",
            title: "Go to Settings",
            category: "Navigation",
            shortcut: "",
            icon_kind: IconKind::Settings,
            run: store::open_settings_from_any_mode,
        },
        PaletteAction {
            id: "lyrics-translate",
            title: "Toggle Lyrics Translation",
            category: "Lyrics",
            shortcut: "",
            icon_kind: IconKind::Lyrics,
            run: store::toggle_lyrics_translation,
        },
        PaletteAction {
            id: "lyrics-reset-offset",
            title: "Reset Lyrics Sync Offset (0ms)",
            category: "Lyrics",
            shortcut: "",
            icon_kind: IconKind::Refresh,
            run: store::reset_lyrics_offset_ms,
        },
        PaletteAction {
            id: "export-queue-m3u",
            title: "Export Queue as M3U Playlist",
            category: "Tools",
            shortcut: "",
            icon_kind: IconKind::Queue,
            run: store::export_queue_m3u,
        },
        PaletteAction {
            id: "export-queue-json",
            title: "Export Queue as JSON Playlist",
            category: "Tools",
            shortcut: "",
            icon_kind: IconKind::Queue,
            run: store::export_queue_json,
        },
        PaletteAction {
            id: "export-local-backup",
            title: "Export Settings & Pinned Backup JSON",
            category: "Tools",
            shortcut: "",
            icon_kind: IconKind::Download,
            run: store::export_local_backup_to_clipboard,
        },
        PaletteAction {
            id: "open-cast",
            title: "Cast / AirPlay Device Picker",
            category: "Devices",
            shortcut: "",
            icon_kind: IconKind::Cast,
            run: || store::set_cast_sheet_open(true),
        },
        PaletteAction {
            id: "toggle-theme",
            title: "Cycle Appearance Theme (System / Dark / Light)",
            category: "Appearance",
            shortcut: "",
            icon_kind: IconKind::Moon,
            run: || {
                let next = match store::theme_choice() {
                    ThemeChoice::System => ThemeChoice::Dark,
                    ThemeChoice::Dark => ThemeChoice::Light,
                    ThemeChoice::Light => ThemeChoice::System,
                };
                store::set_theme_choice(next);
            },
        },
    ]
}

fn dismiss_palette() {
    set_text_input_focused(false);
    store::close_command_palette();
}

pub fn command_palette_sheet() -> impl IntoElement {
    let query = signal(String::new());

    when(store::command_palette_open, move || {
        // Every open starts with an empty query, whichever path closed it.
        query.set(String::new());
        modal_sheet_backdrop(
            "command-palette-overlay",
            move || {
                query.set(String::new());
                dismiss_palette();
            },
            modal_panel_container(
                "Command Palette",
                "Esc to close • Enter runs top match",
                view()
                    .w_full()
                    .gap_3()
                    .child(
                        input()
                            .test_id("command-palette-input")
                            .value(move || query.get())
                            .on_change(move |v: &str| query.set(v.to_owned()))
                            .on_focus(|| set_text_input_focused(true))
                            .on_blur(|| set_text_input_focused(false))
                            .on_submit(move |_txt: &str| {
                                let needle = query.get_untracked().trim().to_ascii_lowercase();
                                if let Some(action) = palette_actions().iter().find(|a| {
                                    needle.is_empty()
                                        || a.title.to_ascii_lowercase().contains(&needle)
                                        || a.category.to_ascii_lowercase().contains(&needle)
                                }) {
                                    query.set(String::new());
                                    dismiss_palette();
                                    (action.run)();
                                }
                            })
                            .placeholder("Type a command (play, lyrics, export, backup, cast…)")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .w_full()
                            .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                            .px_3p5()
                            .text_sm()
                            .text_color(move || theme().foreground)
                            .bg(pill_glass_surface)
                            .rounded(move || theme().radius)
                            .border_1()
                            .border_color(move || theme().input)
                            .focus(|s| s.border_color(move || theme().ring)),
                    )
                    .child(scroll().max_h(px(340.0)).child(dynamic(move || {
                        let needle = query.get().trim().to_ascii_lowercase();
                        let matches: Vec<&'static PaletteAction> = palette_actions()
                            .iter()
                            .filter(|a| {
                                needle.is_empty()
                                    || a.title.to_ascii_lowercase().contains(&needle)
                                    || a.category.to_ascii_lowercase().contains(&needle)
                            })
                            .collect();
                        if matches.is_empty() {
                            return view()
                                .p_4()
                                .items_center()
                                .child(
                                    text("No matching commands")
                                        .text_sm()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .into_element();
                        }
                        view()
                            .gap_1()
                            .children(matches.into_iter().map(move |action| {
                                let run = action.run;
                                button()
                                    .test_id(&format!("cmd-palette-{}", action.id))
                                    .w_full()
                                    .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                    .px_3()
                                    .py_2()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .rounded(radius_card)
                                    .hover(|s| s.bg(pill_glass_hover))
                                    .active(|s| s.opacity(0.84))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || {
                                        query.set(String::new());
                                        dismiss_palette();
                                        run();
                                    })
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_row()
                                            .items_center()
                                            .gap_2p5()
                                            .child(icon(action.icon_kind, 16.0, move || {
                                                theme().muted_foreground
                                            }))
                                            .child(
                                                view()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .child(
                                                        text(action.title)
                                                            .number_of_lines(1)
                                                            .text_sm()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || theme().foreground),
                                                    )
                                                    .child(
                                                        text(action.category).text_xs().text_color(
                                                            move || theme().muted_foreground,
                                                        ),
                                                    ),
                                            ),
                                    )
                                    .when(!action.shortcut.is_empty(), |row| {
                                        row.child(
                                            view()
                                                .px_2()
                                                .py_0p5()
                                                .rounded(radius_pill)
                                                .bg(pill_glass_surface)
                                                .border_1()
                                                .border_color(glass_hairline)
                                                .child(
                                                    text(action.shortcut)
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                ),
                                        )
                                    })
                            }))
                            .into_element()
                    }))),
            ),
        )
    })
}
