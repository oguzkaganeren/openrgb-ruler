use std::collections::BTreeMap;
use std::env;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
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
    if changed {
        if let Ok(mut b) = backend().lock() {
            b.client = None;
            b.initial_discovery_done = false;
        }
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
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("openrgb");
        if is_executable(&candidate) {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

pub fn is_available() -> bool {
    if let Ok(guard) = backend().try_lock() {
        if guard.client.is_some() {
            return true;
        }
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

    let mut guard = backend()
        .lock()
        .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
    match guard.execute_action_sdk(action, target, force_mode_update) {
        Ok(()) => Ok(()),
        Err(sdk_err) => {
            if !has_openrgb_binary() {
                return Err(sdk_err);
            }
            // Fallback to CLI only if SDK server could not be reached/started.
            if sdk_err.starts_with("OpenRGB SDK unavailable") {
                execute_action_cli(action, target)
                    .map_err(|cli_err| format!("{cli_err} ({sdk_err})"))
            } else {
                Err(sdk_err)
            }
        }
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
                return (false, Vec::new(), Vec::new(), Some(sdk_err));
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
        Err(sdk_err) => {
            if !has_openrgb_binary() || !sdk_err.starts_with("OpenRGB SDK unavailable") {
                return Err(sdk_err);
            }
            resize_zone_cli(device_id, zone_id, new_size)
                .map_err(|cli_err| format!("{cli_err} ({sdk_err})"))?;
            let devices = refresh_devices_cli()?;
            devices
                .into_iter()
                .find(|d| d.id == device_id)
                .ok_or_else(|| format!("Device #{device_id} not found after resize"))
        }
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
        Err(e) => Err(e),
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
        Err(e) => Err(e),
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

    fn ensure_connected(&mut self) -> Result<&mut SdkClient, String> {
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
                        if let Some(child) = self.managed_server.as_mut() {
                            if let Ok(Some(status)) = child.try_wait() {
                                self.managed_server = None;
                                return Err(format!(
                                    "OpenRGB SDK unavailable: managed server exited with {status}"
                                ));
                            }
                        }
                        thread::sleep(Duration::from_millis(60));
                    }
                }
            }
            return Err(format!("OpenRGB SDK unavailable: {last_err}"));
        }

        Err(format!(
            "OpenRGB SDK unavailable: could not connect to {host}:{port}"
        ))
    }

    fn ensure_managed_server(&mut self, host: &str, port: u16) -> Result<(), String> {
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
            .map_err(|e| format!("OpenRGB SDK unavailable: failed to start openrgb --server: {e}"))?;

        self.managed_server = Some(child);
        self.initial_discovery_done = false;
        Ok(())
    }

    fn with_reconnect<T, F>(&mut self, mut op: F) -> Result<T, String>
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
                    return Err(format!("OpenRGB SDK connection error: {err}"));
                }
                Err(SdkError::Logical(msg)) => return Err(msg),
            }
        }
        Err("OpenRGB SDK request failed after reconnect".to_string())
    }

    fn refresh_hardware_sdk(&mut self) -> Result<(Vec<RgbDevice>, Vec<String>), String> {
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
    ) -> Result<RgbDevice, String> {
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
                eprintln!("[openrgb] failed to persist zone size: {e}");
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
    ) -> Result<(), String> {
        if matches!(action, RgbAction::RestorePrevious) {
            let Some(snapshots) = self.last_snapshot.clone() else {
                return Err("No previous RGB state captured yet".into());
            };
            let res = self.with_reconnect(|client| restore_snapshots_sdk(client, &snapshots));
            return res;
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
            if capture_snap && captured_snapshot.is_none() {
                if let Ok(snaps) = capture_all_snapshots_sdk(client) {
                    captured_snapshot = Some(snaps);
                }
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
                let mut grouped: BTreeMap<
                    u32,
                    Vec<(Option<u32>, Option<&str>, (u8, u8, u8), bool)>,
                > = BTreeMap::new();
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
            }
        });
        if result.is_ok() {
            if let Some(snaps) = captured_snapshot {
                self.last_snapshot = Some(snaps);
            }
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

// ── Smooth Transitions, Hardware Modes & Notification Flash ──────────────────

const FADE_STEP_INTERVAL: Duration = Duration::from_millis(40); // ~25 FPS
const MODE_SPECIFIC_MIN_INTERVAL: Duration = Duration::from_millis(500); // max 2 Hz to protect SMBus/EEPROM

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let mix = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn representative_controller_rgb(ctrl: &SdkController) -> (u8, u8, u8) {
    if let Some([r, g, b, _]) = ctrl.led_colors.first().copied() {
        return (r, g, b);
    }
    if let Ok(idx) = usize::try_from(ctrl.active_mode) {
        if let Some(mode) = ctrl.modes.get(idx) {
            if let Some([r, g, b, _]) = mode.colors.first().copied() {
                return (r, g, b);
            }
        }
    }
    (0, 0, 0)
}

fn apply_fade_color_sdk(
    client: &mut SdkClient,
    device_ids: &[u32],
    target_rgb: (u8, u8, u8),
    transition_ms: u32,
    force_mode_update: bool,
    my_gen: u64,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let duration_ms = transition_ms.clamp(100, 10_000) as u64;
    let steps = (duration_ms / FADE_STEP_INTERVAL.as_millis() as u64).max(2);

    struct FadeDevice {
        id: u32,
        start_rgb: (u8, u8, u8),
        slot: FlowSlot,
        last_mode_write: Option<Instant>,
    }

    let mut devices = Vec::with_capacity(device_ids.len());
    for &id in device_ids {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let start_rgb = representative_controller_rgb(&ctrl);
        let Some(mode_idx) = select_mode_for_direct_animation(&ctrl) else {
            apply_set_color(
                client,
                id,
                &ctrl,
                target_rgb.0,
                target_rgb.1,
                target_rgb.2,
                force_mode_update,
            )?;
            continue;
        };
        let mut mode = ctrl.modes[mode_idx].clone();
        if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
            && mode.brightness_max > mode.brightness_min
            && mode.brightness != mode.brightness_max
        {
            mode.brightness = mode.brightness_max;
        }
        if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 && ctrl.num_leds > 0 {
            if force_mode_update
                || ctrl.active_mode != mode_idx as i32
                || mode.color_mode != MODE_COLORS_PER_LED
            {
                mode.color_mode = MODE_COLORS_PER_LED;
                client.update_mode(id, mode_idx as i32, &mode)?;
            }
            devices.push(FadeDevice {
                id,
                start_rgb,
                slot: FlowSlot::PerLedDevice {
                    device_id: id,
                    num_leds: ctrl.num_leds,
                },
                last_mode_write: None,
            });
        } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
            mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
            if mode.colors.is_empty() {
                mode.colors.push([start_rgb.0, start_rgb.1, start_rgb.2, 0]);
            }
            devices.push(FadeDevice {
                id,
                start_rgb,
                slot: FlowSlot::ModeSpecificDevice {
                    device_id: id,
                    mode_idx: mode_idx as i32,
                    mode_template: mode,
                },
                last_mode_write: None,
            });
        }
    }

    for step in 1..=steps {
        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            break;
        }
        let is_final = step == steps;
        let t = if is_final {
            1.0
        } else {
            smoothstep(step as f32 / steps as f32)
        };
        let now = Instant::now();
        for dev in &mut devices {
            let (r, g, b) = lerp_rgb(dev.start_rgb, target_rgb, t);
            match &dev.slot {
                FlowSlot::PerLedDevice { num_leds, .. } => {
                    client.update_leds(dev.id, *num_leds, [r, g, b, 0])?;
                }
                FlowSlot::ModeSpecificDevice {
                    mode_idx,
                    mode_template,
                    ..
                } => {
                    let allow = is_final
                        || dev
                            .last_mode_write
                            .is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(250));
                    if allow {
                        let mut mode = mode_template.clone();
                        for c in &mut mode.colors {
                            *c = [r, g, b, 0];
                        }
                        client.update_mode(dev.id, *mode_idx, &mode)?;
                        dev.last_mode_write = Some(now);
                    }
                }
                FlowSlot::PerLedZone { .. } => {}
            }
        }
        client.flush()?;
        if !is_final {
            thread::sleep(FADE_STEP_INTERVAL);
        }
    }
    Ok(())
}

fn apply_hardware_mode_sdk(
    client: &mut SdkClient,
    device_ids: &[u32],
    mode_name: &str,
    hex: Option<&str>,
    percent: u8,
    speed: Option<u8>,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let requested = mode_name.trim();
    if requested.is_empty() {
        return Err(SdkError::Logical("Mode name cannot be empty".into()));
    }
    let parsed_rgb = match hex.map(str::trim).filter(|s| !s.is_empty()) {
        Some(h) => {
            let (r, g, b) = parse_hex_rgb(h)
                .ok_or_else(|| SdkError::Logical(format!("Invalid hex color: {h}")))?;
            Some(if percent >= 100 {
                (r, g, b)
            } else {
                scale_rgb_brightness(r, g, b, percent)
            })
        }
        None => None,
    };

    let mut applied = 0usize;
    for &id in device_ids {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let mode_idx = ctrl
            .modes
            .iter()
            .position(|m| m.name.trim().eq_ignore_ascii_case(requested))
            .or_else(|| {
                let req_lower = requested.to_ascii_lowercase();
                ctrl.modes
                    .iter()
                    .position(|m| m.name.to_ascii_lowercase().contains(&req_lower))
            });
        let Some(mode_idx) = mode_idx else {
            continue;
        };
        let mut mode = ctrl.modes[mode_idx].clone();
        if let Some(spd) = speed {
            if (mode.flags & MODE_FLAG_HAS_SPEED) != 0 {
                mode.speed = map_percent_to_range(spd, mode.speed_min, mode.speed_max);
            }
        }
        if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
            mode.brightness =
                map_percent_to_range(percent, mode.brightness_min, mode.brightness_max);
        }
        if let Some((r, g, b)) = parsed_rgb {
            if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let min_len = (mode.colors_min as usize).max(1);
                if mode.colors.len() < min_len {
                    mode.colors.resize(min_len, [r, g, b, 0]);
                } else {
                    for c in &mut mode.colors {
                        *c = [r, g, b, 0];
                    }
                }
            }
        }
        client.update_mode(id, mode_idx as i32, &mode)?;
        if let Some((r, g, b)) = parsed_rgb {
            if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0
                && mode.color_mode == MODE_COLORS_PER_LED
                && ctrl.num_leds > 0
            {
                client.update_leds(id, ctrl.num_leds, [r, g, b, 0])?;
            }
        }
        applied += 1;
    }

    if applied == 0 && !device_ids.is_empty() {
        return Err(SdkError::Logical(format!(
            "No targeted device supports mode \"{requested}\""
        )));
    }
    client.flush()?;
    Ok(())
}

