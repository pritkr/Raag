//! Deterministic Studio-Grade Editorial SVG Artwork Generator for Fixture & Signed-Out Mode.
//!
//! Produces self-contained `data:image/svg+xml;base64,...` artwork URIs so signed-out and
//! offline users see rich, vibrant, bespoke album sleeves, playlist covers, and concert-stage
//! artist banners instead of bare letter squares — while live signed-in sessions seamlessly
//! load real YouTube Music artwork URLs.

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(BASE64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64_TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn fnv1a(seed: &str) -> u64 {
    let mut h: u64 = 14695981039346656037;
    for b in seed.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

struct ArtPalette {
    c1: &'static str,
    c2: &'static str,
    c3: &'static str,
    accent: &'static str,
}

const ART_PALETTES: [ArtPalette; 10] = [
    // Deep Crimson Velvet (Tera Mera Rishta / Bollywood Romance)
    ArtPalette {
        c1: "#3d090b",
        c2: "#8a161f",
        c3: "#c9352b",
        accent: "#ff8c69",
    },
    // Golden Amber & Espresso (Ishq-e-Jaan / Acoustic Warmth)
    ArtPalette {
        c1: "#2a1b08",
        c2: "#6e4713",
        c3: "#c47d1f",
        accent: "#ffd27d",
    },
    // Cyan Stage Spotlight (Arijit Singh Live / Concert)
    ArtPalette {
        c1: "#06212e",
        c2: "#0a5c78",
        c3: "#14a8c4",
        accent: "#6df2ff",
    },
    // Neon Magenta Pop (I-Pop Hits / Charts)
    ArtPalette {
        c1: "#2d0b3a",
        c2: "#8f1b8c",
        c3: "#e0389b",
        accent: "#ff99df",
    },
    // Lush Emerald Canopy (Coke Studio / Indie Acoustic)
    ArtPalette {
        c1: "#092418",
        c2: "#125c39",
        c3: "#22a065",
        accent: "#7ef5ba",
    },
    // Sunset Vermilion & Indigo (Bollywood Party / Desi Hits)
    ArtPalette {
        c1: "#1c0f38",
        c2: "#6b1f6e",
        c3: "#e35336",
        accent: "#ffc266",
    },
    // Midnight Tokyo Violet (Synthwave / Late Night)
    ArtPalette {
        c1: "#0d1230",
        c2: "#2b388f",
        c3: "#6b47e6",
        accent: "#a8c7ff",
    },
    // Terracotta & Teal Cinema (Romantic Classics)
    ArtPalette {
        c1: "#0c2529",
        c2: "#1d5b66",
        c3: "#c75d32",
        accent: "#ffb88c",
    },
    // Rose Gold Nocturne (Unplugged / Melodies)
    ArtPalette {
        c1: "#29101c",
        c2: "#732345",
        c3: "#c95b7a",
        accent: "#ffd1dc",
    },
    // Electric Cobalt & Gold (Workout / Adrenaline)
    ArtPalette {
        c1: "#0a1733",
        c2: "#17408c",
        c3: "#2575e6",
        accent: "#ffe066",
    },
];

/// Generates a crisp 320x320 studio-grade editorial album/playlist cover data URI.
pub fn cover_art_uri(seed: &str, title: &str, subtitle: &str) -> String {
    let h = fnv1a(seed);
    let pal = &ART_PALETTES[(h as usize) % ART_PALETTES.len()];
    let variant = ((h >> 8) % 4) as u8;
    let short_title = xml_escape(&truncate_chars(title.trim(), 20));
    let short_sub = xml_escape(&truncate_chars(subtitle.trim(), 24));
    let initial = xml_escape(
        &title
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "♪".into()),
    );

    let motif = match variant {
        0 => format!(
            // Concentric vinyl disc + glowing center label
            r##"<circle cx="220" cy="110" r="108" fill="none" stroke="{acc}" stroke-opacity="0.22" stroke-width="1.5"/>
            <circle cx="220" cy="110" r="82" fill="none" stroke="#ffffff" stroke-opacity="0.16" stroke-width="1.5"/>
            <circle cx="220" cy="110" r="56" fill="{c3}" fill-opacity="0.45"/>
            <circle cx="220" cy="110" r="18" fill="{c1}" fill-opacity="0.88"/>
            <circle cx="220" cy="110" r="5" fill="{acc}"/>"##,
            acc = pal.accent,
            c3 = pal.c3,
            c1 = pal.c1
        ),
        1 => format!(
            // Acoustic wave arcs & radiant spotlight orb
            r##"<path d="M-20 175 Q80 95 160 150 T340 120" fill="none" stroke="{acc}" stroke-opacity="0.48" stroke-width="5" stroke-linecap="round"/>
            <path d="M-20 205 Q95 130 185 180 T340 155" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2.5" stroke-linecap="round"/>
            <circle cx="96" cy="108" r="54" fill="{acc}" fill-opacity="0.24"/>
            <circle cx="96" cy="108" r="24" fill="#ffffff" fill-opacity="0.18"/>"##,
            acc = pal.accent
        ),
        2 => format!(
            // Modern geometric editorial split blocks & equalizer bars
            r##"<rect x="198" y="34" width="90" height="90" rx="20" fill="{acc}" fill-opacity="0.22" transform="rotate(14 243 79)"/>
            <rect x="44" y="64" width="12" height="62" rx="6" fill="#ffffff" fill-opacity="0.32"/>
            <rect x="64" y="42" width="12" height="84" rx="6" fill="{acc}" fill-opacity="0.72"/>
            <rect x="84" y="56" width="12" height="70" rx="6" fill="#ffffff" fill-opacity="0.45"/>
            <rect x="104" y="74" width="12" height="52" rx="6" fill="#ffffff" fill-opacity="0.24"/>"##,
            acc = pal.accent
        ),
        _ => format!(
            // Luminous twin aurora rings & diagonal glass prism
            r##"<polygon points="150,0 320,0 320,210 70,130" fill="{acc}" fill-opacity="0.14"/>
            <circle cx="235" cy="96" r="76" fill="{c3}" fill-opacity="0.38"/>
            <circle cx="110" cy="128" r="64" fill="{acc}" fill-opacity="0.20"/>
            <text x="235" y="114" text-anchor="middle" font-family="Inter,system-ui,sans-serif" font-size="58" font-weight="800" fill="#ffffff" fill-opacity="0.22">{init}</text>"##,
            acc = pal.accent,
            c3 = pal.c3,
            init = initial
        ),
    };

    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 320" width="320" height="320">
<defs>
  <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">
    <stop offset="0%" stop-color="{c1}"/>
    <stop offset="52%" stop-color="{c2}"/>
    <stop offset="100%" stop-color="{c3}"/>
  </linearGradient>
  <radialGradient id="glow" cx="72%" cy="24%" r="68%">
    <stop offset="0%" stop-color="{acc}" stop-opacity="0.62"/>
    <stop offset="55%" stop-color="{c2}" stop-opacity="0.15"/>
    <stop offset="100%" stop-color="{c1}" stop-opacity="0"/>
  </radialGradient>
  <linearGradient id="scrim" x1="0%" y1="45%" x2="0%" y2="100%">
    <stop offset="0%" stop-color="#000000" stop-opacity="0"/>
    <stop offset="100%" stop-color="#000000" stop-opacity="0.76"/>
  </linearGradient>
</defs>
<rect width="320" height="320" fill="url(#bg)"/>
<rect width="320" height="320" fill="url(#glow)"/>
{motif}
<rect width="320" height="320" fill="url(#scrim)"/>
<circle cx="28" cy="28" r="11" fill="#000000" fill-opacity="0.32" stroke="#ffffff" stroke-opacity="0.35" stroke-width="1.2"/>
<polygon points="25,22 25,34 34,28" fill="#ffffff" fill-opacity="0.9"/>
<text x="22" y="266" font-family="Inter,-apple-system,BlinkMacSystemFont,sans-serif" font-size="25" font-weight="800" fill="#ffffff" letter-spacing="-0.4">{title}</text>
<text x="22" y="292" font-family="Inter,-apple-system,BlinkMacSystemFont,sans-serif" font-size="14" font-weight="500" fill="#ffffff" fill-opacity="0.78">{sub}</text>
</svg>"##,
        c1 = pal.c1,
        c2 = pal.c2,
        c3 = pal.c3,
        acc = pal.accent,
        motif = motif,
        title = short_title,
        sub = short_sub
    );

    format!(
        "data:image/svg+xml;base64,{}",
        encode_base64(svg.as_bytes())
    )
}

