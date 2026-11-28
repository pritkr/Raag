//! Dynamic Artwork-Driven Ambient Color Extraction (Off-UI-Thread & Cached by Track ID).
//!
//! Extracts dominant and muted atmospheric backdrop colors from album artwork RGB pixels
//! (quantized saturation-weighted bucket clustering) or computes a deterministic curated
//! editorial palette for monogram/fallback artwork. Every dark/light ambient tone is
//! luminance-clamped so foreground typography strictly preserves WCAG AA contrast (`>= 4.5:1`).

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

/// Calibrated atmospheric ambient palette for one track, safe for both Dark and Light themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbientPalette {
    /// Deep atmospheric backdrop tint for Dark mode (`#RRGGBB` -> `[r, g, b]`).
    pub dark_backdrop: [u8; 3],
    /// Subtle elevated glow / artwork halo accent for Dark mode.
    pub dark_accent: [u8; 3],
    /// Soft tinted parchment/glass backdrop for Light mode.
    pub light_backdrop: [u8; 3],
    /// Muted editorial accent tint for Light mode.
    pub light_accent: [u8; 3],
}

impl Default for AmbientPalette {
    fn default() -> Self {
        Self {
            dark_backdrop: [28, 13, 14],
            dark_accent: [188, 44, 52],
            light_backdrop: [252, 241, 241],
            light_accent: [244, 194, 198],
        }
    }
}

/// Curated editorial palettes (dark_backdrop, dark_accent, light_backdrop, light_accent)
/// calibrated so white text (`#f4f5f7`) exceeds 10:1 on dark_backdrop and ink (`#111214`)
/// exceeds 13:1 on light_backdrop, while dark_accent delivers lush ytm-rs satin vibrancy.
const EDITORIAL_PALETTES: [AmbientPalette; 6] = [
    // Deep Crimson Velvet (matches 07_now_playing_01_expanded.png)
    AmbientPalette {
        dark_backdrop: [44, 12, 14],
        dark_accent: [210, 46, 56],
        light_backdrop: [252, 240, 242],
        light_accent: [244, 196, 206],
    },
    // Warm Golden Olive & Amber (matches 01_home_01.png & 05_listen_together_1.png)
    AmbientPalette {
        dark_backdrop: [38, 27, 11],
        dark_accent: [212, 136, 36],
        light_backdrop: [252, 246, 235],
        light_accent: [246, 218, 176],
    },
    // Deep Ocean Teal & Amber (matches 06_settings_05_connections_1.png & 09_artist_detail_1.png)
    AmbientPalette {
        dark_backdrop: [12, 32, 42],
        dark_accent: [26, 168, 198],
        light_backdrop: [237, 247, 252],
        light_accent: [192, 230, 246],
    },
    // Lush Emerald Canopy
    AmbientPalette {
        dark_backdrop: [12, 34, 22],
        dark_accent: [44, 184, 102],
        light_backdrop: [237, 249, 243],
        light_accent: [194, 238, 212],
    },
    // Nocturne Plum Orchid
    AmbientPalette {
        dark_backdrop: [30, 14, 42],
        dark_accent: [168, 66, 224],
        light_backdrop: [246, 240, 252],
        light_accent: [224, 200, 248],
    },
    // Midnight Royal Indigo
    AmbientPalette {
        dark_backdrop: [14, 20, 44],
        dark_accent: [64, 118, 242],
        light_backdrop: [238, 242, 252],
        light_accent: [198, 214, 248],
    },
];