fn apply_flash_sdk(
    client: &mut SdkClient,
    resolved: &ResolvedTargets,
    rgb: (u8, u8, u8),
    count: u8,
    duration_ms: u32,
    my_gen: u64,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let pre_snapshot = capture_all_snapshots_sdk(client)?;
    let pulses = count.clamp(1, 10) as usize;
    let half_ms = (duration_ms.clamp(150, 3000) / 2).max(60) as u64;
    let mut controllers: Vec<(u32, SdkController)> = Vec::new();
    for &id in &resolved.whole_devices {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        controllers.push((id, ctrl));
    }

    let mut interrupted = false;
    for _ in 0..pulses {
        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            interrupted = true;
            break;
        }
        for (id, ctrl) in &controllers {
            apply_set_color(client, *id, ctrl, rgb.0, rgb.1, rgb.2, false)?;
        }
        client.flush()?;
        thread::sleep(Duration::from_millis(half_ms));

        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            interrupted = true;
            break;
        }
        for (id, ctrl) in &controllers {
            apply_turn_off(client, *id, ctrl, false)?;
        }
        client.flush()?;
        thread::sleep(Duration::from_millis(half_ms));
    }

    if !interrupted {
        restore_snapshots_sdk(client, &pre_snapshot)?;
    }
    Ok(())
}

// ── Smooth Wallpaper Color Flow Animator ──────────────────────────────────────

const FLOW_ZONE_PHASE_OFFSET: f32 = 0.35;

#[derive(Clone, Debug)]
enum FlowSlot {
    PerLedDevice {
        device_id: u32,
        num_leds: usize,
    },
    PerLedZone {
        device_id: u32,
        zone_id: u32,
        num_leds: usize,
    },
    ModeSpecificDevice {
        device_id: u32,
        mode_idx: i32,
        mode_template: SdkMode,
    },
}

fn build_flow_keyframes(palette: &WallpaperPalette, percent: u8) -> Vec<(u8, u8, u8)> {
    let mut keys: Vec<(u8, u8, u8)> = palette
        .colors
        .iter()
        .map(|h| scale_hex_rgb(h, percent))
        .collect();
    if keys.is_empty() {
        keys.push(scale_hex_rgb(&palette.vibrant, percent));
    }
    if keys.len() == 1 {
        // Generate a subtle breathing/harmonizing transition loop for single-color wallpapers.
        let (r, g, b) = keys[0];
        let lift = |c: u8| ((c as f32 * 1.18).min(255.0)) as u8;
        let dim = |c: u8| ((c as f32 * 0.52).max(0.0)) as u8;
        keys.push((lift(r), lift(g), lift(b)));
        keys.push((dim(r), dim(g), dim(b)));
    }
    keys
}

/// Smoothly sample an RGB color along a cyclic keyframe list using cosine easing.
fn sample_flow_color(keyframes: &[(u8, u8, u8)], phase: f32) -> (u8, u8, u8) {
    let n = keyframes.len();
    if n == 0 {
        return (0, 0, 0);
    }
    if n == 1 {
        return keyframes[0];
    }
    let wrapped = phase.rem_euclid(n as f32);
    let idx = (wrapped.floor() as usize) % n;
    let next = (idx + 1) % n;
    let frac = wrapped - wrapped.floor();
    let ease = 0.5 - 0.5 * (std::f32::consts::PI * frac).cos();

    let (r0, g0, b0) = keyframes[idx];
    let (r1, g1, b1) = keyframes[next];
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * ease).round().clamp(0.0, 255.0) as u8;
    (lerp(r0, r1), lerp(g0, g1), lerp(b0, b1))
}

/// Prefer `Direct` mode for smooth real-time LED transitions (avoids flash/NVRAM writes on boards
/// that persist `Static`), falling back to `Custom`, `Static`, or any color-capable mode.
fn select_mode_for_direct_animation(ctrl: &SdkController) -> Option<usize> {
    let find_named_per_led = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_per_led(m))
    };

    if let Some(idx) = find_named_per_led("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named_per_led("Custom") {
        return Some(idx);
    }
    if let Some(idx) = find_named_per_led("Static") {
        return Some(idx);
    }
    if let Ok(active) = usize::try_from(ctrl.active_mode) {
        if ctrl.modes.get(active).is_some_and(mode_supports_per_led) {
            return Some(active);
        }
    }
    if let Some(idx) = ctrl.modes.iter().position(mode_supports_per_led) {
        return Some(idx);
    }
    select_mode_for_color(ctrl)
}

fn prepare_flow_slots_sdk(
    client: &mut SdkClient,
    target: &DeviceTarget,
    keyframes: &[(u8, u8, u8)],
    force_mode_update: bool,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<Vec<FlowSlot>, SdkError> {
    let resolved = resolve_targets(client, target)?;
    let mut slots: Vec<FlowSlot> = Vec::new();

    for id in resolved.whole_devices {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let mode_idx = select_mode_for_direct_animation(&ctrl);
        let can_per_led = mode_idx.is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

        if let Some(mi) = mode_idx {
            let mut mode = ctrl.modes[mi].clone();
            let mut brightness_adjusted = false;
            if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }
            if can_per_led {
                let need_switch = force_mode_update
                    || ctrl.active_mode != mi as i32
                    || mode.color_mode != MODE_COLORS_PER_LED
                    || brightness_adjusted;
                if need_switch {
                    mode.color_mode = MODE_COLORS_PER_LED;
                    client.update_mode(id, mi as i32, &mode)?;
                }
                let active_zones: Vec<(u32, usize)> = ctrl
                    .zones
                    .iter()
                    .enumerate()
                    .filter(|(_, z)| z.leds_count > 0)
                    .map(|(zi, z)| (zi as u32, z.leds_count as usize))
                    .collect();
                if active_zones.len() > 1 {
                    for (zid, count) in active_zones {
                        slots.push(FlowSlot::PerLedZone {
                            device_id: id,
                            zone_id: zid,
                            num_leds: count,
                        });
                    }
                } else if ctrl.num_leds > 0 {
                    slots.push(FlowSlot::PerLedDevice {
                        device_id: id,
                        num_leds: ctrl.num_leds,
                    });
                }
            } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
                if mode.colors_max > 0 {
                    color_count = color_count.min(mode.colors_max as usize);
                }
                mode.colors = vec![[0, 0, 0, 0]; color_count];
                slots.push(FlowSlot::ModeSpecificDevice {
                    device_id: id,
                    mode_idx: mi as i32,
                    mode_template: mode,
                });
            }
        } else if ctrl.num_leds > 0 {
            slots.push(FlowSlot::PerLedDevice {
                device_id: id,
                num_leds: ctrl.num_leds,
            });
        }
    }

    for (dev_id, zone_ids) in resolved.device_zones {
        let ctrl = client.request_controller_data(dev_id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
        let mode_idx = select_mode_for_direct_animation(&ctrl);
        let can_per_led = mode_idx.is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

        if let Some(mi) = mode_idx {
            let mut mode = ctrl.modes[mi].clone();
            let mut brightness_adjusted = false;
            if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }
            if can_per_led {
                let need_switch = force_mode_update
                    || ctrl.active_mode != mi as i32
                    || mode.color_mode != MODE_COLORS_PER_LED
                    || brightness_adjusted;
                if need_switch {
                    mode.color_mode = MODE_COLORS_PER_LED;
                    client.update_mode(dev_id, mi as i32, &mode)?;
                }
                for zid in zone_ids {
                    if let Some(z) = ctrl.zones.get(zid as usize) {
                        if z.leds_count > 0 {
                            slots.push(FlowSlot::PerLedZone {
                                device_id: dev_id,
                                zone_id: zid,
                                num_leds: z.leds_count as usize,
                            });
                        }
                    }
                }
            } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
                if mode.colors_max > 0 {
                    color_count = color_count.min(mode.colors_max as usize);
                }
                mode.colors = vec![[0, 0, 0, 0]; color_count];
                slots.push(FlowSlot::ModeSpecificDevice {
                    device_id: dev_id,
                    mode_idx: mi as i32,
                    mode_template: mode,
                });
            }
        }
    }

    // Apply initial frame immediately so the user sees instant feedback.
    let mut initial_state = vec![(None, None); slots.len()];
    render_flow_frame_sdk(client, &slots, keyframes, 0.0, &mut initial_state)?;
    Ok(slots)
}

fn render_flow_frame_sdk(
    client: &mut SdkClient,
    slots: &[FlowSlot],
    keyframes: &[(u8, u8, u8)],
    base_phase: f32,
    mode_specific_state: &mut [(Option<Instant>, Option<(u8, u8, u8)>)],
) -> Result<(), SdkError> {
    let now = Instant::now();
    let mut wrote_any = false;
    for (slot_idx, slot) in slots.iter().enumerate() {
        let phase = base_phase + (slot_idx as f32) * FLOW_ZONE_PHASE_OFFSET;
        let (r, g, b) = sample_flow_color(keyframes, phase);
        match slot {
            FlowSlot::PerLedDevice {
                device_id,
                num_leds,
            } => {
                client.update_leds(*device_id, *num_leds, [r, g, b, 0])?;
                wrote_any = true;
            }
            FlowSlot::PerLedZone {
                device_id,
                zone_id,
                num_leds,
            } => {
                client.update_zone_leds(*device_id, *zone_id, *num_leds, [r, g, b, 0])?;
                wrote_any = true;
            }
            FlowSlot::ModeSpecificDevice {
                device_id,
                mode_idx,
                mode_template,
            } => {
                // Throttle ModeSpecific UPDATE_MODE calls to <= 2 Hz and skip unchanged colors
                // to protect sensitive SMBus/EEPROM motherboard & RAM controllers.
                if let Some((last_time, last_rgb)) = mode_specific_state.get_mut(slot_idx) {
                    let too_soon = last_time
                        .is_some_and(|t| now.duration_since(t) < MODE_SPECIFIC_MIN_INTERVAL);
                    if too_soon || *last_rgb == Some((r, g, b)) {
                        continue;
                    }
                    *last_time = Some(now);
                    *last_rgb = Some((r, g, b));
                }
                let mut mode = mode_template.clone();
                for c in &mut mode.colors {
                    *c = [r, g, b, 0];
                }
                client.update_mode(*device_id, *mode_idx, &mode)?;
                wrote_any = true;
            }
        }
    }
    if wrote_any {
        client.flush()?;
    }
    Ok(())
}

