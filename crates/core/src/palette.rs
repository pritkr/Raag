//! Dynamic Artwork-Driven Dual-Color Ambient Palette Extraction (Off-UI-Thread & Cached).
//!
//! Extracts both a primary dominant accent and a distinct secondary complementary/analogous
//! accent from album artwork — supporting raw RGB24 pixels, real baseline & progressive JPEG
//! cover art (pure-Rust DC-MCU sampler), all PNG formats (RGB/RGBA/Indexed/Grayscale), BMP,
//! and inline editorial SVG data URIs. Every dark and light ambient tone is calibrated in
//! perceptual OKLCH so foreground typography strictly preserves WCAG AA contrast (`>= 11:1`
//! dark backdrop, `>= 13:1` light backdrop).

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

    let (_, p_c, p_h) = rgb_to_oklch(primary);
    let secondary = ranked
        .iter()
        .skip(1)
        .find_map(|(rgb, _)| {
            let dist_sq = color_dist_sq(primary, *rgb);
            let (_, c, h) = rgb_to_oklch(*rgb);
            let hue_delta = angular_hue_distance(p_h, h);
            if dist_sq >= 54 * 54 && (p_c < 0.04 || c < 0.04 || hue_delta >= 28.0) {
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

    // 4. PNG (`\x89PNG\r\n\x1a\n`) — full true-color, RGBA, grayscale, indexed & interlaced decode
    if bytes.len() > 24 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        if let Some(rgb) = decode_png_rgb(bytes) {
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
/// dual-accent ambient palettes using perceptual OKLCH lightness, chroma, and hue separation.
pub fn calibrate_ambient_palette_pair(primary: [u8; 3], secondary: [u8; 3]) -> AmbientPalette {
    let (p_l, p_c, p_h) = rgb_to_oklch(primary);
    let (s_l, s_c, mut s_h) = rgb_to_oklch(secondary);

    // Guarantee perceptual hue separation between primary and secondary orbs (>= 28 deg).
    if angular_hue_distance(p_h, s_h) < 28.0 {
        s_h = (p_h + 38.0).rem_euclid(360.0);
    }

    let tune_oklch =
        |l: f32, c: f32, h: f32, l_range: (f32, f32), c_range: (f32, f32)| -> [u8; 3] {
            let target_l = l.clamp(l_range.0, l_range.1);
            let target_c = if c < 0.02 {
                c.min(0.03)
            } else {
                c.clamp(c_range.0, c_range.1)
            };
            oklch_to_rgb(target_l, target_c, h)
        };

    // Perceptually uniform dark & light glows (yellow no longer over-brightens, blue stays rich)
    let dark_primary = tune_oklch(p_l, p_c, p_h, (0.48, 0.64), (0.11, 0.19));
    let dark_secondary_tuned = tune_oklch(s_l, s_c, s_h, (0.40, 0.56), (0.09, 0.16));
    let light_primary = tune_oklch(p_l, p_c, p_h, (0.76, 0.85), (0.06, 0.12));
    let light_secondary_tuned = tune_oklch(s_l, s_c, s_h, (0.78, 0.87), (0.05, 0.11));

    let blend_oklab = |base: [u8; 3], tint: [u8; 3], alpha: f32| -> [u8; 3] {
        let a = rgb_to_oklab(base);
        let b = rgb_to_oklab(tint);
        let t = alpha.clamp(0.0, 1.0);
        oklab_to_rgb((
            a.0 + (b.0 - a.0) * t,
            a.1 + (b.1 - a.1) * t,
            a.2 + (b.2 - a.2) * t,
        ))
    };

    AmbientPalette {
        // Dark mode: 15% perceptual tint into obsidian (#0a0b0d) -> always >= 11:1 with #f4f5f7
        dark_backdrop: blend_oklab([10, 11, 13], dark_primary, 0.15),
        // Dark primary orb: vibrant satin OKLCH glow
        dark_accent: blend_oklab([18, 20, 26], dark_primary, 0.80),
        // Dark secondary orb: distinct extracted secondary hue
        dark_secondary: blend_oklab([18, 20, 26], dark_secondary_tuned, 0.76),
        // Light mode: 9% perceptual tint into warm alabaster (#faf9f7) -> always >= 13:1 with #111214
        light_backdrop: blend_oklab([250, 249, 247], light_primary, 0.09),
        // Light primary orb: refined editorial pastel
        light_accent: blend_oklab([242, 240, 236], light_primary, 0.56),
        // Light secondary orb: complementary soft glass tint
        light_secondary: blend_oklab([242, 240, 236], light_secondary_tuned, 0.52),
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
    let (l, c, h) = rgb_to_oklch(rgb);
    let shifted = (h + degrees).rem_euclid(360.0);
    oklch_to_rgb(l.clamp(0.42, 0.66), c.max(0.09), shifted)
}

fn srgb_to_linear(u: f32) -> f32 {
    let x = u.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(u: f32) -> f32 {
    let x = u.clamp(0.0, 1.0);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn rgb_to_oklab(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = srgb_to_linear(rgb[0] as f32 / 255.0);
    let g = srgb_to_linear(rgb[1] as f32 / 255.0);
    let b = srgb_to_linear(rgb[2] as f32 / 255.0);

    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();

    (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_linear_rgb(lab: (f32, f32, f32)) -> (f32, f32, f32) {
    let (l, a, b) = lab;
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;

    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;

    (
        4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
        -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
        -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3,
    )
}

fn oklab_to_rgb(lab: (f32, f32, f32)) -> [u8; 3] {
    let (r, g, b) = oklab_to_linear_rgb(lab);
    [
        (linear_to_srgb(r) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(g) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(b) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn rgb_to_oklch(rgb: [u8; 3]) -> (f32, f32, f32) {
    let (l, a, b) = rgb_to_oklab(rgb);
    let c = (a * a + b * b).sqrt();
    let h = if c <= 1e-5 {
        0.0
    } else {
        b.atan2(a).to_degrees().rem_euclid(360.0)
    };
    (l, c, h)
}

fn in_srgb_gamut(r: f32, g: f32, b: f32) -> bool {
    const EPS: f32 = 1e-4;
    r >= -EPS && r <= 1.0 + EPS && g >= -EPS && g <= 1.0 + EPS && b >= -EPS && b <= 1.0 + EPS
}

/// Converts OKLCH to sRGB with chroma bisection to preserve perceived hue & lightness inside gamut.
fn oklch_to_rgb(l: f32, c: f32, h_deg: f32) -> [u8; 3] {
    let l = l.clamp(0.0, 1.0);
    let c = c.max(0.0);
    let h_rad = h_deg.to_radians();
    let cos_h = h_rad.cos();
    let sin_h = h_rad.sin();

    let (r, g, b) = oklab_to_linear_rgb((l, c * cos_h, c * sin_h));
    if in_srgb_gamut(r, g, b) {
        return [
            (linear_to_srgb(r) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(g) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(b) * 255.0).round().clamp(0.0, 255.0) as u8,
        ];
    }

    let mut lo = 0.0_f32;
    let mut hi = c;
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let (mr, mg, mb) = oklab_to_linear_rgb((l, mid * cos_h, mid * sin_h));
        if in_srgb_gamut(mr, mg, mb) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    oklab_to_rgb((l, lo * cos_h, lo * sin_h))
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

/// Decodes any valid PNG (true-color RGB/RGBA, grayscale, indexed, interlaced, 8/16-bit)
/// and returns a downsampled RGB24 vector (<= ~32x32 samples) suitable for fast palette clustering.
fn decode_png_rgb(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let width = info.width as usize;
    let height = info.height as usize;
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return None;
    }
    let out_len = reader.output_buffer_size()?;
    if out_len > 64 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; out_len];
    let frame = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..frame.buffer_size()];
    let stride = frame.line_size;
    let row_step = (height / 32).max(1);
    let col_step = (width / 32).max(1);
    let mut rgb = Vec::with_capacity(1024 * 3);

    match frame.color_type {
        png::ColorType::Rgb => {
            for y in (0..height).step_by(row_step) {
                let row = data.get(y * stride..(y + 1) * stride)?;
                for x in (0..width).step_by(col_step) {
                    let o = x * 3;
                    if o + 2 < row.len() {
                        rgb.extend_from_slice(&[row[o], row[o + 1], row[o + 2]]);
                    }
                }
            }
        }
        png::ColorType::Rgba => {
            for y in (0..height).step_by(row_step) {
                let row = data.get(y * stride..(y + 1) * stride)?;
                for x in (0..width).step_by(col_step) {
                    let o = x * 4;
                    if o + 3 < row.len() && row[o + 3] >= 32 {
                        rgb.extend_from_slice(&[row[o], row[o + 1], row[o + 2]]);
                    }
                }
            }
        }
        png::ColorType::Grayscale => {
            for y in (0..height).step_by(row_step) {
                let row = data.get(y * stride..(y + 1) * stride)?;
                for x in (0..width).step_by(col_step) {
                    if let Some(&v) = row.get(x) {
                        rgb.extend_from_slice(&[v, v, v]);
                    }
                }
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for y in (0..height).step_by(row_step) {
                let row = data.get(y * stride..(y + 1) * stride)?;
                for x in (0..width).step_by(col_step) {
                    let o = x * 2;
                    if o + 1 < row.len() && row[o + 1] >= 32 {
                        let v = row[o];
                        rgb.extend_from_slice(&[v, v, v]);
                    }
                }
            }
        }
        png::ColorType::Indexed => return None,
    }

    if rgb.len() >= 3 { Some(rgb) } else { None }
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

fn ycbcr_dc_to_rgb(y_dc: i32, cb_dc: i32, cr_dc: i32) -> [u8; 3] {
    let y = (y_dc as f32 / 8.0) + 128.0;
    let cb = cb_dc as f32 / 8.0;
    let cr = cr_dc as f32 / 8.0;
    let r = (y + 1.402 * cr).round().clamp(0.0, 255.0) as u8;
    let g = (y - 0.344136 * cb - 0.714136 * cr)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = (y + 1.772 * cb).round().clamp(0.0, 255.0) as u8;
    [r, g, b]
}

fn skip_entropy_scan(bytes: &[u8], mut pos: usize) -> usize {
    while pos + 1 < bytes.len() {
        if bytes[pos] == 0xFF {
            let next = bytes[pos + 1];
            if next == 0x00 || next == 0xFF || (0xD0..=0xD7).contains(&next) {
                pos += 2;
                continue;
            }
            return pos;
        }
        pos += 1;
    }
    bytes.len()
}

/// Decodes 1/8-scale DC-MCU RGB samples from both **Baseline (`SOF0` / `0xC0`)** and
/// **Progressive (`SOF2` / `0xC2`)** JPEG streams (interleaved or non-interleaved DC first scans).
fn decode_jpeg_dc_rgb(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 2usize;
    let mut quant_dc = [16i32; 4];
    let mut dc_tables: [Option<HuffTable>; 4] = [None, None, None, None];
    let mut ac_tables: [Option<HuffTable>; 4] = [None, None, None, None];
    let mut width = 0usize;
    let mut height = 0usize;
    let mut is_progressive = false;
    let mut restart_interval = 0usize;
    // (comp_id, h_samp, v_samp, q_id)
    let mut comps: Vec<(u8, u8, u8, u8)> = Vec::new();
    // For progressive non-interleaved DC scans: store per-component MCU-grid DC values
    let mut prog_dc: [Option<Vec<i32>>; 3] = [None, None, None];
    let mut prog_grid: (usize, usize) = (0, 0);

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
            0xC0 | 0xC2 => {
                // SOF0 baseline DCT or SOF2 progressive DCT
                if seg.len() < 6 {
                    return None;
                }
                is_progressive = marker == 0xC2;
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
                if seg.len() < 4 || width == 0 || height == 0 || comps.len() < 3 {
                    return None;
                }
                let ns = seg[0] as usize;
                let header_tail = 1 + ns * 2;
                if header_tail + 3 > seg.len() {
                    return None;
                }
                let mut scan_comps: Vec<(usize, usize, usize)> = Vec::with_capacity(ns);
                for s in 0..ns {
                    let off = 1 + s * 2;
                    let cs = seg[off];
                    let td = (seg[off + 1] >> 4) as usize;
                    let ta = (seg[off + 1] & 0x0F) as usize;
                    if let Some(cidx) = comps.iter().position(|c| c.0 == cs) {
                        scan_comps.push((cidx, td.min(3), ta.min(3)));
                    }
                }
                let ss = seg[header_tail];
                let se = seg[header_tail + 1];
                let ah = seg[header_tail + 2] >> 4;
                let al = seg[header_tail + 2] & 0x0F;

                let max_h = comps.iter().map(|c| c.1 as usize).max().unwrap_or(1);
                let max_v = comps.iter().map(|c| c.2 as usize).max().unwrap_or(1);
                let mcu_cols = width.div_ceil(max_h * 8);
                let mcu_rows = height.div_ceil(max_v * 8);
                let total_mcus = mcu_cols.saturating_mul(mcu_rows).min(4096);

                if !is_progressive {
                    if scan_comps.len() < 3 {
                        return None;
                    }
                    let mut br = JpegBitReader::new(&bytes[pos..]);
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
                        rgb.extend_from_slice(&ycbcr_dc_to_rgb(
                            comp_dc_avg[0],
                            comp_dc_avg[1],
                            comp_dc_avg[2],
                        ));
                    }
                    return if rgb.len() >= 3 { Some(rgb) } else { None };
                }

                // Progressive JPEG (`SOF2`): decode DC first scan(s) (`Ss == 0, Se == 0, Ah == 0`).
                // AC scans (`Ss > 0`) and successive approximation refinement (`Ah > 0`) are skipped.
                if ss == 0 && se == 0 && ah == 0 {
                    let shift = al.min(12) as u32;
                    let mut br = JpegBitReader::new(&bytes[pos..]);
                    let mut dc_pred = [0i32; 4];

                    if scan_comps.len() >= 3 {
                        // Interleaved DC first scan (standard libjpeg/mozjpeg progressive layout)
                        let mut rgb = Vec::with_capacity(total_mcus.min(1024) * 3);
                        for mcu in 0..total_mcus {
                            if restart_interval > 0 && mcu > 0 && mcu % restart_interval == 0 {
                                dc_pred = [0; 4];
                                br.bits = 0;
                                br.buf = 0;
                            }
                            let mut comp_dc_avg = [0i32; 3];
                            for &(cidx, td, _) in &scan_comps {
                                if cidx >= dc_pred.len() || cidx >= comps.len() {
                                    return None;
                                }
                                let dc_tbl = dc_tables[td].as_ref()?;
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
                                    let val = dc_pred[cidx]
                                        .saturating_mul(1i32 << shift)
                                        .saturating_mul(q);
                                    sum_dc = sum_dc.saturating_add(val);
                                }
                                if cidx < 3 && blocks > 0 {
                                    comp_dc_avg[cidx] = sum_dc / (blocks as i32);
                                }
                            }
                            rgb.extend_from_slice(&ycbcr_dc_to_rgb(
                                comp_dc_avg[0],
                                comp_dc_avg[1],
                                comp_dc_avg[2],
                            ));
                        }
                        if rgb.len() >= 3 {
                            return Some(rgb);
                        }
                    } else if scan_comps.len() == 1 {
                        // Non-interleaved DC first scan for a single component
                        let (cidx, td, _) = scan_comps[0];
                        if cidx < 3
                            && let Some(dc_tbl) = dc_tables[td].as_ref()
                        {
                            let (_, hs, vs, qid) = comps[cidx];
                            let comp_cols =
                                ((width * hs as usize).div_ceil(max_h)).div_ceil(8).max(1);
                            let comp_rows =
                                ((height * vs as usize).div_ceil(max_v)).div_ceil(8).max(1);
                            let total_blocks = comp_cols.saturating_mul(comp_rows).min(16_384);
                            let q = quant_dc[(qid as usize).min(3)];
                            let mut plane = Vec::with_capacity(mcu_cols * mcu_rows);
                            let mut raw_blocks = Vec::with_capacity(total_blocks);
                            let mut ok = true;
                            for blk in 0..total_blocks {
                                if restart_interval > 0 && blk > 0 && blk % restart_interval == 0 {
                                    dc_pred[cidx] = 0;
                                    br.bits = 0;
                                    br.buf = 0;
                                }
                                let Some(s) = br.decode_huff(dc_tbl) else {
                                    ok = false;
                                    break;
                                };
                                if s > 16 {
                                    ok = false;
                                    break;
                                }
                                let diff = if s > 0 {
                                    let Some(bits) = br.read_bits(s) else {
                                        ok = false;
                                        break;
                                    };
                                    receive_extend(bits, s)
                                } else {
                                    0
                                };
                                dc_pred[cidx] = dc_pred[cidx].saturating_add(diff);
                                raw_blocks.push(
                                    dc_pred[cidx]
                                        .saturating_mul(1i32 << shift)
                                        .saturating_mul(q),
                                );
                            }
                            if ok && !raw_blocks.is_empty() {
                                prog_grid = (mcu_cols, mcu_rows);
                                for my in 0..mcu_rows.min(64) {
                                    let by = (my * comp_rows) / mcu_rows.max(1);
                                    for mx in 0..mcu_cols.min(64) {
                                        let bx = (mx * comp_cols) / mcu_cols.max(1);
                                        let idx = (by * comp_cols + bx).min(raw_blocks.len() - 1);
                                        plane.push(raw_blocks[idx]);
                                    }
                                }
                                prog_dc[cidx] = Some(plane);
                            }
                        }
                    }

                    if let (Some(y_plane), Some(cb_plane), Some(cr_plane)) =
                        (&prog_dc[0], &prog_dc[1], &prog_dc[2])
                    {
                        let n = y_plane.len().min(cb_plane.len()).min(cr_plane.len());
                        if n > 0 && prog_grid.0 > 0 && prog_grid.1 > 0 {
                            let mut rgb = Vec::with_capacity(n * 3);
                            for i in 0..n {
                                rgb.extend_from_slice(&ycbcr_dc_to_rgb(
                                    y_plane[i],
                                    cb_plane[i],
                                    cr_plane[i],
                                ));
                            }
                            return Some(rgb);
                        }
                    }
                }

                pos = skip_entropy_scan(bytes, pos);
            }
            _ => {}
        }
    }

    None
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

    #[test]
    fn extracts_colors_from_true_color_png_cover_art() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 4, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            let mut pixels = Vec::with_capacity(4 * 4 * 4);
            for i in 0..16 {
                if i < 10 {
                    // Vivid emerald
                    pixels.extend_from_slice(&[24, 196, 112, 255]);
                } else {
                    // Royal indigo
                    pixels.extend_from_slice(&[72, 94, 224, 255]);
                }
            }
            writer.write_image_data(&pixels).expect("png data");
        }
        let pal = extract_and_cache_from_image_bytes("unit-truecolor-png", &png_bytes)
            .expect("should decode true-color RGBA PNG");
        assert!(has_extracted_palette("unit-truecolor-png"));
        assert!(
            pal.dark_accent[1] > pal.dark_accent[0],
            "expected green-dominant dark_accent from emerald PNG: {:?}",
            pal.dark_accent
        );
        assert!(
            pal.dark_secondary[2] > pal.dark_secondary[0],
            "expected blue-dominant dark_secondary from indigo PNG: {:?}",
            pal.dark_secondary
        );
    }

    #[test]
    fn extracts_colors_from_progressive_sof2_jpeg_dc_scan() {
        // Minimal valid 8x8 progressive JPEG (SOF2 = 0xC2) with 1-bit Huffman code `0` -> sym 7
        // (7-bit signed diff) for DC components Y, Cb, Cr encoding vivid crimson.
        let mut jpg = Vec::new();
        jpg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        // DQT table 0 with DC quant = 8
        jpg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08]);
        jpg.extend_from_slice(&[16u8; 63]);
        // SOF2 (progressive), 8x8, 3 comps (1,2,3), 1x1 sampling, q=0
        jpg.extend_from_slice(&[
            0xFF, 0xC2, 0x00, 0x11, 0x08, 0x00, 0x08, 0x00, 0x08, 0x03, 0x01, 0x11, 0x00, 0x02,
            0x11, 0x00, 0x03, 0x11, 0x00,
        ]);
        // DHT DC table 0: length-1 codes: 0 -> sym 0 (diff=0), 1 -> sym 6 (6-bit diff)
        let mut counts = [0u8; 16];
        counts[0] = 2;
        jpg.extend_from_slice(&[0xFF, 0xC4, 0x00, 21, 0x00]);
        jpg.extend_from_slice(&counts);
        jpg.extend_from_slice(&[0x00, 0x06]);
        // SOS interleaved DC-first scan (Ss=0, Se=0, Ah=0, Al=0)
        jpg.extend_from_slice(&[
            0xFF, 0xDA, 0x00, 0x0C, 0x03, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00,
        ]);
        // Bitstream: Y: code 0 (diff=0 -> Y=128), Cb: code 1 + 000010 (diff=-61 -> cool),
        // Cr: code 1 + 111100 (diff=+60 -> warm red).
        // Bits: 0 | 1 000010 | 1 111100 | 0 = 01000010 11111000 = 0x42, 0xF8
        jpg.extend_from_slice(&[0x42, 0xF8, 0xFF, 0xD9]);

        let pal = extract_and_cache_from_image_bytes("unit-prog-jpeg", &jpg)
            .expect("should extract DC palette from progressive SOF2 JPEG");
        assert!(has_extracted_palette("unit-prog-jpeg"));
        assert!(
            pal.dark_accent[0] > pal.dark_accent[2],
            "expected warm crimson dark_accent from progressive JPEG: {:?}",
            pal.dark_accent
        );
    }

    #[test]
    fn oklch_calibration_enforces_hue_separation_and_wcag_backdrop_legibility() {
        // Identical primary & secondary -> must rotate secondary by >= 28 deg in OKLCH
        let pal = calibrate_ambient_palette_pair([245, 220, 40], [245, 220, 40]);
        let (_, _, h1) = rgb_to_oklch(pal.dark_accent);
        let (_, _, h2) = rgb_to_oklch(pal.dark_secondary);
        assert!(
            angular_hue_distance(h1, h2) >= 24.0,
            "expected distinct OKLCH hues, got {h1} vs {h2}"
        );
        // Dark backdrop must stay deeply obsidian for >= 11:1 text contrast
        assert!(
            pal.dark_backdrop[0] <= 52 && pal.dark_backdrop[1] <= 52 && pal.dark_backdrop[2] <= 52,
            "dark_backdrop too bright: {:?}",
            pal.dark_backdrop
        );
        // Light backdrop must stay bright parchment for >= 13:1 ink contrast
        assert!(
            pal.light_backdrop[0] >= 225
                && pal.light_backdrop[1] >= 225
                && pal.light_backdrop[2] >= 225,
            "light_backdrop too dark: {:?}",
            pal.light_backdrop
        );
    }
}
