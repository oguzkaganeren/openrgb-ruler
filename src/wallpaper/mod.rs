use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use image::{
    AnimationDecoder, DynamicImage, GenericImageView, codecs::gif::GifDecoder,
    imageops::FilterType,
};
use serde_json::Value;

use crate::model::{WallpaperColorMode, format_rgb_hex, parse_hex_rgb};
use crate::util::has_binary;


mod detect;
mod extract;
#[cfg(test)]
mod tests;

use detect::*;
use extract::*;

/// Detected desktop background source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallpaperSource {
    /// A local image file (including resolved images inside KDE wallpaper packages).
    ImageFile(PathBuf),
    /// A solid background color configured by the desktop environment.
    SolidColor(u8, u8, u8),
    /// An active dynamic/Wallpaper Engine wallpaper managed by Waywallen.
    Waywallen {
        id: String,
        name: String,
        kind: String,
        preview: Option<PathBuf>,
        resource: Option<PathBuf>,
        scheme_color: Option<(u8, u8, u8)>,
    },
}

/// Extracted color palette for the active desktop wallpaper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallpaperPalette {
    /// Human-readable source description (filename or solid color label).
    pub source_label: String,
    /// Path to the wallpaper image file, when file-based.
    pub image_path: Option<PathBuf>,
    /// Unique fingerprint reflecting path + file metadata (or solid RGB) for fast change detection.
    pub fingerprint: String,
    /// Most vibrant prominent accent color (6-char uppercase hex, no `#`).
    pub vibrant: String,
    /// Most dominant color area (6-char uppercase hex, no `#`).
    pub dominant: String,
    /// Ordered list of up to 6 distinct harmonizing palette colors (6-char uppercase hex, no `#`).
    pub colors: Vec<String>,
}

impl WallpaperPalette {
    pub fn color_for_mode(&self, mode: WallpaperColorMode) -> &str {
        match mode {
            WallpaperColorMode::Vibrant => &self.vibrant,
            WallpaperColorMode::Dominant => &self.dominant,
            WallpaperColorMode::Palette | WallpaperColorMode::Flow => self
                .colors
                .first()
                .map(String::as_str)
                .unwrap_or(&self.vibrant),
        }
    }

    pub fn palette_color_at(&self, index: usize) -> &str {
        if self.colors.is_empty() {
            &self.vibrant
        } else {
            &self.colors[index % self.colors.len()]
        }
    }
}

static PALETTE_CACHE: OnceLock<Mutex<Option<WallpaperPalette>>> = OnceLock::new();

fn palette_cache() -> &'static Mutex<Option<WallpaperPalette>> {
    PALETTE_CACHE.get_or_init(|| Mutex::new(None))
}

/// Return a fast fingerprint for the currently active wallpaper without decoding any image.
pub fn detect_wallpaper_fingerprint() -> Result<String, String> {
    // Fast path: if OPENRGB_WALLPAPER is not set and Waywallen is active, only query `status`
    // (~10ms) without invoking `wallpaper get` or decoding media until the active ID changes.
    let has_override = env::var("OPENRGB_WALLPAPER")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    if !has_override
        && let Some(id) = detect_waywallen_active_id() {
            return Ok(format!("waywallen:{id}"));
        }

    let source = detect_wallpaper_source()?;
    Ok(source_fingerprint(&source))
}

/// Detect the current wallpaper and extract (or return cached) its RGB palette.
pub fn current_wallpaper_palette() -> Result<WallpaperPalette, String> {
    current_wallpaper_palette_inner(false)
}

/// Force re-detection and re-extraction of the current wallpaper palette (bypassing cache).
pub fn current_wallpaper_palette_fresh() -> Result<WallpaperPalette, String> {
    current_wallpaper_palette_inner(true)
}

fn current_wallpaper_palette_inner(force_refresh: bool) -> Result<WallpaperPalette, String> {
    let source = detect_wallpaper_source()?;
    let fp = source_fingerprint(&source);

    if !force_refresh
        && let Ok(guard) = palette_cache().lock()
            && let Some(ref cached) = *guard
                && cached.fingerprint == fp {
                    return Ok(cached.clone());
                }

    let palette = extract_palette_from_source(&source, fp)?;
    if let Ok(mut guard) = palette_cache().lock() {
        *guard = Some(palette.clone());
    }
    Ok(palette)
}

