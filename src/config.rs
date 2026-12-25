use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::{Rule, WallpaperColorMode, default_flow_fps, default_flow_speed_ms};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static ZONE_SIZES_LOCK: Mutex<()> = Mutex::new(());

fn default_true() -> bool {
    true
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    6742
}

fn default_brightness() -> u8 {
    100
}

fn default_process_poll_ms() -> u64 {
    1000
}

fn default_wallpaper_poll_ms() -> u64 {
    1500
}

/// User preference for light/dark appearance.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    System,
    #[default]
    Dark,
    Light,
}

impl ThemePreference {
    pub fn resolve_dark(self, system_dark: Option<bool>, fallback_dark: bool) -> bool {
        match self {
            ThemePreference::System => system_dark.unwrap_or(fallback_dark),
            ThemePreference::Dark => true,
            ThemePreference::Light => false,
        }
    }
}

/// Persistent user preferences saved at `~/.config/openrgb-ruler/settings.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub dark_mode: bool,
    /// Optional explicit theme mode (`"system"`, `"dark"`, `"light"`).
    /// When absent (legacy v1–v3.3 configs), falls back to `dark_mode`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_mode: Option<ThemePreference>,
    /// Use the desktop portal's `org.freedesktop.appearance` → `accent-color` when available.
    #[serde(default)]
    pub use_system_accent: bool,
    #[serde(default = "default_host")]
    pub openrgb_host: String,
    #[serde(default = "default_port")]
    pub openrgb_port: u16,
    #[serde(default)]
    pub wallpaper_mode: WallpaperColorMode,
    #[serde(default = "default_brightness")]
    pub wallpaper_brightness: u8,
    #[serde(default = "default_flow_speed_ms")]
    pub flow_speed_ms: u32,
    #[serde(default = "default_flow_fps")]
    pub flow_fps: u8,
    #[serde(default = "default_process_poll_ms")]
    pub process_poll_ms: u64,
    #[serde(default = "default_wallpaper_poll_ms")]
    pub wallpaper_poll_ms: u64,
    #[serde(default)]
    pub desktop_notifications: bool,
    /// Optional latitude in degrees for solar sunrise/sunset triggers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    /// Optional longitude in degrees for solar sunrise/sunset triggers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    /// Optional localhost HTTP webhook port (disabled when `None` or `0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_port: Option<u16>,
    /// Optional shared secret required as `Authorization: Bearer <token>` or `X-Webhook-Token` on webhook requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_token: Option<String>,
}

impl AppSettings {
    pub fn effective_theme_mode(&self) -> ThemePreference {
        self.theme_mode.unwrap_or(if self.dark_mode {
            ThemePreference::Dark
        } else {
            ThemePreference::Light
        })
    }

    pub fn sanitized(mut self) -> Self {
        let host = self.openrgb_host.trim();
        if host.is_empty() {
            self.openrgb_host = default_host();
        } else if host.len() != self.openrgb_host.len() {
            self.openrgb_host = host.to_string();
        }
        if self.openrgb_port == 0 {
            self.openrgb_port = default_port();
        }
        if self.webhook_port == Some(0) {
            self.webhook_port = None;
        }
        self.webhook_token = self
            .webhook_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToOwned::to_owned);
        self.wallpaper_brightness = self.wallpaper_brightness.clamp(1, 100);
        self.flow_fps = self.flow_fps.clamp(1, 60);
        self.flow_speed_ms = self.flow_speed_ms.clamp(100, 60_000);
        self.process_poll_ms = self.process_poll_ms.clamp(250, 10_000);
        self.wallpaper_poll_ms = self.wallpaper_poll_ms.clamp(500, 30_000);
        if self
            .latitude
            .is_some_and(|v| !v.is_finite() || !(-90.0..=90.0).contains(&v))
        {
            self.latitude = None;
        }
        if self
            .longitude
            .is_some_and(|v| !v.is_finite() || !(-180.0..=180.0).contains(&v))
        {
            self.longitude = None;
        }
        self
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dark_mode: true,
            theme_mode: Some(ThemePreference::Dark),
            use_system_accent: false,
            openrgb_host: default_host(),
            openrgb_port: default_port(),
            wallpaper_mode: WallpaperColorMode::Vibrant,
            wallpaper_brightness: default_brightness(),
            flow_speed_ms: default_flow_speed_ms(),
            flow_fps: default_flow_fps(),
            process_poll_ms: default_process_poll_ms(),
            wallpaper_poll_ms: default_wallpaper_poll_ms(),
            desktop_notifications: false,
            latitude: None,
            longitude: None,
            webhook_port: None,
            webhook_token: None,
        }
    }
}

