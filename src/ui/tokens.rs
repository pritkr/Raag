//! Semantic theme, glass, motion, and typography tokens reading from `theme.json` via `nsh_base::theme()`.
//!
//! Zero raw hex/RGB values in presentation code (`src/screens/`, `src/ui/controls/`).
//! All static glass, pill, cover-gradient, and genre-tint colors live in `theme.json`.

use std::time::Duration;

use nsh_base::theme;
use nsh_core::prelude::*;
use resonance_contract::{VideoSponsorCategory, VideoThemePreset};
use resonance_core::palette::AmbientPalette;

/// Breakpoint separating mobile bottom-bar layout from desktop sidebar layout.
pub const DESKTOP_MIN_WIDTH: f32 = 820.0;

/// Breakpoint enabling the persistent Desktop right-hand Queue/Lyrics panel (when toggled or wide).
pub const DESKTOP_PANEL_MIN_WIDTH: f32 = 1080.0;

/// Minimum interactive touch target on Android/mobile per Binary Visual Rubric #1.
pub const MOBILE_MIN_TOUCH_TARGET: f32 = 48.0;

/// Compact narrow-mobile threshold (320px–379px) for responsive reflow & artwork scaling.
pub const NARROW_VIEWPORT_MAX_WIDTH: f32 = 380.0;

/// Optimal prose line-length cap (~60–72ch at 14–16px body size).
pub const PROSE_MAX_WIDTH: f32 = 660.0;

/// Motion & glass-blur tokens honoring system reduced-motion and emil-design-eng cadence.
pub mod motion {
    use super::*;

    pub const FAST_MS: u64 = 120;
    pub const NORMAL_MS: u64 = 180;
    pub const SPRING_MS: u64 = 240;

    /// Micro-interaction press response duration (ms, Apple instant pointer-down cadence).
    pub const PRESS_MS: f32 = 100.0;
    /// Toggle switch track color & thumb glide duration (ms).
    pub const SWITCH_MS: f32 = 160.0;
    /// Artwork-driven ambient shader palette cross-fade duration (ms).
    pub const PALETTE_FADE_MS: f32 = 250.0;
    /// Calm non-spatial opacity/color cross-fade duration under reduced motion (ms).
    pub const REDUCED_CROSSFADE_MS: f32 = 200.0;
    /// Ambient stage intensity ramp between Browse and Now Playing (ms).
    pub const STAGE_INTENSITY_MS: f32 = 250.0;
    /// Desktop sidebar collapse/expand transition duration (ms).
    pub const SIDEBAR_MS: f32 = 200.0;
    /// Floating status toast entrance duration (ms).
    pub const TOAST_ENTER_MS: f32 = 180.0;
    /// Desktop right-hand side panel entrance duration (ms).
    pub const PANEL_ENTER_MS: f32 = 200.0;
    /// Mobile/Android modal bottom sheet entrance duration (ms).
    pub const SHEET_ENTER_MS: f32 = 220.0;
    /// Mobile Now Playing screen entrance duration (ms).
    pub const PLAYER_ENTER_MS: f32 = 240.0;
    /// Synced lyric active-line handoff duration (ms).
    pub const LYRIC_MS: f32 = 200.0;
    /// Tactile confirmation duration for Like / Play-Pause state toggles (ms).
    pub const ICON_FEEDBACK_MS: f32 = 140.0;
    /// Tactile button press scale (exact 0.97, gated by `!store::reduced_motion()`).
    pub const PRESS_SCALE: f32 = 0.97;
    /// Minimum downward pan distance (pt) to dismiss a mobile/Android bottom sheet.
    pub const SHEET_DISMISS_DISTANCE: f32 = 96.0;
    /// Minimum downward fling velocity (pt/s) to dismiss a mobile/Android bottom sheet.
    pub const SHEET_DISMISS_VELOCITY: f32 = 680.0;
    /// Minimum downward pan distance (pt) to collapse mobile Now Playing.
    pub const PLAYER_DISMISS_DISTANCE: f32 = 112.0;
    /// Minimum downward fling velocity (pt/s) to collapse mobile Now Playing.
    pub const PLAYER_DISMISS_VELOCITY: f32 = 720.0;

