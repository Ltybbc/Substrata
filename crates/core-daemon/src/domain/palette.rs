//! Harmonic 4-color album-art palette extractor (pure Rust, zero OS dependencies).
//!
//! Produces `[dark_background, primary_accent, highlight_accent, flare_accent]` in linear-friendly
//! `[r, g, b, 1.0]` floats (`0.0..=1.0`), rejecting muddy gray pixels and enforcing hue separation.

#[cfg(test)]
use anyhow::Context;

const HUE_BINS: usize = 24;

#[derive(Debug, Clone, Copy, Default)]
struct HueBucket {
    weight: f32,
    r_sum: f32,
    g_sum: f32,
    b_sum: f32,
    sat_sum: f32,
    lum_sum: f32,
}

/// Extracts 4 harmonic RGBA colors from tightly packed 8-bit RGBA image bytes.
pub fn extract_palette_from_rgba(rgba: &[u8], width: u32, height: u32) -> [[f32; 4]; 4] {
    let pixel_count = (width as usize).saturating_mul(height as usize);
    let available = rgba.len() / 4;
    let total = pixel_count.min(available);
    if total == 0 {
        return default_fallback_palette();
    }

    // Subsample large album covers to keep extraction sub-millisecond.
    let stride = (total / 4096).max(1);
    let mut bins = [HueBucket::default(); HUE_BINS];

    let mut bg_r_sum = 0.0f32;
    let mut bg_g_sum = 0.0f32;
    let mut bg_b_sum = 0.0f32;
    let mut bg_weight = 0.0f32;

    for idx in (0..total).step_by(stride) {
        let base = idx * 4;
        let a = rgba[base + 3];
        if a < 180 {
            continue;
        }
        let r = rgba[base] as f32 / 255.0;
        let g = rgba[base + 1] as f32 / 255.0;
        let b = rgba[base + 2] as f32 / 255.0;
        let (h, s, l) = rgb_to_hsl(r, g, b);

        // Dark / low-mid pixels contribute to the tinted background base.
        let bg_w = 1.0 - (l - 0.18).abs().min(1.0) * 0.7;
        bg_r_sum += r * bg_w;
        bg_g_sum += g * bg_w;
        bg_b_sum += b * bg_w;
        bg_weight += bg_w;

        // Filter out muddy gray, crushed blacks, and blown-out whites for accent slots.
        if s < 0.22 || !(0.14..=0.88).contains(&l) {
            continue;
        }

        let bin_idx = ((h / 360.0) * HUE_BINS as f32).floor() as usize % HUE_BINS;
        let l_favor = (1.0 - (l - 0.55).abs() * 1.4).max(0.15);
        let weight = s * s * l_favor;

        let bucket = &mut bins[bin_idx];
        bucket.weight += weight;
        bucket.r_sum += r * weight;
        bucket.g_sum += g * weight;
        bucket.b_sum += b * weight;
        bucket.sat_sum += s * weight;
        bucket.lum_sum += l * weight;
    }

    // Slot 0: rich dark dominant background derived from average image tint.
    let (base_h, base_s) = if bg_weight > 0.0 {
        let (h, s, _) = rgb_to_hsl(
            bg_r_sum / bg_weight,
            bg_g_sum / bg_weight,
            bg_b_sum / bg_weight,
        );
        (h, s)
    } else {
        (220.0, 0.35)
    };

    // Rank hue buckets by vivid weighted score.
    let mut order: Vec<usize> = (0..HUE_BINS)
        .filter(|&i| bins[i].weight > 0.01)
        .collect();
    order.sort_by(|&a, &b| bins[b].weight.total_cmp(&bins[a].weight));

    // Pick up to 3 well-separated hues (first pass >= 30 deg / 2 bins, second pass >= 15 deg / 1 bin).
    let mut chosen: Vec<usize> = Vec::with_capacity(3);
    for min_gap in [2usize, 1usize, 0usize] {
        for &idx in &order {
            if chosen.len() == 3 {
                break;
            }
            if chosen.contains(&idx) {
                continue;
            }
            let separated = chosen.iter().all(|&other| circular_bin_dist(idx, other) >= min_gap);
            if separated {
                chosen.push(idx);
            }
        }
        if chosen.len() == 3 {
            break;
        }
    }

    // Derive background tint anchored to strongest accent hue if available.
    let bg_hue = if let Some(&primary_bin) = chosen.first() {
        let b = bins[primary_bin];
        let (h, _, _) = rgb_to_hsl(b.r_sum / b.weight, b.g_sum / b.weight, b.b_sum / b.weight);
        h
    } else {
        base_h
    };
    let (bg_r, bg_g, bg_b) = hsl_to_rgb(bg_hue, base_s.clamp(0.18, 0.45), 0.075);
    let slot0 = [bg_r, bg_g, bg_b, 1.0];

    let mut accents = [[0.0f32; 4]; 3];
    for (slot, &bin_idx) in accents.iter_mut().zip(chosen.iter()) {
        let b = bins[bin_idx];
        let avg_r = b.r_sum / b.weight;
        let avg_g = b.g_sum / b.weight;
        let avg_b = b.b_sum / b.weight;
        let (h, s, l) = rgb_to_hsl(avg_r, avg_g, avg_b);
        let target_s = s.clamp(0.50, 0.92);
        let target_l = l.clamp(0.45, 0.70);
        let (r, g, b_out) = hsl_to_rgb(h, target_s, target_l);
        *slot = [r, g, b_out, 1.0];
    }

    // Fill any missing accent slots (e.g., monochrome or duotone album covers) harmoniously.
    let anchor_h = if !chosen.is_empty() {
        let (h, _, _) = rgb_to_hsl(accents[0][0], accents[0][1], accents[0][2]);
        h
    } else {
        base_h
    };
    let fallback_offsets = [0.0f32, 42.0, 210.0];
    let fallback_lums = [0.50f32, 0.64, 0.56];
    for i in chosen.len()..3 {
        let h = (anchor_h + fallback_offsets[i]) % 360.0;
        let (r, g, b) = hsl_to_rgb(h, 0.58, fallback_lums[i]);
        accents[i] = [r, g, b, 1.0];
    }

    [slot0, accents[0], accents[1], accents[2]]
}

