//! Dynamic Artwork-Driven Dual-Color Ambient Palette Extraction (Off-UI-Thread & Cached).
//!
//! Extracts both a primary dominant accent and a distinct secondary complementary/analogous
//! accent from album artwork — supporting raw RGB24 pixels, real JPEG cover art (via a fast
//! pure-Rust baseline DC-MCU sampler), BMP/PNG palettes, and inline editorial SVG data URIs.
//! Every dark and light ambient tone is luminance-clamped so foreground typography strictly
//! preserves WCAG AA contrast (`>= 4.5:1`, dark backdrop `>= 11:1`, light backdrop `>= 13:1`).

use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

fn default_dark_secondary() -> [u8; 3] {
    [132, 42, 118]
}

fn default_light_secondary() -> [u8; 3] {
    [232, 204, 230]
}

/// Calibrated dual-accent atmospheric ambient palette for one track, safe for Dark & Light themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbientPalette {
    /// Deep atmospheric backdrop tint for Dark mode (`#RRGGBB` -> `[r, g, b]`).
    pub dark_backdrop: [u8; 3],
    /// Primary elevated glow / artwork halo accent for Dark mode.
    pub dark_accent: [u8; 3],
    /// Distinct secondary aurora orb accent extracted from cover art for Dark mode.
    #[serde(default = "default_dark_secondary")]
    pub dark_secondary: [u8; 3],
    /// Soft tinted parchment/glass backdrop for Light mode.
    pub light_backdrop: [u8; 3],
    /// Primary muted editorial accent tint for Light mode.
    pub light_accent: [u8; 3],
    /// Distinct secondary pastel glass tint for Light mode.
    #[serde(default = "default_light_secondary")]
    pub light_secondary: [u8; 3],
}

impl Default for AmbientPalette {
    fn default() -> Self {
        Self {
            dark_backdrop: [26, 12, 14],
            dark_accent: [196, 48, 58],
            dark_secondary: [134, 42, 116],
            light_backdrop: [252, 241, 241],
            light_accent: [244, 194, 198],
            light_secondary: [232, 204, 228],
        }
    }
}

/// Curated dual-accent editorial palettes calibrated so white text (`#f4f5f7`) exceeds 10:1
/// on `dark_backdrop` and ink (`#111214`) exceeds 13:1 on `light_backdrop`.
const EDITORIAL_PALETTES: [AmbientPalette; 6] = [
    // Deep Crimson Velvet + Warm Amber Gold
    AmbientPalette {
        dark_backdrop: [38, 12, 14],
        dark_accent: [210, 48, 58],
        dark_secondary: [198, 108, 42],
        light_backdrop: [252, 240, 242],
        light_accent: [244, 196, 206],
        light_secondary: [244, 214, 188],
    },
    // Warm Golden Amber + Deep Terracotta Rose
    AmbientPalette {
        dark_backdrop: [34, 24, 11],
        dark_accent: [212, 136, 38],
        dark_secondary: [168, 66, 54],
        light_backdrop: [252, 246, 235],
        light_accent: [246, 218, 176],
        light_secondary: [240, 198, 192],
    },
    // Deep Ocean Cyan + Royal Cobalt Indigo
    AmbientPalette {
        dark_backdrop: [11, 28, 38],
        dark_accent: [26, 168, 198],
        dark_secondary: [68, 92, 218],
        light_backdrop: [237, 247, 252],
        light_accent: [192, 230, 246],
        light_secondary: [204, 214, 248],
    },
    // Lush Emerald Canopy + Deep Lagoon Teal
    AmbientPalette {
        dark_backdrop: [11, 30, 20],
        dark_accent: [44, 184, 106],
        dark_secondary: [24, 146, 168],
        light_backdrop: [237, 249, 243],
        light_accent: [194, 238, 212],
        light_secondary: [192, 232, 240],
    },
    // Nocturne Plum Orchid + Neon Magenta Coral
    AmbientPalette {
        dark_backdrop: [28, 13, 38],
        dark_accent: [168, 66, 224],
        dark_secondary: [218, 64, 144],
        light_backdrop: [246, 240, 252],
        light_accent: [224, 200, 248],
        light_secondary: [244, 198, 224],
    },
    // Midnight Royal Indigo + Violet Aurora
    AmbientPalette {
        dark_backdrop: [13, 18, 40],
        dark_accent: [64, 118, 242],
        dark_secondary: [148, 72, 228],
        light_backdrop: [238, 242, 252],
        light_accent: [198, 214, 248],
        light_secondary: [222, 202, 248],
    },
];

