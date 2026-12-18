use super::*;

// ── Deterministic Color Extraction & Palette Generation ───────────────────────

#[derive(Clone, Copy, Debug)]
pub(super) struct WeightedColor {
    pub(super) r: f32,
    pub(super) g: f32,
    pub(super) b: f32,
    pub(super) weight: f32,
}

pub(super) fn extract_colors_from_path(path: &Path) -> Result<(String, String, Vec<String>), String> {
    let pixels = collect_pixels_from_image_path(path)?;
    Ok(extract_colors_from_rgb_pixels(&pixels))
}

pub(super) fn collect_pixels_from_image_path(path: &Path) -> Result<Vec<(u8, u8, u8)>, String> {
    // Support multi-frame animated GIFs (common for Wallpaper Engine preview.gif)
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
        && let Ok(file) = fs::File::open(path)
            && let Ok(decoder) = GifDecoder::new(BufReader::new(file))
                && let Ok(frames) = decoder.into_frames().collect_frames()
                    && !frames.is_empty() {
                        let step = (frames.len() / 6).max(1);
                        let mut pixels = Vec::new();
                        for frame in frames.into_iter().step_by(step).take(6) {
                            let dyn_img = DynamicImage::ImageRgba8(frame.into_buffer());
                            collect_pixels_from_dynamic_image(&dyn_img, 48, &mut pixels);
                        }
                        if !pixels.is_empty() {
                            return Ok(pixels);
                        }
                    }

    let img = image::open(path).map_err(|e| {
        format!(
            "Failed to read wallpaper image \"{}\": {e}",
            path.display()
        )
    })?;
    let mut pixels = Vec::new();
    collect_pixels_from_dynamic_image(&img, 64, &mut pixels);
    Ok(pixels)
}

pub(super) fn collect_pixels_from_dynamic_image(
    img: &DynamicImage,
    max_dim: u32,
    out: &mut Vec<(u8, u8, u8)>,
) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let thumb = if w > max_dim || h > max_dim {
        img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        img.clone()
    };
    let rgba = thumb.to_rgba8();
    out.reserve(rgba.pixels().len());
    for px in rgba.pixels() {
        let [r, g, b, a] = px.0;
        if a >= 128 {
            out.push((r, g, b));
        }
    }
}

/// Extract `(vibrant_hex, dominant_hex, palette_hexes)` from a decoded image.
#[cfg(test)]
pub fn extract_colors_from_image(img: &DynamicImage) -> (String, String, Vec<String>) {
    let mut pixels = Vec::new();
    collect_pixels_from_dynamic_image(img, 64, &mut pixels);
    extract_colors_from_rgb_pixels(&pixels)
}

