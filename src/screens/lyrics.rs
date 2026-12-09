//! Priority Visual Surface #2: Synced Karaoke Lyrics.
//! Atmospheric artwork-driven backdrop, frosted header with sync source & step controls,
//! and virtualized list of large readable tap-to-seek lyric lines (zero backdrop blur in rows).
//! Uses semantic design tokens from `theme.json` and `crate::ui::tokens`.

use std::cell::Cell;
use std::rc::Rc;

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use resonance_contract::LyricSyncKind;

use crate::store::{self, AppTab};
use crate::ui::controls::{secondary_button, status_card, svg_icon_button};
use crate::ui::icons::IconKind;
use crate::ui::text_format::pluralize;
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, color_lyric_active, color_lyric_inactive, frosted_card_surface,
    glass_hairline, pill_glass_hover, pill_glass_surface, radius_card, radius_pill,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LyricsScrollMode {
    /// Automatically centers active line at 38% viewport height on line change.
    #[default]
    AutoFollow,
    /// User manually scrolled; suppress auto-scroll until `resume_at_unix_ms` or tap "Sync".
    UserBrowsing { resume_at_unix_ms: u64 },
}

pub const PROGRAMMATIC_SCROLL_GUARD_MS: u64 = 350;
pub const USER_BROWSING_HYSTERESIS_MS: u64 = 5_000;