/// Decodes PNG bytes in pure Rust and extracts a 4-color harmonic shader palette.
#[cfg(test)]
pub fn extract_palette_from_png_bytes(png_bytes: &[u8]) -> anyhow::Result<[[f32; 4]; 4]> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().context("decode PNG header")?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).context("decode PNG frame")?;
    let bytes = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in bytes {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Indexed => anyhow::bail!("Unsupported indexed PNG color type"),
    };

    Ok(extract_palette_from_rgba(&rgba, info.width, info.height))
}

fn circular_bin_dist(a: usize, b: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(HUE_BINS - d)
}

fn default_fallback_palette() -> [[f32; 4]; 4] {
    [
        [0.02, 0.04, 0.09, 1.0],
        [0.08, 0.56, 0.62, 1.0],
        [0.24, 0.85, 0.64, 1.0],
        [0.54, 0.36, 0.92, 1.0],
    ]
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d < 1e-5 {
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
    (h % 360.0, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s < 1e-5 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = (h.rem_euclid(360.0)) / 360.0;
    (
        hue_to_rgb(p, q, hk + 1.0 / 3.0),
        hue_to_rgb(p, q, hk),
        hue_to_rgb(p, q, hk - 1.0 / 3.0),
    )
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_cover(w: u32, h: u32) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let px = if y < h / 2 && x < w / 2 {
                    [16, 22, 48, 255] // deep navy background
                } else if y < h / 2 {
                    [235, 50, 145, 255] // vivid magenta
                } else if x < w / 3 {
                    [30, 210, 230, 255] // bright cyan
                } else if x < (w * 2) / 3 {
                    [128, 126, 124, 255] // muddy gray noise (must be rejected)
                } else {
                    [245, 190, 42, 255] // golden amber
                };
                rgba.extend_from_slice(&px);
            }
        }
        rgba
    }

    #[test]
    fn extracts_dark_bg_and_three_vivid_distinct_accents() {
        let rgba = build_synthetic_cover(64, 64);
        let pal = extract_palette_from_rgba(&rgba, 64, 64);

        for color in &pal {
            for &c in color {
                assert!(c.is_finite() && (0.0..=1.0).contains(&c));
            }
            assert_eq!(color[3], 1.0);
        }

        let (_, _, bg_l) = rgb_to_hsl(pal[0][0], pal[0][1], pal[0][2]);
        assert!(bg_l < 0.20, "background slot must be dark, got l={bg_l}");

        let mut hues = Vec::new();
        for accent in &pal[1..] {
            let (h, s, l) = rgb_to_hsl(accent[0], accent[1], accent[2]);
            assert!(s > 0.35, "accent must reject muddy gray, got s={s}");
            assert!(l > 0.25 && l < 0.85, "accent luminance out of range: {l}");
            hues.push(h);
        }

        for i in 0..3 {
            for j in (i + 1)..3 {
                let raw_diff = (hues[i] - hues[j]).abs();
                let diff = raw_diff.min(360.0 - raw_diff);
                assert!(diff > 20.0, "accents too similar in hue: {hues:?}");
            }
        }
    }

    #[test]
    fn png_roundtrip_palette_extraction_works() {
        let rgba = build_synthetic_cover(32, 32);
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 32, 32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            writer.write_image_data(&rgba).expect("png data");
        }

        let pal = extract_palette_from_png_bytes(&png_bytes).expect("extract from png");
        assert_eq!(pal, extract_palette_from_rgba(&rgba, 32, 32));
    }
}