    /// Strictly capped backdrop blur tokens (< 20px for crisp 60/120fps glass compositing).
    /// Nested overlays and cards use lighter 12px blur to avoid heavy stacked double-readback passes.
    pub const GLASS_BLUR_BAR: f32 = 18.0;
    pub const GLASS_BLUR_SIDEBAR: f32 = 16.0;
    pub const GLASS_BLUR_OVERLAY: f32 = 12.0;
    pub const GLASS_BLUR_CARD: f32 = 12.0;

    pub fn duration_ms(base_ms: u64, reduced_motion: bool) -> Duration {
        if reduced_motion {
            Duration::from_millis(0)
        } else {
            Duration::from_millis(base_ms)
        }
    }

    pub fn transition_ms(base_ms: f32, reduced_motion: bool) -> f32 {
        if reduced_motion { 0.0 } else { base_ms }
    }

    /// Preserves gentle non-spatial opacity/color cross-fades under reduced motion
    /// so palettes, lyrics, and overlays never snap harshly while motion/transforms stay off.
    pub fn crossfade_ms(base_ms: f32, reduced_motion: bool) -> f32 {
        if reduced_motion {
            REDUCED_CROSSFADE_MS.min(base_ms)
        } else {
            base_ms
        }
    }

    /// Keyboard-initiated high-frequency actions always execute at 0ms (never animated).
    pub fn effective_duration_ms(base_ms: f32, reduced_motion: bool, from_keyboard: bool) -> f32 {
        if reduced_motion || from_keyboard {
            0.0
        } else {
            base_ms
        }
    }
}

pub fn is_desktop_layout() -> bool {
    window().width.0 >= DESKTOP_MIN_WIDTH
}

/// Reactive breakpoint helper matching `is_desktop_layout()`.
pub fn breakpoint_is_desktop() -> bool {
    window().width.0 >= DESKTOP_MIN_WIDTH
}

/// Responsive grid column count based on current window width.
pub fn grid_columns() -> u32 {
    let w = window().width.0;
    if w >= 1280.0 {
        5
    } else if w >= 960.0 {
        4
    } else if w >= 640.0 {
        3
    } else {
        2
    }
}

/// Responsive 16:9 YouTube video grid column count (1 on mobile, 2–4 on desktop).
pub fn video_grid_columns() -> usize {
    let w = window().width.0;
    if w >= 1400.0 {
        4
    } else if w >= 1040.0 {
        3
    } else if w >= 660.0 {
        2
    } else {
        1
    }
}

pub fn is_narrow_viewport() -> bool {
    window().width.0 < NARROW_VIEWPORT_MAX_WIDTH
}

pub fn is_desktop_panel_visible() -> bool {
    window().width.0 >= DESKTOP_PANEL_MIN_WIDTH
}

pub fn radius_card() -> Points {
    px(theme().number("radius-card").unwrap_or(12.0))
}

pub fn radius_inset() -> Points {
    px(theme().number("radius-inset").unwrap_or(8.0))
}

/// Concentric inner radius for elements nested inside a `radius_panel` container (`18px - 10px - 1px = 7px`).
pub fn radius_panel_inner() -> Points {
    px((theme().number("radius-panel").unwrap_or(18.0) - 11.0).max(4.0))
}

/// Concentric inner radius for tabs/segments nested inside a `radius_card` container (`12px - 4px = 8px`).
pub fn radius_tab_inner() -> Points {
    radius_inset()
}

pub fn radius_panel() -> Points {
    px(theme().number("radius-panel").unwrap_or(18.0))
}

pub fn radius_pill() -> Points {
    px(theme().number("radius-pill").unwrap_or(999.0))
}

fn rgb_u8_to_hsla(c: [u8; 3], alpha: f32) -> Hsla {
    let packed = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32);
    let mut h: Hsla = rgb(packed).into();
    h.a = alpha.clamp(0.0, 1.0);
    h
}

/// Artwork-driven atmospheric ambient backdrop surface for Now Playing & Synced Lyrics,
/// calibrated per scheme to preserve WCAG AA contrast (>= 11:1 dark, >= 13:1 light).
/// Falls back to clean solid `theme().background` when Dynamic Background is disabled.
pub fn ambient_backdrop_color(palette: AmbientPalette) -> AdaptiveColor {
    let preset = crate::store::video_theme_preset();
    if preset == VideoThemePreset::MaterialBlack {
        return theme().color("oled-canvas").unwrap_or(theme().background);
    }
    if preset == VideoThemePreset::MaterialLight || !crate::store::dynamic_background() {
        return theme().background;
    }
    AdaptiveColor::new(
        rgb_u8_to_hsla(palette.light_backdrop, 1.0),
        rgb_u8_to_hsla(palette.dark_backdrop, 1.0),
    )
}