fn start_wallpaper_flow(
    percent: u8,
    flow_speed_ms: u32,
    flow_fps: u8,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    let palette = wallpaper::current_wallpaper_palette()?;
    let keyframes = build_flow_keyframes(&palette, percent);
    let my_gen = FLOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let saved_sizes = config::load_zone_sizes();
    let fps = flow_fps.clamp(1, 60) as u64;
    let frame_interval = Duration::from_millis((1000 / fps).max(16));
    let seconds_per_color = flow_speed_ms.clamp(500, 30_000) as f32 / 1000.0;

    let slots = {
        let mut guard = backend()
            .lock()
            .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
        let mut flow_snapshot: Option<Vec<ControllerSnapshot>> = None;
        let flow_res = guard.with_reconnect(|client| {
            if flow_snapshot.is_none() {
                if let Ok(snaps) = capture_all_snapshots_sdk(client) {
                    flow_snapshot = Some(snaps);
                }
            }
            prepare_flow_slots_sdk(client, target, &keyframes, force_mode_update, &saved_sizes)
        });
        if flow_res.is_ok() {
            if let Some(snaps) = flow_snapshot {
                guard.last_snapshot = Some(snaps);
            }
        }
        match flow_res {
            Ok(slots) => slots,
            Err(sdk_err) => {
                if has_openrgb_binary() && sdk_err.starts_with("OpenRGB SDK unavailable") {
                    // Fallback to static palette/vibrant via CLI when SDK is unavailable.
                    return execute_action_cli(
                        &RgbAction::MatchWallpaper {
                            mode: WallpaperColorMode::Palette,
                            percent,
                            flow_speed_ms,
                            flow_fps,
                        },
                        target,
                    )
                    .map_err(|cli_err| format!("{cli_err} ({sdk_err})"));
                }
                return Err(sdk_err);
            }
        }
    };

    if slots.is_empty() {
        return Ok(());
    }

    FLOW_ACTIVE.store(true, Ordering::SeqCst);
    let _ = thread::Builder::new()
        .name("openrgb-flow".to_string())
        .spawn(move || {
            let start = Instant::now();
            let mut mode_specific_state = vec![(None, None); slots.len()];
            loop {
                thread::sleep(frame_interval);
                if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let elapsed = start.elapsed().as_secs_f32();
                let base_phase = elapsed / seconds_per_color;

                let frame_res = {
                    let Ok(mut guard) = backend().lock() else {
                        break;
                    };
                    if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
                        break;
                    }
                    guard.with_reconnect(|client| {
                        render_flow_frame_sdk(
                            client,
                            &slots,
                            &keyframes,
                            base_phase,
                            &mut mode_specific_state,
                        )
                    })
                };

                if frame_res.is_err() {
                    break;
                }
            }
            if FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
                FLOW_ACTIVE.store(false, Ordering::SeqCst);
            }
        });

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
            if let Some(&saved) = saved_sizes.get(&key) {
                if saved > 0 && saved >= z.leds_min && saved <= z.leds_max {
                    client.resize_zone(device_id, z_idx as u32, saved)?;
                    resized = true;
                }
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
        if let Some((id, n)) = controllers.iter().find(|(id, _)| *id == preferred_id) {
            if n.trim().eq_ignore_ascii_case(target_name) {
                return Some(*id);
            }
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
        if let Some(z) = ctrl.zones.get(preferred_zone_id as usize) {
            if z.name.trim().eq_ignore_ascii_case(target_name) {
                return preferred_zone_id;
            }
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
                    if let Some(resolved) = resolve_device_index(&names, id, Some(name)) {
                        if !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
                    }
                }
            } else {
                for name in device_names {
                    if let Some(resolved) = resolve_device_index(&names, u32::MAX, Some(name)) {
                        if !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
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

// ── Mode Selection & Application ─────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
struct SdkMode {
    name: String,
    value: i32,
    flags: u32,
    speed_min: u32,
    speed_max: u32,
    brightness_min: u32,
    brightness_max: u32,
    colors_min: u32,
    colors_max: u32,
    speed: u32,
    brightness: u32,
    direction: u32,
    color_mode: u32,
    colors: Vec<[u8; 4]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SdkZone {
    name: String,
    leds_min: u32,
    leds_max: u32,
    leds_count: u32,
}

#[derive(Clone, Debug)]
struct SdkController {
    name: String,
    active_mode: i32,
    modes: Vec<SdkMode>,
    zones: Vec<SdkZone>,
    num_leds: usize,
    led_colors: Vec<[u8; 4]>,
}

impl SdkController {
    fn into_rgb_device(self, id: u32) -> RgbDevice {
        let mut offset = 0usize;
        let zones = self
            .zones
            .into_iter()
            .enumerate()
            .map(|(z_idx, z)| {
                let count = z.leds_count as usize;
                let current_hex = if count > 0 && offset < self.led_colors.len() {
                    let end = (offset + count).min(self.led_colors.len());
                    let slice = &self.led_colors[offset..end];
                    let rep = slice
                        .iter()
                        .copied()
                        .find(|c| c[0] != 0 || c[1] != 0 || c[2] != 0)
                        .or_else(|| slice.first().copied());
                    rep.map(|[r, g, b, _]| format_rgb_hex(r, g, b))
                } else {
                    None
                };
                offset = offset.saturating_add(count);
                RgbZone {
                    id: z_idx as u32,
                    name: z.name,
                    leds_count: z.leds_count,
                    leds_min: z.leds_min,
                    leds_max: z.leds_max,
                    current_hex,
                }
            })
            .collect();

        RgbDevice {
            id,
            name: self.name,
            zones,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectedMode {
    NativeOff(usize),
    Color(usize),
}

fn mode_supports_color(mode: &SdkMode) -> bool {
    (mode.flags & (MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_MODE_SPECIFIC_COLOR)) != 0
}

fn mode_supports_per_led(mode: &SdkMode) -> bool {
    (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0
}

fn select_mode_for_color(ctrl: &SdkController) -> Option<usize> {
    let find_named = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_color(m))
    };

    // Prefer Static (hardware-backed solid color) -> Direct (instant per-LED) -> Custom -> active -> any color-capable mode
    if let Some(idx) = find_named("Static") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Custom") {
        return Some(idx);
    }
    if let Ok(active) = usize::try_from(ctrl.active_mode) {
        if ctrl.modes.get(active).is_some_and(mode_supports_color) {
            return Some(active);
        }
    }
    if let Some(idx) = ctrl.modes.iter().position(mode_supports_per_led) {
        return Some(idx);
    }
    ctrl.modes
        .iter()
        .position(|m| (m.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0)
}

/// Prefer a mode that supports per-LED colors so individual RGB headers/zones
/// can each have their own independent color.
fn select_mode_for_per_led_color(ctrl: &SdkController) -> Option<usize> {
    let find_named = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_per_led(m))
    };

    if let Some(idx) = find_named("Static") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Custom") {
        return Some(idx);
    }
    if let Ok(active) = usize::try_from(ctrl.active_mode) {
        if ctrl.modes.get(active).is_some_and(mode_supports_per_led) {
            return Some(active);
        }
    }
    if let Some(idx) = ctrl.modes.iter().position(mode_supports_per_led) {
        return Some(idx);
    }
    select_mode_for_color(ctrl)
}

fn select_mode_for_off(ctrl: &SdkController) -> Option<SelectedMode> {
    if let Some(idx) = ctrl
        .modes
        .iter()
        .position(|m| m.name.eq_ignore_ascii_case("Off"))
    {
        return Some(SelectedMode::NativeOff(idx));
    }
    select_mode_for_color(ctrl).map(SelectedMode::Color)
}

fn apply_turn_off(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    match select_mode_for_off(ctrl) {
        Some(SelectedMode::NativeOff(idx)) => {
            let mode = &ctrl.modes[idx];
            client.update_mode(device_id, idx as i32, mode)?;
            if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 && ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [0, 0, 0, 0])?;
            }
            Ok(())
        }
        Some(SelectedMode::Color(idx)) => {
            apply_color_with_mode(client, device_id, ctrl, idx, 0, 0, 0, false, force_mode_update)
        }
        None => {
            if ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [0, 0, 0, 0])?;
            }
            Ok(())
        }
    }
}