static PALETTE_CACHE: OnceLock<RwLock<HashMap<String, AmbientPalette>>> = OnceLock::new();
static EXTRACTED_IDS: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<String, AmbientPalette>> {
    PALETTE_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn extracted_ids() -> &'static RwLock<HashSet<String>> {
    EXTRACTED_IDS.get_or_init(|| RwLock::new(HashSet::new()))
}

const MAX_PALETTE_CACHE_ENTRIES: usize = 2048;

/// Returns `true` if real cover-art pixels/colors have already been extracted for `track_id`.
pub fn has_extracted_palette(track_id: &str) -> bool {
    extracted_ids()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .contains(track_id)
}

/// Stores an externally extracted palette (for example from a background worker) in the cache.
pub fn cache_extracted_palette(track_id: &str, palette: AmbientPalette) {
    {
        let mut guard = cache().write().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_PALETTE_CACHE_ENTRIES && !guard.contains_key(track_id) {
            guard.clear();
        }
        guard.insert(track_id.to_owned(), palette);
    }
    {
        let mut guard = extracted_ids().write().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_PALETTE_CACHE_ENTRIES && !guard.contains(track_id) {
            guard.clear();
        }
        guard.insert(track_id.to_owned());
    }
}

/// Returns a cached ambient palette for `track_id`, computing a deterministic editorial
/// palette if real artwork pixels have not yet been analyzed.
pub fn palette_for_track(track_id: &str, seed_text: &str) -> AmbientPalette {
    palette_for_track_with_artwork(track_id, seed_text, None)
}