/// Artwork-driven elevated glow / halo accent behind album art & active ambient highlights.
pub fn ambient_accent_color(palette: AmbientPalette) -> AdaptiveColor {
    AdaptiveColor::new(
        rgb_u8_to_hsla(palette.light_accent, 0.94),
        rgb_u8_to_hsla(palette.dark_accent, 0.94),
    )
}

fn hsla_to_rgb_u8(h: Hsla) -> [u8; 3] {
    let hue = h.h.rem_euclid(1.0);
    let s = h.s.clamp(0.0, 1.0);
    let l = h.l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((hue * 6.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = if hue < 1.0 / 6.0 {
        (c, x, 0.0)
    } else if hue < 2.0 / 6.0 {
        (x, c, 0.0)
    } else if hue < 3.0 / 6.0 {
        (0.0, c, x)
    } else if hue < 4.0 / 6.0 {
        (0.0, x, c)
    } else if hue < 5.0 / 6.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn ambient_shader_palette_triple_for_scheme(
    palette: AmbientPalette,
    preset: crate::store::AppearancePreset,
    is_dark: bool,
) -> (Hsla, Hsla, Hsla) {
    let base = if is_dark {
        rgb_u8_to_hsla(palette.dark_backdrop, 1.0)
    } else {
        rgb_u8_to_hsla(palette.light_backdrop, 1.0)
    };
    let accent = if is_dark {
        rgb_u8_to_hsla(palette.dark_accent, 1.0)
    } else {
        rgb_u8_to_hsla(palette.light_accent, 1.0)
    };
    let secondary = if is_dark {
        rgb_u8_to_hsla(palette.dark_secondary, 1.0)
    } else {
        rgb_u8_to_hsla(palette.light_secondary, 1.0)
    };

    let mut c1 = base;
    c1.s = (c1.s * 1.18).clamp(0.18, 0.76);
    c1.a = 1.0;

    let mut c2 = accent;
    if is_dark {
        c2.s = (c2.s * 1.28).clamp(0.62, 0.96);
        c2.l = c2.l.clamp(0.42, 0.58);
    } else {
        c2.s = (c2.s * 1.24).clamp(0.42, 0.78);
        c2.l = c2.l.clamp(0.72, 0.85);
    }
    c2.a = 1.0;

    // Real cover-art secondary accent for lush dual-color ytm-rs glass depth
    let mut c3 = secondary;
    if is_dark {
        c3.s = (c3.s * 1.20).clamp(0.54, 0.92);
        c3.l = c3.l.clamp(0.36, 0.52);
    } else {
        c3.s = (c3.s * 1.16).clamp(0.36, 0.72);
        c3.l = c3.l.clamp(0.74, 0.86);
    }
    c3.a = 1.0;

    match preset {
        crate::store::AppearancePreset::RaagAmbient => {}
        crate::store::AppearancePreset::AppleMusic => {
            c2.s = (c2.s * 1.22).clamp(0.72, 0.98);
            c3.h = (c2.h + 0.20).fract();
            if is_dark {
                c1.s = (c1.s * 1.25).clamp(0.35, 0.82);
                c2.l = (c2.l * 1.12).clamp(0.42, 0.56);
                c3.s = (c3.s * 1.15).clamp(0.62, 0.94);
                c3.l = (c3.l * 1.10).clamp(0.32, 0.48);
            }
        }
        crate::store::AppearancePreset::AppleTify => {
            c1.h = 0.40;
            c2.h = 0.39;
            c3.h = 0.47;
            if is_dark {
                c1.s = 0.32;
                c1.l = 0.08;
                c2.s = 0.82;
                c2.l = 0.38;
                c3.s = 0.68;
                c3.l = 0.28;
            } else {
                c1.s = 0.22;
                c2.s = 0.58;
                c3.s = 0.48;
            }
        }
        crate::store::AppearancePreset::BetterYtm => {
            c1.s = (c1.s * 0.32).clamp(0.04, 0.16);
            c2.s = (c2.s * 0.58).clamp(0.22, 0.52);
            c3.s = (c3.s * 0.48).clamp(0.18, 0.42);
            if is_dark {
                c1.l = 0.06;
                c2.l = 0.24;
                c3.l = 0.19;
            }
        }
        crate::store::AppearancePreset::Burn => {
            c1.h = 0.02;
            c2.h = 0.03;
            c3.h = 0.09;
            if is_dark {
                c1.s = 0.56;
                c1.l = 0.11;
                c2.s = 0.90;
                c2.l = 0.44;
                c3.s = 0.84;
                c3.l = 0.34;
            } else {
                c1.s = 0.30;
                c2.s = 0.68;
                c3.s = 0.58;
            }
        }
        crate::store::AppearancePreset::Clarity => {
            c1.h = 0.56;
            c2.s = (c2.s * 0.78).clamp(0.36, 0.72);
            c3.h = (c2.h + 0.48).fract();
            if is_dark {
                c1.s = 0.34;
                c1.l = 0.10;
                c2.l = (c2.l * 0.96).clamp(0.34, 0.46);
                c3.l = (c3.l * 0.96).clamp(0.28, 0.40);
            }
        }
    }

    (c1, c2, c3)
}

/// Resolves an artwork `AmbientPalette` + active `AppearancePreset` into RGB triples for preview hosts.
pub fn ambient_shader_palette_rgb_for_scheme(
    palette: AmbientPalette,
    preset: crate::store::AppearancePreset,
    is_dark: bool,
) -> ([u8; 3], [u8; 3], [u8; 3]) {
    let (c1, c2, c3) = ambient_shader_palette_triple_for_scheme(palette, preset, is_dark);
    (hsla_to_rgb_u8(c1), hsla_to_rgb_u8(c2), hsla_to_rgb_u8(c3))
}

/// Resolves an artwork `AmbientPalette` into a 3-color harmonic HSLA triple for the GPU ambient
/// drift shader under the currently active color scheme (`c1` deep base, `c2` luminous primary aurora,
/// `c3` analogous warm/cool harmonic drift).
pub fn ambient_shader_palette_triple(palette: AmbientPalette) -> (Hsla, Hsla, Hsla) {
    let base = color(ambient_backdrop_color(palette));
    let is_dark = base.l < 0.5;
    let preset = crate::store::appearance_preset();
    ambient_shader_palette_triple_for_scheme(palette, preset, is_dark)
}

/// Live gradient pair for a given `AppearancePreset` computed from the active song's cover palette.
pub fn ambient_preset_preview_pair(
    palette: AmbientPalette,
    preset: crate::store::AppearancePreset,
) -> (AdaptiveColor, AdaptiveColor) {
    let (l_base, l_accent, l_comp) =
        ambient_shader_palette_triple_for_scheme(palette, preset, false);
    let (d_base, d_accent, d_comp) =
        ambient_shader_palette_triple_for_scheme(palette, preset, true);
    let from = AdaptiveColor::new(
        Hsla {
            l: (l_accent.l * 0.88 + l_base.l * 0.12).clamp(0.45, 0.86),
            ..l_accent
        },
        Hsla {
            l: (d_accent.l * 0.90 + d_base.l * 0.10).clamp(0.18, 0.50),
            ..d_accent
        },
    );
    let to = AdaptiveColor::new(
        Hsla {
            l: (l_comp.l * 0.72 + l_base.l * 0.28).clamp(0.40, 0.88),
            ..l_comp
        },
        Hsla {
            l: (d_comp.l * 0.68 + d_base.l * 0.32).clamp(0.10, 0.38),
            ..d_comp
        },
    );
    (from, to)
}

/// Active track accent tint for the thin full-width bottom player progress bar.
pub fn ambient_progress_color(palette: AmbientPalette) -> AdaptiveColor {
    let boost = |c: [u8; 3], light_mode: bool| -> [u8; 3] {
        if light_mode {
            // Deepen slightly so progress stands out cleanly in Light mode
            [
                (c[0] as f32 * 0.62) as u8,
                (c[1] as f32 * 0.62) as u8,
                (c[2] as f32 * 0.62) as u8,
            ]
        } else {
            // Brighten toward crisp luminous white-tinted accent in Dark mode
            [
                ((c[0] as f32 * 0.35) + 165.0).min(255.0) as u8,
                ((c[1] as f32 * 0.35) + 165.0).min(255.0) as u8,
                ((c[2] as f32 * 0.35) + 165.0).min(255.0) as u8,
            ]
        }
    };
    AdaptiveColor::new(
        rgb_u8_to_hsla(boost(palette.light_accent, true), 1.0),
        rgb_u8_to_hsla(boost(palette.dark_accent, false), 1.0),
    )
}

/// Subtle warm top-ambient tint matching the reference YouTube Music Desktop canvas glow.
pub fn color_ambient_warm() -> AdaptiveColor {
    theme().color("ambient-warm").unwrap_or(theme().accent)
}

fn mix_hsla_srgb(base: Hsla, tint: Hsla, strength: f32, alpha: f32) -> Hsla {
    let t = strength.clamp(0.0, 1.0);
    let b_rgb = hsla_to_rgb_u8(base);
    let t_rgb = hsla_to_rgb_u8(tint);
    let blended = [
        ((b_rgb[0] as f32) * (1.0 - t) + (t_rgb[0] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        ((b_rgb[1] as f32) * (1.0 - t) + (t_rgb[1] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        ((b_rgb[2] as f32) * (1.0 - t) + (t_rgb[2] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    ];
    rgb_u8_to_hsla(blended, alpha)
}

/// Gently tints frosted glass chrome with 5%–8% of the active track's calibrated ambient accent
/// so player bars, sidebars, drawers, and cards harmonize with the live artwork backdrop.
fn tinted_glass_surface(
    light_base: Hsla,
    light_alpha: f32,
    dark_base: Hsla,
    dark_alpha: f32,
    tint_strength: f32,
) -> AdaptiveColor {
    let pal = crate::store::active_ambient_palette();
    let light_tint = rgb_u8_to_hsla(pal.light_accent, 1.0);
    let dark_tint = rgb_u8_to_hsla(pal.dark_accent, 1.0);
    AdaptiveColor::new(
        mix_hsla_srgb(light_base, light_tint, tint_strength * 0.75, light_alpha),
        mix_hsla_srgb(dark_base, dark_tint, tint_strength, dark_alpha),
    )
}

/// Calibrated translucent frosted glass surface for Desktop Player Bar, Mini-Player & Bottom Nav.
/// Switches to crisp solid `color_player_surface()` when Dynamic Background is disabled.
pub fn frosted_bar_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return color_player_surface();
    }
    let base = color(theme().color("glass-bar").unwrap_or(theme().card));
    tinted_glass_surface(base, 0.64, base, 0.28, 0.07)
}

/// Calibrated translucent frosted glass surface for the Left Sidebar over the moving ambient backdrop.
/// Switches to crisp solid `color_sidebar_surface()` when Dynamic Background is disabled.
pub fn frosted_sidebar_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return color_sidebar_surface();
    }
    let base = color(theme().color("glass-sidebar").unwrap_or(theme().card));
    tinted_glass_surface(base, 0.56, base, 0.14, 0.06)
}

/// Calibrated translucent frosted glass surface for the Right `Up next` Queue / Lyrics drawer.
pub fn frosted_drawer_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().card;
    }
    let base = color(theme().color("glass-drawer").unwrap_or(theme().card));
    tinted_glass_surface(base, 0.68, base, 0.34, 0.07)
}

/// Calibrated translucent frosted glass surface for the sticky Desktop Top Header.
pub fn frosted_header_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().background;
    }
    let base = color(theme().color("glass-header").unwrap_or(theme().background));
    tinted_glass_surface(base, 0.52, base, 0.10, 0.05)
}

/// Calibrated translucent glass card surface for Settings cards, Listen Together cards, and Search Top Result.
pub fn frosted_settings_card() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().card;
    }
    let light_base = color(theme().card);
    let dark_base = color(
        theme()
            .color("glass-settings-card")
            .unwrap_or(theme().foreground),
    );
    tinted_glass_surface(light_base, 0.72, dark_base, 0.085, 0.06)
}