/// Generates a wide 1200x420 concert-stage atmospheric artist hero banner matching `09_artist_detail_1.png`.
pub fn artist_banner_uri(seed: &str, artist_name: &str) -> String {
    let h = fnv1a(seed);
    let pal = if artist_name.to_lowercase().contains("arijit") {
        // Signature cyan-teal concert spotlight matching 09_artist_detail_1.png
        &ART_PALETTES[2]
    } else {
        &ART_PALETTES[(h as usize) % ART_PALETTES.len()]
    };

    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 420" width="1200" height="420" preserveAspectRatio="xMidYMid slice">
<defs>
  <linearGradient id="stage" x1="0%" y1="0%" x2="100%" y2="100%">
    <stop offset="0%" stop-color="{c1}"/>
    <stop offset="48%" stop-color="{c2}"/>
    <stop offset="100%" stop-color="{c3}"/>
  </linearGradient>
  <radialGradient id="spot1" cx="62%" cy="18%" r="54%">
    <stop offset="0%" stop-color="{acc}" stop-opacity="0.88"/>
    <stop offset="48%" stop-color="{c3}" stop-opacity="0.34"/>
    <stop offset="100%" stop-color="{c1}" stop-opacity="0"/>
  </radialGradient>
  <radialGradient id="spot2" cx="22%" cy="16%" r="36%">
    <stop offset="0%" stop-color="#ffffff" stop-opacity="0.65"/>
    <stop offset="45%" stop-color="{acc}" stop-opacity="0.22"/>
    <stop offset="100%" stop-color="{c1}" stop-opacity="0"/>
  </radialGradient>
  <linearGradient id="fade" x1="0%" y1="20%" x2="0%" y2="100%">
    <stop offset="0%" stop-color="#000000" stop-opacity="0.06"/>
    <stop offset="100%" stop-color="#000000" stop-opacity="0.66"/>
  </linearGradient>
</defs>
<rect width="1200" height="420" fill="url(#stage)"/>
<rect width="1200" height="420" fill="url(#spot1)"/>
<rect width="1200" height="420" fill="url(#spot2)"/>
<polygon points="710,0 1180,0 940,420 520,420" fill="{acc}" fill-opacity="0.16"/>
<polygon points="180,0 420,0 640,420 340,420" fill="#ffffff" fill-opacity="0.08"/>
<!-- Stylized live stage vocalist & mic silhouette -->
<circle cx="715" cy="148" r="64" fill="{c1}" fill-opacity="0.58"/>
<path d="M590 420 C605 292 648 238 715 238 C782 238 825 292 840 420 Z" fill="{c1}" fill-opacity="0.64"/>
<line x1="818" y1="226" x2="915" y2="420" stroke="{acc}" stroke-opacity="0.52" stroke-width="10" stroke-linecap="round"/>
<ellipse cx="808" cy="212" rx="22" ry="14" transform="rotate(-32 808 212)" fill="#ffffff" fill-opacity="0.45"/>
<circle cx="242" cy="86" r="24" fill="#ffffff" fill-opacity="0.72"/>
<circle cx="980" cy="112" r="16" fill="{acc}" fill-opacity="0.62"/>
<rect width="1200" height="420" fill="url(#fade)"/>
</svg>"##,
        c1 = pal.c1,
        c2 = pal.c2,
        c3 = pal.c3,
        acc = pal.accent
    );

    format!(
        "data:image/svg+xml;base64,{}",
        encode_base64(svg.as_bytes())
    )
}