/// Returns a cached ambient palette for `track_id`, extracting immediately from inline
/// `data:image/svg+xml` cover art URIs when present, or falling back to a deterministic
/// curated editorial palette until async cover-art extraction completes.
pub fn palette_for_track_with_artwork(
    track_id: &str,
    seed_text: &str,
    artwork_url: Option<&str>,
) -> AmbientPalette {
    if let Some(hit) = cache()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(track_id)
        .copied()
    {
        return hit;
    }

    if let Some(uri) = artwork_url
        && uri.starts_with("data:image/svg+xml")
        && let Some(extracted) = extract_and_cache_from_svg_data_uri(track_id, uri)
    {
        return extracted;
    }

    let mut hash: u64 = 14695981039346656037;
    for b in track_id.bytes().chain(seed_text.bytes()) {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let palette = EDITORIAL_PALETTES[(hash as usize) % EDITORIAL_PALETTES.len()];
    {
        let mut guard = cache().write().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_PALETTE_CACHE_ENTRIES && !guard.contains_key(track_id) {
            guard.clear();
        }
        guard.insert(track_id.to_owned(), palette);
    }
    palette
}

/// Extracts primary & distinct secondary ambient tones from raw RGB24 pixel samples
/// (`[r, g, b, ...]`) using chroma-weighted 5-bit quantized bucket clustering, clamps
/// luminance for WCAG AA text contrast in both Dark and Light themes, and caches by `track_id`.
pub fn extract_and_cache_from_rgb(track_id: &str, rgb_pixels: &[u8]) -> AmbientPalette {
    if rgb_pixels.len() < 3 {
        return palette_for_track(track_id, track_id);
    }

    // 32x32x32 quantized RGB histogram weighted strongly by chroma (saturation) so vibrant
    // album sleeve accents dominate over black/white borders or letterboxing.
    type BucketAcc = (u64, u64, u64, u64);
    let mut chromatic_buckets: HashMap<(u8, u8, u8), BucketAcc> = HashMap::new();
    let mut all_buckets: HashMap<(u8, u8, u8), BucketAcc> = HashMap::new();

    let pixel_count = rgb_pixels.len() / 3;
    let step = (pixel_count / 1024).max(1);
    let mut idx = 0;
    while idx + 2 < rgb_pixels.len() {
        let r = rgb_pixels[idx];
        let g = rgb_pixels[idx + 1];
        let b = rgb_pixels[idx + 2];
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = (max_c - min_c) as u64;
        let luma = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8;
        let weight = 1 + chroma * 3 + (chroma * chroma) / 12;
        let key = (r >> 3, g >> 3, b >> 3);

        let all_entry = all_buckets.entry(key).or_insert((0, 0, 0, 0));
        all_entry.0 += r as u64 * weight;
        all_entry.1 += g as u64 * weight;
        all_entry.2 += b as u64 * weight;
        all_entry.3 += weight;

        if luma >= 14 && luma <= 245 && chroma >= 12 {
            let entry = chromatic_buckets.entry(key).or_insert((0, 0, 0, 0));
            entry.0 += r as u64 * weight;
            entry.1 += g as u64 * weight;
            entry.2 += b as u64 * weight;
            entry.3 += weight;
        }
        idx += step * 3;
    }

    let source = if chromatic_buckets.is_empty() {
        all_buckets
    } else {
        chromatic_buckets
    };

    let mut ranked: Vec<([u8; 3], u64)> = source
        .into_values()
        .filter(|v| v.3 > 0)
        .map(|(rs, gs, bs, w)| ([(rs / w) as u8, (gs / w) as u8, (bs / w) as u8], w))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));

    let primary = ranked.first().map(|(rgb, _)| *rgb).unwrap_or([180, 48, 68]);

    let (p_h, p_s, _) = rgb_to_hsl(primary);
    let secondary = ranked
        .iter()
        .skip(1)
        .find_map(|(rgb, _)| {
            let dist_sq = color_dist_sq(primary, *rgb);
            let (h, s, _) = rgb_to_hsl(*rgb);
            let hue_delta = angular_hue_distance(p_h, h);
            if dist_sq >= 58 * 58 && (p_s < 0.14 || s < 0.14 || hue_delta >= 26.0) {
                Some(*rgb)
            } else {
                None
            }
        })
        .unwrap_or_else(|| shift_hue_rgb(primary, 38.0));

    let palette = calibrate_ambient_palette_pair(primary, secondary);
    cache_extracted_palette(track_id, palette);
    palette
}

/// Extracts and caches an [`AmbientPalette`] directly from encoded artwork bytes
/// (JPEG, SVG XML, uncompressed BMP, or indexed PNG `PLTE`). Returns `None` if unsupported.
pub fn extract_and_cache_from_image_bytes(track_id: &str, bytes: &[u8]) -> Option<AmbientPalette> {
    if bytes.len() < 4 {
        return None;
    }

    // 1. SVG XML text
    if looks_like_svg(bytes) {
        if let Ok(svg_text) = std::str::from_utf8(bytes) {
            return extract_and_cache_from_svg_str(track_id, svg_text);
        }
    }

    // 2. Baseline JPEG (FF D8) — fast DC-coefficient MCU color extractor
    if bytes[0] == 0xFF && bytes[1] == 0xD8 {
        if let Some(rgb) = decode_jpeg_dc_rgb(bytes) {
            if rgb.len() >= 3 {
                return Some(extract_and_cache_from_rgb(track_id, &rgb));
            }
        }
    }

    // 3. Uncompressed 24/32-bit BMP
    if bytes[0] == b'B' && bytes[1] == b'M' {
        if let Some(rgb) = decode_bmp_rgb(bytes) {
            if rgb.len() >= 3 {
                return Some(extract_and_cache_from_rgb(track_id, &rgb));
            }
        }
    }

    // 4. PNG (`\x89PNG\r\n\x1a\n`) — indexed PLTE chunk extraction
    if bytes.len() > 24 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        if let Some(rgb) = decode_png_plte_rgb(bytes) {
            if rgb.len() >= 3 {
                return Some(extract_and_cache_from_rgb(track_id, &rgb));
            }
        }
    }

    None
}

