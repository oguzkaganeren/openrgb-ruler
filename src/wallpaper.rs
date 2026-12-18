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
    if !has_override {
        if let Some(id) = detect_waywallen_active_id() {
            return Ok(format!("waywallen:{id}"));
        }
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

    if !force_refresh {
        if let Ok(guard) = palette_cache().lock() {
            if let Some(ref cached) = *guard {
                if cached.fingerprint == fp {
                    return Ok(cached.clone());
                }
            }
        }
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
                if let Some(res) = resource.as_ref().filter(|p| p.is_file()) {
                    if let Ok(p) = collect_pixels_from_image_path(res) {
                        pixels.extend(p);
                        image_path = Some(res.clone());
                    }
                }
            } else if kind.eq_ignore_ascii_case("video") {
                if let Some(res) = resource.as_ref().filter(|p| p.is_file()) {
                    let sampled = sample_video_rgb_pixels(res);
                    if !sampled.is_empty() {
                        pixels.extend(sampled);
                    }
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

// ── Wallpaper Source Detection ────────────────────────────────────────────────

/// Detect the active desktop wallpaper across Linux desktop environments and window managers.
pub fn detect_wallpaper_source() -> Result<WallpaperSource, String> {
    // 1. Explicit override via environment variable (image path, package dir, or #RRGGBB hex)
    if let Ok(override_val) = env::var("OPENRGB_WALLPAPER") {
        let trimmed = override_val.trim();
        if !trimmed.is_empty() {
            if let Some((r, g, b)) = parse_hex_rgb(trimmed) {
                return Ok(WallpaperSource::SolidColor(r, g, b));
            }
            if let Some(path) = resolve_wallpaper_path(trimmed, true) {
                return Ok(WallpaperSource::ImageFile(path));
            }
            return Err(format!(
                "OPENRGB_WALLPAPER path \"{trimmed}\" could not be resolved to an image file"
            ));
        }
    }

    // 2. Prefer Waywallen when active (Waywallen overrides Plasma/GNOME/Hyprland wallpaper layer)
    if let Some(src) = detect_waywallen_source() {
        return Ok(src);
    }

    let de = format!(
        "{} {}",
        env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        env::var("DESKTOP_SESSION").unwrap_or_default()
    )
    .to_ascii_lowercase();

    // 2. Try detected desktop environment first
    if de.contains("kde") || de.contains("plasma") {
        if let Some(src) = detect_kde_plasma() {
            return Ok(src);
        }
    } else if de.contains("gnome")
        || de.contains("ubuntu")
        || de.contains("budgie")
        || de.contains("pantheon")
    {
        if let Some(src) = detect_gnome() {
            return Ok(src);
        }
    } else if de.contains("hyprland") {
        if let Some(src) = detect_hyprland() {
            return Ok(src);
        }
    } else if de.contains("xfce") {
        if let Some(src) = detect_xfce() {
            return Ok(src);
        }
    } else if de.contains("cinnamon") {
        if let Some(src) = detect_cinnamon() {
            return Ok(src);
        }
    } else if de.contains("mate") {
        if let Some(src) = detect_mate() {
            return Ok(src);
        }
    }

    // 3. Fallback across all supported backends (useful on custom WMs or minimal sessions)
    if let Some(src) = detect_kde_plasma()
        .or_else(detect_hyprland)
        .or_else(detect_gnome)
        .or_else(detect_xfce)
        .or_else(detect_cinnamon)
        .or_else(detect_mate)
        .or_else(detect_feh)
        .or_else(detect_nitrogen)
    {
        return Ok(src);
    }

    Err("Could not detect desktop wallpaper. Supported: Waywallen (Wallpaper Engine), KDE Plasma, GNOME, Hyprland (swww/hyprpaper), XFCE, Cinnamon, MATE, feh, nitrogen, or set OPENRGB_WALLPAPER.".into())
}

// ── Waywallen (Wallpaper Engine / dynamic Linux wallpaper daemon) ─────────────

fn has_binary(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }
    }
    false
}

fn detect_waywallen_active_id() -> Option<String> {
    if !has_binary("waywallen-switch") {
        return None;
    }
    let out = run_stdout("waywallen-switch", &["--json", "--timeout", "2", "status"])?;
    parse_waywallen_status_active_id(&out)
}

fn parse_waywallen_status_active_id(json_str: &str) -> Option<String> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    if val.get("stopped").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    if let Some(state) = val.get("state").and_then(Value::as_str) {
        if state != "healthy" {
            return None;
        }
    }
    let playback = val.get("playback")?;
    for key in ["displays", "canvases"] {
        if let Some(arr) = playback.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(id) = item.get("current_id").and_then(Value::as_str) {
                    let trimmed = id.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

fn detect_waywallen_source() -> Option<WallpaperSource> {
    let id = detect_waywallen_active_id()?;
    let detail = run_stdout(
        "waywallen-switch",
        &["--json", "--timeout", "2", "wallpaper", "get", &id],
    )?;
    parse_waywallen_wallpaper_detail(&detail)
}

fn parse_waywallen_wallpaper_detail(json_str: &str) -> Option<WallpaperSource> {
    let root: Value = serde_json::from_str(json_str).ok()?;
    let wp = root.get("wallpaper").unwrap_or(&root);
    let id = wp.get("id").and_then(Value::as_str)?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let name = wp
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let kind = wp
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("image")
        .to_string();
    let preview = wp
        .get("preview")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let resource = wp
        .get("resource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let scheme_color = wp
        .get("schema_json")
        .and_then(Value::as_str)
        .and_then(parse_waywallen_scheme_color);

    Some(WallpaperSource::Waywallen {
        id,
        name,
        kind,
        preview,
        resource,
        scheme_color,
    })
}

/// Extract Wallpaper Engine's `"waywallen.scheme_color"` (space-separated float RGB `0.0..=1.0`).
fn parse_waywallen_scheme_color(schema_json: &str) -> Option<(u8, u8, u8)> {
    let val: Value = serde_json::from_str(schema_json).ok()?;
    let raw = val
        .get("waywallen.scheme_color")
        .or_else(|| val.get("schemecolor"))
        .and_then(|obj| obj.get("value"))
        .and_then(Value::as_str)?;
    let parts: Vec<f32> = raw
        .split_whitespace()
        .filter_map(|p| p.parse::<f32>().ok())
        .collect();
    if parts.len() == 3 {
        let to_u8 = |f: f32| {
            let scaled = if f <= 1.0 { f * 255.0 } else { f };
            scaled.round().clamp(0.0, 255.0) as u8
        };
        return Some((to_u8(parts[0]), to_u8(parts[1]), to_u8(parts[2])));
    }
    None
}

/// Sample 4 evenly-spaced keyframes from a video wallpaper using fast keyframe seeks via `ffmpeg`.
fn sample_video_rgb_pixels(video_path: &Path) -> Vec<(u8, u8, u8)> {
    if !has_binary("ffmpeg") {
        return Vec::new();
    }

    let duration: f64 = if has_binary("ffprobe") {
        let mut cmd = Command::new("ffprobe");
        cmd.args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(video_path);
        run_command_stdout_with_timeout(cmd, Duration::from_secs(5))
            .and_then(|bytes| String::from_utf8_lossy(&bytes).trim().parse::<f64>().ok())
            .filter(|d| d.is_finite() && *d > 0.5)
            .unwrap_or(10.0)
    } else {
        10.0
    };

    let timestamps: Vec<f64> = if duration <= 2.0 {
        vec![0.0, duration * 0.5]
    } else {
        [0.12, 0.37, 0.62, 0.85]
            .into_iter()
            .map(|frac| (duration * frac).max(0.0))
            .collect()
    };

    let mut pixels = Vec::new();
    for ts in timestamps {
        let ts_arg = format!("{ts:.2}");
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-ss", &ts_arg, "-i"])
            .arg(video_path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale=48:27",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ]);
        let Some(stdout) = run_command_stdout_with_timeout(cmd, Duration::from_secs(8)) else {
            continue;
        };
        if stdout.len() < 3 {
            continue;
        }
        for chunk in stdout.chunks_exact(3) {
            pixels.push((chunk[0], chunk[1], chunk[2]));
        }
    }
    pixels
}

fn detect_kde_plasma() -> Option<WallpaperSource> {
    let config_dir = dirs::config_dir()?;
    let appletsrc = config_dir.join("plasma-org.kde.plasma.desktop-appletsrc");
    let content = fs::read_to_string(&appletsrc).ok()?;
    let prefer_dark = kde_prefers_dark(&config_dir);
    parse_kde_plasma_appletsrc(&content, prefer_dark, |raw, dark| {
        resolve_wallpaper_path(raw, dark)
    })
}

fn kde_prefers_dark(config_dir: &Path) -> bool {
    let kdeglobals = config_dir.join("kdeglobals");
    let Ok(content) = fs::read_to_string(kdeglobals) else {
        return true;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("ColorScheme=") {
            let lower = val.to_ascii_lowercase();
            if lower.contains("light") {
                return false;
            }
            if lower.contains("dark") || lower.contains("black") || lower.contains("night") {
                return true;
            }
        }
    }
    true
}

#[derive(Default)]
struct KdeContainment {
    plugin: String,
    wallpaper_plugin: String,
    last_screen: Option<i32>,
    image_by_plugin: BTreeMap<String, String>,
    slide_paths: Option<String>,
    solid_color: Option<String>,
}

fn parse_kde_plasma_appletsrc<F>(
    content: &str,
    prefer_dark: bool,
    mut resolve_path: F,
) -> Option<WallpaperSource>
where
    F: FnMut(&str, bool) -> Option<PathBuf>,
{
    let mut containments: BTreeMap<String, KdeContainment> = BTreeMap::new();
    let mut current_section = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current_section = line.to_string();
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();

        let tokens = parse_kconfig_section_tokens(&current_section);
        if tokens.first().map(String::as_str) != Some("Containments") || tokens.len() < 2 {
            continue;
        }
        let cid = tokens[1].clone();
        let entry = containments.entry(cid).or_default();

        if tokens.len() == 2 {
            match key {
                "plugin" => entry.plugin = val.to_string(),
                "wallpaperplugin" => entry.wallpaper_plugin = val.to_string(),
                "lastScreen" => entry.last_screen = val.parse::<i32>().ok(),
                _ => {}
            }
        } else if tokens.len() >= 5
            && tokens[2] == "Wallpaper"
            && tokens[4] == "General"
        {
            let wp_plugin = &tokens[3];
            match key {
                "Image" if !val.is_empty() => {
                    entry
                        .image_by_plugin
                        .insert(wp_plugin.clone(), val.to_string());
                }
                "SlidePaths" if !val.is_empty() => {
                    entry.slide_paths = Some(val.to_string());
                }
                "Color" if wp_plugin == "org.kde.color" && !val.is_empty() => {
                    entry.solid_color = Some(val.to_string());
                }
                _ => {}
            }
        }
    }

    // Score desktop containments: prefer desktop/folder containment on primary active screen (lastScreen == 0).
    let mut candidates: Vec<(&String, &KdeContainment)> = containments
        .iter()
        .filter(|(_, c)| {
            let p = c.plugin.as_str();
            !p.contains("panel")
                && (p == "org.kde.plasma.folder"
                    || p == "org.kde.plasma.desktop"
                    || !c.wallpaper_plugin.is_empty()
                    || !c.image_by_plugin.is_empty()
                    || c.solid_color.is_some())
        })
        .collect();

    candidates.sort_by_key(|(id, c)| {
        let is_desktop = matches!(
            c.plugin.as_str(),
            "org.kde.plasma.folder" | "org.kde.plasma.desktop"
        );
        let screen_rank = match c.last_screen {
            Some(s) if s >= 0 => (0, s),
            None => (1, 0),
            Some(s) => (2, s.saturating_neg()),
        };
        let numeric_id = id.parse::<u32>().unwrap_or(u32::MAX);
        (!is_desktop, screen_rank, numeric_id)
    });

    for (_, c) in candidates {
        let wp = if c.wallpaper_plugin.is_empty() {
            "org.kde.image"
        } else {
            c.wallpaper_plugin.as_str()
        };

        if wp == "org.kde.color" {
            if let Some(ref color_str) = c.solid_color {
                if let Some((r, g, b)) = parse_rgb_or_hex(color_str) {
                    return Some(WallpaperSource::SolidColor(r, g, b));
                }
            }
        }

        // Preferred wallpaper plugin's configured Image=
        if let Some(raw_img) = c.image_by_plugin.get(wp) {
            if let Some(path) = resolve_path(raw_img, prefer_dark) {
                return Some(WallpaperSource::ImageFile(path));
            }
        }

        // Slideshow fallback: first entry in SlidePaths=
        if wp == "org.kde.slideshow" {
            if let Some(ref paths) = c.slide_paths {
                for raw in paths.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(path) = resolve_path(raw, prefer_dark) {
                        return Some(WallpaperSource::ImageFile(path));
                    }
                }
            }
        }

        // Fallback to org.kde.image entry on this containment
        if let Some(raw_img) = c.image_by_plugin.get("org.kde.image") {
            if let Some(path) = resolve_path(raw_img, prefer_dark) {
                return Some(WallpaperSource::ImageFile(path));
            }
        }
    }

    None
}

fn parse_kconfig_section_tokens(section: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut inside = false;
    for ch in section.chars() {
        match ch {
            '[' => {
                inside = true;
                cur.clear();
            }
            ']' if inside => {
                inside = false;
                tokens.push(cur.clone());
            }
            _ if inside => cur.push(ch),
            _ => {}
        }
    }
    tokens
}

fn detect_gnome() -> Option<WallpaperSource> {
    let options = run_stdout("gsettings", &["get", "org.gnome.desktop.background", "picture-options"]);
    if options
        .as_deref()
        .map(|s| strip_quotes(s) == "none")
        .unwrap_or(false)
    {
        if let Some(color) = run_stdout("gsettings", &["get", "org.gnome.desktop.background", "primary-color"]) {
            if let Some((r, g, b)) = parse_rgb_or_hex(strip_quotes(&color)) {
                return Some(WallpaperSource::SolidColor(r, g, b));
            }
        }
    }

    let prefer_dark = run_stdout("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"])
        .map(|s| s.to_ascii_lowercase().contains("dark"))
        .unwrap_or(false);

    let keys = if prefer_dark {
        ["picture-uri-dark", "picture-uri"]
    } else {
        ["picture-uri", "picture-uri-dark"]
    };

    for key in keys {
        if let Some(uri) = run_stdout("gsettings", &["get", "org.gnome.desktop.background", key]) {
            let cleaned = strip_quotes(&uri);
            if !cleaned.is_empty() {
                if let Some(path) = resolve_wallpaper_path(cleaned, prefer_dark) {
                    return Some(WallpaperSource::ImageFile(path));
                }
            }
        }
    }
    None
}

fn detect_hyprland() -> Option<WallpaperSource> {
    // 1. swww (popular animated/static Wayland wallpaper daemon)
    if let Some(out) = run_stdout("swww", &["query"]) {
        for line in out.lines() {
            if let Some((_, right)) = line.split_once("image:") {
                let candidate = right.trim();
                if let Some(path) = resolve_wallpaper_path(candidate, true) {
                    return Some(WallpaperSource::ImageFile(path));
                }
            }
        }
    }

    // 2. hyprpaper via hyprctl
    if let Some(out) = run_stdout("hyprctl", &["hyprpaper", "listactive"]) {
        for line in out.lines() {
            if let Some((_, right)) = line.split_once('=') {
                let candidate = right.trim();
                if let Some(path) = resolve_wallpaper_path(candidate, true) {
                    return Some(WallpaperSource::ImageFile(path));
                }
            }
        }
    }

    // 3. hyprpaper.conf static fallback
    if let Some(cfg) = dirs::config_dir().map(|d| d.join("hypr/hyprpaper.conf")) {
        if let Ok(content) = fs::read_to_string(cfg) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') {
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix("wallpaper") {
                    if let Some((_, val)) = rest.split_once('=') {
                        let path_part = val
                            .split_once(',')
                            .map(|(_, p)| p)
                            .unwrap_or(val)
                            .trim();
                        if let Some(path) = resolve_wallpaper_path(path_part, true) {
                            return Some(WallpaperSource::ImageFile(path));
                        }
                    }
                }
            }
        }
    }

    None
}