fn apply_set_color(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    r: u8,
    g: u8,
    b: u8,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    match select_mode_for_color(ctrl) {
        Some(idx) => {
            apply_color_with_mode(client, device_id, ctrl, idx, r, g, b, true, force_mode_update)
        }
        None => {
            if ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_zone_color(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    zone_id: u32,
    r: u8,
    g: u8,
    b: u8,
    ensure_nonzero_brightness: bool,
    force_mode_update: bool,
    error_on_zero_leds: bool,
    mode_already_synced: &mut bool,
) -> Result<(), SdkError> {
    let Some(zone) = ctrl.zones.get(zone_id as usize) else {
        return Err(SdkError::Logical(format!(
            "Zone #{zone_id} not found on device #{device_id} \"{}\" (has {} zone(s))",
            ctrl.name,
            ctrl.zones.len()
        )));
    };

    if zone.leds_count == 0 {
        if error_on_zero_leds {
            return Err(SdkError::Logical(format!(
                "Zone \"{}\" on {} has 0 LEDs configured — click \"Set Size\" on this zone to configure its LED count",
                zone.name, ctrl.name
            )));
        }
        return Ok(());
    }

    match select_mode_for_per_led_color(ctrl) {
        Some(mode_idx) => {
            let mut mode = ctrl.modes[mode_idx].clone();
            let mut brightness_adjusted = false;

            if ensure_nonzero_brightness
                && (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }

            if mode_supports_per_led(&mode) {
                if !*mode_already_synced {
                    let need_mode_switch = force_mode_update
                        || ctrl.active_mode != mode_idx as i32
                        || mode.color_mode != MODE_COLORS_PER_LED
                        || brightness_adjusted;
                    if need_mode_switch {
                        mode.color_mode = MODE_COLORS_PER_LED;
                        client.update_mode(device_id, mode_idx as i32, &mode)?;
                    }
                    *mode_already_synced = true;
                }
                client.update_zone_leds(device_id, zone_id, zone.leds_count as usize, [r, g, b, 0])
            } else {
                // Controller has no per-LED color support; fall back to mode-specific color.
                *mode_already_synced = true;
                apply_color_with_mode(
                    client,
                    device_id,
                    ctrl,
                    mode_idx,
                    r,
                    g,
                    b,
                    ensure_nonzero_brightness,
                    force_mode_update,
                )
            }
        }
        None => client.update_zone_leds(device_id, zone_id, zone.leds_count as usize, [r, g, b, 0]),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_color_with_mode(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    mode_idx: usize,
    r: u8,
    g: u8,
    b: u8,
    ensure_nonzero_brightness: bool,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    let mut mode = ctrl.modes[mode_idx].clone();
    let mut brightness_adjusted = false;

    if ensure_nonzero_brightness
        && (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
        && mode.brightness == 0
        && mode.brightness_max > 0
    {
        mode.brightness = mode.brightness_max;
        brightness_adjusted = true;
    }

    if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 {
        let need_mode_switch = force_mode_update
            || ctrl.active_mode != mode_idx as i32
            || mode.color_mode != MODE_COLORS_PER_LED
            || brightness_adjusted;
        if need_mode_switch {
            mode.color_mode = MODE_COLORS_PER_LED;
            client.update_mode(device_id, mode_idx as i32, &mode)?;
        }
        if ctrl.num_leds > 0 {
            client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
        }
        Ok(())
    } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
        mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
        let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
        if mode.colors_max > 0 {
            color_count = color_count.min(mode.colors_max as usize);
        }
        mode.colors = vec![[r, g, b, 0]; color_count];
        client.update_mode(device_id, mode_idx as i32, &mode)
    } else {
        if force_mode_update || ctrl.active_mode != mode_idx as i32 {
            client.update_mode(device_id, mode_idx as i32, &mode)?;
        }
        if ctrl.num_leds > 0 {
            client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
        }
        Ok(())
    }
}

// ── OpenRGB Binary TCP Protocol Client ───────────────────────────────────────

#[derive(Debug)]
enum SdkError {
    Io(io::Error),
    Logical(String),
}

impl From<io::Error> for SdkError {
    fn from(e: io::Error) -> Self {
        SdkError::Io(e)
    }
}

struct SdkClient {
    stream: TcpStream,
    protocol_version: u32,
}

fn connect_tcp(host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    let mut last_err = io::Error::new(io::ErrorKind::AddrNotAvailable, "no resolved address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(IO_READ_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IO_WRITE_TIMEOUT));
                return Ok(stream);
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

impl SdkClient {
    fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self, String> {
        let stream = connect_tcp(host, port, timeout)
            .map_err(|e| format!("TCP connect {host}:{port} failed: {e}"))?;

        let mut client = Self {
            stream,
            protocol_version: 0,
        };

        // Negotiate SDK protocol version
        client
            .send_packet(0, PKT_REQUEST_PROTOCOL_VERSION, &CLIENT_PROTOCOL_VERSION.to_le_bytes())
            .map_err(|e| format!("protocol version send failed: {e}"))?;
        let payload = client
            .recv_packet(PKT_REQUEST_PROTOCOL_VERSION)
            .map_err(|e| format!("protocol version recv failed: {e}"))?;
        if payload.len() < 4 {
            return Err("invalid protocol version response from OpenRGB server".into());
        }
        let server_ver = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        client.protocol_version = server_ver.min(CLIENT_PROTOCOL_VERSION);

        // Identify client name (fire-and-forget)
        let mut name_bytes = CLIENT_NAME.as_bytes().to_vec();
        name_bytes.push(0);
        client
            .send_packet(0, PKT_SET_CLIENT_NAME, &name_bytes)
            .map_err(|e| format!("set client name failed: {e}"))?;

        Ok(client)
    }

    fn send_packet(&mut self, device_idx: u32, packet_id: u32, payload: &[u8]) -> io::Result<()> {
        let mut hdr = [0u8; HEADER_LEN];
        hdr[0..4].copy_from_slice(HEADER_MAGIC);
        hdr[4..8].copy_from_slice(&device_idx.to_le_bytes());
        hdr[8..12].copy_from_slice(&packet_id.to_le_bytes());
        hdr[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());

        self.stream.write_all(&hdr)?;
        if !payload.is_empty() {
            self.stream.write_all(payload)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }

    fn recv_packet(&mut self, expected_id: u32) -> io::Result<Vec<u8>> {
        loop {
            let mut hdr = [0u8; HEADER_LEN];
            self.stream.read_exact(&mut hdr)?;
            if &hdr[0..4] != HEADER_MAGIC {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid OpenRGB packet magic",
                ));
            }
            let pkt_id = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
            let data_len = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
            let mut payload = vec![0u8; data_len];
            if data_len > 0 {
                self.stream.read_exact(&mut payload)?;
            }
            // Server pushes unsolicited DEVICE_LIST_UPDATED (100) notifications; skip them.
            if pkt_id == PKT_DEVICE_LIST_UPDATED {
                continue;
            }
            if pkt_id != expected_id {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected OpenRGB packet id {pkt_id} (expected {expected_id})"),
                ));
            }
            return Ok(payload);
        }
    }

    fn request_controller_count(&mut self) -> Result<u32, SdkError> {
        self.send_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[])?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_CONTROLLER_COUNT)?;
        if payload.len() < 4 {
            return Err(SdkError::Logical("truncated controller count response".into()));
        }
        Ok(u32::from_le_bytes([
            payload[0], payload[1], payload[2], payload[3],
        ]))
    }

    fn request_controller_data(&mut self, device_idx: u32) -> Result<SdkController, SdkError> {
        let req = if self.protocol_version >= 1 {
            self.protocol_version.to_le_bytes().to_vec()
        } else {
            Vec::new()
        };
        self.send_packet(device_idx, PKT_REQUEST_CONTROLLER_DATA, &req)?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_CONTROLLER_DATA)?;
        parse_controller_data(&payload, self.protocol_version)
            .map_err(|e| SdkError::Logical(format!("Failed to parse controller #{device_idx}: {e}")))
    }

    fn request_profile_list(&mut self) -> Result<Vec<String>, SdkError> {
        if self.protocol_version < 2 {
            return Ok(Vec::new());
        }
        self.send_packet(0, PKT_REQUEST_PROFILE_LIST, &[])?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_PROFILE_LIST)?;
        parse_profile_list_packet(&payload)
            .map_err(|e| SdkError::Logical(format!("Failed to parse profile list: {e}")))
    }

    fn load_profile(&mut self, name: &str) -> Result<(), SdkError> {
        let mut payload = name.as_bytes().to_vec();
        payload.push(0);
        self.send_packet(0, PKT_REQUEST_LOAD_PROFILE, &payload)?;
        self.flush()?;
        Ok(())
    }

    fn update_mode(&mut self, device_idx: u32, mode_idx: i32, mode: &SdkMode) -> Result<(), SdkError> {
        let payload = encode_update_mode_payload(mode_idx, mode, self.protocol_version);
        self.send_packet(device_idx, PKT_UPDATE_MODE, &payload)?;
        Ok(())
    }

    fn update_leds(&mut self, device_idx: u32, num_leds: usize, color: [u8; 4]) -> Result<(), SdkError> {
        let payload = encode_update_leds_payload(num_leds, color);
        self.send_packet(device_idx, PKT_UPDATE_LEDS, &payload)?;
        Ok(())
    }

    fn update_leds_slice(&mut self, device_idx: u32, colors: &[[u8; 4]]) -> Result<(), SdkError> {
        let payload = encode_update_leds_slice_payload(colors);
        self.send_packet(device_idx, PKT_UPDATE_LEDS, &payload)?;
        Ok(())
    }

    fn update_zone_leds(
        &mut self,
        device_idx: u32,
        zone_idx: u32,
        num_leds: usize,
        color: [u8; 4],
    ) -> Result<(), SdkError> {
        let payload = encode_update_zone_leds_payload(zone_idx, num_leds, color);
        self.send_packet(device_idx, PKT_UPDATE_ZONE_LEDS, &payload)?;
        Ok(())
    }

    fn resize_zone(
        &mut self,
        device_idx: u32,
        zone_idx: u32,
        new_size: u32,
    ) -> Result<(), SdkError> {
        let payload = encode_resize_zone_payload(zone_idx, new_size);
        self.send_packet(device_idx, PKT_RESIZE_ZONE, &payload)?;
        Ok(())
    }
}

// ── Binary Serialization / Deserialization Helpers ───────────────────────────

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "offset overflow".to_string())?;
        if end > self.buf.len() {
            return Err(format!(
                "unexpected EOF at {} (need {len}, len {})",
                self.pos,
                self.buf.len()
            ));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_string(&mut self) -> Result<String, String> {
        let len = self.read_u16()? as usize;
        let raw = self.read_bytes(len)?;
        let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
        Ok(String::from_utf8_lossy(trimmed).into_owned())
    }
}

fn parse_controller_data(buf: &[u8], protocol_ver: u32) -> Result<SdkController, String> {
    let mut c = Cursor::new(buf);
    let _data_size = c.read_u32()?;
    let _device_type = c.read_i32()?;
    let name = c.read_string()?;
    if protocol_ver >= 1 {
        let _vendor = c.read_string()?;
    }
    let _description = c.read_string()?;
    let _version = c.read_string()?;
    let _serial = c.read_string()?;
    let _location = c.read_string()?;

    let num_modes = c.read_u16()? as usize;
    let active_mode = c.read_i32()?;

    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        let m_name = c.read_string()?;
        let value = c.read_i32()?;
        let flags = c.read_u32()?;
        let speed_min = c.read_u32()?;
        let speed_max = c.read_u32()?;
        let (brightness_min, brightness_max) = if protocol_ver >= 3 {
            (c.read_u32()?, c.read_u32()?)
        } else {
            (0, 0)
        };
        let colors_min = c.read_u32()?;
        let colors_max = c.read_u32()?;
        let speed = c.read_u32()?;
        let brightness = if protocol_ver >= 3 { c.read_u32()? } else { 0 };
        let direction = c.read_u32()?;
        let color_mode = c.read_u32()?;
        let num_colors = c.read_u16()? as usize;
        let mut colors = Vec::with_capacity(num_colors);
        for _ in 0..num_colors {
            let rgba = c.read_bytes(4)?;
            colors.push([rgba[0], rgba[1], rgba[2], rgba[3]]);
        }
        modes.push(SdkMode {
            name: m_name,
            value,
            flags,
            speed_min,
            speed_max,
            brightness_min,
            brightness_max,
            colors_min,
            colors_max,
            speed,
            brightness,
            direction,
            color_mode,
            colors,
        });
    }

    let num_zones = c.read_u16()? as usize;
    let mut zones = Vec::with_capacity(num_zones);
    for _ in 0..num_zones {
        let z_name = c.read_string()?;
        let _z_type = c.read_i32()?;
        let leds_min = c.read_u32()?;
        let leds_max = c.read_u32()?;
        let leds_count = c.read_u32()?;
        let matrix_len = c.read_u16()? as usize;
        let _matrix = c.read_bytes(matrix_len)?;
        if protocol_ver >= 4 {
            let num_segments = c.read_u16()? as usize;
            for _ in 0..num_segments {
                let _s_name = c.read_string()?;
                let _s_type = c.read_i32()?;
                let _start_idx = c.read_u32()?;
                let _s_leds = c.read_u32()?;
            }
        }
        zones.push(SdkZone {
            name: z_name,
            leds_min,
            leds_max,
            leds_count,
        });
    }

    let num_leds = c.read_u16()? as usize;
    let mut led_colors = Vec::new();
    if c.remaining() > 0 {
        let mut leds_ok = true;
        for _ in 0..num_leds {
            if c.read_string().is_err() || c.read_u32().is_err() {
                leds_ok = false;
                break;
            }
        }
        if leds_ok && c.remaining() >= 2 {
            if let Ok(num_colors) = c.read_u16() {
                let count = num_colors as usize;
                led_colors.reserve(count);
                for _ in 0..count {
                    match c.read_bytes(4) {
                        Ok(rgba) => led_colors.push([rgba[0], rgba[1], rgba[2], rgba[3]]),
                        Err(_) => break,
                    }
                }
            }
        }
    }

    Ok(SdkController {
        name,
        active_mode,
        modes,
        zones,
        num_leds,
        led_colors,
    })
}