/// Extracts and caches an [`AmbientPalette`] from an inline `data:image/svg+xml` cover URI.
pub fn extract_and_cache_from_svg_data_uri(track_id: &str, uri: &str) -> Option<AmbientPalette> {
    let rest = uri.strip_prefix("data:image/svg+xml")?;
    if let Some(b64) = rest.strip_prefix(";base64,") {
        let decoded = decode_base64(b64)?;
        let svg_text = std::str::from_utf8(&decoded).ok()?;
        extract_and_cache_from_svg_str(track_id, svg_text)
    } else if let Some(raw) = rest.strip_prefix(',') {
        extract_and_cache_from_svg_str(track_id, raw)
    } else {
        None
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let probe_len = bytes.len().min(256);
    if let Ok(head) = std::str::from_utf8(&bytes[..probe_len]) {
        let trimmed = head.trim_start();
        trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && head.contains("<svg"))
    } else {
        false
    }
}

fn extract_and_cache_from_svg_str(track_id: &str, svg: &str) -> Option<AmbientPalette> {
    let mut rgb_samples = Vec::new();
    let bytes = svg.as_bytes();
    let mut i = 0usize;
    while i + 7 <= bytes.len() {
        if bytes[i] == b'#' {
            if let Some(rgb) = parse_hex_rgb(&bytes[i + 1..i + 7]) {
                // Skip pure white/black scrim overlays and neutral grays in SVG motifs.
                let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
                let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
                let chroma = max_c - min_c;
                if chroma >= 14 {
                    // Weight gradient stop colors slightly higher than accent strokes.
                    // Scan raw bytes to avoid UTF-8 char-boundary panics near multi-byte titles.
                    let prefix_start = i.saturating_sub(18);
                    let is_stop = bytes[prefix_start..i]
                        .windows(b"stop-color".len())
                        .any(|w| w == b"stop-color");
                    let reps = if is_stop { 4 } else { 1 };
                    for _ in 0..reps {
                        rgb_samples.extend_from_slice(&rgb);
                    }
                }
                i += 7;
                continue;
            }
        }
        i += 1;
    }

    if rgb_samples.len() < 3 {
        return None;
    }
    Some(extract_and_cache_from_rgb(track_id, &rgb_samples))
}

fn parse_hex_rgb(six: &[u8]) -> Option<[u8; 3]> {
    if six.len() < 6 {
        return None;
    }
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let r = (hex(six[0])? << 4) | hex(six[1])?;
    let g = (hex(six[2])? << 4) | hex(six[3])?;
    let b = (hex(six[4])? << 4) | hex(six[5])?;
    Some([r, g, b])
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            buf[len] = 0;
            len += 1;
            if len == 4 {
                out.push((buf[0] << 2) | (buf[1] >> 4));
                if input
                    .as_bytes()
                    .iter()
                    .rev()
                    .take(2)
                    .filter(|&&c| c == b'=')
                    .count()
                    < 2
                {
                    out.push((buf[1] << 4) | (buf[2] >> 2));
                }
                len = 0;
            }
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf[len] = val;
        len += 1;
        if len == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            len = 0;
        }
    }
    Some(out)
}

/// Calibrates a single extracted dominant `[r, g, b]` into WCAG-safe Dark & Light surfaces
/// with an analogous `+38°` secondary ambient hue.
pub fn calibrate_ambient_palette(rgb: [u8; 3]) -> AmbientPalette {
    calibrate_ambient_palette_pair(rgb, shift_hue_rgb(rgb, 38.0))
}