/// Calibrated translucent glass card surface for Now Playing control dock, modals, and popovers.
pub fn frosted_card_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().card;
    }
    let light_base = color(theme().card);
    let dark_base = color(theme().color("glass-card").unwrap_or(theme().foreground));
    tinted_glass_surface(light_base, 0.80, dark_base, 0.22, 0.07)
}

/// Soft dimmed overlay scrim behind glassmorphism modals and bottom sheets.
pub fn overlay_scrim() -> AdaptiveColor {
    theme()
        .color("overlay-scrim")
        .unwrap_or(theme().background)
        .opacity(0.56)
}

/// Subtle translucent pill surface for search bar, mood chips, and action pills.
pub fn pill_glass_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().secondary;
    }
    theme()
        .color("glass-pill")
        .unwrap_or(theme().foreground)
        .opacity(0.08)
}

/// Hover state for translucent pills.
pub fn pill_glass_hover() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().muted;
    }
    theme()
        .color("glass-pill")
        .unwrap_or(theme().foreground)
        .opacity(0.15)
}

/// Active sidebar navigation pill background (subtle translucent glass highlight).
pub fn sidebar_active_surface() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().color("sidebar-accent").unwrap_or(theme().secondary);
    }
    theme()
        .color("glass-pill")
        .unwrap_or(theme().foreground)
        .opacity(0.12)
}

