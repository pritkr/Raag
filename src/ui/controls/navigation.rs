//! Reusable navigation primitives, mobile bottom nav bar, and global keyboard shortcuts.
//! Zero raw color literals — semantic theme tokens only.

use std::sync::atomic::{AtomicBool, Ordering};

use nsh_base::{button, theme};
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use resonance_contract::AppMode;

use crate::store::{self, AppTab, VideoTab};
use crate::ui::controls::sleep_timer_sheet::{close_sleep_timer_sheet, is_sleep_timer_sheet_open};
use crate::ui::controls::speed_sheet::{close_speed_sheet, is_speed_sheet_open};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, frosted_bar_surface, glass_hairline, motion, pill_glass_hover,
    sidebar_active_surface,
};

static TEXT_INPUT_FOCUSED: AtomicBool = AtomicBool::new(false);
static LAST_INPUT_WAS_KEYBOARD: AtomicBool = AtomicBool::new(false);

pub fn set_text_input_focused(focused: bool) {
    TEXT_INPUT_FOCUSED.store(focused, Ordering::SeqCst);
}

pub fn is_text_input_focused() -> bool {
    TEXT_INPUT_FOCUSED.load(Ordering::SeqCst)
}

/// Marks the most recent interaction as keyboard-initiated so high-frequency shortcut
/// transitions run at 0ms (never animated per emil-design-eng).
pub fn mark_keyboard_interaction() {
    LAST_INPUT_WAS_KEYBOARD.store(true, Ordering::SeqCst);
}

pub fn mark_pointer_interaction() {
    LAST_INPUT_WAS_KEYBOARD.store(false, Ordering::SeqCst);
}

pub fn last_interaction_was_keyboard() -> bool {
    LAST_INPUT_WAS_KEYBOARD.load(Ordering::SeqCst)
}

/// Shared pointer-press transition duration (0ms under reduced motion or keyboard navigation).
pub fn ui_press_ms() -> f32 {
    motion::effective_duration_ms(
        motion::PRESS_MS,
        store::reduced_motion(),
        last_interaction_was_keyboard(),
    )
}

/// Shared tactile active press scale (`0.97`, or `1.0` under reduced motion / keyboard navigation).
pub fn ui_press_scale() -> f32 {
    if store::reduced_motion() || last_interaction_was_keyboard() {
        1.0
    } else {
        motion::PRESS_SCALE
    }
}

/// Shared desktop sidebar collapse/expand duration (200ms on pointer, 0ms on keyboard/reduced motion).
pub fn ui_sidebar_ms() -> f32 {
    motion::effective_duration_ms(
        motion::SIDEBAR_MS,
        store::reduced_motion(),
        last_interaction_was_keyboard(),
    )
}

/// Shared non-spatial color cross-fade duration matching `ambient_shell_backdrop` (`250ms`, or `200ms` reduced).
pub fn ui_palette_fade_ms() -> f32 {
    motion::crossfade_ms(motion::PALETTE_FADE_MS, store::reduced_motion())
}

/// Completes a vertical drag-to-dismiss gesture (mobile/Android sheet or mobile Now Playing).
/// Reads the live bound offset (`value_y`) so interrupted mid-spring catches dismiss accurately,
/// calls `on_dismiss` immediately past thresholds (no exit animation), and otherwise springs
/// back to rest carrying the gesture's release velocity (instant snap under reduced motion).
pub fn finish_vertical_dismiss_pan(
    drag_y: AnimatedValue,
    e: &PanEvent,
    min_distance: f32,
    min_velocity: f32,
    on_dismiss: &dyn Fn(),
) {
    let dy = e.value_y.unwrap_or(e.translation.y.0);
    let should_dismiss =
        !e.cancelled && (dy >= min_distance || (dy > 24.0 && e.velocity_y >= min_velocity));
    if should_dismiss {
        on_dismiss();
    } else if store::reduced_motion() {
        drag_y.set(0.0);
    } else {
        drag_y.spring(
            0.0,
            Spring {
                velocity: Some(e.velocity_y),
                ..Spring::default()
            },
        );
    }
}

