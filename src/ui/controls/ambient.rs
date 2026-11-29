//! GPU shader backdrops, live equalizer bars, and fluid transport micro-animations.
//!
//! Zero raw color literals; zero `backdrop_blur` (safe inside virtualized lists).
//! All shaders & animations respect `store::reduced_motion()` and pause when audio is idle.

use std::sync::OnceLock;

use nsh_core::prelude::*;
use nsh_core::shader::{Shader, UniformValue};

use crate::store;
use crate::ui::icons::IconKind;
use crate::ui::tokens::{
    ambient_backdrop_color, ambient_shader_palette_rgb_for_scheme, ambient_shader_palette_triple,
    color_player_accent, motion,
};

const AMBIENT_DRIFT_WGSL: &str = r#"
struct Uniforms {
    prev_c1: vec4f,
    prev_c2: vec4f,
    prev_c3: vec4f,
    next_c1: vec4f,
    next_c2: vec4f,
    next_c3: vec4f,
    mix_t: f32,
};

fn tri_dither(pos: vec2f) -> f32 {
    let h1 = fract(sin(dot(pos, vec2f(12.9898, 78.233))) * 43758.5453);
    let h2 = fract(sin(dot(pos + vec2f(1.37, 2.91), vec2f(39.346, 11.135))) * 24634.6345);
    return (h1 + h2 - 1.0) / 255.0;
}

fn shade(uv: vec2f) -> vec4f {
    let t = clamp(uniforms.mix_t, 0.0, 1.0);
    // Smoothstep cross-fade curve for silkier track-to-track color morphing
    let ease_t = t * t * (3.0 - 2.0 * t);
    let c1 = mix(uniforms.prev_c1.rgb, uniforms.next_c1.rgb, ease_t);
    let c2 = mix(uniforms.prev_c2.rgb, uniforms.next_c2.rgb, ease_t);
    let c3 = mix(uniforms.prev_c3.rgb, uniforms.next_c3.rgb, ease_t);

    let aspect = vec2f(max(nsh.size.x / max(nsh.size.y, 1.0), 0.5), 1.0);
    let p = (uv - vec2f(0.5, 0.5)) * aspect;

    // Organic liquid domain-warped aurora motion (calm, clearly visible ytm-rs / Apple Music drift)
    let phase = nsh.time * 0.58;
    let warp = vec2f(
        sin(p.y * 2.2 + phase * 0.85) * 0.11 + cos(p.x * 1.7 - phase * 0.62) * 0.07,
        cos(p.x * 2.0 - phase * 0.78) * 0.11 + sin(p.y * 1.8 + phase * 0.54) * 0.07,
    );
    let wp = p + warp;

    let center1 = vec2f(-0.28 + sin(phase * 0.73) * 0.42, -0.18 + cos(phase * 0.57) * 0.34) * aspect;
    let center2 = vec2f(0.30 + cos(phase * 0.61 + 2.1) * 0.44, 0.16 + sin(phase * 0.49 + 1.4) * 0.36) * aspect;
    let center3 = vec2f(-0.08 + sin(phase * 0.53 + 4.0) * 0.40, 0.24 + cos(phase * 0.67 + 3.2) * 0.32) * aspect;
    let center4 = vec2f(0.20 + cos(phase * 0.43 + 0.9) * 0.38, -0.24 + sin(phase * 0.63 + 2.6) * 0.30) * aspect;

    let d1 = length(wp - center1);
    let d2 = length(wp - center2);
    let d3 = length(wp - center3);
    let d4 = length(wp - center4);

    let breath1 = 0.94 + 0.12 * sin(phase * 0.90);
    let breath2 = 0.94 + 0.10 * cos(phase * 0.72 + 1.3);
    let w1 = exp(-d1 * d1 * 1.15) * 0.92 * breath1;
    let w2 = exp(-d2 * d2 * 1.25) * 0.86 * breath2;
    let w3 = exp(-d3 * d3 * 1.45) * 0.72;
    let w4 = exp(-d4 * d4 * 1.65) * 0.58;

    var col = c1;
    col = mix(col, c2, clamp(w1, 0.0, 0.90));
    col = mix(col, c3, clamp(w2, 0.0, 0.84));
    col = mix(col, mix(c2, c3, 0.48) * 1.18, clamp(w3, 0.0, 0.62));
    col = mix(col, mix(c1, c2, 0.82) * 1.12, clamp(w4, 0.0, 0.50));

    // Gentle frosted-glass perimeter vignette so text and chrome remain crisp
    let edge = clamp(length(uv - vec2f(0.48, 0.46)) * 1.02, 0.0, 1.0);
    col = mix(col, c1 * 0.74, edge * edge * 0.22);

    // Subtle triangular dithering eliminates 8-bit dark-mode gradient banding
    col = col + vec3f(tri_dither(uv * nsh.size));

    return vec4f(clamp(col, vec3f(0.0), vec3f(1.0)), 1.0);
}
"#;