fn detect_xfce() -> Option<WallpaperSource> {
    let props = run_stdout("xfconf-query", &["-c", "xfce4-desktop", "-l"])?;
    for prop in props.lines() {
        let p = prop.trim();
        if p.ends_with("/last-image") || p.ends_with("/image-path") {
            if let Some(val) = run_stdout("xfconf-query", &["-c", "xfce4-desktop", "-p", p]) {
                if let Some(path) = resolve_wallpaper_path(val.trim(), true) {
                    return Some(WallpaperSource::ImageFile(path));
                }
            }
        }
    }
    None
}

fn detect_cinnamon() -> Option<WallpaperSource> {
    let uri = run_stdout(
        "gsettings",
        &["get", "org.cinnamon.desktop.background", "picture-uri"],
    )?;
    let path = resolve_wallpaper_path(strip_quotes(&uri), true)?;
    Some(WallpaperSource::ImageFile(path))
}

fn detect_mate() -> Option<WallpaperSource> {
    let raw = run_stdout(
        "gsettings",
        &["get", "org.mate.background", "picture-filename"],
    )?;
    let path = resolve_wallpaper_path(strip_quotes(&raw), true)?;
    Some(WallpaperSource::ImageFile(path))
}

fn detect_feh() -> Option<WallpaperSource> {
    let fehbg = dirs::home_dir()?.join(".fehbg");
    let content = fs::read_to_string(fehbg).ok()?;
    for token in parse_fehbg_paths(&content) {
        if let Some(path) = resolve_wallpaper_path(&token, true) {
            return Some(WallpaperSource::ImageFile(path));
        }
    }
    None
}