/// Accessible navigation pill button (>= 48dp touch height).
pub fn nav_pill_button(
    kind: IconKind,
    label: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .selected(active)
        .on_press(move || {
            mark_pointer_interaction();
            on_press();
        })
        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
        .px_3()
        .flex_row()
        .items_center()
        .gap_3()
        .rounded(move || theme().radius)
        .bg(move || {
            if active() {
                sidebar_active_surface()
            } else {
                theme().background
            }
        })
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(kind, 18.0, move || {
            if active() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }))
        .child(
            text(label)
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

/// Consistent shelf / section header row with title and optional trailing subtitle.
pub fn section_header_row(
    title: impl IntoReactive<SharedString>,
    trailing: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            text(title)
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(trailing)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// Reusable Mobile Bottom Navigation Bar with `.flex_shrink_0()`, `.min_h(px(62.0))`,
/// `.pb_safe_area_plus(px(6.0))`, and `>= 48dp` targets so labels are never clipped.
pub fn mobile_bottom_nav_bar<I>(items: I) -> impl IntoElement
where
    I: IntoIterator,
    I::Item: IntoElement,
{
    view()
        .test_id("mobile-bottom-nav")
        .w_full()
        .flex_shrink_0()
        .min_h(px(62.0))
        .pt_1p5()
        .pb_safe_area_plus(px(6.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_around()
        .bg(frosted_bar_surface)
        .transition_colors()
        .duration(ui_palette_fade_ms)
        .ease_out()
        .border_t_1()
        .border_color(glass_hairline)
        .children(items)
}

/// Responsive shell layout helper notes for Wave 1.5 integration into `shell.rs`.
pub fn desktop_responsive_shell_helpers() -> (bool, u32) {
    (
        crate::ui::tokens::breakpoint_is_desktop(),
        crate::ui::tokens::grid_columns(),
    )
}

/// Grouped keyboard shortcut documentation backed directly by [`dispatch_global_shortcut`].
pub struct ShortcutGroup {
    pub title: &'static str,
    pub items: &'static [(&'static str, &'static str)],
}

/// Platform-appropriate search shortcut badge (`⌘K` on macOS, `Ctrl+K` on Linux/other desktops).
pub const fn search_shortcut_badge() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘K"
    } else {
        "Ctrl+K"
    }
}

/// Platform-appropriate search shortcut legend (`⌘K / /` on macOS, `Ctrl+K / /` on Linux/other desktops).
const SEARCH_SHORTCUT_LEGEND: &str = if cfg!(target_os = "macos") {
    "⌘K / /"
} else {
    "Ctrl+K / /"
};

/// Platform-appropriate command palette shortcut legend (`⌘P` on macOS, `Ctrl+P` on Linux/other desktops).
const COMMAND_PALETTE_SHORTCUT_LEGEND: &str = if cfg!(target_os = "macos") {
    "⌘P / ⇧⌘P"
} else {
    "Ctrl+P / Ctrl+Shift+P"
};

/// Single source of truth for in-app keyboard shortcut documentation (Popover & Settings),
/// matching every binding handled by [`dispatch_global_shortcut`].
pub const GLOBAL_SHORTCUT_GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "Playback",
        items: &[
            ("Space", "Play / Pause"),
            ("← / →", "Seek ±5s (accumulates to ±15s)"),
            ("Shift + ← / →", "Seek ±15 seconds"),
            ("N / P", "Next / Previous track"),
            ("S / R", "Shuffle / Repeat"),
        ],
    },
    ShortcutGroup {
        title: "Video & Shorts",
        items: &[
            ("Hold Space", "2× speed in Video"),
            ("F", "Toggle Fullscreen"),
            ("I", "Toggle Picture-in-Picture"),
            ("J / K", "Next / Previous Short"),
        ],
    },
    ShortcutGroup {
        title: "Audio & Library",
        items: &[
            ("↑ / ↓", "Volume up / down (±5%)"),
            ("M", "Mute / Unmute"),
            ("L", "Like current media"),
        ],
    },
    ShortcutGroup {
        title: "Navigation",
        items: &[
            (COMMAND_PALETTE_SHORTCUT_LEGEND, "Command palette"),
            (SEARCH_SHORTCUT_LEGEND, "Focus search"),
            ("Esc", "Close active overlay"),
        ],
    },
];