static PALETTE_CACHE: OnceLock<RwLock<HashMap<String, AmbientPalette>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<String, AmbientPalette>> {
    PALETTE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Returns a cached ambient palette for `track_id`, computing a deterministic editorial
/// palette if real artwork pixels have not yet been analyzed.
pub fn palette_for_track(track_id: &str, seed_text: &str) -> AmbientPalette {
    if let Ok(guard) = cache().read()
        && let Some(hit) = guard.get(track_id)
    {
        return *hit;
    }

    let mut hash: u64 = 14695981039346656037;
    for b in track_id.bytes().chain(seed_text.bytes()) {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let palette = EDITORIAL_PALETTES[(hash as usize) % EDITORIAL_PALETTES.len()];
    if let Ok(mut guard) = cache().write() {
        guard.insert(track_id.to_owned(), palette);
    }
    palette
}

/// Extracts dominant & muted ambient tones from raw RGB24 pixel samples (`[r, g, b, ...]`)
/// using fast 4-bit quantized saturation-weighted bucket clustering, clamps luminance for
/// WCAG AA text contrast in both Dark and Light themes, and caches by `track_id`.
pub fn extract_and_cache_from_rgb(track_id: &str, rgb_pixels: &[u8]) -> AmbientPalette {
    if rgb_pixels.len() < 3 {
        return palette_for_track(track_id, track_id);
    }

    // 16x16x16 quantized RGB histogram weighted by chroma (saturation) so vibrant album art
    // colors dominate over grey borders/letterboxing.
    type BucketAcc = (u64, u64, u64, u64);
    let mut buckets: HashMap<(u8, u8, u8), BucketAcc> = HashMap::new();
    let step = (rgb_pixels.len() / 3 / 512).max(1);
    let mut idx = 0;
    while idx + 2 < rgb_pixels.len() {
        let r = rgb_pixels[idx];
        let g = rgb_pixels[idx + 1];
        let b = rgb_pixels[idx + 2];
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = (max_c - min_c) as u64;
        let weight = 1 + chroma * 2;
        let key = (r >> 4, g >> 4, b >> 4);
        let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += r as u64 * weight;
        entry.1 += g as u64 * weight;
        entry.2 += b as u64 * weight;
        entry.3 += weight;
        idx += step * 3;
    }

    let dominant = buckets
        .into_values()
        .max_by_key(|v| v.3)
        .filter(|v| v.3 > 0)
        .map(|(rs, gs, bs, w)| [(rs / w) as u8, (gs / w) as u8, (bs / w) as u8])
        .unwrap_or([180, 48, 68]);

    let palette = calibrate_ambient_palette(dominant);
    if let Ok(mut guard) = cache().write() {
        guard.insert(track_id.to_owned(), palette);
    }
    palette
}

/// Calibrates any extracted dominant `[r, g, b]` into WCAG-safe Dark & Light ambient surfaces.
pub fn calibrate_ambient_palette(rgb: [u8; 3]) -> AmbientPalette {
    let blend = |base: [u8; 3], tint: [u8; 3], alpha: f32| -> [u8; 3] {
        [
            ((base[0] as f32) * (1.0 - alpha) + (tint[0] as f32) * alpha)
                .round()
                .clamp(0.0, 255.0) as u8,
            ((base[1] as f32) * (1.0 - alpha) + (tint[1] as f32) * alpha)
                .round()
                .clamp(0.0, 255.0) as u8,
            ((base[2] as f32) * (1.0 - alpha) + (tint[2] as f32) * alpha)
                .round()
                .clamp(0.0, 255.0) as u8,
        ]
    };

    AmbientPalette {
        // Dark mode: 14% dominant tint mixed into obsidian (#0a0b0d) -> always >= 11:1 with #f4f5f7
        dark_backdrop: blend([10, 11, 13], rgb, 0.14),
        // Dark accent halo: 62% vibrant dominant tint mixed into #14161c for lush aurora depth
        dark_accent: blend([20, 22, 28], rgb, 0.62),
        // Light mode: 8% dominant tint mixed into warm alabaster (#faf9f7) -> always >= 13:1 with #111214
        light_backdrop: blend([250, 249, 247], rgb, 0.08),
        // Light accent halo: 32% dominant tint mixed into #f0eee9
        light_accent: blend([240, 238, 233], rgb, 0.32),
    }
}