/// Calibrates extracted `(primary, secondary)` cover-art colors into WCAG-safe Dark & Light
/// dual-accent ambient palettes for smooth blurred-glass backgrounds.
pub fn calibrate_ambient_palette_pair(primary: [u8; 3], secondary: [u8; 3]) -> AmbientPalette {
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

    let tune_dark_glow =
        |rgb: [u8; 3], min_sat: f32, target_l_min: f32, target_l_max: f32| -> [u8; 3] {
            let (h, s, l) = rgb_to_hsl(rgb);
            let sat = if s < 0.08 { s } else { s.clamp(min_sat, 0.86) };
            let lum = l.clamp(target_l_min, target_l_max);
            hsl_to_rgb(h, sat, lum)
        };

    let primary_glow = tune_dark_glow(primary, 0.48, 0.36, 0.56);
    let secondary_glow = tune_dark_glow(secondary, 0.44, 0.32, 0.54);

    AmbientPalette {
        // Dark mode: 14% primary tint mixed into obsidian (#0a0b0d) -> always >= 11:1 with #f4f5f7
        dark_backdrop: blend([10, 11, 13], primary_glow, 0.14),
        // Dark primary orb: vibrant satin glow mixed with deep charcoal
        dark_accent: blend([18, 20, 26], primary_glow, 0.72),
        // Dark secondary orb: distinct extracted secondary color for multi-orb atmospheric depth
        dark_secondary: blend([18, 20, 26], secondary_glow, 0.68),
        // Light mode: 8% tint mixed into warm alabaster (#faf9f7) -> always >= 13:1 with #111214
        light_backdrop: blend([250, 249, 247], primary_glow, 0.08),
        // Light primary orb: refined pastel tint
        light_accent: blend([240, 238, 233], primary_glow, 0.34),
        // Light secondary orb: complementary soft glass tint
        light_secondary: blend([240, 238, 233], secondary_glow, 0.30),
    }
}

fn color_dist_sq(a: [u8; 3], b: [u8; 3]) -> i32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    dr * dr + dg * dg + db * db
}

fn angular_hue_distance(h1: f32, h2: f32) -> f32 {
    let d = (h1 - h2).abs() % 360.0;
    if d > 180.0 { 360.0 - d } else { d }
}

fn shift_hue_rgb(rgb: [u8; 3], degrees: f32) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb);
    let shifted = (h + degrees).rem_euclid(360.0);
    hsl_to_rgb(shifted, s.max(0.28), l.clamp(0.28, 0.62))
}