const EQ_BARS_WGSL: &str = r#"
struct Uniforms {
    accent: vec4f,
    active: f32,
};

fn bar_mask(uv: vec2f, center_x: f32, half_w: f32, height: f32) -> f32 {
    let dx = abs(uv.x - center_x) - half_w;
    let top_y = 1.0 - height;
    let in_x = 1.0 - smoothstep(0.0, 0.04, dx);
    let in_y = smoothstep(top_y - 0.04, top_y + 0.02, uv.y) * (1.0 - smoothstep(0.94, 1.0, uv.y));
    return in_x * in_y;
}

fn shade(uv: vec2f) -> vec4f {
    let t = nsh.time * 4.8;
    let play = clamp(uniforms.active, 0.0, 1.0);

    let h1 = mix(0.32, 0.24 + 0.66 * (0.5 + 0.5 * sin(t * 1.05 + 0.2)), play);
    let h2 = mix(0.58, 0.30 + 0.66 * (0.5 + 0.5 * sin(t * 1.37 + 2.1)), play);
    let h3 = mix(0.40, 0.22 + 0.64 * (0.5 + 0.5 * sin(t * 0.91 + 4.3)), play);

    let m1 = bar_mask(uv, 0.22, 0.095, h1);
    let m2 = bar_mask(uv, 0.50, 0.095, h2);
    let m3 = bar_mask(uv, 0.78, 0.095, h3);

    let alpha = clamp(max(m1, max(m2, m3)), 0.0, 1.0);
    return vec4f(uniforms.accent.rgb, alpha * uniforms.accent.a);
}
"#;

fn ambient_drift_shader() -> Option<Shader> {
    static COMPILED: OnceLock<Option<Shader>> = OnceLock::new();
    COMPILED
        .get_or_init(|| Shader::compile(AMBIENT_DRIFT_WGSL).ok())
        .clone()
}

fn eq_bars_shader() -> Option<Shader> {
    static COMPILED: OnceLock<Option<Shader>> = OnceLock::new();
    COMPILED
        .get_or_init(|| Shader::compile(EQ_BARS_WGSL).ok())
        .clone()
}

/// Thread-safe snapshot of the active track's calibrated ambient shader palette for preview hosts.
#[derive(Debug, Clone, Copy)]
pub struct AmbientBackdropSnapshot {
    pub dark_base: [u8; 3],
    pub dark_accent: [u8; 3],
    pub dark_comp: [u8; 3],
    pub light_base: [u8; 3],
    pub light_accent: [u8; 3],
    pub light_comp: [u8; 3],
    pub dynamic_enabled: bool,
    pub theme_override: Option<&'static str>,
    pub reduced_motion: bool,
    pub is_playing: bool,
}

impl Default for AmbientBackdropSnapshot {
    fn default() -> Self {
        let p = resonance_core::palette::AmbientPalette::default();
        let (dark_base, dark_accent, dark_comp) =
            ambient_shader_palette_rgb_for_scheme(p, store::AppearancePreset::RaagAmbient, true);
        let (light_base, light_accent, light_comp) =
            ambient_shader_palette_rgb_for_scheme(p, store::AppearancePreset::RaagAmbient, false);
        Self {
            dark_base,
            dark_accent,
            dark_comp,
            light_base,
            light_accent,
            light_comp,
            dynamic_enabled: true,
            theme_override: None,
            reduced_motion: false,
            is_playing: true,
        }
    }
}