fn parse_fehbg_paths(content: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut chars = content.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' || ch == '"' {
            let quote = ch;
            let mut buf = String::new();
            for c in chars.by_ref() {
                if c == quote {
                    break;
                }
                buf.push(c);
            }
            if !buf.is_empty() && !buf.starts_with('-') {
                results.push(buf);
            }
        }
    }
    results
}

fn detect_nitrogen() -> Option<WallpaperSource> {
    let cfg = dirs::config_dir()?.join("nitrogen/bg-saved.cfg");
    let content = fs::read_to_string(cfg).ok()?;
    for line in content.lines() {
        if let Some(val) = line.trim().strip_prefix("file=") {
            if let Some(path) = resolve_wallpaper_path(val.trim(), true) {
                return Some(WallpaperSource::ImageFile(path));
            }
        }
    }
    None
}

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

fn run_command_stdout_with_timeout(mut cmd: Command, timeout: Duration) -> Option<Vec<u8>> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdout_pipe = child.stdout.take()?;

    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let bytes = reader.join().unwrap_or_default();
    if status.is_some_and(|s| s.success()) {
        Some(bytes)
    } else {
        None
    }
}

fn run_stdout(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let bytes = run_command_stdout_with_timeout(cmd, COMMAND_TIMEOUT)?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn strip_quotes(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('\'') && s.ends_with('\'')) || (s.starts_with('"') && s.ends_with('"')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Parse `"R,G,B"` (KDE `org.kde.color`) or `"#RRGGBB"` / `"RRGGBB"`.
fn parse_rgb_or_hex(input: &str) -> Option<(u8, u8, u8)> {
    let trimmed = input.trim();
    if let Some(rgb) = parse_hex_rgb(trimmed) {
        return Some(rgb);
    }
    // Handle `rgb(r, g, b)` or `r,g,b`
    let inner = trimmed
        .strip_prefix("rgb(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(trimmed);
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() == 3 {
        let r: u8 = parts[0].parse().ok()?;
        let g: u8 = parts[1].parse().ok()?;
        let b: u8 = parts[2].parse().ok()?;
        return Some((r, g, b));
    }
    None
}

/// Resolve a `file://` URI, `~/` path, plain file path, or KDE wallpaper package directory into a concrete image path.
pub(crate) fn resolve_wallpaper_path(raw: &str, prefer_dark: bool) -> Option<PathBuf> {
    let cleaned = raw.trim().trim_matches('"').trim_matches('\'');
    if cleaned.is_empty() {
        return None;
    }

    let decoded = if let Some(rest) = cleaned.strip_prefix("file://") {
        // Strip optional `localhost` authority if present (`file://localhost/path`)
        let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
        percent_decode(path_part)
    } else {
        cleaned.to_string()
    };

    let path = if let Some(rest) = decoded.strip_prefix("~/") {
        dirs::home_dir()?.join(rest)
    } else {
        PathBuf::from(&decoded)
    };

    if path.is_file() {
        return Some(path);
    }

    if path.is_dir() {
        return find_best_image_in_dir(&path, prefer_dark);
    }

    None
}

fn find_best_image_in_dir(dir: &Path, prefer_dark: bool) -> Option<PathBuf> {
    let search_dirs: Vec<PathBuf> = if prefer_dark {
        vec![
            dir.join("contents/images_dark"),
            dir.join("contents/images"),
            dir.to_path_buf(),
        ]
    } else {
        vec![
            dir.join("contents/images"),
            dir.join("contents/images_dark"),
            dir.to_path_buf(),
        ]
    };

    for candidate_dir in search_dirs {
        if !candidate_dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&candidate_dir) else {
            continue;
        };
        let mut best: Option<(u64, u64, PathBuf)> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() || !is_supported_image_ext(&p) {
                continue;
            }
            let area = parse_resolution_area(&p).unwrap_or(0);
            let file_len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let score = (area, file_len);
            if best
                .as_ref()
                .map(|(ba, bl, _)| score > (*ba, *bl))
                .unwrap_or(true)
            {
                best = Some((area, file_len, p));
            }
        }
        if let Some((_, _, p)) = best {
            return Some(p);
        }
    }
    None
}

fn is_supported_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
    )
}