fn rgb_to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    if s <= 1e-5 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v, v, v];
    }
    let hue2rgb = |p: f32, q: f32, mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = h.rem_euclid(360.0) / 360.0;
    [
        (hue2rgb(p, q, hk + 1.0 / 3.0) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8,
        (hue2rgb(p, q, hk) * 255.0).round().clamp(0.0, 255.0) as u8,
        (hue2rgb(p, q, hk - 1.0 / 3.0) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

fn decode_bmp_rgb(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 54 {
        return None;
    }
    let data_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let width =
        i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs() as usize;
    let height =
        i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs() as usize;
    let bpp = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
    let compression = u32::from_le_bytes([bytes[30], bytes[31], bytes[32], bytes[33]]);
    if compression != 0
        || (bpp != 24 && bpp != 32)
        || width == 0
        || height == 0
        || width > 16_384
        || height > 16_384
        || data_offset >= bytes.len()
    {
        return None;
    }
    let bytes_per_px = bpp / 8;
    let row_bytes = width.checked_mul(bytes_per_px)?;
    let stride = row_bytes.div_ceil(4).checked_mul(4)?;
    let row_step = (height / 32).max(1);
    let col_step = (width / 32).max(1);
    let mut rgb = Vec::new();
    for y in (0..height).step_by(row_step) {
        let Some(row_start) = y
            .checked_mul(stride)
            .and_then(|off| data_offset.checked_add(off))
        else {
            break;
        };
        let Some(row_end) = row_start.checked_add(row_bytes) else {
            break;
        };
        if row_end > bytes.len() {
            break;
        }
        for x in (0..width).step_by(col_step) {
            let p = row_start + x * bytes_per_px;
            rgb.push(bytes[p + 2]);
            rgb.push(bytes[p + 1]);
            rgb.push(bytes[p]);
        }
    }
    Some(rgb)
}

fn decode_png_plte_rgb(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.checked_add(len)?;
        if data_end + 4 > bytes.len() {
            break;
        }
        if kind == b"PLTE" && len >= 3 && len % 3 == 0 {
            return Some(bytes[data_start..data_end].to_vec());
        }
        if kind == b"IEND" {
            break;
        }
        pos = data_end + 4;
    }
    None
}

// ---------------------------------------------------------------------------
// Fast Pure-Rust Baseline JPEG DC-MCU Sampler (8x8 block averages -> RGB)
// ---------------------------------------------------------------------------
// YouTube Music artwork (`lh3.googleusercontent.com` / `i.ytimg.com`) is
// predominantly baseline JPEG. Decoding only the DC component of each MCU
// gives an exact 1/8th-scale RGB thumbnail ideal for palette clustering in
// < 1ms with zero external crates.

#[derive(Clone, Default)]
struct HuffTable {
    codes: Vec<(u16, u8, u8)>, // (code, bit_len, symbol)
}

impl HuffTable {
    fn from_counts_and_syms(counts: &[u8; 16], syms: &[u8]) -> Self {
        let mut codes = Vec::with_capacity(syms.len());
        let mut code: u16 = 0;
        let mut idx = 0usize;
        for (len_idx, &count) in counts.iter().enumerate() {
            let bit_len = (len_idx + 1) as u8;
            for _ in 0..count {
                if let Some(&sym) = syms.get(idx) {
                    codes.push((code, bit_len, sym));
                    idx += 1;
                }
                code = code.wrapping_add(1);
            }
            code <<= 1;
        }
        Self { codes }
    }
}

struct JpegBitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    bits: u8,
}

impl<'a> JpegBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    fn refill(&mut self) {
        while self.bits <= 24 && self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            if b == 0xFF {
                if self.pos >= self.data.len() {
                    break;
                }
                let next = self.data[self.pos];
                if next == 0x00 {
                    self.pos += 1;
                } else if (0xD0..=0xD7).contains(&next) {
                    // Restart marker inside entropy stream
                    self.pos += 1;
                    continue;
                } else {
                    self.pos = self.data.len();
                    break;
                }
            }
            self.buf = (self.buf << 8) | b as u32;
            self.bits += 8;
        }
    }

    fn read_bits(&mut self, n: u8) -> Option<u16> {
        if n == 0 {
            return Some(0);
        }
        if n > 16 {
            return None;
        }
        if self.bits < n {
            self.refill();
        }
        if self.bits < n {
            return None;
        }
        self.bits -= n;
        let mask = (1u32 << n) - 1;
        Some(((self.buf >> self.bits) & mask) as u16)
    }

    fn decode_huff(&mut self, table: &HuffTable) -> Option<u8> {
        if table.codes.is_empty() {
            return None;
        }
        let mut acc: u16 = 0;
        let mut cursor = 0usize;
        for bit_len in 1u8..=16 {
            let bit = self.read_bits(1)?;
            acc = (acc << 1) | bit;
            while cursor < table.codes.len() && table.codes[cursor].1 < bit_len {
                cursor += 1;
            }
            let mut probe = cursor;
            while probe < table.codes.len() && table.codes[probe].1 == bit_len {
                if table.codes[probe].0 == acc {
                    return Some(table.codes[probe].2);
                }
                probe += 1;
            }
        }
        None
    }
}

fn receive_extend(bits: u16, count: u8) -> i32 {
    if count == 0 || count > 16 {
        return 0;
    }
    let vt = 1i32 << (count - 1);
    let v = bits as i32;
    if v < vt { v + (-1i32 << count) + 1 } else { v }
}