/// Extract `(vibrant_hex, dominant_hex, palette_hexes)` from raw RGB pixels.
pub fn extract_colors_from_rgb_pixels(pixels: &[(u8, u8, u8)]) -> (String, String, Vec<String>) {
    if pixels.is_empty() {
        let fallback = "6366F1".to_string();
        return (fallback.clone(), fallback.clone(), vec![fallback]);
    }

    // Quantize pixels into 5-bit-per-channel buckets (32x32x32) to make k-means lightning-fast.
    let mut buckets: BTreeMap<u16, (u64, u64, u64, u64)> = BTreeMap::new();
    let mut total_pixels = 0u64;

    for &(r, g, b) in pixels {
        let key = (((r as u16) >> 3) << 10) | (((g as u16) >> 3) << 5) | ((b as u16) >> 3);
        let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += r as u64;
        entry.1 += g as u64;
        entry.2 += b as u64;
        entry.3 += 1;
        total_pixels += 1;
    }

    if total_pixels == 0 {
        let fallback = "6366F1".to_string();
        return (fallback.clone(), fallback.clone(), vec![fallback]);
    }

    let samples: Vec<WeightedColor> = buckets
        .into_values()
        .map(|(sr, sg, sb, count)| {
            let c = count as f32;
            WeightedColor {
                r: sr as f32 / c,
                g: sg as f32 / c,
                b: sb as f32 / c,
                weight: c / total_pixels as f32,
            }
        })
        .collect();

    let clusters = kmeans_cluster(&samples, 8, 12);
    if clusters.is_empty() {
        let fallback = "6366F1".to_string();
        return (fallback.clone(), fallback.clone(), vec![fallback]);
    }

    // 1. Dominant color: highest-weight non-pitch-black cluster (fallback to heaviest cluster).
    let dom_cluster = clusters
        .iter()
        .filter(|c| rgb_to_hsv(c.r, c.g, c.b).2 >= 0.08)
        .max_by(|a, b| a.weight.total_cmp(&b.weight))
        .or_else(|| clusters.iter().max_by(|a, b| a.weight.total_cmp(&b.weight)))
        .copied()
        .unwrap();
    let dominant_rgb = normalize_for_led(dom_cluster.r, dom_cluster.g, dom_cluster.b, false);
    let dominant_hex = format_rgb_hex(dominant_rgb.0, dominant_rgb.1, dominant_rgb.2);

    // 2. Vibrant accent color: highest vibrancy score among saturated clusters.
    let best_vibrant = clusters
        .iter()
        .filter(|c| {
            let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
            s >= 0.14 && v >= 0.10
        })
        .max_by(|a, b| vibrancy_score(a).total_cmp(&vibrancy_score(b)))
        .copied();

    let vibrant_rgb = match best_vibrant {
        Some(c) => normalize_for_led(c.r, c.g, c.b, true),
        None => dominant_rgb,
    };
    let vibrant_hex = format_rgb_hex(vibrant_rgb.0, vibrant_rgb.1, vibrant_rgb.2);

    // 3. Multi-color palette (up to 6 distinct harmonizing colors for multi-device/zone spread).
    let mut ranked = clusters;
    ranked.sort_by(|a, b| palette_rank_score(b).total_cmp(&palette_rank_score(a)));

    let mut palette_rgbs: Vec<(u8, u8, u8)> = Vec::with_capacity(6);
    palette_rgbs.push(vibrant_rgb);
    if color_distance(vibrant_rgb, dominant_rgb) >= 42.0 {
        palette_rgbs.push(dominant_rgb);
    }

    for min_dist in [56.0f32, 30.0f32] {
        for c in &ranked {
            if palette_rgbs.len() >= 6 {
                break;
            }
            let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
            if v < 0.05 && palette_rgbs.len() >= 2 {
                continue;
            }
            let candidate = normalize_for_led(c.r, c.g, c.b, s >= 0.18);
            if palette_rgbs
                .iter()
                .all(|&existing| color_distance(existing, candidate) >= min_dist)
            {
                palette_rgbs.push(candidate);
            }
        }
    }

    let palette_hexes: Vec<String> = palette_rgbs
        .into_iter()
        .map(|(r, g, b)| format_rgb_hex(r, g, b))
        .collect();

    (vibrant_hex, dominant_hex, palette_hexes)
}