fn parse_resolution_area(path: &Path) -> Option<u64> {
    let stem = path.file_stem()?.to_str()?;
    let (w, h) = stem.split_once('x')?;
    let w: u64 = w.parse().ok()?;
    let h: u64 = h.parse().ok()?;
    Some(w.saturating_mul(h))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ── Deterministic Color Extraction & Palette Generation ───────────────────────

#[derive(Clone, Copy, Debug)]
struct WeightedColor {
    r: f32,
    g: f32,
    b: f32,
    weight: f32,
}

fn extract_colors_from_path(path: &Path) -> Result<(String, String, Vec<String>), String> {
    let pixels = collect_pixels_from_image_path(path)?;
    Ok(extract_colors_from_rgb_pixels(&pixels))
}

fn collect_pixels_from_image_path(path: &Path) -> Result<Vec<(u8, u8, u8)>, String> {
    // Support multi-frame animated GIFs (common for Wallpaper Engine preview.gif)
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
    {
        if let Ok(file) = fs::File::open(path) {
            if let Ok(decoder) = GifDecoder::new(BufReader::new(file)) {
                if let Ok(frames) = decoder.into_frames().collect_frames() {
                    if !frames.is_empty() {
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
                }
            }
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

fn collect_pixels_from_dynamic_image(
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

fn kmeans_cluster(samples: &[WeightedColor], k: usize, iterations: usize) -> Vec<WeightedColor> {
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
        for slot in &mut sums {
            *slot = (0.0, 0.0, 0.0, 0.0);
        }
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

fn vibrancy_score(c: &WeightedColor) -> f32 {
    let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    let area_factor = c.weight.powf(0.40);
    let sat_factor = 0.08 + s.powf(1.55);
    let val_factor = (0.20 + 0.80 * v) * (1.0 - 0.30 * (v - 0.72).abs());
    area_factor * sat_factor * val_factor
}

fn palette_rank_score(c: &WeightedColor) -> f32 {
    let (_, s, v) = rgb_to_hsv(c.r, c.g, c.b);
    c.weight.powf(0.50) * (0.30 + 0.70 * s) * (0.25 + 0.75 * v)
}

/// Normalize an extracted RGB color so physical RGB LEDs glow vividly instead of appearing off
/// on dark wallpapers while still preserving hue and pure-black edge cases.
fn normalize_for_led(r: f32, g: f32, b: f32, boost_vibrancy: bool) -> (u8, u8, u8) {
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

fn dist_sq(r1: f32, g1: f32, b1: f32, r2: f32, g2: f32, b2: f32) -> f32 {
    let dr = r1 - r2;
    let dg = g1 - g2;
    let db = b1 - b2;
    dr * dr + dg * dg + db * db
}

fn color_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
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

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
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

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn parses_kde_plasma_appletsrc_primary_screen_and_percent_encoding() {
        let sample = r#"
[Containments][1]
plugin=org.kde.panel
lastScreen=0

[Containments][2]
lastScreen=-1
plugin=org.kde.plasma.folder
wallpaperplugin=org.kde.image

[Containments][2][Wallpaper][org.kde.image][General]
Image=file:///home/user/Old%20Monitor.jpg

[Containments][14]
lastScreen=0
plugin=org.kde.plasma.folder
wallpaperplugin=org.kde.image

[Containments][14][Wallpaper][org.kde.image][General]
Image=file:///home/user/My%20Wallpapers/G%C3%BCnbat%C4%B1m%C4%B1.png
"#;
        let detected = parse_kde_plasma_appletsrc(sample, true, |raw, _| {
            let stripped = raw.strip_prefix("file://").unwrap_or(raw);
            Some(PathBuf::from(percent_decode(stripped)))
        });
        assert_eq!(
            detected,
            Some(WallpaperSource::ImageFile(PathBuf::from(
                "/home/user/My Wallpapers/Günbatımı.png"
            )))
        );
    }

    #[test]
    fn parses_kde_plasma_solid_color_wallpaper() {
        let sample = r#"
[Containments][3]
lastScreen=0
plugin=org.kde.plasma.desktop
wallpaperplugin=org.kde.color

[Containments][3][Wallpaper][org.kde.color][General]
Color=6,182,212
"#;
        let detected = parse_kde_plasma_appletsrc(sample, true, |_, _| None);
        assert_eq!(detected, Some(WallpaperSource::SolidColor(6, 182, 212)));
    }

    #[test]
    fn parses_fehbg_quoted_paths() {
        let fehbg = "#!/bin/sh\nfeh --no-fehbg --bg-fill '/home/user/Pictures/night sky.png'\n";
        assert_eq!(
            parse_fehbg_paths(fehbg),
            vec!["/home/user/Pictures/night sky.png".to_string()]
        );
    }

    #[test]
    fn extracts_dominant_vibrant_and_distinct_palette_colors() {
        // 60x60 image: 65% deep slate blue background, 20% vivid orange sun, 15% bright cyan glow
        let mut img = RgbaImage::new(60, 60);
        for y in 0..60 {
            for x in 0..60 {
                let px = if y < 39 {
                    Rgba([28, 42, 74, 255]) // dark navy background (dominant)
                } else if y < 51 {
                    Rgba([245, 115, 22, 255]) // vivid orange accent
                } else {
                    Rgba([6, 200, 220, 255]) // vivid cyan accent
                };
                img.put_pixel(x, y, px);
            }
        }

        let (vibrant, dominant, palette) = extract_colors_from_image(&DynamicImage::ImageRgba8(img));
        let (vr, vg, vb) = parse_hex_rgb(&vibrant).expect("valid vibrant hex");
        let (dr, dg, db) = parse_hex_rgb(&dominant).expect("valid dominant hex");

        // Dominant should be bluish (B > R and B > G)
        assert!(db > dr && db > dg, "expected dominant blue, got #{dominant}");
        // Vibrant should be vivid orange or cyan (high saturation, noticeably different from dark navy)
        let (_, vs, vv) = rgb_to_hsv(vr as f32, vg as f32, vb as f32);
        assert!(vs > 0.70 && vv > 0.70, "expected saturated vibrant color, got #{vibrant}");
        // Palette should contain all 3 distinct hues
        assert!(
            palette.len() >= 3,
            "expected at least 3 distinct palette colors, got {palette:?}"
        );
    }

    #[test]
    fn extracts_monochrome_and_solid_images_without_panicking() {
        let solid = RgbaImage::from_pixel(16, 16, Rgba([180, 180, 180, 255]));
        let (vibrant, dominant, palette) =
            extract_colors_from_image(&DynamicImage::ImageRgba8(solid));
        assert_eq!(vibrant, "B4B4B4");
        assert_eq!(dominant, "B4B4B4");
        assert_eq!(palette, vec!["B4B4B4".to_string()]);

        let black = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 255]));
        let (v2, d2, p2) = extract_colors_from_image(&DynamicImage::ImageRgba8(black));
        assert_eq!(v2, "000000");
        assert_eq!(d2, "000000");
        assert_eq!(p2, vec!["000000".to_string()]);
    }

    #[test]
    fn resolves_kde_wallpaper_package_directory() {
        let tmp = std::env::temp_dir().join(format!(
            "openrgb_ruler_wp_test_{}",
            std::process::id()
        ));
        let images_dir = tmp.join("contents/images");
        let dark_dir = tmp.join("contents/images_dark");
        fs::create_dir_all(&images_dir).unwrap();
        fs::create_dir_all(&dark_dir).unwrap();
        fs::write(images_dir.join("1920x1080.png"), b"small").unwrap();
        fs::write(images_dir.join("3840x2160.png"), b"large").unwrap();
        fs::write(dark_dir.join("2560x1440.png"), b"dark").unwrap();

        let dark_pick = resolve_wallpaper_path(tmp.to_str().unwrap(), true);
        assert_eq!(dark_pick, Some(dark_dir.join("2560x1440.png")));

        let light_pick = resolve_wallpaper_path(tmp.to_str().unwrap(), false);
        assert_eq!(light_pick, Some(images_dir.join("3840x2160.png")));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_waywallen_status_and_wallpaper_detail_json() {
        let status_json = r#"{
            "state": "healthy",
            "stopped": false,
            "playback": {
                "displays": [
                    {"display_id": "3", "current_id": "9392", "playlist_id": "1"}
                ]
            }
        }"#;
        assert_eq!(
            parse_waywallen_status_active_id(status_json),
            Some("9392".to_string())
        );

        let stopped_json = r#"{"state":"healthy","stopped":true,"playback":{"displays":[{"current_id":"9392"}]}}"#;
        assert_eq!(parse_waywallen_status_active_id(stopped_json), None);

        let detail_json = r#"{
            "wallpaper": {
                "id": "9392",
                "name": "Galaxy Home 4K #3",
                "type": "video",
                "preview": "/tmp/preview.jpg",
                "resource": "/tmp/galaxy.mp4",
                "schema_json": "{\"waywallen.scheme_color\":{\"type\":\"color\",\"value\":\"0.11765 0.21176 0.34118\"}}"
            }
        }"#;
        let parsed = parse_waywallen_wallpaper_detail(detail_json).expect("parse detail");
        assert_eq!(
            parsed,
            WallpaperSource::Waywallen {
                id: "9392".into(),
                name: "Galaxy Home 4K #3".into(),
                kind: "video".into(),
                preview: Some(PathBuf::from("/tmp/preview.jpg")),
                resource: Some(PathBuf::from("/tmp/galaxy.mp4")),
                scheme_color: Some((30, 54, 87)),
            }
        );
    }

    #[test]
    fn strip_quotes_handles_single_quote_and_empty() {
        assert_eq!(strip_quotes(""), "");
        assert_eq!(strip_quotes("'"), "'");
        assert_eq!(strip_quotes("\""), "\"");
        assert_eq!(strip_quotes("''"), "");
        assert_eq!(strip_quotes("\"hello\""), "hello");
        assert_eq!(strip_quotes(" 'world' "), "world");
    }

    #[test]
    #[ignore]
    fn live_wallpaper_palette_detection() {
        let t0 = std::time::Instant::now();
        let palette = current_wallpaper_palette_fresh().expect("detect live wallpaper");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "Detected in {ms:.1}ms: {} (fp={}) -> vibrant=#{}, dominant=#{}, palette={:?}",
            palette.source_label,
            palette.fingerprint,
            palette.vibrant,
            palette.dominant,
            palette.colors
        );
        assert!(!palette.colors.is_empty());
    }
}