/// Pure state-machine transition for synced lyrics auto-scroll hysteresis.
pub fn update_lyrics_scroll_mode(
    current: LyricsScrollMode,
    now_ms: u64,
    last_programmatic_scroll_ms: u64,
    user_scrolled: bool,
    sync_tapped: bool,
) -> LyricsScrollMode {
    if sync_tapped {
        return LyricsScrollMode::AutoFollow;
    }
    if user_scrolled {
        if now_ms.saturating_sub(last_programmatic_scroll_ms) > PROGRAMMATIC_SCROLL_GUARD_MS {
            return LyricsScrollMode::UserBrowsing {
                resume_at_unix_ms: now_ms.saturating_add(USER_BROWSING_HYSTERESIS_MS),
            };
        }
        return current;
    }
    match current {
        LyricsScrollMode::UserBrowsing { resume_at_unix_ms } if now_ms >= resume_at_unix_ms => {
            LyricsScrollMode::AutoFollow
        }
        other => other,
    }
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn effective_lyrics_pos_ms(pos_ms: u64, offset_ms: i32) -> u64 {
    pos_ms.saturating_add_signed(i64::from(offset_ms))
}

fn format_offset_label(offset_ms: i32) -> String {
    if offset_ms == 0 {
        "0ms".to_owned()
    } else if offset_ms > 0 {
        format!("+{offset_ms}ms")
    } else {
        format!("\u{2212}{}ms", offset_ms.unsigned_abs())
    }
}

pub fn lyrics_screen() -> impl IntoElement {
    let has_lyrics = move || store::current_lyrics().is_some_and(|doc| !doc.lines.is_empty());
    let list_ref = element_ref();
    let scroll_mode = signal(LyricsScrollMode::AutoFollow);
    let last_scrolled_line = Rc::new(Cell::new(None::<usize>));
    let last_prog_scroll_ms = Rc::new(Cell::new(0u64));

    let list_ref_eff = list_ref;
    let last_line_eff = last_scrolled_line.clone();
    let last_prog_eff = last_prog_scroll_ms.clone();
    effect(move || {
        let pos = effective_lyrics_pos_ms(
            store::player_snapshot().position_ms,
            store::lyrics_offset_ms(),
        );
        let active_idx = store::current_lyrics().and_then(|d| d.active_line_index(pos));
        let now = now_unix_ms();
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

    view()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .items_center()
        .p_4()
        .child(
            view()
                .relative()
                .w_full()
                .max_w(px(860.0))
                .flex_1()
                .min_h(px(0.0))
                .gap_3()
                .child(lyrics_header(has_lyrics))
                .child(
                    when(has_lyrics, {
                        let last_prog_scroll_ms = last_prog_scroll_ms.clone();
                        move || {
                            list(
                                || store::current_lyrics().map(|d| d.lines.len()).unwrap_or(0),
                                move |at| {
                                    let line = computed(move || {
                                        store::current_lyrics()
                                            .and_then(|d| d.lines.get(at.index()).cloned())
                                    });
                                    let is_active = move || {
                                        let pos = effective_lyrics_pos_ms(
                                            store::player_snapshot().position_ms,
                                            store::lyrics_offset_ms(),
                                        );
                                        store::current_lyrics()
                                            .and_then(|d| d.active_line_index(pos))
                                            == Some(at.index())
                                    };
                                    // Performance rule: ZERO blur inside list rows.
                                    button()
                                        .w_full()
                                        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                        .px_4()
                                        .py_3()
                                        .rounded(radius_card)
                                        .style_when(is_active, |s| s.bg(pill_glass_surface))
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .active(|s| s.opacity(0.85))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || {
                                            if let Some(l) = line.get_untracked()
                                                && l.end_ms > 0
                                            {
                                                scroll_mode.set(LyricsScrollMode::AutoFollow);
                                                let seek_target = l.start_ms.saturating_add_signed(
                                                    -i64::from(store::lyrics_offset_ms()),
                                                );
                                                store::seek_ms(seek_target);
                                            }
                                        })
                                        .child(dynamic(move || {
                                            let l_opt = line.get();
                                            let Some(l) = l_opt else {
                                                return view().w_full().into_element();
                                            };
                                            let settings = store::settings_snapshot();
                                            let scale = (settings.lyrics_text_size_pct as f32
                                                / 100.0)
                                                .clamp(0.75, 1.5);
                                            let active_px = 24.0 * scale;
                                            let inactive_px = 18.0 * scale;
                                            let sub_px = (13.0 * scale).clamp(11.0, 18.0);
                                            let is_centered = settings
                                                .lyrics_style
                                                .eq_ignore_ascii_case("Centered")
                                                || settings
                                                    .lyrics_style
                                                    .eq_ignore_ascii_case("Center");
                                            let pos = effective_lyrics_pos_ms(
                                                store::player_snapshot().position_ms,
                                                settings.lyrics_offset_ms,
                                            );
                                            let active_idx = store::current_lyrics()
                                                .and_then(|d| d.active_line_index(pos));
                                            let active_now = active_idx == Some(at.index());
                                            let line_px =
                                                if active_now { active_px } else { inactive_px };
                                            let base_weight =
                                                match settings.lyrics_line_weight.as_str() {
                                                    "Light" if line_px >= 18.0 => FontWeight::LIGHT,
                                                    "Light" | "Normal" | "Regular" => {
                                                        FontWeight::NORMAL
                                                    }
                                                    "Bold" => FontWeight::BOLD,
                                                    _ => FontWeight::MEDIUM,
                                                };
                                            let dist = active_idx
                                                .map(|a| at.index().abs_diff(a))
                                                .unwrap_or(1);
                                            let inactive_opacity = match dist {
                                                0 => 1.0_f32,
                                                1 => 0.64_f32,
                                                2 => 0.46_f32,
                                                _ => 0.32_f32,
                                            };
                                            let trimmed = l.text.trim();
                                            let is_instrumental =
                                                l.is_instrumental || trimmed.is_empty();
                                            let roman_sub = if settings.lyrics_romanization
                                                && !is_instrumental
                                            {
                                                resonance_core::lyrics_enrich::romanize_line(
                                                    trimmed,
                                                )
                                            } else {
                                                None
                                            };
                                            let trans_sub = if settings.lyrics_translation
                                                && !is_instrumental
                                            {
                                                resonance_core::lyrics_enrich::translate_line(
                                                    trimmed,
                                                    &settings.lyrics_target_lang,
                                                )
                                            } else {
                                                None
                                            };

                                            let mut stack = view().w_full().gap_1();
                                            if is_centered {
                                                stack = stack.items_center();
                                            }

                                            let is_word = active_now
                                                && store::current_lyrics().is_some_and(|d| {
                                                    d.sync_kind == LyricSyncKind::Word
                                                })
                                                && !l.words.is_empty();
                                            if is_word {
                                                let mut word_row = view()
                                                    .w_full()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .gap_1p5();
                                                if is_centered {
                                                    word_row = word_row.justify_center();
                                                }
                                                stack = stack.child(word_row.children(
                                                    l.words.into_iter().map(move |w| {
                                                        let lit = pos >= w.start_ms;
                                                        text(w.text)
                                                            .text_size(px(active_px))
                                                            .font_weight(FontWeight::BOLD)
                                                            .opacity(if lit {
                                                                1.0_f32
                                                            } else {
                                                                0.42_f32
                                                            })
                                                            .text_color(move || {
                                                                if lit {
                                                                    color_lyric_active()
                                                                } else {
                                                                    color_lyric_inactive()
                                                                }
                                                            })
                                                    }),
                                                ));
                                            } else {
                                                let display = if is_instrumental {
                                                    "♪".to_owned()
                                                } else {
                                                    trimmed.to_owned()
                                                };
                                                stack = stack.child(
                                                    text(display)
                                                        .text_size(px(if active_now {
                                                            active_px
                                                        } else {
                                                            inactive_px
                                                        }))
                                                        .font_weight(if active_now {
                                                            FontWeight::BOLD
                                                        } else {
                                                            base_weight
                                                        })
                                                        .opacity(if active_now {
                                                            1.0_f32
                                                        } else {
                                                            inactive_opacity
                                                        })
                                                        .transition()
                                                        .duration(|| {
                                                            crate::ui::tokens::motion::crossfade_ms(
                                                                crate::ui::tokens::motion::LYRIC_MS,
                                                                store::reduced_motion(),
                                                            )
                                                        })
                                                        .ease_out()
                                                        .text_color(move || {
                                                            if active_now {
                                                                color_lyric_active()
                                                            } else {
                                                                color_lyric_inactive()
                                                            }
                                                        }),
                                                );
                                            }

                                            if let Some(rom) = roman_sub {
                                                stack = stack.child(
                                                    text(rom)
                                                        .text_size(px(sub_px))
                                                        .text_color(color_lyric_inactive)
                                                        .opacity(if active_now {
                                                            0.84
                                                        } else {
                                                            0.56
                                                        }),
                                                );
                                            }
                                            if let Some(tr) = trans_sub {
                                                stack = stack.child(
                                                    text(tr)
                                                        .text_size(px(sub_px))
                                                        .italic()
                                                        .text_color(color_lyric_inactive)
                                                        .opacity(if active_now {
                                                            0.80
                                                        } else {
                                                            0.52
                                                        }),
                                                );
                                            }

                                            stack.into_element()
                                        }))
                                },
                            )
                            .element_ref(&list_ref)
                            .on_scroll({
                                let last_prog = last_prog_scroll_ms.clone();
                                move |_: &ScrollEvent| {
                                    let now = now_unix_ms();
                                    let next = update_lyrics_scroll_mode(
                                        scroll_mode.get_untracked(),
                                        now,
                                        last_prog.get(),
                                        true,
                                        false,
                                    );
                                    if next != scroll_mode.get_untracked() {
                                        scroll_mode.set(next);
                                    }
                                }
                            })
                            .keys(|| {
                                store::current_lyrics()
                                    .map(|d| {
                                        (0..d.lines.len())
                                            .map(|i| SharedString::from(format!("lyric-{i}")))
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default()
                            })
                            .estimated_item_size(px(56.0))
                            .flex_1()
                        }
                    })
                    .otherwise(|| {
                        view().flex_1().justify_center().child(status_card(
                            "No lyrics available",
                            "Play a song to view time-synced lyrics here.",
                            Some("Open Search"),
                            Some(Box::new(|| store::set_tab(AppTab::Search))),
                        ))
                    }),
                )
                .child(when(
                    move || {
                        has_lyrics()
                            && matches!(scroll_mode.get(), LyricsScrollMode::UserBrowsing { .. })
                    },
                    move || {
                        let list_sync = list_ref;
                        let last_prog_sync = last_prog_scroll_ms.clone();
                        view().w_full().items_center().pt_1().child(
                            button()
                                .test_id("lyrics-sync-pill")
                                .on_press(move || {
                                    scroll_mode.set(LyricsScrollMode::AutoFollow);
                                    let pos = effective_lyrics_pos_ms(
                                        store::player_snapshot().position_ms,
                                        store::lyrics_offset_ms(),
                                    );
                                    if let Some(idx) = store::current_lyrics()
                                        .and_then(|d| d.active_line_index(pos))
                                    {
                                        last_prog_sync.set(now_unix_ms());
                                        list_sync.scroll_to_index(
                                            idx as u32,
                                            percentage(0.38),
                                            px(0.0),
                                            !store::reduced_motion(),
                                        );
                                    }
                                })
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_4()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .bg(move || theme().primary)
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text("Sync to current line")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        )
                    },
                )),
        )
}

fn lyrics_header(has_lyrics: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    view()
        .p_3p5()
        .gap_3()
        .rounded(radius_card)
        .backdrop_blur(px(crate::ui::tokens::motion::GLASS_BLUR_CARD))
        .backdrop_material(BackdropMaterial::Thin)
        .bg(frosted_card_surface)
        .transition_colors()
        .duration(crate::ui::controls::ui_palette_fade_ms)
        .ease_out()
        .border_1()
        .border_color(glass_hairline)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .child(svg_icon_button(
                            IconKind::ChevronDown,
                            18.0,
                            MOBILE_MIN_TOUCH_TARGET,
                            "Back",
                            true,
                            move || theme().foreground,
                            store::go_back,
                        ))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_0p5()
                                .child(
                                    text("Lyrics")
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(move || {
                                        SharedString::from(
                                            store::player_snapshot()
                                                .current_track
                                                .map(|t| {
                                                    format!("{} — {}", t.title, t.artist_display())
                                                })
                                                .unwrap_or_else(|| "No active track".into()),
                                        )
                                    })
                                    .number_of_lines(1)
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(
                    view()
                        .px_3()
                        .py_1()
                        .rounded(radius_pill)
                        .bg(pill_glass_surface)
                        .border_1()
                        .border_color(glass_hairline)
                        .child(
                            text(move || {
                                SharedString::from(
                                    store::current_lyrics()
                                        .map(|d| {
                                            if d.sync_kind == LyricSyncKind::Plain {
                                                format!("Lyrics • {}", d.provider)
                                            } else {
                                                format!("Synced • {}", d.provider)
                                            }
                                        })
                                        .unwrap_or_else(|| "No lyrics loaded".into()),
                                )
                            })
                            .test_id("lyrics-source-badge")
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(when(has_lyrics, || {
            let translation_on = || store::settings_snapshot().lyrics_translation;
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(move || {
                        let pos = effective_lyrics_pos_ms(
                            store::player_snapshot().position_ms,
                            store::lyrics_offset_ms(),
                        );
                        let line_info = store::current_lyrics()
                            .map(|d| {
                                let total = d.lines.len();
                                match d.active_line_index(pos) {
                                    Some(i) => format!("Line {} / {}", i + 1, total),
                                    None if d.sync_kind == LyricSyncKind::Plain => {
                                        pluralize(total, "line", "lines")
                                    }
                                    None => pluralize(total, "timed line", "timed lines"),
                                }
                            })
                            .unwrap_or_default();
                        SharedString::from(line_info)
                    })
                    .test_id("lyrics-line-counter")
                    .text_xs()
                    .tabular_nums()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            button()
                                .test_id("lyrics-translation-toggle")
                                .accessibility_label("Toggle lyrics translation")
                                .selected(translation_on)
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_3()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if translation_on() {
                                        theme().primary
                                    } else {
                                        pill_glass_surface()
                                    }
                                })
                                .border_1()
                                .border_color(glass_hairline)
                                .hover(|s| s.opacity(0.9))
                                .active(|s| s.opacity(0.8))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(store::toggle_lyrics_translation)
                                .child(
                                    text(move || {
                                        if translation_on() {
                                            SharedString::from("Translate: On")
                                        } else {
                                            SharedString::from("Translate")
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if translation_on() {
                                            theme().primary_foreground
                                        } else {
                                            theme().foreground
                                        }
                                    }),
                                ),
                        )
                        .child(
                            text("Timing")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(secondary_button("\u{2212}100ms", || {
                            store::adjust_lyrics_offset_ms(-100);
                        }))
                        .child(
                            button()
                                .test_id("lyrics-offset-reset")
                                .accessibility_label("Reset lyrics timing offset")
                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                .px_3()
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
                                .on_press(store::reset_lyrics_offset_ms)
                                .child(
                                    text(move || {
                                        SharedString::from(format_offset_label(
                                            store::lyrics_offset_ms(),
                                        ))
                                    })
                                    .text_xs()
                                    .tabular_nums()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(secondary_button("+100ms", || {
                            store::adjust_lyrics_offset_ms(100);
                        }))
                        .child(
                            text("Seek")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(secondary_button("\u{2212}5s", || {
                            let pos = store::player_snapshot().position_ms;
                            store::seek_ms(pos.saturating_sub(5_000));
                        }))
                        .child(secondary_button("+5s", || {
                            let pos = store::player_snapshot().position_ms;
                            store::seek_ms(pos.saturating_add(5_000));
                        })),
                )
        }))
}
