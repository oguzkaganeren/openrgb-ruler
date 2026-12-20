use std::collections::BTreeMap;
use std::env;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::config;
use crate::model::{
    DeviceTarget, RgbAction, RgbDevice, RgbZone, WallpaperColorMode, ZoneColorAssignment,
    ZoneTarget, format_rgb_hex, map_percent_to_range, parse_hex_rgb, scale_rgb_brightness,
};
use crate::wallpaper::{self, WallpaperPalette};

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 6742;

mod backend;
mod cli;
mod targets;
mod effects;
mod modes;
mod protocol;
#[cfg(test)]
mod tests;

use backend::*;
use cli::*;
use targets::*;
use effects::*;
use modes::*;
use protocol::*;

const CLIENT_PROTOCOL_VERSION: u32 = 4;
const CLIENT_NAME: &str = "OpenRGB Ruler";

const HEADER_MAGIC: &[u8; 4] = b"ORGB";
const HEADER_LEN: usize = 16;

// OpenRGB SDK packet IDs
const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
const PKT_SET_CLIENT_NAME: u32 = 50;
const PKT_DEVICE_LIST_UPDATED: u32 = 100;
const PKT_REQUEST_PROFILE_LIST: u32 = 150;
const PKT_REQUEST_LOAD_PROFILE: u32 = 152;
const PKT_RESIZE_ZONE: u32 = 1000;
const PKT_UPDATE_LEDS: u32 = 1050;
const PKT_UPDATE_ZONE_LEDS: u32 = 1051;
const PKT_UPDATE_MODE: u32 = 1101;

// OpenRGB mode flags & color modes
const MODE_FLAG_HAS_SPEED: u32 = 1 << 0;
const MODE_FLAG_HAS_BRIGHTNESS: u32 = 1 << 4;
const MODE_FLAG_HAS_PER_LED_COLOR: u32 = 1 << 5;
const MODE_FLAG_HAS_MODE_SPECIFIC_COLOR: u32 = 1 << 6;

const MODE_COLORS_PER_LED: u32 = 1;
const MODE_COLORS_MODE_SPECIFIC: u32 = 2;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(150);
const IO_READ_TIMEOUT: Duration = Duration::from_secs(3);
const IO_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

static BACKEND: OnceLock<Mutex<OpenRgbBackend>> = OnceLock::new();
static CONFIGURED_ENDPOINT: OnceLock<RwLock<(String, u16)>> = OnceLock::new();
static FLOW_GENERATION: AtomicU64 = AtomicU64::new(0);
static FLOW_ACTIVE: AtomicBool = AtomicBool::new(false);
static SYSTEM_ACCENT_RGB: OnceLock<RwLock<Option<(u8, u8, u8)>>> = OnceLock::new();

/// Cache the latest desktop portal accent color (`0.0..=1.0` floats) for `MatchAccentColor`.
pub fn set_system_accent_rgb(accent: Option<(f64, f64, f64)>) {
    let cell = SYSTEM_ACCENT_RGB.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = cell.write() {
        *guard = accent.map(|(r, g, b)| {
            (
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        });
    }
}

pub fn get_system_accent_rgb() -> Option<(u8, u8, u8)> {
    SYSTEM_ACCENT_RGB
        .get()
        .and_then(|c| c.read().ok())
        .and_then(|g| *g)
}

/// Stop any active background wallpaper color-flow transition thread.
pub fn stop_color_flow() {
    FLOW_GENERATION.fetch_add(1, Ordering::SeqCst);
    FLOW_ACTIVE.store(false, Ordering::SeqCst);
}

/// Returns `true` while a continuous wallpaper Color Flow transition is running.
pub fn is_color_flow_active() -> bool {
    FLOW_ACTIVE.load(Ordering::Relaxed)
}

fn backend() -> &'static Mutex<OpenRgbBackend> {
    BACKEND.get_or_init(|| Mutex::new(OpenRgbBackend::new()))
}

/// Update the default OpenRGB SDK endpoint from saved settings.
/// Explicit `OPENRGB_HOST` / `OPENRGB_PORT` environment variables still take precedence.
/// Drops any cached TCP client so the next action connects to the updated server.
pub fn configure_endpoint(host: String, port: u16) {
    let trimmed = host.trim();
    let next_host = if trimmed.is_empty() {
        DEFAULT_HOST.to_string()
    } else {
        trimmed.to_string()
    };
    let next_port = if port == 0 { DEFAULT_PORT } else { port };
    let cell = CONFIGURED_ENDPOINT.get_or_init(|| RwLock::new((DEFAULT_HOST.to_string(), DEFAULT_PORT)));
    let changed = {
        let mut guard = cell.write().unwrap_or_else(|e| e.into_inner());
        let c = guard.0 != next_host || guard.1 != next_port;
        if c {
            *guard = (next_host, next_port);
        }
        c
    };
    if changed
        && let Ok(mut b) = backend().lock() {
            b.client = None;
            b.initial_discovery_done = false;
        }
}