pub(super) fn kmeans_cluster(samples: &[WeightedColor], k: usize, iterations: usize) -> Vec<WeightedColor> {
    if samples.is_empty() {
        return Vec::new();
    }
    let k = k.min(samples.len());
    if samples.len() <= k {
        return samples.to_vec();
    }

    // Deterministic k-means++ initialization: start with heaviest bucket, then pick max(weight * dist²).
    let mut centers: Vec<(f32, f32, f32)> = Vec::with_capacity(k);
    let first = samples
        .iter()
        .max_by(|a, b| a.weight.total_cmp(&b.weight))
        .unwrap();
    centers.push((first.r, first.g, first.b));

    while centers.len() < k {
        let mut best_idx = 0usize;
        let mut best_score = -1.0f32;
        for (i, s) in samples.iter().enumerate() {
            let min_d2 = centers
                .iter()
                .map(|&(cr, cg, cb)| dist_sq(s.r, s.g, s.b, cr, cg, cb))
                .fold(f32::INFINITY, f32::min);
            let score = min_d2 * s.weight.sqrt();
            if score > best_score {
                best_score = score;
                best_idx = i;
            }
        }
        let chosen = samples[best_idx];
        centers.push((chosen.r, chosen.g, chosen.b));
    }

    let mut sums = vec![(0.0f32, 0.0f32, 0.0f32, 0.0f32); k];
    for _ in 0..iterations {
        sums.fill((0.0, 0.0, 0.0, 0.0));
        for s in samples {
            let mut best_c = 0usize;
            let mut best_d2 = f32::INFINITY;
            for (ci, &(cr, cg, cb)) in centers.iter().enumerate() {
                let d2 = dist_sq(s.r, s.g, s.b, cr, cg, cb);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_c = ci;
                }
            }
            let slot = &mut sums[best_c];
            slot.0 += s.r * s.weight;
            slot.1 += s.g * s.weight;
            slot.2 += s.b * s.weight;
            slot.3 += s.weight;
        }

        let mut moved = false;
        for (ci, slot) in sums.iter().enumerate() {
            if slot.3 > 0.0 {
                let nr = slot.0 / slot.3;
                let ng = slot.1 / slot.3;
                let nb = slot.2 / slot.3;
                if dist_sq(centers[ci].0, centers[ci].1, centers[ci].2, nr, ng, nb) > 0.25 {
                    moved = true;
                }
                centers[ci] = (nr, ng, nb);
            }
        }
        if !moved {
            break;
        }
    }

    sums.into_iter()
        .filter(|slot| slot.3 > 0.0)
        .map(|(sr, sg, sb, w)| WeightedColor {
            r: sr / w,
            g: sg / w,
            b: sb / w,
            weight: w,
        })
        .collect()
}

pub(super) fn vibrancy_score(c: &WeightedColor) -> f32 {
    let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    let area_factor = c.weight.powf(0.40);
    let sat_factor = 0.08 + s.powf(1.55);
    let val_factor = (0.20 + 0.80 * v) * (1.0 - 0.30 * (v - 0.72).abs());
    area_factor * sat_factor * val_factor
}

pub(super) fn palette_rank_score(c: &WeightedColor) -> f32 {
    let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    c.weight.powf(0.50) * (0.30 + 0.70 * s) * (0.25 + 0.75 * v)
}

/// Normalize an extracted RGB color so physical RGB LEDs glow vividly instead of appearing off
/// on dark wallpapers while still preserving hue and pure-black edge cases.
pub(super) fn normalize_for_led(r: f32, g: f32, b: f32, boost_vibrancy: bool) -> (u8, u8, u8) {
    let (h, mut s, mut v) = rgb_to_hsv(r, g, b);
    if v <= 0.03 {
        return (0, 0, 0);
    }

    if boost_vibrancy {
        if s > 0.12 {
            s = (s * 1.15).min(1.0);
            v = v.max(0.58);
        } else {
            v = v.max(0.38);
        }
    } else if v < 0.34 {
        // Gentle floor for dark dominant wallpapers so LEDs remain visible in the right hue.
        v = 0.34 + (v / 0.34) * 0.12;
        if s > 0.12 {
            s = (s * 1.08).min(1.0);
        }
    }

    hsv_to_rgb(h, s, v)
}

pub(super) fn dist_sq(r1: f32, g1: f32, b1: f32, r2: f32, g2: f32, b2: f32) -> f32 {
    let dr = r1 - r2;
    let dg = g1 - g2;
    let db = b1 - b2;
    dr * dr + dg * dg + db * db
}

pub(super) fn color_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    // Weighted perceptual RGB distance (redmean approximation)
    let rmean = (a.0 as f32 + b.0 as f32) * 0.5;
    let dr = a.0 as f32 - b.0 as f32;
    let dg = a.1 as f32 - b.1 as f32;
    let db = a.2 as f32 - b.2 as f32;
    (((2.0 + rmean / 256.0) * dr * dr)
        + (4.0 * dg * dg)
        + ((2.0 + (255.0 - rmean) / 256.0) * db * db))
        .sqrt()
        * 0.5
}

pub(super) fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = (r / 255.0).clamp(0.0, 1.0);
    let g = (g / 255.0).clamp(0.0, 1.0);
    let b = (b / 255.0).clamp(0.0, 1.0);

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

pub(super) fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