fn parse_profile_list_packet(buf: &[u8]) -> Result<Vec<String>, String> {
    let mut c = Cursor::new(buf);
    let _data_size = c.read_u32()?;
    let count = c.read_u16()? as usize;
    let mut profiles = Vec::with_capacity(count);
    for _ in 0..count {
        let name = c.read_string()?;
        if !name.is_empty() {
            profiles.push(name);
        }
    }
    Ok(profiles)
}

fn encode_update_mode_payload(mode_idx: i32, mode: &SdkMode, protocol_ver: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(96 + mode.name.len() + mode.colors.len() * 4);
    out.extend_from_slice(&0u32.to_le_bytes()); // data_size placeholder
    out.extend_from_slice(&mode_idx.to_le_bytes());

    let name_bytes = mode.name.as_bytes();
    let name_len = (name_bytes.len() + 1) as u16;
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(name_bytes);
    out.push(0);

    out.extend_from_slice(&mode.value.to_le_bytes());
    out.extend_from_slice(&mode.flags.to_le_bytes());
    out.extend_from_slice(&mode.speed_min.to_le_bytes());
    out.extend_from_slice(&mode.speed_max.to_le_bytes());
    if protocol_ver >= 3 {
        out.extend_from_slice(&mode.brightness_min.to_le_bytes());
        out.extend_from_slice(&mode.brightness_max.to_le_bytes());
    }
    out.extend_from_slice(&mode.colors_min.to_le_bytes());
    out.extend_from_slice(&mode.colors_max.to_le_bytes());
    out.extend_from_slice(&mode.speed.to_le_bytes());
    if protocol_ver >= 3 {
        out.extend_from_slice(&mode.brightness.to_le_bytes());
    }
    out.extend_from_slice(&mode.direction.to_le_bytes());
    out.extend_from_slice(&mode.color_mode.to_le_bytes());
    out.extend_from_slice(&(mode.colors.len() as u16).to_le_bytes());
    for color in &mode.colors {
        out.extend_from_slice(color);
    }

    let total_len = out.len() as u32;
    out[0..4].copy_from_slice(&total_len.to_le_bytes());
    out
}

fn encode_update_leds_slice_payload(colors: &[[u8; 4]]) -> Vec<u8> {
    let count = colors.len().min(u16::MAX as usize);
    let total_len = (4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for color in &colors[..count] {
        out.extend_from_slice(color);
    }
    out
}

fn encode_update_leds_payload(num_leds: usize, color: [u8; 4]) -> Vec<u8> {
    let count = num_leds.min(u16::MAX as usize);
    let total_len = (4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for _ in 0..count {
        out.extend_from_slice(&color);
    }
    out
}

fn encode_update_zone_leds_payload(zone_idx: u32, num_leds: usize, color: [u8; 4]) -> Vec<u8> {
    let count = num_leds.min(u16::MAX as usize);
    let total_len = (4 + 4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&zone_idx.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for _ in 0..count {
        out.extend_from_slice(&color);
    }
    out
}

fn encode_resize_zone_payload(zone_idx: u32, new_size: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&(zone_idx as i32).to_le_bytes());
    out[4..8].copy_from_slice(&(new_size as i32).to_le_bytes());
    out
}

// ── CLI Fallback (only used if SDK server is completely unavailable) ─────────

fn resize_zone_cli(device_id: u32, zone_id: u32, new_size: u32) -> Result<(), String> {
    let output = Command::new("openrgb")
        .args([
            "--noautoconnect",
            "--device",
            &device_id.to_string(),
            "--zone",
            &zone_id.to_string(),
            "--size",
            &new_size.to_string(),
        ])
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exited with status {}", output.status)
        };
        Err(format!("OpenRGB resize error: {detail}"))
    }
}

fn format_scaled_hex(hex: &str, percent: u8) -> String {
    if let Some((r, g, b)) = parse_hex_rgb(hex) {
        if percent >= 100 {
            format_rgb_hex(r, g, b)
        } else {
            let (sr, sg, sb) = scale_rgb_brightness(r, g, b, percent);
            format_rgb_hex(sr, sg, sb)
        }
    } else {
        hex.trim().trim_start_matches('#').to_uppercase()
    }
}

fn execute_action_cli(action: &RgbAction, target: &DeviceTarget) -> Result<(), String> {
    if matches!(action, RgbAction::RestorePrevious) {
        return Err("Restore Previous State requires the OpenRGB SDK server".into());
    }
    if matches!(action, RgbAction::Flash { .. }) {
        return Err("Flash notification action requires the OpenRGB SDK server".into());
    }
    if let RgbAction::MatchWallpaper { mode, percent, .. } = action {
        let palette = wallpaper::current_wallpaper_palette()?;
        if *mode == WallpaperColorMode::Palette {
            if let DeviceTarget::Specific { ids, zones, .. } = target {
                let mut assignments = Vec::new();
                let mut idx = 0usize;
                for &dev_id in ids {
                    assignments.push(ZoneColorAssignment {
                        device_id: dev_id,
                        zone_id: None,
                        hex: palette.palette_color_at(idx).to_string(),
                        percent: *percent,
                        turn_off: false,
                        device_name: None,
                        zone_name: None,
                    });
                    idx += 1;
                }
                for z in zones {
                    if ids.contains(&z.device_id) {
                        continue;
                    }
                    assignments.push(ZoneColorAssignment {
                        device_id: z.device_id,
                        zone_id: Some(z.zone_id),
                        hex: palette.palette_color_at(idx).to_string(),
                        percent: *percent,
                        turn_off: false,
                        device_name: None,
                        zone_name: None,
                    });
                    idx += 1;
                }
                if !assignments.is_empty() {
                    return execute_action_cli(
                        &RgbAction::SetZoneColors { assignments },
                        &DeviceTarget::All,
                    );
                }
            }
        }
        return execute_action_cli(
            &RgbAction::SetColor {
                hex: palette.color_for_mode(*mode).to_string(),
                percent: *percent,
                transition_ms: 0,
            },
            target,
        );
    }

    let mut cmd = Command::new("openrgb");
    cmd.arg("--noautoconnect");

    if let RgbAction::SetZoneColors { assignments } = action {
        if assignments.is_empty() {
            return Err("Add at least one device or zone color assignment".into());
        }
        for ZoneColorAssignment {
            device_id,
            zone_id,
            hex,
            percent,
            turn_off,
            ..
        } in assignments
        {
            cmd.args(["--device", &device_id.to_string()]);
            if let Some(z) = zone_id {
                cmd.args(["--zone", &z.to_string()]);
                let color_hex = if *turn_off {
                    "000000".to_string()
                } else {
                    format_scaled_hex(hex, *percent)
                };
                cmd.args(["-m", "Static", "-c", &color_hex]);
            } else if *turn_off {
                cmd.args(["-m", "Off"]);
            } else {
                let color_hex = format_scaled_hex(hex, *percent);
                cmd.args(["-m", "Static", "-c", &color_hex]);
            }
        }
    } else {
        let args = action_to_args(action);
        match target {
            DeviceTarget::All => {
                cmd.args(&args);
            }
            DeviceTarget::Specific { ids, zones, .. } => {
                if matches!(action, RgbAction::LoadProfile { .. })
                    || (ids.is_empty() && zones.is_empty())
                {
                    cmd.args(&args);
                } else {
                    for id in ids {
                        cmd.args(["--device", &id.to_string()]);
                        cmd.args(&args);
                    }
                    for z in zones {
                        if ids.contains(&z.device_id) {
                            continue;
                        }
                        cmd.args([
                            "--device",
                            &z.device_id.to_string(),
                            "--zone",
                            &z.zone_id.to_string(),
                        ]);
                        match action {
                            // Never switch the whole controller to `-m Off` when targeting a single zone.
                            RgbAction::TurnOff => {
                                cmd.args(["-m", "Static", "-c", "000000"]);
                            }
                            _ => {
                                cmd.args(&args);
                            }
                        }
                    }
                }
            }
        }
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exited with status {}", output.status)
        };
        Err(format!("OpenRGB error: {detail}"))
    }
}

fn refresh_devices_cli() -> Result<Vec<RgbDevice>, String> {
    let output = Command::new("openrgb")
        .args(["--noautoconnect", "--list-devices"])
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty() {
            return Err(format!("OpenRGB device scan failed: {stderr}"));
        }
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_devices_output(&stdout))
}

fn refresh_profiles_cli() -> Result<Vec<String>, String> {
    let output = Command::new("openrgb")
        .args(["--noautoconnect", "--list-profiles"])
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty() {
            return Err(format!("OpenRGB profile scan failed: {stderr}"));
        }
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_profiles_output(&stdout))
}

fn parse_devices_output(stdout: &str) -> Vec<RgbDevice> {
    let mut devices: Vec<RgbDevice> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(zones_str) = trimmed.strip_prefix("Zones:") {
            if let Some(last_dev) = devices.last_mut() {
                for (z_idx, raw) in zones_str.split(',').enumerate() {
                    let z_name = raw.trim().trim_matches('\'').trim().to_string();
                    if !z_name.is_empty() {
                        last_dev.zones.push(RgbZone {
                            id: z_idx as u32,
                            name: z_name,
                            leds_count: 0,
                            leds_min: 0,
                            leds_max: 0,
                            current_hex: None,
                        });
                    }
                }
            }
            continue;
        }
        if let Some(colon) = trimmed.find(": ") {
            let idx_str = &trimmed[..colon];
            if let Ok(id) = idx_str.trim().parse::<u32>() {
                let name = trimmed[colon + 2..].trim().to_string();
                if !name.is_empty() {
                    devices.push(RgbDevice {
                        id,
                        name,
                        zones: Vec::new(),
                    });
                }
            }
        }
    }
    devices
}