pub(super) fn server_host_port() -> (String, u16) {
    let (cfg_host, cfg_port) = CONFIGURED_ENDPOINT
        .get()
        .map(|cell| cell.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_else(|| (DEFAULT_HOST.to_string(), DEFAULT_PORT));
    let host = env::var("OPENRGB_HOST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(cfg_host);
    let port = env::var("OPENRGB_PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(cfg_port);
    (host, port)
}

pub(super) fn is_local_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Fast check for `openrgb` binary in `PATH` without spawning a subprocess.
pub(super) fn has_openrgb_binary() -> bool {
    crate::util::has_binary("openrgb")
}

pub fn is_available() -> bool {
    if let Ok(guard) = backend().try_lock()
        && guard.client.is_some() {
            return true;
        }
    let (host, port) = server_host_port();
    if is_local_host(&host) && has_openrgb_binary() {
        return true;
    }
    connect_tcp(&host, port, Duration::from_millis(80)).is_ok()
}

/// Shut down any managed `openrgb --server` child process started by OpenRGB Ruler.
/// Does nothing if we connected to an external user-managed OpenRGB server.
pub fn shutdown() {
    stop_color_flow();
    if let Ok(mut guard) = backend().lock() {
        guard.shutdown();
    }
}

pub fn execute_action(action: &RgbAction, target: &DeviceTarget) -> Result<(), String> {
    execute_action_inner(action, target, false)
}

/// Same as [`execute_action`], but always re-sends `UPDATE_MODE` even if OpenRGB believes
/// the controller is already in the target mode (useful right after system resume/sleep,
/// when hardware controllers may have power-cycled back to their default effect).
pub fn execute_action_sync_mode(action: &RgbAction, target: &DeviceTarget) -> Result<(), String> {
    execute_action_inner(action, target, true)
}

fn execute_action_inner(
    action: &RgbAction,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    // Always stop any running background color flow before executing a new action.
    stop_color_flow();

    if let RgbAction::MatchWallpaper {
        mode: WallpaperColorMode::Flow,
        percent,
        flow_speed_ms,
        flow_fps,
    } = action
    {
        return start_wallpaper_flow(
            *percent,
            *flow_speed_ms,
            *flow_fps,
            target,
            force_mode_update,
        );
    }

    if let RgbAction::Breathe {
        hex,
        percent,
        period_ms,
    } = action
    {
        return start_breathe_effect(hex, *percent, *period_ms, target, force_mode_update);
    }

    if let RgbAction::GradientWave {
        hex_a,
        hex_b,
        percent,
        period_ms,
    } = action
    {
        return start_gradient_wave(hex_a, hex_b, *percent, *period_ms, target, force_mode_update);
    }

    if let RgbAction::BatteryGradient { percent } = action {
        let cap = read_system_battery_percent()
            .ok_or_else(|| "No battery capacity sensor found under /sys/class/power_supply/BAT*.".to_string())?;
        let rgb = battery_percent_to_rgb(cap);
        let scaled = if *percent >= 100 {
            rgb
        } else {
            scale_rgb_brightness(rgb.0, rgb.1, rgb.2, *percent)
        };
        let action_color = RgbAction::SetColor {
            hex: format_rgb_hex(scaled.0, scaled.1, scaled.2),
            percent: 100,
            transition_ms: 400,
        };
        return execute_action_inner(&action_color, target, force_mode_update);
    }

    if let RgbAction::AmbientSync {
        percent,
        interval_ms,
    } = action
    {
        return start_ambient_sync(*percent, *interval_ms, target, force_mode_update);
    }

    if let RgbAction::ThermalGradient { percent } = action {
        let temp_c = read_max_hwmon_temp_c()
            .ok_or_else(|| "No temperature sensor found under /sys/class/hwmon.".to_string())?;
        let rgb = crate::model::temperature_to_rgb(temp_c);
        let scaled = if *percent >= 100 {
            rgb
        } else {
            scale_rgb_brightness(rgb.0, rgb.1, rgb.2, *percent)
        };
        let action_color = RgbAction::SetColor {
            hex: format_rgb_hex(scaled.0, scaled.1, scaled.2),
            percent: 100,
            transition_ms: 400,
        };
        return execute_action_inner(&action_color, target, force_mode_update);
    }

    if let RgbAction::CircadianTemp { percent } = action {
        use chrono::Timelike;
        let now = chrono::Local::now();
        let now_min = (now.hour() * 60 + now.minute()) as u16;
        let rgb = crate::model::circadian_rgb_for_minute(now_min);
        let scaled = if *percent >= 100 {
            rgb
        } else {
            scale_rgb_brightness(rgb.0, rgb.1, rgb.2, *percent)
        };
        let action_color = RgbAction::SetColor {
            hex: format_rgb_hex(scaled.0, scaled.1, scaled.2),
            percent: 100,
            transition_ms: 600,
        };
        return execute_action_inner(&action_color, target, force_mode_update);
    }

    if let RgbAction::MatchAccentColor { percent } = action {
        let rgb = get_system_accent_rgb().ok_or_else(|| {
            "No system accent color received from org.freedesktop.portal.Settings yet.".to_string()
        })?;
        let scaled = if *percent >= 100 {
            rgb
        } else {
            scale_rgb_brightness(rgb.0, rgb.1, rgb.2, *percent)
        };
        let action_color = RgbAction::SetColor {
            hex: format_rgb_hex(scaled.0, scaled.1, scaled.2),
            percent: 100,
            transition_ms: 300,
        };
        return execute_action_inner(&action_color, target, force_mode_update);
    }

    if let RgbAction::Sequence { steps } = action {
        if steps.is_empty() {
            return Err("Sequence action has no steps.".to_string());
        }
        for (idx, step) in steps.iter().enumerate() {
            execute_action_inner(&step.action, target, force_mode_update)?;
            if step.delay_ms > 0 && idx + 1 < steps.len() {
                thread::sleep(Duration::from_millis(step.delay_ms.min(60_000)));
            }
        }
        return Ok(());
    }

    if let RgbAction::AudioReactive {
        percent,
        interval_ms,
    } = action
    {
        return start_audio_reactive(*percent, *interval_ms, target, force_mode_update);
    }

    let mut guard = backend()
        .lock()
        .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
    match guard.execute_action_sdk(action, target, force_mode_update) {
        Ok(()) => Ok(()),
        Err(BackendError::Unavailable(sdk_err)) if has_openrgb_binary() => {
            // Fallback to CLI only if SDK server could not be reached/started.
            execute_action_cli(action, target).map_err(|cli_err| format!("{cli_err} ({sdk_err})"))
        }
        Err(err) => Err(err.into_message()),
    }
}

/// Single-round-trip hardware discovery over the persistent OpenRGB SDK connection.
pub fn refresh_hardware() -> (bool, Vec<RgbDevice>, Vec<String>, Option<String>) {
    let mut guard = match backend().lock() {
        Ok(g) => g,
        Err(_) => {
            return (
                false,
                Vec::new(),
                Vec::new(),
                Some("OpenRGB backend lock poisoned".to_string()),
            );
        }
    };

    match guard.refresh_hardware_sdk() {
        Ok((devices, profiles)) => (true, devices, profiles, None),
        Err(sdk_err) => {
            if !has_openrgb_binary() {
                return (false, Vec::new(), Vec::new(), Some(sdk_err.into_message()));
            }
            let (devices, dev_err) = match refresh_devices_cli() {
                Ok(d) => (d, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let (profiles, prof_err) = match refresh_profiles_cli() {
                Ok(p) => (p, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            (true, devices, profiles, dev_err.or(prof_err))
        }
    }
}

/// Resize a resizable OpenRGB zone (e.g. an ARGB header like `JRAINBOW1`), persist the
/// size in `~/.config/openrgb-ruler/zone_sizes.json`, and return the refreshed `RgbDevice`.
pub fn resize_zone(device_id: u32, zone_id: u32, new_size: u32) -> Result<RgbDevice, String> {
    let mut guard = backend()
        .lock()
        .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
    match guard.resize_zone_sdk(device_id, zone_id, new_size) {
        Ok(dev) => Ok(dev),
        Err(BackendError::Unavailable(sdk_err)) if has_openrgb_binary() => {
            resize_zone_cli(device_id, zone_id, new_size)
                .map_err(|cli_err| format!("{cli_err} ({sdk_err})"))?;
            let devices = refresh_devices_cli()?;
            devices
                .into_iter()
                .find(|d| d.id == device_id)
                .ok_or_else(|| format!("Device #{device_id} not found after resize"))
        }
        Err(err) => Err(err.into_message()),
    }
}

#[allow(dead_code)]
pub fn refresh_devices() -> Result<Vec<RgbDevice>, String> {
    let mut guard = backend()
        .lock()
        .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
    match guard.refresh_hardware_sdk() {
        Ok((devices, _)) => Ok(devices),
        Err(_) if has_openrgb_binary() => refresh_devices_cli(),
        Err(e) => Err(e.into_message()),
    }
}

#[allow(dead_code)]
pub fn refresh_profiles() -> Result<Vec<String>, String> {
    let mut guard = backend()
        .lock()
        .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
    match guard.refresh_hardware_sdk() {
        Ok((_, profiles)) => Ok(profiles),
        Err(_) if has_openrgb_binary() => refresh_profiles_cli(),
        Err(e) => Err(e.into_message()),
    }
}

