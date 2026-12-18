use super::*;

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
    } else if de.contains("mate")
        && let Some(src) = detect_mate() {
            return Ok(src);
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

pub(super) fn detect_waywallen_active_id() -> Option<String> {
    if !has_binary("waywallen-switch") {
        return None;
    }
    let out = run_stdout("waywallen-switch", &["--json", "--timeout", "2", "status"])?;
    parse_waywallen_status_active_id(&out)
}

pub(super) fn parse_waywallen_status_active_id(json_str: &str) -> Option<String> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    if val.get("stopped").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    if let Some(state) = val.get("state").and_then(Value::as_str)
        && state != "healthy" {
            return None;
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

pub(super) fn detect_waywallen_source() -> Option<WallpaperSource> {
    let id = detect_waywallen_active_id()?;
    let detail = run_stdout(
        "waywallen-switch",
        &["--json", "--timeout", "2", "wallpaper", "get", &id],
    )?;
    parse_waywallen_wallpaper_detail(&detail)
}

pub(super) fn parse_waywallen_wallpaper_detail(json_str: &str) -> Option<WallpaperSource> {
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
pub(super) fn parse_waywallen_scheme_color(schema_json: &str) -> Option<(u8, u8, u8)> {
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
pub(super) fn sample_video_rgb_pixels(video_path: &Path) -> Vec<(u8, u8, u8)> {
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
        for chunk in stdout.as_chunks::<3>().0 {
            pixels.push((chunk[0], chunk[1], chunk[2]));
        }
    }
    pixels
}

pub(super) fn detect_kde_plasma() -> Option<WallpaperSource> {
    let config_dir = dirs::config_dir()?;
    let appletsrc = config_dir.join("plasma-org.kde.plasma.desktop-appletsrc");
    let content = fs::read_to_string(&appletsrc).ok()?;
    let prefer_dark = kde_prefers_dark(&config_dir);
    parse_kde_plasma_appletsrc(&content, prefer_dark, |raw, dark| {
        resolve_wallpaper_path(raw, dark)
    })
}

pub(super) fn kde_prefers_dark(config_dir: &Path) -> bool {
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
pub(super) struct KdeContainment {
    plugin: String,
    wallpaper_plugin: String,
    last_screen: Option<i32>,
    image_by_plugin: BTreeMap<String, String>,
    slide_paths: Option<String>,
    solid_color: Option<String>,
}

pub(super) fn parse_kde_plasma_appletsrc<F>(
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

        if wp == "org.kde.color"
            && let Some(ref color_str) = c.solid_color
                && let Some((r, g, b)) = parse_rgb_or_hex(color_str) {
                    return Some(WallpaperSource::SolidColor(r, g, b));
                }

        // Preferred wallpaper plugin's configured Image=
        if let Some(raw_img) = c.image_by_plugin.get(wp)
            && let Some(path) = resolve_path(raw_img, prefer_dark) {
                return Some(WallpaperSource::ImageFile(path));
            }

        // Slideshow fallback: first entry in SlidePaths=
        if wp == "org.kde.slideshow"
            && let Some(ref paths) = c.slide_paths {
                for raw in paths.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(path) = resolve_path(raw, prefer_dark) {
                        return Some(WallpaperSource::ImageFile(path));
                    }
                }
            }

        // Fallback to org.kde.image entry on this containment
        if let Some(raw_img) = c.image_by_plugin.get("org.kde.image")
            && let Some(path) = resolve_path(raw_img, prefer_dark) {
                return Some(WallpaperSource::ImageFile(path));
            }
    }

    None
}

pub(super) fn parse_kconfig_section_tokens(section: &str) -> Vec<String> {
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

pub(super) fn detect_gnome() -> Option<WallpaperSource> {
    let options = run_stdout("gsettings", &["get", "org.gnome.desktop.background", "picture-options"]);
    if options
        .as_deref()
        .map(|s| strip_quotes(s) == "none")
        .unwrap_or(false)
        && let Some(color) = run_stdout("gsettings", &["get", "org.gnome.desktop.background", "primary-color"])
            && let Some((r, g, b)) = parse_rgb_or_hex(strip_quotes(&color)) {
                return Some(WallpaperSource::SolidColor(r, g, b));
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
            if !cleaned.is_empty()
                && let Some(path) = resolve_wallpaper_path(cleaned, prefer_dark) {
                    return Some(WallpaperSource::ImageFile(path));
                }
        }
    }
    None
}

pub(super) fn detect_hyprland() -> Option<WallpaperSource> {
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
    if let Some(cfg) = dirs::config_dir().map(|d| d.join("hypr/hyprpaper.conf"))
        && let Ok(content) = fs::read_to_string(cfg) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') {
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix("wallpaper")
                    && let Some((_, val)) = rest.split_once('=') {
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

    None
}

pub(super) fn detect_xfce() -> Option<WallpaperSource> {
    let props = run_stdout("xfconf-query", &["-c", "xfce4-desktop", "-l"])?;
    for prop in props.lines() {
        let p = prop.trim();
        if (p.ends_with("/last-image") || p.ends_with("/image-path"))
            && let Some(val) = run_stdout("xfconf-query", &["-c", "xfce4-desktop", "-p", p])
                && let Some(path) = resolve_wallpaper_path(val.trim(), true) {
                    return Some(WallpaperSource::ImageFile(path));
                }
    }
    None
}

pub(super) fn detect_cinnamon() -> Option<WallpaperSource> {
    let uri = run_stdout(
        "gsettings",
        &["get", "org.cinnamon.desktop.background", "picture-uri"],
    )?;
    let path = resolve_wallpaper_path(strip_quotes(&uri), true)?;
    Some(WallpaperSource::ImageFile(path))
}

pub(super) fn detect_mate() -> Option<WallpaperSource> {
    let raw = run_stdout(
        "gsettings",
        &["get", "org.mate.background", "picture-filename"],
    )?;
    let path = resolve_wallpaper_path(strip_quotes(&raw), true)?;
    Some(WallpaperSource::ImageFile(path))
}

pub(super) fn detect_feh() -> Option<WallpaperSource> {
    let fehbg = dirs::home_dir()?.join(".fehbg");
    let content = fs::read_to_string(fehbg).ok()?;
    for token in parse_fehbg_paths(&content) {
        if let Some(path) = resolve_wallpaper_path(&token, true) {
            return Some(WallpaperSource::ImageFile(path));
        }
    }
    None
}

pub(super) fn parse_fehbg_paths(content: &str) -> Vec<String> {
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

pub(super) fn detect_nitrogen() -> Option<WallpaperSource> {
    let cfg = dirs::config_dir()?.join("nitrogen/bg-saved.cfg");
    let content = fs::read_to_string(cfg).ok()?;
    for line in content.lines() {
        if let Some(val) = line.trim().strip_prefix("file=")
            && let Some(path) = resolve_wallpaper_path(val.trim(), true) {
                return Some(WallpaperSource::ImageFile(path));
            }
    }
    None
}

pub(super) const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn run_command_stdout_with_timeout(mut cmd: Command, timeout: Duration) -> Option<Vec<u8>> {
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

pub(super) fn run_stdout(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let bytes = run_command_stdout_with_timeout(cmd, COMMAND_TIMEOUT)?;
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

pub(super) fn strip_quotes(s: &str) -> &str {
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
pub(super) fn parse_rgb_or_hex(input: &str) -> Option<(u8, u8, u8)> {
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

pub(super) fn find_best_image_in_dir(dir: &Path, prefer_dark: bool) -> Option<PathBuf> {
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

pub(super) fn is_supported_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
    )
}

pub(super) fn parse_resolution_area(path: &Path) -> Option<u64> {
    let stem = path.file_stem()?.to_str()?;
    let (w, h) = stem.split_once('x')?;
    let w: u64 = w.parse().ok()?;
    let h: u64 = h.parse().ok()?;
    Some(w.saturating_mul(h))
}

pub(super) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