fn source_fingerprint(source: &WallpaperSource) -> String {
    match source {
        WallpaperSource::SolidColor(r, g, b) => format!("solid:{r:02X}{g:02X}{b:02X}"),
        WallpaperSource::Waywallen { id, .. } => format!("waywallen:{id}"),
        WallpaperSource::ImageFile(path) => {
            let meta = fs::metadata(path).ok();
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("file:{}|{len}|{mtime}", path.display())
        }
    }
}

fn extract_palette_from_source(
    source: &WallpaperSource,
    fingerprint: String,
) -> Result<WallpaperPalette, String> {
    match source {
        WallpaperSource::SolidColor(r, g, b) => {
            let hex = format_rgb_hex(*r, *g, *b);
            Ok(WallpaperPalette {
                source_label: format!("Solid #{hex}"),
                image_path: None,
                fingerprint,
                vibrant: hex.clone(),
                dominant: hex.clone(),
                colors: vec![hex],
            })
        }
        WallpaperSource::ImageFile(path) => {
            let (vibrant, dominant, colors) = extract_colors_from_path(path)?;
            let source_label = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string)
                .unwrap_or_else(|| path.display().to_string());
            Ok(WallpaperPalette {
                source_label,
                image_path: Some(path.clone()),
                fingerprint,
                vibrant,
                dominant,
                colors,
            })
        }
        WallpaperSource::Waywallen {
            id,
            name,
            kind,
            preview,
            resource,
            scheme_color,
        } => {
            let mut pixels: Vec<(u8, u8, u8)> = Vec::new();
            let mut image_path: Option<PathBuf> = None;

            if kind.eq_ignore_ascii_case("image") {
                if let Some(res) = resource.as_ref().filter(|p| p.is_file())
                    && let Ok(p) = collect_pixels_from_image_path(res) {
                        pixels.extend(p);
                        image_path = Some(res.clone());
                    }
            } else if kind.eq_ignore_ascii_case("video")
                && let Some(res) = resource.as_ref().filter(|p| p.is_file()) {
                    let sampled = sample_video_rgb_pixels(res);
                    if !sampled.is_empty() {
                        pixels.extend(sampled);
                    }
                }

            // Use preview image (supports both static jpg/png and animated Wallpaper Engine preview.gif)
            if let Some(prev) = preview.as_ref().filter(|p| p.is_file()) {
                if image_path.is_none() {
                    image_path = Some(prev.clone());
                }
                if pixels.is_empty() {
                    if let Ok(p) = collect_pixels_from_image_path(prev) {
                        pixels.extend(p);
                    }
                } else if let Ok(p) = collect_pixels_from_image_path(prev) {
                    // Lightly blend preview pixels alongside video keyframes for balanced palette
                    pixels.extend(p.into_iter().step_by(3));
                }
            }

            let (vibrant, dominant, mut colors) = if !pixels.is_empty() {
                extract_colors_from_rgb_pixels(&pixels)
            } else if let Some((r, g, b)) = scheme_color {
                let hex = format_rgb_hex(*r, *g, *b);
                (hex.clone(), hex.clone(), vec![hex])
            } else {
                return Err(format!(
                    "Waywallen wallpaper #{id} \"{name}\" has no readable preview or media file"
                ));
            };

            if let Some((sr, sg, sb)) = scheme_color {
                let norm = normalize_for_led(*sr as f32, *sg as f32, *sb as f32, true);
                let scheme_hex = format_rgb_hex(norm.0, norm.1, norm.2);
                if colors.len() < 2
                    && !colors.iter().any(|c| c.eq_ignore_ascii_case(&scheme_hex))
                    && norm != (0, 0, 0)
                {
                    colors.push(scheme_hex);
                }
            }

            let display_name = if name.trim().is_empty() {
                format!("Wallpaper #{id}")
            } else {
                name.trim().to_string()
            };

            Ok(WallpaperPalette {
                source_label: format!("{display_name} (Waywallen)"),
                image_path,
                fingerprint,
                vibrant,
                dominant,
                colors,
            })
        }
    }
}