/// Subtle 1px inner-highlight hairline border for translucent frosted surfaces.
pub fn glass_hairline() -> AdaptiveColor {
    if !crate::store::dynamic_background() {
        return theme().border;
    }
    theme()
        .color("glass-hairline")
        .unwrap_or(theme().border)
        .opacity(0.08)
}

/// Subtle 1px top specular highlight hairline for elevated glass docks and sheets.
pub fn glass_specular_hairline() -> AdaptiveColor {
    theme()
        .color("glass-specular")
        .unwrap_or(theme().foreground)
        .opacity(0.15)
}

/// Pure achromatic 1px hairline outline for album and playlist artwork frames.
pub fn artwork_outline() -> AdaptiveColor {
    AdaptiveColor::new(
        rgb_u8_to_hsla([0, 0, 0], 0.10),
        rgb_u8_to_hsla([255, 255, 255], 0.10),
    )
}

/// Deterministic editorial artwork cover gradient pair `(from, to)` resolved from `theme.json`.
pub fn cover_gradient_pair(seed: &str) -> (AdaptiveColor, AdaptiveColor) {
    let mut hash: u64 = 14695981039346656037;
    for b in seed.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    const KEYS: [(&str, &str); 6] = [
        ("cover-1-from", "cover-1-to"),
        ("cover-2-from", "cover-2-to"),
        ("cover-3-from", "cover-3-to"),
        ("cover-4-from", "cover-4-to"),
        ("cover-5-from", "cover-5-to"),
        ("cover-6-from", "cover-6-to"),
    ];
    let (from_key, to_key) = KEYS[(hash as usize) % KEYS.len()];
    let t = theme();
    (
        t.color(from_key).unwrap_or(t.primary),
        t.color(to_key).unwrap_or(t.accent),
    )
}