/// Resolve the user's XDG config root without relying on unexpanded `~`.
pub fn user_config_root() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn config_dir() -> PathBuf {
    user_config_root().join("openrgb-ruler")
}

fn rules_path() -> PathBuf {
    config_dir().join("rules.json")
}

fn zone_sizes_path() -> PathBuf {
    config_dir().join("zone_sizes.json")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn load_settings_from(path: &Path) -> AppSettings {
    if !path.exists() {
        return AppSettings::default();
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
        .map(AppSettings::sanitized)
        .unwrap_or_default()
}

pub fn load_settings() -> AppSettings {
    load_settings_from(&settings_path())
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let content = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Failed to serialize settings: {e}"))?;
    write_file_atomic(&settings_path(), content.as_bytes())
}

pub fn zone_size_key(device_name: &str, zone_name: &str) -> String {
    format!("{}::{}", device_name.trim(), zone_name.trim())
}

/// Atomically write `content` to `path` via a unique sibling temp file + rename.
pub fn write_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to write temp file: {e}"));
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to replace {}: {e}", path.display()));
    }

    Ok(())
}

pub fn load_rules_from(path: &Path) -> Result<Vec<Rule>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content =
        fs::read_to_string(path).map_err(|e| format!("Failed to read rules file: {e}"))?;
    serde_json::from_str(&content).map_err(|e| format!("Failed to parse rules file: {e}"))
}

#[allow(dead_code)]
pub fn load_rules() -> Result<Vec<Rule>, String> {
    load_rules_from(&rules_path())
}

fn backup_corrupt_file(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rules.json");
    let backup_path = path.with_file_name(format!("{file_name}.corrupt.{ts}"));
    match fs::rename(path, &backup_path) {
        Ok(()) => Some(backup_path),
        Err(_) => match fs::copy(path, &backup_path) {
            Ok(_) => Some(backup_path),
            Err(_) => None,
        },
    }
}

pub fn load_rules_or_backup_from(path: &Path) -> (Vec<Rule>, Option<String>) {
    match load_rules_from(path) {
        Ok(rules) => (rules, None),
        Err(err) => {
            let warning = match backup_corrupt_file(path) {
                Some(backup) => format!(
                    "{err}. The previous file was backed up to {}",
                    backup.display()
                ),
                None => format!("{err}. Starting with an empty rules list."),
            };
            log::warn!("{warning}");
            (Vec::new(), Some(warning))
        }
    }
}

/// Load rules, backing up `rules.json` if it is unreadable/corrupt so subsequent
/// edits never silently destroy the user's existing rules.
pub fn load_rules_or_backup() -> (Vec<Rule>, Option<String>) {
    load_rules_or_backup_from(&rules_path())
}

pub fn save_rules(rules: &[Rule]) -> Result<(), String> {
    let content = serde_json::to_string_pretty(rules)
        .map_err(|e| format!("Failed to serialize rules: {e}"))?;
    write_file_atomic(&rules_path(), content.as_bytes())
}