fn ambient_mirror() -> &'static std::sync::RwLock<AmbientBackdropSnapshot> {
    static MIRROR: OnceLock<std::sync::RwLock<AmbientBackdropSnapshot>> = OnceLock::new();
    MIRROR.get_or_init(|| std::sync::RwLock::new(AmbientBackdropSnapshot::default()))
}

pub fn latest_ambient_snapshot() -> AmbientBackdropSnapshot {
    ambient_mirror()
        .read()
        .map(|g| *g)
        .unwrap_or_default()
}

fn theme_choice_override(choice: store::ThemeChoice) -> Option<&'static str> {
    match choice {
        store::ThemeChoice::Light => Some("light"),
        store::ThemeChoice::Dark => Some("dark"),
        store::ThemeChoice::System => None,
    }
}

fn update_ambient_mirror(
    palette: resonance_core::palette::AmbientPalette,
    preset: store::AppearancePreset,
    dynamic_enabled: bool,
    theme_choice: store::ThemeChoice,
    reduced_motion: bool,
    is_playing: bool,
) {
    let (dark_base, dark_accent, dark_comp) =
        ambient_shader_palette_rgb_for_scheme(palette, preset, true);
    let (light_base, light_accent, light_comp) =
        ambient_shader_palette_rgb_for_scheme(palette, preset, false);
    if let Ok(mut guard) = ambient_mirror().write() {
        *guard = AmbientBackdropSnapshot {
            dark_base,
            dark_accent,
            dark_comp,
            light_base,
            light_accent,
            light_comp,
            dynamic_enabled,
            theme_override: theme_choice_override(theme_choice),
            reduced_motion,
            is_playing,
        };
    }
}

fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let dh = (b.h - a.h + 1.5).rem_euclid(1.0) - 0.5;
    Hsla {
        h: (a.h + dh * t).rem_euclid(1.0),
        s: a.s + (b.s - a.s) * t,
        l: a.l + (b.l - a.l) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn ambient_shader_layer(
    test_id_name: &'static str,
    always_drift_when_allowed: bool,
) -> impl IntoElement {
    let initial_palette = store::active_ambient_palette();
    let initial_preset = store::appearance_preset();
    update_ambient_mirror(
        initial_palette,
        initial_preset,
        store::dynamic_background(),
        store::theme_choice(),
        store::reduced_motion(),
        store::player_snapshot().state.is_playing(),
    );
    let initial = ambient_shader_palette_triple(initial_palette);
    let prev_colors = signal(initial);
    let next_colors = signal(initial);
    let fade_progress: std::rc::Rc<std::cell::Cell<Option<(std::time::Instant, f32)>>> =
        std::rc::Rc::new(std::cell::Cell::new(None));
    let blend = animated_value(1.0);

    let blend_effect = blend.clone();
    let fade_progress_effect = fade_progress.clone();
    effect(move || {
        let palette = store::active_ambient_palette();
        let preset = store::appearance_preset();
        let dynamic_enabled = store::dynamic_background();
        let theme_choice = store::theme_choice();
        let reduced = store::reduced_motion();
        let playing = store::player_snapshot().state.is_playing();
        update_ambient_mirror(
            palette,
            preset,
            dynamic_enabled,
            theme_choice,
            reduced,
            playing,
        );
        let target = ambient_shader_palette_triple(palette);
        let current_target = next_colors.get_untracked();
        if current_target != target {
            // Interpolate from the live mid-fade color so rapid track skips never snap or flash.
            let raw_t = match fade_progress_effect.get() {
                Some((started, dur_ms)) if dur_ms > 0.0 => {
                    (started.elapsed().as_secs_f32() * 1000.0 / dur_ms).clamp(0.0, 1.0)
                }
                _ => 1.0,
            };
            let ease_t = raw_t * raw_t * (3.0 - 2.0 * raw_t);
            let prev = prev_colors.get_untracked();
            let live = (
                lerp_hsla(prev.0, current_target.0, ease_t),
                lerp_hsla(prev.1, current_target.1, ease_t),
                lerp_hsla(prev.2, current_target.2, ease_t),
            );
            prev_colors.set(live);
            next_colors.set(target);
            let fade_ms = motion::transition_ms(motion::PALETTE_FADE_MS, reduced);
            if fade_ms <= 0.0 {
                fade_progress_effect.set(None);
                blend_effect.set(1.0);
            } else {
                fade_progress_effect.set(Some((std::time::Instant::now(), fade_ms)));
                blend_effect.set(0.0);
                blend_effect.timing(1.0, fade_ms, Easing::EaseInOut);
            }
        }
    });

    let maybe_shader = ambient_drift_shader();
    let has_shader = maybe_shader.is_some();

    view()
        .test_id(test_id_name)
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .bg(move || ambient_backdrop_color(store::active_ambient_palette()))
        .child(when(
            move || store::dynamic_background() && shaders_available() && has_shader,
            {
                let shader_handle = maybe_shader.clone();
                let blend_uniform = blend.clone();
                move || {
                    let program = shader_handle.clone().expect("checked is_some");
                    shader()
                        .source(program)
                        .size_full()
                        .paused(move || {
                            store::reduced_motion()
                                || (!always_drift_when_allowed
                                    && !store::player_snapshot().state.is_playing())
                        })
                        .uniform("prev_c1", move || UniformValue::from(prev_colors.get().0))
                        .uniform("prev_c2", move || UniformValue::from(prev_colors.get().1))
                        .uniform("prev_c3", move || UniformValue::from(prev_colors.get().2))
                        .uniform("next_c1", move || UniformValue::from(next_colors.get().0))
                        .uniform("next_c2", move || UniformValue::from(next_colors.get().1))
                        .uniform("next_c3", move || UniformValue::from(next_colors.get().2))
                        .uniform("mix_t", &blend_uniform)
                }
            },
        ))
}

/// Full-window drifting blurred-glass ambient background mounted once behind the entire app shell
/// (sidebar, top bar, main content, queue drawer, and bottom player bar). Never mounted inside
/// virtualized lists, and honors `motion::duration_ms` / `store::reduced_motion()`.
pub fn ambient_shell_backdrop() -> impl IntoElement {
    ambient_shader_layer("ambient-shell-backdrop", true)
}

/// Full-bleed artwork-driven moving ambient shader backdrop for Now Playing & Synced Lyrics,
/// with smooth palette cross-fade and reduced-motion pausing.
pub fn ambient_shader_backdrop() -> impl IntoElement {
    ambient_shader_layer("ambient-now-playing-backdrop", false)
}

/// Minimal 3-bar animated playing equalizer indicator (GPU shader with static themed bar fallback).
/// Automatically pauses when audio is paused or reduced-motion is active. Zero blur — safe in virtual lists.
pub fn live_equalizer_indicator(
    is_playing: impl Fn() -> bool + Copy + 'static,
    size_px: f32,
) -> impl IntoElement {
    let maybe_shader = eq_bars_shader();
    let has_shader = maybe_shader.is_some();

    view()
        .w(px(size_px))
        .h(px(size_px))
        .items_center()
        .justify_center()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .child(
            when(
                move || shaders_available() && has_shader,
                {
                    let shader_handle = maybe_shader.clone();
                    move || {
                        let program = shader_handle.clone().expect("checked is_some");
                        shader()
                            .source(program)
                            .w(px(size_px))
                            .h(px(size_px))
                            .paused(move || !is_playing() || store::reduced_motion())
                            .uniform("accent", move || {
                                UniformValue::from(color(color_player_accent()))
                            })
                            .uniform("active", move || {
                                UniformValue::from(
                                    if is_playing() && !store::reduced_motion() {
                                        1.0_f32
                                    } else {
                                        0.0_f32
                                    },
                                )
                            })
                    }
                },
            )
            .otherwise(move || {
                let bar_w = (size_px * 0.19).max(2.5);
                let gap = (size_px * 0.12).max(2.0);
                view()
                    .w(px(size_px))
                    .h(px(size_px))
                    .flex_row()
                    .items_end()
                    .justify_center()
                    .gap(px(gap))
                    .py_0p5()
                    .child(
                        view()
                            .w(px(bar_w))
                            .h(move || {
                                px(size_px * if is_playing() { 0.56 } else { 0.34 })
                            })
                            .rounded_full()
                            .bg(color_player_accent),
                    )
                    .child(
                        view()
                            .w(px(bar_w))
                            .h(move || {
                                px(size_px * if is_playing() { 0.88 } else { 0.54 })
                            })
                            .rounded_full()
                            .bg(color_player_accent),
                    )
                    .child(
                        view()
                            .w(px(bar_w))
                            .h(move || {
                                px(size_px * if is_playing() { 0.44 } else { 0.38 })
                            })
                            .rounded_full()
                            .bg(color_player_accent),
                    )
            }),
        )
}

/// Tactile scaling Play <-> Pause icon swap (240ms ease-out, reduced-motion gated).
pub fn animated_play_pause_icon(
    is_playing: impl Fn() -> bool + 'static,
    size_px: f32,
    color_fn: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    let is_playing = std::rc::Rc::new(is_playing);
    let scale = animated_value(1.0);
    let was_playing = signal(is_playing());
    let scale_effect = scale.clone();
    let is_playing_effect = is_playing.clone();
    effect(move || {
        let now = is_playing_effect();
        let prev = was_playing.get_untracked();
        if now != prev {
            was_playing.set(now);
            if !store::reduced_motion() {
                scale_effect.set(0.90);
                scale_effect.timing(1.0, motion::SWAP_MS, Easing::EaseOut);
            } else {
                scale_effect.set(1.0);
            }
        }
    });

    view()
        .w(px(size_px))
        .h(px(size_px))
        .items_center()
        .justify_center()
        .bind_scale(&scale)
        .child(crate::ui::icons::reactive_icon(
            move || {
                if is_playing() {
                    IconKind::Pause
                } else {
                    IconKind::Play
                }
            },
            size_px,
            color_fn,
        ))
}

/// Heart icon with a subtle tactile spring pop when transitioning to Liked (reduced-motion gated).
pub fn animated_like_heart(
    is_liked: impl Fn() -> bool + Copy + 'static,
    size_px: f32,
    active_color_fn: impl Fn() -> AdaptiveColor + Copy + 'static,
    inactive_color_fn: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    let scale = animated_value(1.0);
    let was_liked = signal(is_liked());

    let scale_effect = scale.clone();
    effect(move || {
        let now = is_liked();
        let prev = was_liked.get_untracked();
        if now != prev {
            was_liked.set(now);
            if !store::reduced_motion() {
                if now {
                    scale_effect.set(0.90);
                    scale_effect.spring(
                        1.0,
                        Spring {
                            stiffness: 420.0,
                            damping: 18.0,
                            ..Spring::default()
                        },
                    );
                } else {
                    scale_effect.set(0.93);
                    scale_effect.timing(1.0, motion::PRESS_MS, Easing::EaseOut);
                }
            } else {
                scale_effect.set(1.0);
            }
        }
    });

    view()
        .w(px(size_px))
        .h(px(size_px))
        .items_center()
        .justify_center()
        .bind_scale(&scale)
        .child(crate::ui::icons::reactive_icon(
            move || {
                if is_liked() {
                    IconKind::HeartFilled
                } else {
                    IconKind::Heart
                }
            },
            size_px,
            move || {
                if is_liked() {
                    active_color_fn()
                } else {
                    inactive_color_fn()
                }
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_and_eq_shaders_compile() {
        assert!(Shader::compile(AMBIENT_DRIFT_WGSL).is_ok());
        assert!(Shader::compile(EQ_BARS_WGSL).is_ok());
    }

    #[test]
    fn lerp_hsla_wraps_hue_along_shortest_arc() {
        let a = Hsla {
            h: 0.95,
            s: 0.8,
            l: 0.4,
            a: 1.0,
        };
        let b = Hsla {
            h: 0.05,
            s: 0.6,
            l: 0.6,
            a: 1.0,
        };
        let mid = lerp_hsla(a, b, 0.5);
        assert!((mid.h - 0.0).abs() < 1e-4 || (mid.h - 1.0).abs() < 1e-4);
        assert!((mid.s - 0.7).abs() < 1e-4);
        assert!((mid.l - 0.5).abs() < 1e-4);
    }
}