/// High-contrast solid pill button fill (`Play` / floating card play pill), sourced from `theme.json`.
pub fn color_hero_pill_bg() -> AdaptiveColor {
    theme().color("hero-pill").unwrap_or(theme().foreground)
}

pub fn color_hero_pill_fg() -> AdaptiveColor {
    theme()
        .color("hero-pill-foreground")
        .unwrap_or(theme().background)
}

/// Rich genre card colors for Explore & Moods tiles, sourced from `theme.json`.
pub fn genre_card_tint(index: usize) -> AdaptiveColor {
    const KEYS: [&str; 6] = [
        "genre-1", "genre-2", "genre-3", "genre-4", "genre-5", "genre-6",
    ];
    let t = theme();
    t.color(KEYS[index % KEYS.len()]).unwrap_or(t.secondary)
}

/// Vibrant left vertical accent stripe color for `Moods & genres` tiles (matches `02_explore_02.png`).
pub fn genre_stripe_color(index: usize) -> AdaptiveColor {
    const KEYS: [&str; 6] = [
        "stripe-1", "stripe-2", "stripe-3", "stripe-4", "stripe-5", "stripe-6",
    ];
    let t = theme();
    t.color(KEYS[index % KEYS.len()]).unwrap_or(t.primary)
}

pub fn color_player_surface() -> AdaptiveColor {
    theme().color("player").unwrap_or(theme().card)
}

pub fn color_player_accent() -> AdaptiveColor {
    theme().color("player-accent").unwrap_or(theme().primary)
}

pub fn color_sidebar_surface() -> AdaptiveColor {
    theme().color("sidebar").unwrap_or(theme().card)
}