pub fn load_zone_sizes() -> BTreeMap<String, u32> {
    let path = zone_sizes_path();
    if !path.exists() {
        return BTreeMap::new();
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_zone_size(device_name: &str, zone_name: &str, leds_count: u32) -> Result<(), String> {
    let _guard = ZONE_SIZES_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = load_zone_sizes();
    let key = zone_size_key(device_name, zone_name);
    if leds_count == 0 {
        map.remove(&key);
    } else {
        map.insert(key, leds_count);
    }
    let content = serde_json::to_string_pretty(&map)
        .map_err(|e| format!("Failed to serialize zone sizes: {e}"))?;
    write_file_atomic(&zone_sizes_path(), content.as_bytes())
}

/// Create a timestamped backup copy of `rules.json` inside `~/.config/openrgb-ruler/backups/`.
pub fn backup_rules_timestamped() -> Result<PathBuf, String> {
    let src = rules_path();
    if !src.exists() {
        return Err("No rules.json file exists to back up yet.".to_string());
    }
    let backup_dir = config_dir().join("backups");
    fs::create_dir_all(&backup_dir).map_err(|e| format!("Failed to create backup dir: {e}"))?;
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let dest = backup_dir.join(format!("rules-{ts}.json"));
    let data = fs::read(&src).map_err(|e| format!("Failed to read rules.json: {e}"))?;
    write_file_atomic(&dest, &data)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openrgb_ruler_cfg_{tag}_{}_{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn atomic_write_replaces_file_and_leaves_no_temp() {
        let dir = temp_test_dir("atomic");
        let target = dir.join("rules.json");

        write_file_atomic(&target, b"first").expect("first write");
        assert_eq!(fs::read_to_string(&target).unwrap(), "first");

        write_file_atomic(&target, b"second").expect("second write");
        assert_eq!(fs::read_to_string(&target).unwrap(), "second");

        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(entries.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rules_from_missing_returns_empty() {
        let dir = temp_test_dir("missing");
        let target = dir.join("does_not_exist.json");
        let (rules, warning) = load_rules_or_backup_from(&target);
        assert!(rules.is_empty());
        assert!(warning.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rules_or_backup_preserves_corrupt_file() {
        let dir = temp_test_dir("corrupt");
        let target = dir.join("rules.json");
        fs::write(&target, "{ not valid json").expect("write corrupt");

        let (rules, warning) = load_rules_or_backup_from(&target);
        assert!(rules.is_empty());
        let msg = warning.expect("expected warning");
        assert!(msg.contains("backed up"));
        assert!(!target.exists());

        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("rules.json.corrupt."))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(backups[0].path()).unwrap(), "{ not valid json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_roundtrip_and_partial_defaults() {
        let dir = temp_test_dir("settings");
        let path = dir.join("settings.json");
        assert_eq!(load_settings_from(&path), AppSettings::default());

        fs::write(&path, r#"{"dark_mode": false, "openrgb_port": 7000}"#).unwrap();
        let partial = load_settings_from(&path);
        assert!(!partial.dark_mode);
        assert_eq!(partial.effective_theme_mode(), ThemePreference::Light);
        assert!(!partial.use_system_accent);
        assert_eq!(partial.openrgb_port, 7000);
        assert_eq!(partial.openrgb_host, "127.0.0.1");
        assert_eq!(partial.process_poll_ms, 1000);

        fs::write(
            &path,
            r#"{"dark_mode": true, "theme_mode": "system", "use_system_accent": true}"#,
        )
        .unwrap();
        let system = load_settings_from(&path);
        assert_eq!(system.effective_theme_mode(), ThemePreference::System);
        assert!(system.use_system_accent);
        assert!(!ThemePreference::System.resolve_dark(Some(false), true));
        assert!(ThemePreference::System.resolve_dark(None, true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_sanitize_out_of_range_values() {
        let dir = temp_test_dir("sanitize");
        let path = dir.join("settings.json");
        fs::write(
            &path,
            r#"{
                "openrgb_host": "   ",
                "openrgb_port": 0,
                "wallpaper_brightness": 250,
                "flow_fps": 0,
                "flow_speed_ms": 5,
                "process_poll_ms": 10,
                "wallpaper_poll_ms": 999999,
                "latitude": 120.0,
                "longitude": -200.0,
                "webhook_port": 0,
                "webhook_token": "   "
            }"#,
        )
        .unwrap();

        let loaded = load_settings_from(&path);
        assert_eq!(loaded.openrgb_host, "127.0.0.1");
        assert_eq!(loaded.openrgb_port, 6742);
        assert_eq!(loaded.wallpaper_brightness, 100);
        assert_eq!(loaded.flow_fps, 1);
        assert_eq!(loaded.flow_speed_ms, 100);
        assert_eq!(loaded.process_poll_ms, 250);
        assert_eq!(loaded.wallpaper_poll_ms, 30_000);
        assert_eq!(loaded.latitude, None);
        assert_eq!(loaded.longitude, None);
        assert_eq!(loaded.webhook_port, None);
        assert_eq!(loaded.webhook_token, None);

        fs::write(
            &path,
            r#"{"openrgb_host": " 192.168.1.10 ", "webhook_port": 8080, "webhook_token": " my-secret "}"#,
        )
        .unwrap();
        let trimmed = load_settings_from(&path);
        assert_eq!(trimmed.openrgb_host, "192.168.1.10");
        assert_eq!(trimmed.webhook_port, Some(8080));
        assert_eq!(trimmed.webhook_token.as_deref(), Some("my-secret"));
        let _ = fs::remove_dir_all(&dir);
    }
}