/// Returns `true` if `key` is a recognized global shortcut and is allowed under `input_focused`.
pub fn is_shortcut_allowed(key: &str, input_focused: bool) -> bool {
    if input_focused && !matches!(key, "mod+k" | "mod+p" | "mod+shift+p" | "escape") {
        return false;
    }
    matches!(
        key,
        "mod+k"
            | "mod+p"
            | "mod+shift+p"
            | "escape"
            | "space"
            | "left"
            | "right"
            | "shift+left"
            | "shift+right"
            | "n"
            | "p"
            | "l"
            | "m"
            | "s"
            | "r"
            | "f"
            | "i"
            | "j"
            | "k"
            | "up"
            | "down"
            | "/"
    )
}

fn shortcut_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Pure, testable global keyboard shortcut dispatcher.
/// Single-letter and arrow shortcuts are suppressed when `input_focused == true`;
/// modifier shortcuts (`mod+k`, `mod+p`, `mod+shift+p`, `escape`) always execute.
pub fn dispatch_global_shortcut(key: &str, input_focused: bool) -> bool {
    // Resolve the text-input guard before touching any reactive store signal:
    // tests call this directly off the UI runtime.
    if input_focused && !matches!(key, "mod+k" | "mod+p" | "mod+shift+p" | "escape") {
        return false;
    }
    let in_video = store::app_mode() == AppMode::Video && store::active_tab() != AppTab::Settings;
    // A real watch session, not just Video mode: Space/seek must never drive a
    // phantom player and steal the audio session from background music.
    let in_video_player = in_video && store::video_watch_opened();
    let video_tab = store::active_video_tab();

    match key {
        "mod+k" => {
            if in_video {
                store::set_video_tab(VideoTab::VideoSearch);
            } else {
                store::set_tab(AppTab::Search);
            }
            true
        }
        "mod+p" | "mod+shift+p" => {
            store::toggle_command_palette();
            true
        }
        "escape" => {
            if store::command_palette_open() {
                set_text_input_focused(false);
                store::close_command_palette();
                return true;
            }
            if in_video {
                let vs = store::video_snapshot();
                if vs.quality_menu_open || vs.speed_menu_open || vs.caption_menu_open {
                    store::video_close_menus();
                    return true;
                }
                if vs.player.is_fullscreen {
                    store::video_toggle_fullscreen();
                    return true;
                }
                if store::active_video_tab() == VideoTab::Watch {
                    store::go_back();
                    return true;
                }
            }
            if store::add_to_playlist_track().is_some() {
                store::close_add_to_playlist_sheet();
                return true;
            }
            if store::active_track_sheet().is_some() {
                store::close_track_sheet();
                return true;
            }
            if is_sleep_timer_sheet_open() {
                close_sleep_timer_sheet();
                return true;
            }
            if is_speed_sheet_open() {
                close_speed_sheet();
                return true;
            }
            if store::auth_sheet_open() {
                store::close_auth_sheet();
                return true;
            }
            if store::cast_sheet_open() {
                store::set_cast_sheet_open(false);
                return true;
            }
            if store::search_dropdown_open() {
                store::set_search_dropdown_open(false);
                return true;
            }
            if store::volume_popover_open() {
                store::set_volume_popover_open(false);
                return true;
            }
            if store::miniplayer_open() {
                store::set_miniplayer_open(false);
                return true;
            }
            if matches!(store::active_tab(), AppTab::NowPlaying | AppTab::Lyrics) {
                store::go_back();
            }
            true
        }
        _ if input_focused => false,
        "space" => {
            if in_video_player {
                store::video_toggle_play_pause();
            } else if in_video {
                // Video mode without an opened video: no phantom player, and
                // do not steal the audio session from background music.
                return false;
            } else {
                store::toggle_play_pause();
            }
            true
        }
        "left" => {
            if in_video_player {
                store::video_arrow_skip(false, shortcut_now_ms());
            } else {
                let pos = store::player_snapshot().position_ms;
                store::seek_ms(pos.saturating_sub(5_000));
            }
            true
        }
        "right" => {
            if in_video_player {
                store::video_arrow_skip(true, shortcut_now_ms());
            } else {
                let pos = store::player_snapshot().position_ms;
                store::seek_ms(pos.saturating_add(5_000));
            }
            true
        }
        "shift+left" => {
            if in_video_player {
                let pos = store::video_player_snapshot().position_ms;
                store::video_seek_ms(pos.saturating_sub(15_000));
            } else {
                let pos = store::player_snapshot().position_ms;
                store::seek_ms(pos.saturating_sub(15_000));
            }
            true
        }
        "shift+right" => {
            if in_video_player {
                let pos = store::video_player_snapshot().position_ms;
                store::video_seek_ms(pos.saturating_add(15_000));
            } else {
                let pos = store::player_snapshot().position_ms;
                store::seek_ms(pos.saturating_add(15_000));
            }
            true
        }
        "f" => {
            if in_video_player {
                store::video_toggle_fullscreen();
                true
            } else {
                false
            }
        }
        "i" => {
            if in_video_player {
                store::video_toggle_pip();
                true
            } else {
                false
            }
        }
        "j" => {
            if in_video && video_tab == VideoTab::Shorts {
                store::step_short(1);
                true
            } else {
                false
            }
        }
        "k" => {
            if in_video && video_tab == VideoTab::Shorts {
                store::step_short(-1);
                true
            } else {
                false
            }
        }
        "n" => {
            // Music queue commands stay out of Video mode so they never
            // silently change background music while watching.
            if in_video {
                false
            } else {
                store::next_track();
                true
            }
        }
        "p" => {
            if in_video {
                false
            } else {
                store::previous_track();
                true
            }
        }
        "l" => {
            if in_video_player {
                store::video_toggle_like();
            } else {
                store::toggle_like_current();
            }
            true
        }
        "m" => {
            if in_video_player {
                store::video_toggle_mute();
            } else {
                store::toggle_mute();
            }
            true
        }
        "s" => {
            if in_video {
                false
            } else {
                store::toggle_shuffle();
                true
            }
        }
        "r" => {
            if in_video {
                false
            } else {
                store::cycle_repeat();
                true
            }
        }
        "up" => {
            if in_video && video_tab == VideoTab::Shorts {
                store::step_short(-1);
            } else if in_video_player {
                store::video_volume_arrow(true, shortcut_now_ms());
            } else {
                store::adjust_volume(0.05);
            }
            true
        }
        "down" => {
            if in_video && video_tab == VideoTab::Shorts {
                store::step_short(1);
            } else if in_video_player {
                store::video_volume_arrow(false, shortcut_now_ms());
            } else {
                store::adjust_volume(-0.05);
            }
            true
        }
        "/" => {
            if in_video {
                store::set_video_tab(VideoTab::VideoSearch);
            } else {
                store::set_tab(AppTab::Search);
            }
            true
        }
        _ => false,
    }
}