/// Generates a crisp 240x240 circular artist portrait avatar data URI.
pub fn artist_avatar_uri(seed: &str, artist_name: &str) -> String {
    let h = fnv1a(seed);
    let pal = &ART_PALETTES[(h as usize) % ART_PALETTES.len()];
    let initial = xml_escape(
        &artist_name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "♪".into()),
    );

    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 240" width="240" height="240">
<defs>
  <radialGradient id="g" cx="35%" cy="25%" r="85%">
    <stop offset="0%" stop-color="{acc}"/>
    <stop offset="45%" stop-color="{c3}"/>
    <stop offset="100%" stop-color="{c1}"/>
  </radialGradient>
</defs>
<rect width="240" height="240" fill="url(#g)"/>
<circle cx="120" cy="94" r="36" fill="#000000" fill-opacity="0.26"/>
<path d="M56 226 C64 164 88 140 120 140 C152 140 176 164 184 226 Z" fill="#000000" fill-opacity="0.32"/>
<text x="120" y="138" text-anchor="middle" font-family="Inter,system-ui,sans-serif" font-size="76" font-weight="800" fill="#ffffff" fill-opacity="0.88">{init}</text>
</svg>"##,
        c1 = pal.c1,
        c3 = pal.c3,
        acc = pal.accent,
        init = initial
    );

    format!(
        "data:image/svg+xml;base64,{}",
        encode_base64(svg.as_bytes())
    )
}