pub fn color_sidebar_border() -> AdaptiveColor {
    theme().color("sidebar-border").unwrap_or(theme().border)
}

pub fn color_control() -> AdaptiveColor {
    theme().color("control").unwrap_or(theme().primary)
}

pub fn color_control_fg() -> AdaptiveColor {
    theme()
        .color("control-foreground")
        .unwrap_or(theme().primary_foreground)
}

pub fn color_liked() -> AdaptiveColor {
    theme().color("liked").unwrap_or(theme().primary)
}

pub fn color_lyric_active() -> AdaptiveColor {
    theme().color("lyric-active").unwrap_or(theme().foreground)
}

pub fn color_lyric_inactive() -> AdaptiveColor {
    theme()
        .color("lyric-inactive")
        .unwrap_or(theme().muted_foreground)
}

pub fn color_sponsor_badge() -> AdaptiveColor {
    theme().color("sponsor-badge").unwrap_or(theme().primary)
}

pub fn color_status_ok() -> AdaptiveColor {
    theme().color("status-ok").unwrap_or(theme().primary)
}

/// High-contrast text/icon foreground painted on `theme().destructive` fills (`>= 5.9:1` Light & Dark).
pub fn color_destructive_foreground() -> AdaptiveColor {
    theme()
        .color("destructive-foreground")
        .unwrap_or(theme().primary_foreground)
}

/// Guaranteed white (`#ffffff`) foreground for monograms & badges painted over cover gradients.
pub fn color_on_cover() -> AdaptiveColor {
    theme().color("on-cover").unwrap_or(theme().foreground)
}

/// Root canvas surface honoring multi-theme presets (true `#000000` OLED in Material Black).
pub fn app_canvas_bg() -> AdaptiveColor {
    if crate::store::video_theme_preset() == VideoThemePreset::MaterialBlack {
        return theme().color("oled-canvas").unwrap_or(theme().background);
    }
    theme().background
}

/// Elevated card surface for video cards, comments, and watch metadata respecting Material Black OLED.
pub fn video_surface_card() -> AdaptiveColor {
    if crate::store::video_theme_preset() == VideoThemePreset::MaterialBlack {
        return theme().color("oled-card").unwrap_or(theme().card);
    }
    frosted_settings_card()
}

/// True cinema black frame background for 16:9 video & 9:16 Shorts stages.
pub fn video_stage_bg() -> AdaptiveColor {
    theme().color("video-stage").unwrap_or(theme().background)
}

/// Calibrated translucent black scrim for video controls, duration badges, and floating HUD pills.
pub fn video_scrim(alpha: f32) -> AdaptiveColor {
    theme()
        .color("video-scrim")
        .unwrap_or(theme().background)
        .opacity(alpha.clamp(0.0, 1.0))
}

/// Semantic SponsorBlock segment marker tint on the video seek timeline.
pub fn sponsor_segment_color(cat: VideoSponsorCategory) -> AdaptiveColor {
    let key = match cat {
        VideoSponsorCategory::Sponsor => "sb-sponsor",
        VideoSponsorCategory::Intro => "sb-intro",
        VideoSponsorCategory::Outro => "sb-outro",
        VideoSponsorCategory::SelfPromo => "sb-selfpromo",
        VideoSponsorCategory::Interaction => "sb-interaction",
        VideoSponsorCategory::Preview
        | VideoSponsorCategory::Filler
        | VideoSponsorCategory::MusicOfftopic => "sb-filler",
    };
    theme().color(key).unwrap_or(color_sponsor_badge())
}

// ---------------------------------------------------------------------------
// Semantic Typography Helpers (replaces ad-hoc ALL-CAPS strings & repeated styles)
// ---------------------------------------------------------------------------

/// Uppercase tracked eyebrow / section kicker label (semantic Title Case input rendered uppercase).
pub fn eyebrow_label(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .uppercase()
        .letter_spacing(px(0.9))
        .text_color(move || theme().muted_foreground)
}

/// Primary shelf or screen section heading.
pub fn section_title_label(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_lg()
        .letter_spacing(px(-0.4))
        .font_weight(FontWeight::BOLD)
        .text_color(move || theme().foreground)
}

/// Single-line truncated card / row title.
pub fn card_title_label(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .number_of_lines(1)
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().foreground)
}

/// Muted secondary caption / metadata label.
pub fn muted_caption_label(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .number_of_lines(1)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}