/// Registers the full global keyboard shortcut map on the NSH window (stitched into `src/lib.rs` in Wave 1.5).
pub fn register_global_shortcuts() {
    let not_editing = KeyOptions {
        when: When::NotEditing,
        ..Default::default()
    };
    for key in [
        "space",
        "left",
        "right",
        "shift+left",
        "shift+right",
        "n",
        "p",
        "l",
        "m",
        "s",
        "r",
        "f",
        "i",
        "j",
        "k",
        "up",
        "down",
        "/",
    ] {
        on_key_with(key, not_editing, move |_| {
            mark_keyboard_interaction();
            dispatch_global_shortcut(key, is_text_input_focused());
        });
    }
    on_key("mod+k", |_| {
        mark_keyboard_interaction();
        dispatch_global_shortcut("mod+k", is_text_input_focused());
    });
    on_key("mod+p", |_| {
        mark_keyboard_interaction();
        dispatch_global_shortcut("mod+p", is_text_input_focused());
    });
    on_key("mod+shift+p", |_| {
        mark_keyboard_interaction();
        dispatch_global_shortcut("mod+shift+p", is_text_input_focused());
    });
    // Escape must work while a text input is focused: the palette advertises
    // "Esc to close", and the shortcut chain already handles that case.
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..Default::default()
        },
        |_| {
            mark_keyboard_interaction();
            dispatch_global_shortcut("escape", is_text_input_focused());
        },
    );
}
