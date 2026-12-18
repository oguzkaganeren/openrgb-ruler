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

mod cli;
mod effects;
mod modes;
mod protocol;
#[cfg(test)]
mod tests;

use cli::*;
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

fn server_host_port() -> (String, u16) {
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

fn is_local_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Fast check for `openrgb` binary in `PATH` without spawning a subprocess.
fn has_openrgb_binary() -> bool {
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

// ── Persistent SDK Backend + Managed Server ──────────────────────────────────

#[derive(Clone, Debug)]
struct ControllerSnapshot {
    device_id: u32,
    device_name: String,
    active_mode: i32,
    mode: Option<SdkMode>,
    led_colors: Vec<[u8; 4]>,
}

fn capture_all_snapshots_sdk(client: &mut SdkClient) -> Result<Vec<ControllerSnapshot>, SdkError> {
    let count = client.request_controller_count()?;
    let mut snaps = Vec::with_capacity(count as usize);
    for id in 0..count {
        let ctrl = client.request_controller_data(id)?;
        let mode = ctrl
            .active_mode
            .try_into()
            .ok()
            .and_then(|idx: usize| ctrl.modes.get(idx).cloned());
        snaps.push(ControllerSnapshot {
            device_id: id,
            device_name: ctrl.name,
            active_mode: ctrl.active_mode,
            mode,
            led_colors: ctrl.led_colors,
        });
    }
    Ok(snaps)
}

fn restore_snapshots_sdk(
    client: &mut SdkClient,
    snapshots: &[ControllerSnapshot],
) -> Result<(), SdkError> {
    let count = client.request_controller_count()?;
    let mut current_names = Vec::with_capacity(count as usize);
    for id in 0..count {
        let ctrl = client.request_controller_data(id)?;
        current_names.push((id, ctrl.name));
    }

    for snap in snapshots {
        let Some(target_id) =
            resolve_device_index(&current_names, snap.device_id, Some(&snap.device_name))
        else {
            continue;
        };
        if let Some(ref mode) = snap.mode {
            client.update_mode(target_id, snap.active_mode, mode)?;
        }
        if !snap.led_colors.is_empty() {
            let needs_per_led = snap
                .mode
                .as_ref()
                .is_none_or(|m| m.color_mode == MODE_COLORS_PER_LED || (m.flags & MODE_FLAG_HAS_PER_LED_COLOR != 0));
            if needs_per_led {
                client.update_leds_slice(target_id, &snap.led_colors)?;
            }
        }
    }
    client.flush()?;
    Ok(())
}

#[derive(Debug)]
enum BackendError {
    /// SDK server could not be reached or started; callers may fall back to the `openrgb` CLI.
    Unavailable(String),
    /// Connected to SDK, but the request itself failed (invalid input, I/O error, missing device).
    Failed(String),
}

impl BackendError {
    fn into_message(self) -> String {
        match self {
            BackendError::Unavailable(m) | BackendError::Failed(m) => m,
        }
    }
}

impl From<String> for BackendError {
    fn from(msg: String) -> Self {
        BackendError::Failed(msg)
    }
}

impl From<&str> for BackendError {
    fn from(msg: &str) -> Self {
        BackendError::Failed(msg.to_string())
    }
}

struct OpenRgbBackend {
    client: Option<SdkClient>,
    managed_server: Option<Child>,
    initial_discovery_done: bool,
    last_snapshot: Option<Vec<ControllerSnapshot>>,
}

impl OpenRgbBackend {
    fn new() -> Self {
        Self {
            client: None,
            managed_server: None,
            initial_discovery_done: false,
            last_snapshot: None,
        }
    }

    fn shutdown(&mut self) {
        self.client = None;
        if let Some(mut child) = self.managed_server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.initial_discovery_done = false;
    }

    fn ensure_connected(&mut self) -> Result<&mut SdkClient, BackendError> {
        #[allow(clippy::unnecessary_unwrap)]
        if self.client.is_some() {
            return Ok(self.client.as_mut().unwrap());
        }

        let (host, port) = server_host_port();

        // 1. Try connecting to an already-running OpenRGB SDK server first (fast path, ~1ms).
        if let Ok(client) = SdkClient::connect(&host, port, CONNECT_TIMEOUT) {
            self.client = Some(client);
            self.initial_discovery_done = true;
            return Ok(self.client.as_mut().unwrap());
        }

        // 2. If targeting localhost and `openrgb` exists, spawn a managed headless SDK server.
        if is_local_host(&host) && has_openrgb_binary() {
            self.ensure_managed_server(&host, port)?;

            let deadline = Instant::now() + Duration::from_secs(4);
            let mut last_err = String::from("timed out waiting for OpenRGB server");
            while Instant::now() < deadline {
                match SdkClient::connect(&host, port, CONNECT_TIMEOUT) {
                    Ok(mut client) => {
                        if !self.initial_discovery_done {
                            wait_for_initial_devices(&mut client);
                            self.initial_discovery_done = true;
                        }
                        self.client = Some(client);
                        return Ok(self.client.as_mut().unwrap());
                    }
                    Err(e) => {
                        last_err = e;
                        if let Some(child) = self.managed_server.as_mut()
                            && let Ok(Some(status)) = child.try_wait() {
                                self.managed_server = None;
                                return Err(BackendError::Unavailable(format!(
                                    "OpenRGB SDK unavailable: managed server exited with {status}"
                                )));
                            }
                        thread::sleep(Duration::from_millis(60));
                    }
                }
            }
            return Err(BackendError::Unavailable(format!(
                "OpenRGB SDK unavailable: {last_err}"
            )));
        }

        Err(BackendError::Unavailable(format!(
            "OpenRGB SDK unavailable: could not connect to {host}:{port}"
        )))
    }

    fn ensure_managed_server(&mut self, host: &str, port: u16) -> Result<(), BackendError> {
        if let Some(child) = self.managed_server.as_mut() {
            match child.try_wait() {
                Ok(None) => return Ok(()), // Still running
                _ => {
                    self.managed_server = None;
                }
            }
        }

        let child = Command::new("openrgb")
            .args([
                "--server",
                "--server-host",
                host,
                "--server-port",
                &port.to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                BackendError::Unavailable(format!(
                    "OpenRGB SDK unavailable: failed to start openrgb --server: {e}"
                ))
            })?;

        self.managed_server = Some(child);
        self.initial_discovery_done = false;
        Ok(())
    }

    fn with_reconnect<T, F>(&mut self, mut op: F) -> Result<T, BackendError>
    where
        F: FnMut(&mut SdkClient) -> Result<T, SdkError>,
    {
        for attempt in 0..2 {
            let client = self.ensure_connected()?;
            match op(client) {
                Ok(val) => return Ok(val),
                Err(SdkError::Io(err)) if attempt == 0 => {
                    // Drop dead socket (e.g. external OpenRGB closed) and reconnect once.
                    self.client = None;
                    let _ = err;
                }
                Err(SdkError::Io(err)) => {
                    self.client = None;
                    return Err(BackendError::Failed(format!(
                        "OpenRGB SDK connection error: {err}"
                    )));
                }
                Err(SdkError::Logical(msg)) => return Err(BackendError::Failed(msg)),
            }
        }
        Err(BackendError::Failed(
            "OpenRGB SDK request failed after reconnect".to_string(),
        ))
    }

    fn refresh_hardware_sdk(&mut self) -> Result<(Vec<RgbDevice>, Vec<String>), BackendError> {
        let saved_sizes = config::load_zone_sizes();
        self.with_reconnect(|client| {
            let count = client.request_controller_count()?;
            let mut devices = Vec::with_capacity(count as usize);
            for id in 0..count {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                devices.push(ctrl.into_rgb_device(id));
            }
            let profiles = client.request_profile_list().unwrap_or_default();
            Ok((devices, profiles))
        })
    }

    fn resize_zone_sdk(
        &mut self,
        device_id: u32,
        zone_id: u32,
        new_size: u32,
    ) -> Result<RgbDevice, BackendError> {
        self.with_reconnect(|client| {
            let count = client.request_controller_count()?;
            if device_id >= count {
                return Err(SdkError::Logical(format!(
                    "Device #{device_id} not found (OpenRGB reports {count} device(s))"
                )));
            }
            let ctrl = client.request_controller_data(device_id)?;
            let Some(zone) = ctrl.zones.get(zone_id as usize) else {
                return Err(SdkError::Logical(format!(
                    "Zone #{zone_id} not found on device #{device_id} \"{}\"",
                    ctrl.name
                )));
            };
            if zone.leds_max <= zone.leds_min {
                return Err(SdkError::Logical(format!(
                    "Zone \"{}\" on {} has a fixed LED count ({}) and cannot be resized",
                    zone.name, ctrl.name, zone.leds_count
                )));
            }
            if new_size < zone.leds_min || new_size > zone.leds_max {
                return Err(SdkError::Logical(format!(
                    "LED count for \"{}\" must be between {} and {}",
                    zone.name, zone.leds_min, zone.leds_max
                )));
            }

            let dev_name = ctrl.name.clone();
            let zone_name = zone.name.clone();
            client.resize_zone(device_id, zone_id, new_size)?;
            client.flush()?;

            if let Err(e) = config::save_zone_size(&dev_name, &zone_name, new_size) {
                log::warn!("Failed to persist zone size: {e}");
            }

            let updated = client.request_controller_data(device_id)?;
            Ok(updated.into_rgb_device(device_id))
        })
    }

    fn execute_action_sdk(
        &mut self,
        action: &RgbAction,
        target: &DeviceTarget,
        force_mode_update: bool,
    ) -> Result<(), BackendError> {
        if matches!(action, RgbAction::RestorePrevious) {
            let Some(snapshots) = self.last_snapshot.clone() else {
                return Err(BackendError::Failed(
                    "No previous RGB state captured yet".into(),
                ));
            };
            return self.with_reconnect(|client| restore_snapshots_sdk(client, &snapshots));
        }

        // Validate hex colors before touching the wire
        let parsed_color = match action {
            RgbAction::SetColor { hex, percent, .. } => {
                let (r, g, b) = parse_hex_rgb(hex)
                    .ok_or_else(|| format!("Invalid hex color: {hex}"))?;
                let rgb = if *percent >= 100 {
                    (r, g, b)
                } else {
                    scale_rgb_brightness(r, g, b, *percent)
                };
                Some(rgb)
            }
            _ => None,
        };

        let parsed_zone_assignments = match action {
            RgbAction::SetZoneColors { assignments } => {
                if assignments.is_empty() {
                    return Err("Add at least one device or zone color assignment".into());
                }
                let mut resolved = Vec::with_capacity(assignments.len());
                for a in assignments {
                    let rgb = if a.turn_off {
                        (0, 0, 0)
                    } else {
                        let (r, g, b) = parse_hex_rgb(&a.hex)
                            .ok_or_else(|| format!("Invalid hex color: {}", a.hex))?;
                        if a.percent >= 100 {
                            (r, g, b)
                        } else {
                            scale_rgb_brightness(r, g, b, a.percent)
                        }
                    };
                    resolved.push((
                        a.device_id,
                        a.zone_id,
                        a.device_name.clone(),
                        a.zone_name.clone(),
                        rgb,
                        a.turn_off,
                    ));
                }
                Some(resolved)
            }
            _ => None,
        };

        let wallpaper_palette = match action {
            RgbAction::MatchWallpaper { .. } => Some(wallpaper::current_wallpaper_palette()?),
            _ => None,
        };

        let saved_sizes = config::load_zone_sizes();
        let capture_snap = !matches!(action, RgbAction::Flash { .. });
        let my_gen = FLOW_GENERATION.load(Ordering::SeqCst);
        let mut captured_snapshot: Option<Vec<ControllerSnapshot>> = None;
        let result = self.with_reconnect(|client| {
            if capture_snap && captured_snapshot.is_none()
                && let Ok(snaps) = capture_all_snapshots_sdk(client) {
                    captured_snapshot = Some(snaps);
                }
            match action {
            RgbAction::LoadProfile { name } => {
                let requested = name.trim();
                if requested.is_empty() {
                    return Err(SdkError::Logical("Profile name cannot be empty".into()));
                }
                let stripped = requested.strip_suffix(".orp").unwrap_or(requested);
                if client.protocol_version >= 2 {
                    let profiles = client.request_profile_list()?;
                    let resolved = profiles
                        .iter()
                        .find(|p| p.as_str() == requested || p.as_str() == stripped)
                        .cloned();
                    match resolved {
                        Some(prof) => client.load_profile(&prof),
                        None => Err(SdkError::Logical(format!(
                            "OpenRGB profile \"{requested}\" not found"
                        ))),
                    }
                } else {
                    Err(SdkError::Logical(
                        "OpenRGB server protocol < 2 does not support profiles".into(),
                    ))
                }
            }
            RgbAction::TurnOff => {
                let resolved = resolve_targets(client, target)?;
                for id in resolved.whole_devices {
                    let ctrl = client.request_controller_data(id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                    apply_turn_off(client, id, &ctrl, force_mode_update)?;
                }
                let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
                for (dev_id, zone_ids) in resolved.device_zones {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    let mut mode_synced = false;
                    for zone_id in zone_ids {
                        apply_zone_color(
                            client,
                            dev_id,
                            &ctrl,
                            zone_id,
                            0,
                            0,
                            0,
                            false,
                            force_mode_update,
                            single_zone_only,
                            &mut mode_synced,
                        )?;
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::SetColor { transition_ms, .. } => {
                let (r, g, b) = parsed_color.expect("validated above");
                let resolved = resolve_targets(client, target)?;
                if *transition_ms > 0 && !resolved.whole_devices.is_empty() && resolved.device_zones.is_empty() {
                    apply_fade_color_sdk(
                        client,
                        &resolved.whole_devices,
                        (r, g, b),
                        *transition_ms,
                        force_mode_update,
                        my_gen,
                        &saved_sizes,
                    )?;
                    return Ok(());
                }
                for id in resolved.whole_devices {
                    let ctrl = client.request_controller_data(id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                    apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
                }
                let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
                for (dev_id, zone_ids) in resolved.device_zones {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    let mut mode_synced = false;
                    for zone_id in zone_ids {
                        apply_zone_color(
                            client,
                            dev_id,
                            &ctrl,
                            zone_id,
                            r,
                            g,
                            b,
                            true,
                            force_mode_update,
                            single_zone_only,
                            &mut mode_synced,
                        )?;
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::RestorePrevious => unreachable!("handled above"),
            RgbAction::SetZoneColors { .. } => {
                let items = parsed_zone_assignments.as_ref().expect("validated above");
                let count = client.request_controller_count()?;
                let needs_name_lookup = items
                    .iter()
                    .any(|(_, _, dev_name, zone_name, _, _)| {
                        dev_name.is_some() || zone_name.is_some()
                    });
                let controller_names: Vec<(u32, String)> = if needs_name_lookup {
                    let mut list = Vec::with_capacity(count as usize);
                    for id in 0..count {
                        let ctrl = client.request_controller_data(id)?;
                        list.push((id, ctrl.name));
                    }
                    list
                } else {
                    Vec::new()
                };

                // Group assignments by resolved device_id so we query controller data and sync mode once per device.
                type ZoneEntry<'a> = (Option<u32>, Option<&'a str>, (u8, u8, u8), bool);
                let mut grouped: BTreeMap<u32, Vec<ZoneEntry<'_>>> = BTreeMap::new();
                for (dev_id, zone_id, dev_name, zone_name, rgb, turn_off) in items {
                    let resolved_dev = if needs_name_lookup {
                        resolve_device_index(&controller_names, *dev_id, dev_name.as_deref())
                    } else if *dev_id < count {
                        Some(*dev_id)
                    } else {
                        None
                    };
                    let Some(resolved_dev) = resolved_dev else {
                        return Err(SdkError::Logical(format!(
                            "Target device #{dev_id} not found (OpenRGB reports {count} device(s))"
                        )));
                    };
                    grouped.entry(resolved_dev).or_default().push((
                        *zone_id,
                        zone_name.as_deref(),
                        *rgb,
                        *turn_off,
                    ));
                }

                let single_item = items.len() == 1;
                for (dev_id, entries) in grouped {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    let mut mode_synced = false;
                    for (zone_opt, zone_name, (r, g, b), turn_off) in entries {
                        match zone_opt {
                            None => {
                                if turn_off {
                                    apply_turn_off(client, dev_id, &ctrl, force_mode_update)?;
                                } else {
                                    apply_set_color(
                                        client,
                                        dev_id,
                                        &ctrl,
                                        r,
                                        g,
                                        b,
                                        force_mode_update,
                                    )?;
                                }
                                mode_synced = true;
                            }
                            Some(zone_id) => {
                                let resolved_zone =
                                    resolve_zone_index(&ctrl, zone_id, zone_name);
                                apply_zone_color(
                                    client,
                                    dev_id,
                                    &ctrl,
                                    resolved_zone,
                                    r,
                                    g,
                                    b,
                                    !turn_off,
                                    force_mode_update,
                                    single_item,
                                    &mut mode_synced,
                                )?;
                            }
                        }
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::MatchWallpaper { mode, percent, .. } => {
                let palette = wallpaper_palette.as_ref().expect("resolved above");
                apply_wallpaper_palette_sdk(
                    client,
                    palette,
                    *mode,
                    *percent,
                    target,
                    force_mode_update,
                    &saved_sizes,
                )
            }
            RgbAction::SetMode {
                mode_name,
                hex,
                percent,
                speed,
            } => {
                let resolved = resolve_targets(client, target)?;
                apply_hardware_mode_sdk(
                    client,
                    &resolved.whole_devices,
                    mode_name,
                    hex.as_deref(),
                    *percent,
                    *speed,
                    &saved_sizes,
                )
            }
            RgbAction::Flash {
                hex,
                percent,
                count,
                duration_ms,
            } => {
                let (r, g, b) = parse_hex_rgb(hex)
                    .ok_or_else(|| SdkError::Logical(format!("Invalid hex color: {hex}")))?;
                let rgb = if *percent >= 100 {
                    (r, g, b)
                } else {
                    scale_rgb_brightness(r, g, b, *percent)
                };
                let resolved = resolve_targets(client, target)?;
                apply_flash_sdk(
                    client,
                    &resolved,
                    rgb,
                    *count,
                    *duration_ms,
                    my_gen,
                    &saved_sizes,
                )
            }
            RgbAction::Breathe { .. }
            | RgbAction::GradientWave { .. }
            | RgbAction::BatteryGradient { .. }
            | RgbAction::AmbientSync { .. } => Ok(()),
            }
        });
        if result.is_ok()
            && let Some(snaps) = captured_snapshot {
                self.last_snapshot = Some(snaps);
            }
        result
    }
}

impl Drop for OpenRgbBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn scale_hex_rgb(hex: &str, percent: u8) -> (u8, u8, u8) {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((99, 102, 241));
    if percent >= 100 {
        (r, g, b)
    } else {
        scale_rgb_brightness(r, g, b, percent)
    }
}

fn apply_wallpaper_palette_sdk(
    client: &mut SdkClient,
    palette: &WallpaperPalette,
    mode: WallpaperColorMode,
    percent: u8,
    target: &DeviceTarget,
    force_mode_update: bool,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let resolved = resolve_targets(client, target)?;

    match mode {
        WallpaperColorMode::Vibrant | WallpaperColorMode::Dominant => {
            let (r, g, b) = scale_hex_rgb(palette.color_for_mode(mode), percent);
            for id in resolved.whole_devices {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
                apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
            }
            let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
            for (dev_id, zone_ids) in resolved.device_zones {
                let ctrl = client.request_controller_data(dev_id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
                let mut mode_synced = false;
                for zone_id in zone_ids {
                    apply_zone_color(
                        client,
                        dev_id,
                        &ctrl,
                        zone_id,
                        r,
                        g,
                        b,
                        true,
                        force_mode_update,
                        single_zone_only,
                        &mut mode_synced,
                    )?;
                }
            }
        }
        WallpaperColorMode::Palette | WallpaperColorMode::Flow => {
            let scaled_colors: Vec<(u8, u8, u8)> = if palette.colors.is_empty() {
                vec![scale_hex_rgb(&palette.vibrant, percent)]
            } else {
                palette
                    .colors
                    .iter()
                    .map(|hex| scale_hex_rgb(hex, percent))
                    .collect()
            };
            let mut color_idx = 0usize;
            let mut next_rgb = || {
                let c = scaled_colors[color_idx % scaled_colors.len()];
                color_idx += 1;
                c
            };

            for id in resolved.whole_devices {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
                let active_zones: Vec<u32> = ctrl
                    .zones
                    .iter()
                    .enumerate()
                    .filter(|(_, z)| z.leds_count > 0)
                    .map(|(zi, _)| zi as u32)
                    .collect();
                let can_per_zone = active_zones.len() > 1
                    && select_mode_for_per_led_color(&ctrl)
                        .is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

                if can_per_zone {
                    let mut mode_synced = false;
                    for zone_id in active_zones {
                        let (r, g, b) = next_rgb();
                        apply_zone_color(
                            client,
                            id,
                            &ctrl,
                            zone_id,
                            r,
                            g,
                            b,
                            true,
                            force_mode_update,
                            false,
                            &mut mode_synced,
                        )?;
                    }
                } else {
                    let (r, g, b) = next_rgb();
                    apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
                }
            }

            let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
            for (dev_id, zone_ids) in resolved.device_zones {
                let ctrl = client.request_controller_data(dev_id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
                let mut mode_synced = false;
                for zone_id in zone_ids {
                    let (r, g, b) = next_rgb();
                    apply_zone_color(
                        client,
                        dev_id,
                        &ctrl,
                        zone_id,
                        r,
                        g,
                        b,
                        true,
                        force_mode_update,
                        single_zone_only,
                        &mut mode_synced,
                    )?;
                }
            }
        }
    }

    client.flush()?;
    Ok(())
}

/// If the controller has any resizable zone currently at 0 LEDs whose size was saved in
/// `zone_sizes.json`, automatically send `PKT_RESIZE_ZONE` and re-read controller data.
fn maybe_restore_saved_zone_sizes(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: SdkController,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<SdkController, SdkError> {
    if saved_sizes.is_empty() {
        return Ok(ctrl);
    }
    let mut resized = false;
    for (z_idx, z) in ctrl.zones.iter().enumerate() {
        if z.leds_count == 0 && z.leds_max > z.leds_min {
            let key = config::zone_size_key(&ctrl.name, &z.name);
            if let Some(&saved) = saved_sizes.get(&key)
                && saved > 0 && saved >= z.leds_min && saved <= z.leds_max {
                    client.resize_zone(device_id, z_idx as u32, saved)?;
                    resized = true;
                }
        }
    }
    if resized {
        client.flush()?;
        client.request_controller_data(device_id)
    } else {
        Ok(ctrl)
    }
}

/// Wait briefly after spawning a brand-new `openrgb --server` so hardware detection
/// registers the RGB controllers before we return the initial device list or run an action.
fn wait_for_initial_devices(client: &mut SdkClient) {
    let start = Instant::now();
    let max_wait_zero = Duration::from_secs(4);
    let settle_window = Duration::from_millis(350);

    let mut last_count = 0u32;
    let mut last_change = Instant::now();

    loop {
        let count = match client.request_controller_count() {
            Ok(c) => c,
            Err(_) => return,
        };

        if count != last_count {
            last_count = count;
            last_change = Instant::now();
        }

        if count > 0 && last_change.elapsed() >= settle_window {
            return;
        }
        if count == 0 && start.elapsed() >= max_wait_zero {
            return;
        }
        if start.elapsed() >= Duration::from_secs(6) {
            return;
        }

        thread::sleep(Duration::from_millis(100));
    }
}

struct ResolvedTargets {
    whole_devices: Vec<u32>,
    device_zones: BTreeMap<u32, Vec<u32>>,
    has_whole_devices: bool,
    zone_only_count: usize,
}

/// Resolve a preferred device index, preferring a matching `device_name` when indices shift.
fn resolve_device_index(
    controllers: &[(u32, String)],
    preferred_id: u32,
    name: Option<&str>,
) -> Option<u32> {
    let trimmed = name.map(str::trim).filter(|s| !s.is_empty());
    if let Some(target_name) = trimmed {
        // Fast path: keep preferred_id if its name still matches (handles duplicate models).
        if let Some((id, n)) = controllers.iter().find(|(id, _)| *id == preferred_id)
            && n.trim().eq_ignore_ascii_case(target_name) {
                return Some(*id);
            }
        if let Some((id, _)) = controllers
            .iter()
            .find(|(_, n)| n.trim().eq_ignore_ascii_case(target_name))
        {
            return Some(*id);
        }
    }
    controllers
        .iter()
        .find(|(id, _)| *id == preferred_id)
        .map(|(id, _)| *id)
}

/// Resolve a preferred zone index on `ctrl`, preferring a matching `zone_name` when indices shift.
fn resolve_zone_index(ctrl: &SdkController, preferred_zone_id: u32, zone_name: Option<&str>) -> u32 {
    let trimmed = zone_name.map(str::trim).filter(|s| !s.is_empty());
    if let Some(target_name) = trimmed {
        if let Some(z) = ctrl.zones.get(preferred_zone_id as usize)
            && z.name.trim().eq_ignore_ascii_case(target_name) {
                return preferred_zone_id;
            }
        if let Some((idx, _)) = ctrl
            .zones
            .iter()
            .enumerate()
            .find(|(_, z)| z.name.trim().eq_ignore_ascii_case(target_name))
        {
            return idx as u32;
        }
    }
    preferred_zone_id
}

fn resolve_targets(
    client: &mut SdkClient,
    target: &DeviceTarget,
) -> Result<ResolvedTargets, SdkError> {
    let count = client.request_controller_count()?;
    match target {
        DeviceTarget::All => {
            let whole_devices: Vec<u32> = (0..count).collect();
            let has_whole_devices = !whole_devices.is_empty();
            Ok(ResolvedTargets {
                whole_devices,
                device_zones: BTreeMap::new(),
                has_whole_devices,
                zone_only_count: 0,
            })
        }
        DeviceTarget::Specific {
            ids,
            zones,
            device_names,
        } => {
            let needs_lookup = !device_names.is_empty()
                || zones
                    .iter()
                    .any(|z| z.device_name.is_some() || z.zone_name.is_some());
            let mut controllers: Vec<(u32, SdkController)> = Vec::new();
            let mut names: Vec<(u32, String)> = Vec::new();
            if needs_lookup {
                for id in 0..count {
                    let ctrl = client.request_controller_data(id)?;
                    names.push((id, ctrl.name.clone()));
                    controllers.push((id, ctrl));
                }
            }

            let mut whole_devices = Vec::new();
            if !device_names.is_empty() && device_names.len() == ids.len() {
                for (&id, name) in ids.iter().zip(device_names.iter()) {
                    if let Some(resolved) = resolve_device_index(&names, id, Some(name))
                        && !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
                }
            } else {
                for name in device_names {
                    if let Some(resolved) = resolve_device_index(&names, u32::MAX, Some(name))
                        && !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
                }
                if device_names.is_empty() || whole_devices.is_empty() {
                    for &id in ids {
                        if id < count && !whole_devices.contains(&id) {
                            whole_devices.push(id);
                        }
                    }
                }
            }

            let mut device_zones: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            let mut zone_only_count = 0usize;
            for ZoneTarget {
                device_id,
                zone_id,
                device_name,
                zone_name,
            } in zones
            {
                let resolved_dev = if needs_lookup {
                    resolve_device_index(&names, *device_id, device_name.as_deref())
                } else if *device_id < count {
                    Some(*device_id)
                } else {
                    None
                };
                let Some(resolved_dev) = resolved_dev else {
                    continue;
                };
                // Whole device selection supersedes individual zone entries on that device.
                if whole_devices.contains(&resolved_dev) {
                    continue;
                }
                let resolved_zone = if zone_name.is_some() {
                    controllers
                        .iter()
                        .find(|(id, _)| *id == resolved_dev)
                        .map(|(_, c)| resolve_zone_index(c, *zone_id, zone_name.as_deref()))
                        .unwrap_or(*zone_id)
                } else {
                    *zone_id
                };
                let list = device_zones.entry(resolved_dev).or_default();
                if !list.contains(&resolved_zone) {
                    list.push(resolved_zone);
                    zone_only_count += 1;
                }
            }

            if whole_devices.is_empty()
                && device_zones.is_empty()
                && (!ids.is_empty() || !zones.is_empty() || !device_names.is_empty())
            {
                return Err(SdkError::Logical(format!(
                    "Target device(s)/zone(s) not found (OpenRGB reports {count} device(s))"
                )));
            }
            let has_whole_devices = !whole_devices.is_empty();
            Ok(ResolvedTargets {
                whole_devices,
                device_zones,
                has_whole_devices,
                zone_only_count,
            })
        }
    }
}