fn decode_jpeg_dc_rgb(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 2usize;
    let mut quant_dc = [16i32; 4];
    let mut dc_tables: [Option<HuffTable>; 4] = [None, None, None, None];
    let mut ac_tables: [Option<HuffTable>; 4] = [None, None, None, None];
    let mut width = 0usize;
    let mut height = 0usize;
    let mut restart_interval = 0usize;
    // (comp_id, h_samp, v_samp, q_id)
    let mut comps: Vec<(u8, u8, u8, u8)> = Vec::new();
    // (comp_idx, dc_tid, ac_tid)
    let mut scan_comps: Vec<(usize, usize, usize)> = Vec::new();
    let mut sos_data_start = None;

    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xD9 {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let seg = &bytes[pos + 2..pos + seg_len];
        pos += seg_len;

        match marker {
            0xDB => {
                // DQT: only need DC entry [0]
                let mut i = 0usize;
                while i < seg.len() {
                    let pq = seg[i] >> 4;
                    let tq = (seg[i] & 0x0F) as usize;
                    i += 1;
                    let step = if pq == 0 { 64 } else { 128 };
                    if i + step > seg.len() {
                        break;
                    }
                    if tq < 4 {
                        quant_dc[tq] = if pq == 0 {
                            seg[i] as i32
                        } else {
                            u16::from_be_bytes([seg[i], seg[i + 1]]) as i32
                        };
                    }
                    i += step;
                }
            }
            0xC0 => {
                // SOF0 baseline DCT
                if seg.len() < 6 {
                    return None;
                }
                height = u16::from_be_bytes([seg[1], seg[2]]) as usize;
                width = u16::from_be_bytes([seg[3], seg[4]]) as usize;
                let nf = seg[5] as usize;
                comps.clear();
                for c in 0..nf {
                    let off = 6 + c * 3;
                    if off + 3 > seg.len() {
                        return None;
                    }
                    let cid = seg[off];
                    let h = (seg[off + 1] >> 4).max(1);
                    let v = (seg[off + 1] & 0x0F).max(1);
                    let q = seg[off + 2];
                    comps.push((cid, h, v, q));
                }
            }
            0xC2 => {
                // Progressive JPEG — skip cleanly so we don't misparse.
                return None;
            }
            0xC4 => {
                // DHT
                let mut i = 0usize;
                while i + 17 <= seg.len() {
                    let tc = seg[i] >> 4;
                    let th = (seg[i] & 0x0F) as usize;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&seg[i + 1..i + 17]);
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    i += 17;
                    if i + total > seg.len() {
                        break;
                    }
                    let table = HuffTable::from_counts_and_syms(&counts, &seg[i..i + total]);
                    if th < 4 {
                        if tc == 0 {
                            dc_tables[th] = Some(table);
                        } else {
                            ac_tables[th] = Some(table);
                        }
                    }
                    i += total;
                }
            }
            0xDD => {
                if seg.len() >= 2 {
                    restart_interval = u16::from_be_bytes([seg[0], seg[1]]) as usize;
                }
            }
            0xDA => {
                // SOS
                if seg.is_empty() {
                    return None;
                }
                let ns = seg[0] as usize;
                scan_comps.clear();
                for s in 0..ns {
                    let off = 1 + s * 2;
                    if off + 2 > seg.len() {
                        return None;
                    }
                    let cs = seg[off];
                    let td = (seg[off + 1] >> 4) as usize;
                    let ta = (seg[off + 1] & 0x0F) as usize;
                    if let Some(cidx) = comps.iter().position(|c| c.0 == cs) {
                        scan_comps.push((cidx, td.min(3), ta.min(3)));
                    }
                }
                sos_data_start = Some(pos);
                break;
            }
            _ => {}
        }
    }

    let start = sos_data_start?;
    if width == 0 || height == 0 || comps.len() < 3 || scan_comps.len() < 3 {
        return None;
    }

    let max_h = comps.iter().map(|c| c.1 as usize).max().unwrap_or(1);
    let max_v = comps.iter().map(|c| c.2 as usize).max().unwrap_or(1);
    let mcu_cols = width.div_ceil(max_h * 8);
    let mcu_rows = height.div_ceil(max_v * 8);
    let total_mcus = mcu_cols.saturating_mul(mcu_rows).min(4096);

    let mut br = JpegBitReader::new(&bytes[start..]);
    let mut dc_pred = [0i32; 4];
    let mut rgb = Vec::with_capacity(total_mcus.min(1024) * 3);

    for mcu in 0..total_mcus {
        if restart_interval > 0 && mcu > 0 && mcu % restart_interval == 0 {
            dc_pred = [0; 4];
            br.bits = 0;
            br.buf = 0;
        }
        let mut comp_dc_avg = [0i32; 3];
        for &(cidx, td, ta) in &scan_comps {
            if cidx >= dc_pred.len() || cidx >= comps.len() {
                return None;
            }
            let dc_tbl = dc_tables[td].as_ref()?;
            let ac_tbl = ac_tables[ta].as_ref()?;
            let (_, hs, vs, qid) = comps[cidx];
            let blocks = (hs as usize).saturating_mul(vs as usize).min(16);
            let q = quant_dc[(qid as usize).min(3)];
            let mut sum_dc = 0i32;

            for _ in 0..blocks {
                let s = br.decode_huff(dc_tbl)?;
                if s > 16 {
                    return None;
                }
                let diff = if s > 0 {
                    let bits = br.read_bits(s)?;
                    receive_extend(bits, s)
                } else {
                    0
                };
                dc_pred[cidx] = dc_pred[cidx].saturating_add(diff);
                sum_dc = sum_dc.saturating_add(dc_pred[cidx].saturating_mul(q));

                // Skip AC coefficients for this 8x8 block
                let mut k = 1usize;
                while k < 64 {
                    let rs = br.decode_huff(ac_tbl)?;
                    let r = (rs >> 4) as usize;
                    let sz = rs & 0x0F;
                    if sz == 0 {
                        if r == 15 {
                            k += 16;
                        } else {
                            break;
                        }
                    } else {
                        let _ = br.read_bits(sz)?;
                        k += r + 1;
                    }
                }
            }
            if cidx < 3 && blocks > 0 {
                comp_dc_avg[cidx] = sum_dc / (blocks as i32);
            }
        }

        // Convert YCbCr DC (scaled by 8 from 8x8 DCT) to RGB
        let y = (comp_dc_avg[0] as f32 / 8.0) + 128.0;
        let cb = comp_dc_avg[1] as f32 / 8.0;
        let cr = comp_dc_avg[2] as f32 / 8.0;
        let r = (y + 1.402 * cr).round().clamp(0.0, 255.0) as u8;
        let g = (y - 0.344136 * cb - 0.714136 * cr)
            .round()
            .clamp(0.0, 255.0) as u8;
        let b = (y + 1.772 * cb).round().clamp(0.0, 255.0) as u8;
        rgb.push(r);
        rgb.push(g);
        rgb.push(b);
    }

    if rgb.len() >= 3 { Some(rgb) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_distinct_primary_and_secondary_colors_from_rgb() {
        let mut pixels = Vec::new();
        // 60% crimson, 40% ocean teal
        for _ in 0..60 {
            pixels.extend_from_slice(&[215, 40, 56]);
        }
        for _ in 0..40 {
            pixels.extend_from_slice(&[28, 172, 204]);
        }
        let pal = extract_and_cache_from_rgb("unit-dual-test", &pixels);
        assert!(has_extracted_palette("unit-dual-test"));
        assert_ne!(pal.dark_accent, pal.dark_secondary);
        assert!(
            pal.dark_accent[0] > pal.dark_accent[2],
            "primary should be warm crimson: {:?}",
            pal.dark_accent
        );
        assert!(
            pal.dark_secondary[2] > pal.dark_secondary[0],
            "secondary should be cool teal: {:?}",
            pal.dark_secondary
        );
    }

    #[test]
    fn extracts_live_colors_from_editorial_svg_cover_uri() {
        let uri = crate::artwork_gen::cover_art_uri("svg-pal-seed", "Midnight Reflections", "Raag");
        let pal = extract_and_cache_from_svg_data_uri("unit-svg-test", &uri)
            .expect("should parse SVG data URI colors");
        assert!(has_extracted_palette("unit-svg-test"));
        assert_ne!(pal.dark_accent, pal.dark_secondary);
    }

    #[test]
    fn svg_and_jpeg_decoders_never_panic_on_multibyte_utf8_or_malformed_bytes() {
        let utf8_svg = r##"<svg><text>日本語🎵ééééé</text><stop stop-color="#e63946"/><stop stop-color="#1d3557"/></svg>"##;
        let pal = extract_and_cache_from_image_bytes("unit-utf8-svg", utf8_svg.as_bytes());
        assert!(pal.is_some());

        // Malformed JPEG with bogus header/entropy must cleanly return None without panic.
        let bad_jpeg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x08, 0x08, 0x00, 0x10, 0x00, 0x10, 0x03,
        ];
        assert!(extract_and_cache_from_image_bytes("unit-bad-jpeg", &bad_jpeg).is_none());
    }
}