fn parse_profiles_output(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn action_to_args(action: &RgbAction) -> Vec<String> {
    match action {
        RgbAction::TurnOff => vec!["-m".to_string(), "Off".to_string()],
        RgbAction::SetColor { hex, percent, .. } => {
            let scaled_hex = format_scaled_hex(hex, *percent);
            vec![
                "-m".to_string(),
                "Static".to_string(),
                "-c".to_string(),
                scaled_hex,
            ]
        }
        RgbAction::SetZoneColors { .. }
        | RgbAction::MatchWallpaper { .. }
        | RgbAction::RestorePrevious
        | RgbAction::Flash { .. } => Vec::new(),
        RgbAction::SetMode {
            mode_name,
            hex,
            percent,
            ..
        } => {
            let mut args = vec!["-m".to_string(), mode_name.clone()];
            if let Some(h) = hex.as_deref().filter(|s| !s.trim().is_empty()) {
                args.push("-c".to_string());
                args.push(format_scaled_hex(h, *percent));
            }
            args
        }
        RgbAction::LoadProfile { name } => vec!["-p".to_string(), name.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_device_and_zone_by_name_when_indices_shift() {
        let ctrls = vec![
            (0, "Corsair RAM".to_string()),
            (1, "MSI Motherboard".to_string()),
            (2, "Corsair RAM".to_string()),
        ];
        // Preferred ID matches name -> stays at 2 (distinguishes duplicate models)
        assert_eq!(resolve_device_index(&ctrls, 2, Some("Corsair RAM")), Some(2));
        // Preferred ID shifted from 0 to 1 -> resolves by name to 1
        assert_eq!(
            resolve_device_index(&ctrls, 0, Some("msi motherboard")),
            Some(1)
        );
        // Unknown name -> falls back to preferred ID if in range
        assert_eq!(resolve_device_index(&ctrls, 1, Some("Removed Device")), Some(1));

        let ctrl = SdkController {
            name: "MSI".into(),
            active_mode: 0,
            modes: vec![],
            zones: vec![
                SdkZone {
                    name: "JRGB1".into(),
                    leds_min: 1,
                    leds_max: 1,
                    leds_count: 1,
                },
                SdkZone {
                    name: "JARGB_V2_1".into(),
                    leds_min: 0,
                    leds_max: 240,
                    leds_count: 12,
                },
            ],
            num_leds: 13,
            led_colors: vec![],
        };
        assert_eq!(resolve_zone_index(&ctrl, 0, Some("JARGB_V2_1")), 1);
        assert_eq!(resolve_zone_index(&ctrl, 1, Some("Missing")), 1);

        let payload = encode_update_leds_slice_payload(&[[1, 2, 3, 0], [4, 5, 6, 0]]);
        assert_eq!(payload.len(), 4 + 2 + 8);
    }

    fn make_mode(name: &str, flags: u32, color_mode: u32) -> SdkMode {
        SdkMode {
            name: name.to_string(),
            value: 0,
            flags,
            speed_min: 0,
            speed_max: 0,
            brightness_min: 0,
            brightness_max: 100,
            colors_min: 0,
            colors_max: 0,
            speed: 0,
            brightness: 100,
            direction: 0,
            color_mode,
            colors: Vec::new(),
        }
    }

    #[test]
    fn action_to_args_scales_brightness_safely() {
        let args = action_to_args(&RgbAction::SetColor {
            hex: "FF8040".into(),
            percent: 50,
            transition_ms: 0,
        });
        assert_eq!(args, vec!["-m", "Static", "-c", "7F4020"]);

        let args_turnoff = action_to_args(&RgbAction::TurnOff);
        assert_eq!(args_turnoff, vec!["-m", "Off"]);

        let args_profile = action_to_args(&RgbAction::LoadProfile {
            name: "Gaming".into(),
        });
        assert_eq!(args_profile, vec!["-p", "Gaming"]);

        let args_mode = action_to_args(&RgbAction::SetMode {
            mode_name: "Breathing".into(),
            hex: Some("FF0000".into()),
            percent: 100,
            speed: Some(50),
        });
        assert_eq!(args_mode, vec!["-m", "Breathing", "-c", "FF0000"]);

        let args_short = action_to_args(&RgbAction::SetColor {
            hex: "abc".into(),
            percent: 50,
            transition_ms: 0,
        });
        assert_eq!(args_short, vec!["-m", "Static", "-c", "ABC"]);
    }

    #[test]
    fn parses_openrgb_device_and_profile_output() {
        let dev_out = "\
Attempting to connect to local OpenRGB server.
0: Corsair Vengeance RGB DDR5
  Zones: 'DRAM'
1: Palit GeForce RTX 5070 Ti GamingPro-S
  Type: GPU
2: MSI PRO Z790-A MAX WIFI (MS-7E07)
  Zones: 'JRGB1', 'JARGB_V2_1', 'JARGB_V2_2', 'Onboard LEDs'
";
        let devices = parse_devices_output(dev_out);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].id, 0);
        assert_eq!(devices[0].name, "Corsair Vengeance RGB DDR5");
        assert_eq!(devices[0].zones.len(), 1);
        assert_eq!(devices[0].zones[0].name, "DRAM");
        assert_eq!(devices[2].id, 2);
        assert_eq!(devices[2].zones.len(), 4);
        assert_eq!(devices[2].zones[1].name, "JARGB_V2_1");
        assert_eq!(devices[2].zones[3].id, 3);

        let prof_out = "Gaming\n\nNightMode\n  Work  \n";
        let profiles = parse_profiles_output(prof_out);
        assert_eq!(profiles, vec!["Gaming", "NightMode", "Work"]);
    }

    #[test]
    fn selects_modes_across_real_controller_types() {
        // Corsair RAM: Direct + Custom (no Static, no Off)
        let corsair = SdkController {
            name: "Corsair Vengeance RGB DDR5".into(),
            active_mode: 0,
            modes: vec![
                make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
                make_mode("Custom", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            ],
            zones: Vec::new(),
            num_leds: 10,
            led_colors: Vec::new(),
        };
        assert_eq!(select_mode_for_color(&corsair), Some(0));
        assert_eq!(select_mode_for_off(&corsair), Some(SelectedMode::Color(0)));

        // Palit GPU: Off + Direct (no Static)
        let palit = SdkController {
            name: "Palit RTX 5070 Ti".into(),
            active_mode: 0,
            modes: vec![
                make_mode("Off", 0, 0),
                make_mode(
                    "Direct",
                    MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                    MODE_COLORS_PER_LED,
                ),
            ],
            zones: Vec::new(),
            num_leds: 1,
            led_colors: Vec::new(),
        };
        assert_eq!(select_mode_for_color(&palit), Some(1));
        assert_eq!(
            select_mode_for_off(&palit),
            Some(SelectedMode::NativeOff(0))
        );

        // MSI Motherboard: Direct + Static (no Off)
        let msi = SdkController {
            name: "MSI PRO Z790-A".into(),
            active_mode: 1,
            modes: vec![
                make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
                make_mode(
                    "Static",
                    MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                    MODE_COLORS_PER_LED,
                ),
            ],
            zones: Vec::new(),
            num_leds: 1,
            led_colors: Vec::new(),
        };
        assert_eq!(select_mode_for_color(&msi), Some(1));
        assert_eq!(select_mode_for_off(&msi), Some(SelectedMode::Color(1)));

        // Controller where Static is mode-specific only, Direct is per-LED:
        // per-LED zone selection must prefer Direct over mode-specific Static.
        let split_modes = SdkController {
            name: "Mixed Controller".into(),
            active_mode: 0,
            modes: vec![
                make_mode(
                    "Static",
                    MODE_FLAG_HAS_MODE_SPECIFIC_COLOR,
                    MODE_COLORS_MODE_SPECIFIC,
                ),
                make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            ],
            zones: Vec::new(),
            num_leds: 6,
            led_colors: Vec::new(),
        };
        assert_eq!(select_mode_for_color(&split_modes), Some(0));
        assert_eq!(select_mode_for_per_led_color(&split_modes), Some(1));
    }

    #[test]
    fn encodes_update_leds_zone_leds_and_mode_payloads_with_exact_lengths() {
        let leds = encode_update_leds_payload(3, [0xEF, 0x44, 0x44, 0x00]);
        assert_eq!(leds.len(), 4 + 2 + 12);
        assert_eq!(u32::from_le_bytes(leds[0..4].try_into().unwrap()), 18);
        assert_eq!(u16::from_le_bytes(leds[4..6].try_into().unwrap()), 3);
        assert_eq!(&leds[6..10], &[0xEF, 0x44, 0x44, 0x00]);

        let zleds = encode_update_zone_leds_payload(2, 4, [0x06, 0xB6, 0xD4, 0x00]);
        assert_eq!(zleds.len(), 4 + 4 + 2 + 16);
        assert_eq!(u32::from_le_bytes(zleds[0..4].try_into().unwrap()), 26);
        assert_eq!(u32::from_le_bytes(zleds[4..8].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(zleds[8..10].try_into().unwrap()), 4);
        assert_eq!(&zleds[10..14], &[0x06, 0xB6, 0xD4, 0x00]);
        assert_eq!(&zleds[22..26], &[0x06, 0xB6, 0xD4, 0x00]);

        let mode = make_mode("Static", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED);
        let mode_payload = encode_update_mode_payload(1, &mode, 4);
        let declared = u32::from_le_bytes(mode_payload[0..4].try_into().unwrap()) as usize;
        assert_eq!(declared, mode_payload.len());
        assert_eq!(i32::from_le_bytes(mode_payload[4..8].try_into().unwrap()), 1);
    }

    #[test]
    fn parses_profile_list_binary_packet() {
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&0u32.to_le_bytes());
        pkt.extend_from_slice(&2u16.to_le_bytes());
        for name in ["Gaming", "Night"] {
            let len = (name.len() + 1) as u16;
            pkt.extend_from_slice(&len.to_le_bytes());
            pkt.extend_from_slice(name.as_bytes());
            pkt.push(0);
        }
        let len = pkt.len() as u32;
        pkt[0..4].copy_from_slice(&len.to_le_bytes());

        let parsed = parse_profile_list_packet(&pkt).expect("parse profiles");
        assert_eq!(parsed, vec!["Gaming", "Night"]);
    }

    fn encode_test_string(out: &mut Vec<u8>, s: &str) {
        let len = (s.len() + 1) as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    fn encode_test_controller_v4(
        name: &str,
        active_mode: i32,
        modes: &[SdkMode],
        num_leds: u16,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0u32.to_le_bytes()); // data_size
        out.extend_from_slice(&0i32.to_le_bytes()); // device_type
        encode_test_string(&mut out, name);
        encode_test_string(&mut out, "Vendor");
        encode_test_string(&mut out, "Desc");
        encode_test_string(&mut out, "1.0");
        encode_test_string(&mut out, "SN");
        encode_test_string(&mut out, "I2C");
        out.extend_from_slice(&(modes.len() as u16).to_le_bytes());
        out.extend_from_slice(&active_mode.to_le_bytes());
        for m in modes {
            encode_test_string(&mut out, &m.name);
            out.extend_from_slice(&m.value.to_le_bytes());
            out.extend_from_slice(&m.flags.to_le_bytes());
            out.extend_from_slice(&m.speed_min.to_le_bytes());
            out.extend_from_slice(&m.speed_max.to_le_bytes());
            out.extend_from_slice(&m.brightness_min.to_le_bytes());
            out.extend_from_slice(&m.brightness_max.to_le_bytes());
            out.extend_from_slice(&m.colors_min.to_le_bytes());
            out.extend_from_slice(&m.colors_max.to_le_bytes());
            out.extend_from_slice(&m.speed.to_le_bytes());
            out.extend_from_slice(&m.brightness.to_le_bytes());
            out.extend_from_slice(&m.direction.to_le_bytes());
            out.extend_from_slice(&m.color_mode.to_le_bytes());
            out.extend_from_slice(&(m.colors.len() as u16).to_le_bytes());
            for c in &m.colors {
                out.extend_from_slice(c);
            }
        }
        // 1 zone with 1 v4 segment
        out.extend_from_slice(&1u16.to_le_bytes());
        encode_test_string(&mut out, "Main");
        out.extend_from_slice(&0i32.to_le_bytes()); // zone_type
        out.extend_from_slice(&(num_leds as u32).to_le_bytes());
        out.extend_from_slice(&(num_leds as u32).to_le_bytes());
        out.extend_from_slice(&(num_leds as u32).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // matrix_len
        out.extend_from_slice(&1u16.to_le_bytes()); // num_segments (v4)
        encode_test_string(&mut out, "Seg0");
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(num_leds as u32).to_le_bytes());
        // num_leds
        out.extend_from_slice(&num_leds.to_le_bytes());
        let len = out.len() as u32;
        out[0..4].copy_from_slice(&len.to_le_bytes());
        out
    }

    #[test]
    fn sdk_client_roundtrip_and_unsolicited_update_handling() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().unwrap().port();

        let server_thread = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut received_packets: Vec<(u32, u32, Vec<u8>)> = Vec::new();

            let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
                let mut hdr = [0u8; HEADER_LEN];
                s.read_exact(&mut hdr)?;
                assert_eq!(&hdr[0..4], HEADER_MAGIC);
                let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
                let mut body = vec![0u8; len];
                if len > 0 {
                    s.read_exact(&mut body)?;
                }
                Ok((dev, pid, body))
            };

            let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
                let mut hdr = [0u8; HEADER_LEN];
                hdr[0..4].copy_from_slice(HEADER_MAGIC);
                hdr[4..8].copy_from_slice(&dev.to_le_bytes());
                hdr[8..12].copy_from_slice(&pid.to_le_bytes());
                hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
                s.write_all(&hdr).unwrap();
                s.write_all(body).unwrap();
            };

            let ctrl0 = encode_test_controller_v4(
                "Mock RAM",
                0,
                &[make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED)],
                4,
            );
            let ctrl1 = encode_test_controller_v4(
                "Mock GPU",
                0,
                &[
                    make_mode("Off", 0, 0),
                    make_mode(
                        "Direct",
                        MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                        MODE_COLORS_PER_LED,
                    ),
                ],
                1,
            );

            while let Ok((dev, pid, body)) = read_one(&mut sock) {
                received_packets.push((dev, pid, body));
                match pid {
                    PKT_REQUEST_PROTOCOL_VERSION => {
                        send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &6u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_COUNT => {
                        // Inject an unsolicited DEVICE_LIST_UPDATED before replying!
                        send_one(&mut sock, 0, PKT_DEVICE_LIST_UPDATED, &[]);
                        send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &2u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_DATA => {
                        let resp = if dev == 0 { &ctrl0 } else { &ctrl1 };
                        send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, resp);
                    }
                    _ => {}
                }
            }
            received_packets
        });

        let mut client =
            SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
        assert_eq!(client.protocol_version, 4);
        assert_eq!(client.request_controller_count().unwrap(), 2);

        // TurnOff device 0 (Direct-only, already in Direct) -> skips UPDATE_MODE, sends UPDATE_LEDS black
        let c0 = client.request_controller_data(0).unwrap();
        assert_eq!(c0.name, "Mock RAM");
        assert_eq!(c0.num_leds, 4);
        apply_turn_off(&mut client, 0, &c0, false).unwrap();

        // SetColor device 1 (currently Off -> must switch to Direct mode 1 then UPDATE_LEDS)
        let c1 = client.request_controller_data(1).unwrap();
        assert_eq!(c1.name, "Mock GPU");
        apply_set_color(&mut client, 1, &c1, 0xEF, 0x44, 0x44, false).unwrap();
        client.flush().unwrap();
        drop(client);

        let packets = server_thread.join().unwrap();
        let ops: Vec<(u32, u32)> = packets.iter().map(|(d, p, _)| (*d, *p)).collect();
        // Device 0 TurnOff should NOT emit UPDATE_MODE (already Direct), only UPDATE_LEDS
        assert!(!ops.contains(&(0, PKT_UPDATE_MODE)));
        assert!(ops.contains(&(0, PKT_UPDATE_LEDS)));
        // Device 1 SetColor should emit UPDATE_MODE (Off -> Direct) AND UPDATE_LEDS
        let idx_mode = ops.iter().position(|x| *x == (1, PKT_UPDATE_MODE)).unwrap();
        let idx_leds = ops.iter().position(|x| *x == (1, PKT_UPDATE_LEDS)).unwrap();
        assert!(idx_mode < idx_leds);
    }

    fn encode_test_multizone_controller_v4(
        name: &str,
        active_mode: i32,
        modes: &[SdkMode],
        zones: &[(&str, u32, [u8; 4])],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0u32.to_le_bytes()); // data_size
        out.extend_from_slice(&0i32.to_le_bytes()); // device_type
        encode_test_string(&mut out, name);
        encode_test_string(&mut out, "MSI");
        encode_test_string(&mut out, "Motherboard");
        encode_test_string(&mut out, "1.0");
        encode_test_string(&mut out, "SN");
        encode_test_string(&mut out, "HID");
        out.extend_from_slice(&(modes.len() as u16).to_le_bytes());
        out.extend_from_slice(&active_mode.to_le_bytes());
        for m in modes {
            encode_test_string(&mut out, &m.name);
            out.extend_from_slice(&m.value.to_le_bytes());
            out.extend_from_slice(&m.flags.to_le_bytes());
            out.extend_from_slice(&m.speed_min.to_le_bytes());
            out.extend_from_slice(&m.speed_max.to_le_bytes());
            out.extend_from_slice(&m.brightness_min.to_le_bytes());
            out.extend_from_slice(&m.brightness_max.to_le_bytes());
            out.extend_from_slice(&m.colors_min.to_le_bytes());
            out.extend_from_slice(&m.colors_max.to_le_bytes());
            out.extend_from_slice(&m.speed.to_le_bytes());
            out.extend_from_slice(&m.brightness.to_le_bytes());
            out.extend_from_slice(&m.direction.to_le_bytes());
            out.extend_from_slice(&m.color_mode.to_le_bytes());
            out.extend_from_slice(&(m.colors.len() as u16).to_le_bytes());
            for c in &m.colors {
                out.extend_from_slice(c);
            }
        }
        out.extend_from_slice(&(zones.len() as u16).to_le_bytes());
        let mut total_leds = 0u32;
        for &(z_name, count, _) in zones {
            encode_test_string(&mut out, z_name);
            out.extend_from_slice(&1i32.to_le_bytes()); // linear
            out.extend_from_slice(&0u32.to_le_bytes()); // leds_min
            out.extend_from_slice(&240u32.to_le_bytes()); // leds_max
            out.extend_from_slice(&count.to_le_bytes()); // leds_count
            out.extend_from_slice(&0u16.to_le_bytes()); // matrix_len
            out.extend_from_slice(&0u16.to_le_bytes()); // num_segments (v4)
            total_leds += count;
        }
        out.extend_from_slice(&(total_leds as u16).to_le_bytes());
        for i in 0..total_leds {
            encode_test_string(&mut out, &format!("LED {i}"));
            out.extend_from_slice(&i.to_le_bytes());
        }
        out.extend_from_slice(&(total_leds as u16).to_le_bytes());
        for &(_, count, color) in zones {
            for _ in 0..count {
                out.extend_from_slice(&color);
            }
        }
        let len = out.len() as u32;
        out[0..4].copy_from_slice(&len.to_le_bytes());
        out
    }

    #[test]
    fn parses_multizone_controller_and_updates_individual_zones() {
        use std::net::TcpListener;

        let mobo_bytes = encode_test_multizone_controller_v4(
            "MSI PRO Z790-A MAX WIFI (MS-7E07)",
            0,
            &[
                make_mode("Off", 0, 0),
                make_mode(
                    "Static",
                    MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                    MODE_COLORS_PER_LED,
                ),
            ],
            &[
                ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
                ("JARGB_V2_1", 8, [0x06, 0xB6, 0xD4, 0x00]),
                ("JARGB_V2_2", 0, [0x00, 0x00, 0x00, 0x00]),
                ("JARGB_V2_3", 4, [0x8B, 0x5C, 0xF6, 0x00]),
            ],
        );

        let parsed = parse_controller_data(&mobo_bytes, 4).expect("parse mobo");
        assert_eq!(parsed.zones.len(), 4);
        assert_eq!(parsed.num_leds, 13);
        let dev = parsed.clone().into_rgb_device(3);
        assert_eq!(dev.zones[0].name, "JRGB1");
        assert_eq!(dev.zones[0].current_hex.as_deref(), Some("EF4444"));
        assert_eq!(dev.zones[1].name, "JARGB_V2_1");
        assert_eq!(dev.zones[1].leds_count, 8);
        assert_eq!(dev.zones[1].current_hex.as_deref(), Some("06B6D4"));
        assert_eq!(dev.zones[2].leds_count, 0);
        assert_eq!(dev.zones[2].current_hex, None);
        assert_eq!(dev.zones[3].current_hex.as_deref(), Some("8B5CF6"));

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().unwrap().port();
        let mobo_for_server = mobo_bytes.clone();

        let server_thread = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut received_packets: Vec<(u32, u32, Vec<u8>)> = Vec::new();

            let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
                let mut hdr = [0u8; HEADER_LEN];
                s.read_exact(&mut hdr)?;
                let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
                let mut body = vec![0u8; len];
                if len > 0 {
                    s.read_exact(&mut body)?;
                }
                Ok((dev, pid, body))
            };

            let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
                let mut hdr = [0u8; HEADER_LEN];
                hdr[0..4].copy_from_slice(HEADER_MAGIC);
                hdr[4..8].copy_from_slice(&dev.to_le_bytes());
                hdr[8..12].copy_from_slice(&pid.to_le_bytes());
                hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
                s.write_all(&hdr).unwrap();
                s.write_all(body).unwrap();
            };

            while let Ok((dev, pid, body)) = read_one(&mut sock) {
                received_packets.push((dev, pid, body));
                match pid {
                    PKT_REQUEST_PROTOCOL_VERSION => {
                        send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_COUNT => {
                        send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &1u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_DATA => {
                        send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, &mobo_for_server);
                    }
                    _ => {}
                }
            }
            received_packets
        });

        let mut client =
            SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
        let ctrl = client.request_controller_data(0).unwrap();

        // Update zone 0 (Red), zone 1 (Cyan), zone 2 (0 LEDs, skipped in batch), zone 3 (Off = black, NOT NativeOff!)
        let mut mode_synced = false;
        apply_zone_color(&mut client, 0, &ctrl, 0, 0xFF, 0x00, 0x00, true, false, false, &mut mode_synced).unwrap();
        apply_zone_color(&mut client, 0, &ctrl, 1, 0x06, 0xB6, 0xD4, true, false, false, &mut mode_synced).unwrap();
        apply_zone_color(&mut client, 0, &ctrl, 2, 0xFF, 0xFF, 0xFF, true, false, false, &mut mode_synced).unwrap();
        apply_zone_color(&mut client, 0, &ctrl, 3, 0x00, 0x00, 0x00, false, false, false, &mut mode_synced).unwrap();
        client.flush().unwrap();
        drop(client);

        let packets = server_thread.join().unwrap();
        let mode_updates: Vec<_> = packets
            .iter()
            .filter(|(_, p, _)| *p == PKT_UPDATE_MODE)
            .collect();
        // Mode switches once from Off (0) -> Static (1)
        assert_eq!(mode_updates.len(), 1);
        assert_eq!(i32::from_le_bytes(mode_updates[0].2[4..8].try_into().unwrap()), 1);

        let zone_updates: Vec<_> = packets
            .iter()
            .filter(|(_, p, _)| *p == PKT_UPDATE_ZONE_LEDS)
            .collect();
        // Zones 0, 1, 3 updated (zone 2 skipped because 0 LEDs)
        assert_eq!(zone_updates.len(), 3);
        assert_eq!(u32::from_le_bytes(zone_updates[0].2[4..8].try_into().unwrap()), 0);
        assert_eq!(&zone_updates[0].2[10..14], &[0xFF, 0x00, 0x00, 0x00]);
        assert_eq!(u32::from_le_bytes(zone_updates[1].2[4..8].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(zone_updates[1].2[8..10].try_into().unwrap()), 8);
        assert_eq!(&zone_updates[1].2[10..14], &[0x06, 0xB6, 0xD4, 0x00]);
        assert_eq!(u32::from_le_bytes(zone_updates[2].2[4..8].try_into().unwrap()), 3);
        assert_eq!(u16::from_le_bytes(zone_updates[2].2[8..10].try_into().unwrap()), 4);
        assert_eq!(&zone_updates[2].2[10..14], &[0x00, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn encodes_resize_zone_and_auto_restores_zero_led_zones() {
        use std::net::TcpListener;

        let payload = encode_resize_zone_payload(2, 24);
        assert_eq!(payload.len(), 8);
        assert_eq!(i32::from_le_bytes(payload[0..4].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(payload[4..8].try_into().unwrap()), 24);

        let before = encode_test_multizone_controller_v4(
            "MSI PRO Z790-A MAX WIFI (MS-7E07)",
            1,
            &[make_mode(
                "Static",
                MODE_FLAG_HAS_PER_LED_COLOR,
                MODE_COLORS_PER_LED,
            )],
            &[
                ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
                ("JRAINBOW1", 0, [0x00, 0x00, 0x00, 0x00]),
            ],
        );
        let after = encode_test_multizone_controller_v4(
            "MSI PRO Z790-A MAX WIFI (MS-7E07)",
            1,
            &[make_mode(
                "Static",
                MODE_FLAG_HAS_PER_LED_COLOR,
                MODE_COLORS_PER_LED,
            )],
            &[
                ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
                ("JRAINBOW1", 16, [0x00, 0x00, 0x00, 0x00]),
            ],
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().unwrap().port();

        let server_thread = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut resized = false;
            let mut resize_packets: Vec<(u32, i32, i32)> = Vec::new();

            let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
                let mut hdr = [0u8; HEADER_LEN];
                s.read_exact(&mut hdr)?;
                let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
                let mut body = vec![0u8; len];
                if len > 0 {
                    s.read_exact(&mut body)?;
                }
                Ok((dev, pid, body))
            };

            let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
                let mut hdr = [0u8; HEADER_LEN];
                hdr[0..4].copy_from_slice(HEADER_MAGIC);
                hdr[4..8].copy_from_slice(&dev.to_le_bytes());
                hdr[8..12].copy_from_slice(&pid.to_le_bytes());
                hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
                s.write_all(&hdr).unwrap();
                s.write_all(body).unwrap();
            };

            while let Ok((dev, pid, body)) = read_one(&mut sock) {
                match pid {
                    PKT_REQUEST_PROTOCOL_VERSION => {
                        send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                    }
                    PKT_RESIZE_ZONE => {
                        let z = i32::from_le_bytes(body[0..4].try_into().unwrap());
                        let sz = i32::from_le_bytes(body[4..8].try_into().unwrap());
                        resize_packets.push((dev, z, sz));
                        resized = true;
                    }
                    PKT_REQUEST_CONTROLLER_DATA => {
                        let resp = if resized { &after } else { &before };
                        send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, resp);
                    }
                    _ => {}
                }
            }
            resize_packets
        });

        let mut client =
            SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
        let ctrl = client.request_controller_data(3).unwrap();
        assert_eq!(ctrl.zones[1].leds_count, 0);

        let mut saved = BTreeMap::new();
        saved.insert(
            config::zone_size_key("MSI PRO Z790-A MAX WIFI (MS-7E07)", "JRAINBOW1"),
            16,
        );
        let updated = maybe_restore_saved_zone_sizes(&mut client, 3, ctrl, &saved).unwrap();
        assert_eq!(updated.zones[1].leds_count, 16);
        drop(client);

        let resize_packets = server_thread.join().unwrap();
        assert_eq!(resize_packets, vec![(3, 1, 16)]);
    }

    #[test]
    fn wallpaper_palette_distributes_across_multizone_devices() {
        use std::net::TcpListener;

        let ctrl_buf = encode_test_multizone_controller_v4(
            "Test Motherboard",
            0,
            &[make_mode(
                "Static",
                MODE_FLAG_HAS_PER_LED_COLOR,
                MODE_COLORS_PER_LED,
            )],
            &[
                ("JRGB1", 1, [0x00, 0x00, 0x00, 0x00]),
                ("JARGB1", 4, [0x00, 0x00, 0x00, 0x00]),
                ("JARGB2", 4, [0x00, 0x00, 0x00, 0x00]),
            ],
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().unwrap().port();

        let server_thread = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut zone_updates: Vec<(u32, u32, [u8; 4])> = Vec::new();

            let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
                let mut hdr = [0u8; HEADER_LEN];
                s.read_exact(&mut hdr)?;
                let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
                let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
                let mut body = vec![0u8; len];
                if len > 0 {
                    s.read_exact(&mut body)?;
                }
                Ok((dev, pid, body))
            };

            let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
                let mut hdr = [0u8; HEADER_LEN];
                hdr[0..4].copy_from_slice(HEADER_MAGIC);
                hdr[4..8].copy_from_slice(&dev.to_le_bytes());
                hdr[8..12].copy_from_slice(&pid.to_le_bytes());
                hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
                s.write_all(&hdr).unwrap();
                s.write_all(body).unwrap();
            };

            while let Ok((dev, pid, body)) = read_one(&mut sock) {
                match pid {
                    PKT_REQUEST_PROTOCOL_VERSION => {
                        send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_COUNT => {
                        send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &1u32.to_le_bytes());
                    }
                    PKT_REQUEST_CONTROLLER_DATA => {
                        send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, &ctrl_buf);
                    }
                    PKT_UPDATE_ZONE_LEDS => {
                        let zone_idx = u32::from_le_bytes(body[4..8].try_into().unwrap());
                        let first_color = [body[10], body[11], body[12], body[13]];
                        zone_updates.push((dev, zone_idx, first_color));
                    }
                    _ => {}
                }
            }
            zone_updates
        });

        let palette = WallpaperPalette {
            source_label: "test.png".into(),
            image_path: None,
            fingerprint: "test".into(),
            vibrant: "FF0000".into(),
            dominant: "00FF00".into(),
            colors: vec!["FF0000".into(), "00FF00".into(), "0000FF".into()],
        };

        let mut client =
            SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
        apply_wallpaper_palette_sdk(
            &mut client,
            &palette,
            WallpaperColorMode::Palette,
            50,
            &DeviceTarget::All,
            false,
            &BTreeMap::new(),
        )
        .expect("apply palette");
        drop(client);

        let updates = server_thread.join().unwrap();
        assert_eq!(
            updates,
            vec![
                (0, 0, [127, 0, 0, 0]),
                (0, 1, [0, 127, 0, 0]),
                (0, 2, [0, 0, 127, 0]),
            ]
        );
    }

    #[test]
    fn flow_color_interpolation_and_direct_mode_selection() {
        let keys = vec![(255, 0, 0), (0, 0, 255)];
        assert_eq!(sample_flow_color(&keys, 0.0), (255, 0, 0));
        assert_eq!(sample_flow_color(&keys, 0.5), (128, 0, 128));
        assert_eq!(sample_flow_color(&keys, 1.0), (0, 0, 255));
        assert_eq!(sample_flow_color(&keys, 2.0), (255, 0, 0));

        // Single-color wallpaper expands into a subtle 3-stop breathing transition loop
        let single_palette = WallpaperPalette {
            source_label: "Solid #0080FF".into(),
            image_path: None,
            fingerprint: "solid:0080FF".into(),
            vibrant: "0080FF".into(),
            dominant: "0080FF".into(),
            colors: vec!["0080FF".into()],
        };
        assert_eq!(build_flow_keyframes(&single_palette, 100).len(), 3);

        // Direct mode is preferred over Static for smooth real-time transitions
        let ctrl = SdkController {
            name: "Board".into(),
            active_mode: 0,
            modes: vec![
                make_mode("Static", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
                make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            ],
            zones: vec![],
            num_leds: 12,
            led_colors: vec![],
        };
        assert_eq!(select_mode_for_direct_animation(&ctrl), Some(1));
    }

    #[test]
    #[ignore]
    fn live_openrgb_managed_server_lifecycle_and_latency() {
        let t0 = Instant::now();
        let (avail1, devs1, profs1, err1) = refresh_hardware();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("Cold start (auto-spawn + discover): {cold_ms:.2} ms, avail={avail1}, devs={}, profs={}, err={err1:?}", devs1.len(), profs1.len());
        assert!(avail1);
        assert!(err1.is_none());

        let t1 = Instant::now();
        let (avail2, devs2, _profs2, err2) = refresh_hardware();
        let warm_ms = t1.elapsed().as_secs_f64() * 1000.0;
        println!("Warm persistent SDK query: {warm_ms:.2} ms, devs={:?}", devs2);
        assert!(avail2);
        assert!(err2.is_none());
        assert_eq!(devs1, devs2);
        assert!(warm_ms < 100.0, "expected warm SDK query < 100ms, got {warm_ms:.2}ms");

        shutdown();
    }
}
