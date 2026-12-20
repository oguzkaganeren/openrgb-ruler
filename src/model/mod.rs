use serde::{Deserialize, Serialize};

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_true() -> bool {
    true
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

pub fn default_flow_speed_ms() -> u32 {
    3500
}

fn is_default_flow_speed_ms(v: &u32) -> bool {
    *v == 3500
}

pub fn default_flow_fps() -> u8 {
    20
}

fn is_default_flow_fps(v: &u8) -> bool {
    *v == 20
}

fn default_flash_count() -> u8 {
    3
}

fn default_flash_duration_ms() -> u32 {
    600
}

fn default_breathe_period_ms() -> u32 {
    2400
}

fn default_ambient_interval_ms() -> u32 {
    1200
}

fn default_battery_threshold() -> u8 {
    20
}

fn default_temp_threshold() -> u8 {
    80
}

fn is_default_match_mode(m: &ProcessMatchMode) -> bool {
    *m == ProcessMatchMode::Exact
}

/// How process-name triggers and conditions match against running processes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProcessMatchMode {
    /// Exact case-sensitive basename match (legacy default).
    #[default]
    Exact,
    /// Exact case-insensitive basename match (e.g. `game.exe` matches `Game.exe`).
    CaseInsensitive,
    /// Case-insensitive substring match against extracted process names.
    Contains,
}

impl ProcessMatchMode {
    pub fn label(self) -> &'static str {
        match self {
            ProcessMatchMode::Exact => "Exact",
            ProcessMatchMode::CaseInsensitive => "Ignore Case",
            ProcessMatchMode::Contains => "Contains",
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => ProcessMatchMode::CaseInsensitive,
            2 => ProcessMatchMode::Contains,
            _ => ProcessMatchMode::Exact,
        }
    }

    pub fn index(self) -> usize {
        match self {
            ProcessMatchMode::Exact => 0,
            ProcessMatchMode::CaseInsensitive => 1,
            ProcessMatchMode::Contains => 2,
        }
    }
}

/// Guard condition evaluated with AND semantics when a rule's trigger fires.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum RuleCondition {
    /// Match only when local time is within `[start, end]` (`HH:MM`, supports overnight wrap like `22:00`..`07:00`).
    TimeRange { start: String, end: String },
    /// Match only when the desktop session is locked (`locked: true`) or unlocked (`locked: false`).
    SessionLocked { locked: bool },
    /// Match only when a process matching `process_name` is running (`running: true`) or not running (`running: false`).
    ProcessRunning {
        process_name: String,
        #[serde(default = "default_true")]
        running: bool,
        #[serde(default, skip_serializing_if = "is_default_match_mode")]
        match_mode: ProcessMatchMode,
    },
    /// Match only when on battery (`on_battery: true`) or on AC power (`on_battery: false`).
    PowerSource { on_battery: bool },
    /// Match only when battery percentage is above (`above: true`) or at/below (`above: false`) `threshold`.
    BatteryLevel {
        above: bool,
        #[serde(default = "default_battery_threshold")]
        threshold: u8,
    },
    /// Match only on selected weekdays (`0=Sun..=6=Sat`; empty = every day).
    DayOfWeek { days: Vec<u8> },
    /// Match only when at least one rule in `group` is enabled.
    ActiveGroup { group: String },
}

impl RuleCondition {
    pub fn label(&self) -> String {
        match self {
            RuleCondition::TimeRange { start, end } => format!("Time {start}–{end}"),
            RuleCondition::SessionLocked { locked: true } => "While locked".to_string(),
            RuleCondition::SessionLocked { locked: false } => "While unlocked".to_string(),
            RuleCondition::ProcessRunning {
                process_name,
                running,
                match_mode,
            } => {
                let state = if *running { "running" } else { "not running" };
                if *match_mode == ProcessMatchMode::Exact {
                    format!("{process_name} {state}")
                } else {
                    format!("{process_name} ({}) {state}", match_mode.label())
                }
            }
            RuleCondition::PowerSource { on_battery: true } => "On battery".to_string(),
            RuleCondition::PowerSource { on_battery: false } => "On AC power".to_string(),
            RuleCondition::BatteryLevel { above: true, threshold } => {
                format!("Battery > {threshold}%")
            }
            RuleCondition::BatteryLevel { above: false, threshold } => {
                format!("Battery ≤ {threshold}%")
            }
            RuleCondition::DayOfWeek { days } => {
                if days.is_empty() || days.len() == 7 {
                    "Every day".to_string()
                } else {
                    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
                    let mut sorted = days.clone();
                    sorted.sort_unstable();
                    sorted.dedup();
                    let list: Vec<&str> = sorted
                        .iter()
                        .filter_map(|&d| NAMES.get(d as usize).copied())
                        .collect();
                    format!("Days: {}", list.join(", "))
                }
            }
            RuleCondition::ActiveGroup { group } => format!("Group active: {group}"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneTarget {
    pub device_id: u32,
    pub zone_id: u32,
    /// Optional device name used to stay resilient when OpenRGB device indices shift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Optional zone name used to stay resilient when zone indices shift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_name: Option<String>,
}

impl ZoneTarget {
    pub fn new(device_id: u32, zone_id: u32) -> Self {
        Self {
            device_id,
            zone_id,
            device_name: None,
            zone_name: None,
        }
    }

    pub fn from_known(device_id: u32, zone_id: u32, known_devices: &[RgbDevice]) -> Self {
        let dev = known_devices.iter().find(|d| d.id == device_id);
        let device_name = dev.map(|d| d.name.clone());
        let zone_name = dev
            .and_then(|d| d.zones.iter().find(|z| z.id == zone_id))
            .map(|z| z.name.clone());
        Self {
            device_id,
            zone_id,
            device_name,
            zone_name,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
#[derive(Default)]
pub enum DeviceTarget {
    /// Apply action to all connected devices.
    #[default]
    All,
    /// Apply action only to the listed device indices and/or specific device zones.
    Specific {
        #[serde(default)]
        ids: Vec<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        zones: Vec<ZoneTarget>,
        /// Optional device names paired with `ids` for resilience across USB replugs/reboots.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        device_names: Vec<String>,
    },
}


impl DeviceTarget {
    pub fn summary(&self, known_devices: &[RgbDevice]) -> String {
        match self {
            DeviceTarget::All => "All Devices".to_string(),
            DeviceTarget::Specific { ids, zones, .. } => {
                if ids.is_empty() && zones.is_empty() {
                    "No devices selected".to_string()
                } else if zones.is_empty() {
                    if ids.len() == 1 {
                        let id = ids[0];
                        known_devices
                            .iter()
                            .find(|d| d.id == id)
                            .map(|d| format!("#{} {}", d.id, d.name))
                            .unwrap_or_else(|| format!("Device #{id}"))
                    } else {
                        format!("{} specific devices", ids.len())
                    }
                } else if ids.is_empty() {
                    if zones.len() == 1 {
                        let z = &zones[0];
                        zone_display_label(z.device_id, z.zone_id, known_devices)
                    } else {
                        let first_dev = zones[0].device_id;
                        if zones.iter().all(|z| z.device_id == first_dev) {
                            let dev_label = known_devices
                                .iter()
                                .find(|d| d.id == first_dev)
                                .map(|d| format!("#{} {}", d.id, d.name))
                                .unwrap_or_else(|| format!("Device #{first_dev}"));
                            format!("{dev_label} · {} zones", zones.len())
                        } else {
                            format!("{} specific zones", zones.len())
                        }
                    }
                } else {
                    format!(
                        "{} device{}, {} zone{}",
                        ids.len(),
                        if ids.len() == 1 { "" } else { "s" },
                        zones.len(),
                        if zones.len() == 1 { "" } else { "s" }
                    )
                }
            }
        }
    }
}

pub fn zone_display_label(device_id: u32, zone_id: u32, known_devices: &[RgbDevice]) -> String {
    if let Some(dev) = known_devices.iter().find(|d| d.id == device_id) {
        if let Some(zone) = dev.zones.iter().find(|z| z.id == zone_id) {
            return format!("#{device_id} · {}", zone.name);
        }
        return format!("#{device_id} {} · Zone #{zone_id}", dev.name);
    }
    format!("Device #{device_id} · Zone #{zone_id}")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RgbZone {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub leds_count: u32,
    #[serde(default)]
    pub leds_min: u32,
    #[serde(default)]
    pub leds_max: u32,
    /// Representative current hex color (6 uppercase hex chars without `#`), if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_hex: Option<String>,
}

impl RgbZone {
    pub fn is_resizable(&self) -> bool {
        self.leds_max > self.leds_min
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RgbDevice {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub zones: Vec<RgbZone>,
}

impl RgbDevice {
    pub fn total_leds(&self) -> u32 {
        self.zones.iter().map(|z| z.leds_count).sum()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(from = "RuleRaw")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub triggers: Vec<Trigger>,
    pub action: RgbAction,
    #[serde(default)]
    pub device_target: DeviceTarget,
    /// Optional guard conditions (all must hold for the rule to fire).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<RuleCondition>,
    /// When `true`, stop evaluating lower-priority rules for the same trigger event.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_on_match: bool,
    /// When `true`, reconcile this rule once on startup if its schedule/process/wallpaper applies.
    #[serde(default, skip_serializing_if = "is_false")]
    pub run_on_startup: bool,
    /// Optional delay in seconds before executing the action after matching.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub delay_secs: u64,
    /// Minimum interval in seconds before this rule may fire again automatically.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub cooldown_secs: u64,
    /// Optional rule set / group name (e.g. `"Gaming"`, `"Work"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// When `true`, automatically restore previous RGB state when the inverse state trigger occurs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub restore_on_exit: bool,
}

/// Raw deserialization helper — supports old single-`trigger` format and new `triggers` array.
#[derive(Deserialize)]
struct RuleRaw {
    id: String,
    name: String,
    enabled: bool,
    #[serde(default)]
    triggers: Vec<Trigger>,
    trigger: Option<Trigger>,
    action: RgbAction,
    #[serde(default)]
    device_target: DeviceTarget,
    #[serde(default)]
    conditions: Vec<RuleCondition>,
    #[serde(default)]
    stop_on_match: bool,
    #[serde(default)]
    run_on_startup: bool,
    #[serde(default)]
    delay_secs: u64,
    #[serde(default)]
    cooldown_secs: u64,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    restore_on_exit: bool,
}

impl From<RuleRaw> for Rule {
    fn from(raw: RuleRaw) -> Self {
        let mut triggers = raw.triggers;
        if triggers.is_empty()
            && let Some(t) = raw.trigger {
                triggers.push(t);
            }
        Rule {
            id: raw.id,
            name: raw.name,
            enabled: raw.enabled,
            triggers,
            action: raw.action,
            device_target: raw.device_target,
            conditions: raw.conditions,
            stop_on_match: raw.stop_on_match,
            run_on_startup: raw.run_on_startup,
            delay_secs: raw.delay_secs,
            cooldown_secs: raw.cooldown_secs,
            group: raw
                .group
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty()),
            restore_on_exit: raw.restore_on_exit,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum Trigger {
    SystemLock,
    SystemUnlock,
    ProcessStart {
        process_name: String,
        #[serde(default, skip_serializing_if = "is_default_match_mode")]
        match_mode: ProcessMatchMode,
    },
    ProcessStop {
        process_name: String,
        #[serde(default, skip_serializing_if = "is_default_match_mode")]
        match_mode: ProcessMatchMode,
    },
    SessionIdle { seconds: u64 },
    /// Fired when the screensaver/idle state ends (user becomes active again).
    SessionActive,
    /// Fired just before the system suspends to sleep.
    Suspend,
    /// Fired just after the system resumes from sleep.
    Resume,
    /// Fire at a specific time. `time` is "HH:MM" (24-hour). `days` is 0=Sun…6=Sat; empty = every day.
    TimeOfDay { time: String, days: Vec<u8> },
    /// Fired when the desktop wallpaper (or solid background color) changes.
    WallpaperChanged,
    /// Fired when the system switches to AC power (UPower).
    PowerAc,
    /// Fired when the system switches to battery power (UPower).
    PowerBattery,
    /// Fired when battery percentage drops to or below `threshold` while discharging.
    BatteryLow {
        #[serde(default = "default_battery_threshold")]
        threshold: u8,
    },
    /// Fired when the desktop color scheme switches to dark (`org.freedesktop.portal.Settings`).
    ThemeDark,
    /// Fired when the desktop color scheme switches to light (`org.freedesktop.portal.Settings`).
    ThemeLight,
    /// Fired when the highest detected `/sys/class/hwmon` temperature reaches or exceeds `threshold_c` (°C).
    TemperatureAbove {
        #[serde(default = "default_temp_threshold")]
        threshold_c: u8,
    },
    /// Fired when an MPRIS media player begins playing.
    MediaPlaying,
    /// Fired when all MPRIS media players pause or stop.
    MediaPaused,
    /// Fired when any process opens a `/dev/video*` capture device (meeting/streaming).
    CameraActive,
    /// Fired when all `/dev/video*` capture devices are closed.
    CameraInactive,
    /// Fired when the focused window class or title matches `pattern` (Hyprland / Sway).
    ActiveWindowMatch {
        pattern: String,
        #[serde(default, skip_serializing_if = "is_default_match_mode")]
        match_mode: ProcessMatchMode,
    },
    /// Fired when a microphone capture stream becomes active (PipeWire/PulseAudio).
    MicActive,
    /// Fired when all microphone capture streams become inactive.
    MicInactive,
    /// Fired when the highest detected `/sys/class/hwmon` temperature falls to or below `threshold_c` (°C).
    TemperatureBelow {
        #[serde(default = "default_temp_cool_threshold")]
        threshold_c: u8,
    },
    /// Fired at computed local sunrise (with optional offset in minutes).
    Sunrise {
        #[serde(default)]
        offset_minutes: i16,
    },
    /// Fired at computed local sunset (with optional offset in minutes).
    Sunset {
        #[serde(default)]
        offset_minutes: i16,
    },
    /// Fired when an input/USB/Bluetooth device matching `name_pattern` connects.
    DeviceConnected { name_pattern: String },
    /// Fired when an input/USB/Bluetooth device matching `name_pattern` disconnects.
    DeviceDisconnected { name_pattern: String },
    /// Fired when a desktop notification (`org.freedesktop.Notifications`) matches `app_pattern`.
    NotificationReceived {
        #[serde(default)]
        app_pattern: String,
    },
    /// Fired once when OpenRGB Ruler starts up.
    SystemStartup,
    /// Fired when OpenRGB Ruler shuts down (SIGTERM / SIGINT / quit).
    SystemShutdown,
}

fn default_temp_cool_threshold() -> u8 {
    60
}

impl Trigger {
    pub fn label(&self) -> String {
        match self {
            Trigger::SystemLock => "System Lock".to_string(),
            Trigger::SystemUnlock => "System Unlock".to_string(),
            Trigger::ProcessStart {
                process_name,
                match_mode,
            } => {
                if *match_mode == ProcessMatchMode::Exact {
                    format!("Process Start: {process_name}")
                } else {
                    format!("Process Start: {process_name} ({})", match_mode.label())
                }
            }
            Trigger::ProcessStop {
                process_name,
                match_mode,
            } => {
                if *match_mode == ProcessMatchMode::Exact {
                    format!("Process Stop: {process_name}")
                } else {
                    format!("Process Stop: {process_name} ({})", match_mode.label())
                }
            }
            Trigger::SessionIdle { seconds } => {
                if *seconds >= 60 && *seconds % 60 == 0 {
                    let mins = seconds / 60;
                    format!("Session Idle: {mins}m ({seconds}s)")
                } else {
                    format!("Session Idle: {seconds}s")
                }
            }
            Trigger::SessionActive => "Session Active".to_string(),
            Trigger::Suspend => "System Suspend".to_string(),
            Trigger::Resume => "System Resume".to_string(),
            Trigger::TimeOfDay { time, days } => {
                if days.is_empty() || days.len() == 7 {
                    format!("At {time} · Every day")
                } else {
                    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
                    let mut sorted = days.clone();
                    sorted.sort_unstable();
                    sorted.dedup();
                    let list: Vec<&str> = sorted
                        .iter()
                        .filter_map(|&d| NAMES.get(d as usize).copied())
                        .collect();
                    format!("At {time} · {}", list.join(", "))
                }
            }
            Trigger::WallpaperChanged => "Wallpaper Changed".to_string(),
            Trigger::PowerAc => "AC Power Connected".to_string(),
            Trigger::PowerBattery => "On Battery Power".to_string(),
            Trigger::BatteryLow { threshold } => format!("Battery Low (≤{threshold}%)"),
            Trigger::ThemeDark => "System Theme: Dark".to_string(),
            Trigger::ThemeLight => "System Theme: Light".to_string(),
            Trigger::TemperatureAbove { threshold_c } => format!("Temp ≥ {threshold_c}°C"),
            Trigger::MediaPlaying => "Media Playing".to_string(),
            Trigger::MediaPaused => "Media Paused / Stopped".to_string(),
            Trigger::CameraActive => "Camera Active (On Air)".to_string(),
            Trigger::CameraInactive => "Camera Inactive".to_string(),
            Trigger::ActiveWindowMatch {
                pattern,
                match_mode,
            } => {
                if *match_mode == ProcessMatchMode::Exact {
                    format!("Active Window: {pattern}")
                } else {
                    format!("Active Window: {pattern} ({})", match_mode.label())
                }
            }
            Trigger::MicActive => "Mic Active (On Air)".to_string(),
            Trigger::MicInactive => "Mic Inactive".to_string(),
            Trigger::TemperatureBelow { threshold_c } => format!("Temp ≤ {threshold_c}°C"),
            Trigger::Sunrise { offset_minutes } => {
                if *offset_minutes == 0 {
                    "At Sunrise".to_string()
                } else if *offset_minutes > 0 {
                    format!("Sunrise +{offset_minutes}m")
                } else {
                    format!("Sunrise {offset_minutes}m")
                }
            }
            Trigger::Sunset { offset_minutes } => {
                if *offset_minutes == 0 {
                    "At Sunset".to_string()
                } else if *offset_minutes > 0 {
                    format!("Sunset +{offset_minutes}m")
                } else {
                    format!("Sunset {offset_minutes}m")
                }
            }
            Trigger::DeviceConnected { name_pattern } => format!("Device Connected: {name_pattern}"),
            Trigger::DeviceDisconnected { name_pattern } => {
                format!("Device Disconnected: {name_pattern}")
            }
            Trigger::NotificationReceived { app_pattern } => {
                if app_pattern.trim().is_empty() {
                    "Any Notification".to_string()
                } else {
                    format!("Notification: {app_pattern}")
                }
            }
            Trigger::SystemStartup => "On App Startup".to_string(),
            Trigger::SystemShutdown => "On App Shutdown".to_string(),
        }
    }
}


mod action;
#[cfg(test)]
mod tests;

pub use action::{RgbAction, SequenceStep, WallpaperColorMode, ZoneColorAssignment};

/// Normalize a hex string (with or without leading `#`) into uppercase 6-char hex.
pub fn normalize_hex(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_start_matches('#');
    if trimmed.len() == 6 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(trimmed.to_uppercase())
    } else {
        None
    }
}

/// Parse 6-char hex string (with optional `#`) into `(r, g, b)`.
pub fn parse_hex_rgb(input: &str) -> Option<(u8, u8, u8)> {
    let hex = normalize_hex(input)?;
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Format `(r, g, b)` into uppercase 6-char hex string (no `#`).
pub fn format_rgb_hex(r: u8, g: u8, b: u8) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

/// Map a `0..=100` percentage onto an OpenRGB controller range (`min..=max`),
/// supporting inverted hardware ranges where `min > max`.
pub fn map_percent_to_range(percent: u8, min: u32, max: u32) -> u32 {
    let p = percent.min(100) as f64 / 100.0;
    let val = min as f64 + (max as f64 - min as f64) * p;
    val.round().clamp(0.0, u32::MAX as f64) as u32
}

/// Scale `(r, g, b)` by a brightness percentage `0..=100`.
pub fn scale_rgb_brightness(r: u8, g: u8, b: u8, percent: u8) -> (u8, u8, u8) {
    let p = percent.min(100) as u32;
    (
        ((r as u32 * p) / 100) as u8,
        ((g as u32 * p) / 100) as u8,
        ((b as u32 * p) / 100) as u8,
    )
}

/// Parse a 24-hour `HH:MM` string into minutes since midnight (`0..1440`).
pub fn parse_time_minutes(input: &str) -> Option<u16> {
    let norm = parse_time_hhmm(input)?;
    let (h, m) = norm.split_once(':')?;
    let h: u16 = h.parse().ok()?;
    let m: u16 = m.parse().ok()?;
    Some(h * 60 + m)
}

/// Check whether `now_minutes` (`0..1440`) falls within `[start, end]` (`HH:MM`).
/// Supports overnight ranges such as `22:00`..`07:00`.
pub fn time_in_range(now_minutes: u16, start: &str, end: &str) -> bool {
    let (Some(s), Some(e)) = (parse_time_minutes(start), parse_time_minutes(end)) else {
        return false;
    };
    if s <= e {
        now_minutes >= s && now_minutes <= e
    } else {
        now_minutes >= s || now_minutes <= e
    }
}

/// Validate a 24-hour `HH:MM` string and normalize to zero-padded `HH:MM`.
pub fn parse_time_hhmm(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    if h_str.is_empty() || h_str.len() > 2 || m_str.len() != 2 {
        return None;
    }
    let h: u8 = h_str.parse().ok()?;
    let m: u8 = m_str.parse().ok()?;
    if h <= 23 && m <= 59 {
        Some(format!("{h:02}:{m:02}"))
    } else {
        None
    }
}

/// Compute approximate local sunrise and sunset as minutes since midnight (`0..1440`)
/// using the NOAA solar declination/hour-angle approximation.
pub fn compute_sunrise_sunset_minutes(
    day_of_year: u32,
    latitude_deg: f64,
    longitude_deg: f64,
    utc_offset_hours: f64,
) -> (u16, u16) {
    let lat = latitude_deg.clamp(-65.0, 65.0).to_radians();
    let d = day_of_year.clamp(1, 366) as f64;
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (d - 1.0);

    // Equation of time (minutes)
    let eqtime = 229.18
        * (0.000075
            + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());

    // Solar declination (radians)
    let decl = 0.006918
        - 0.399912 * gamma.cos()
        + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();

    // Solar zenith for sunrise/sunset = 90.833°
    let cos_ha = (90.833_f64.to_radians().cos() / (lat.cos() * decl.cos()))
        - (lat.tan() * decl.tan());
    let ha_deg = cos_ha.clamp(-1.0, 1.0).acos().to_degrees();

    let sunrise_utc = 720.0 - 4.0 * (longitude_deg + ha_deg) - eqtime;
    let sunset_utc = 720.0 - 4.0 * (longitude_deg - ha_deg) - eqtime;
    let offset = utc_offset_hours * 60.0;

    let wrap = |m: f64| -> u16 { m.rem_euclid(1440.0).round() as u16 };
    (wrap(sunrise_utc + offset), wrap(sunset_utc + offset))
}

/// Map local minute-of-day (`0..1440`) to a circadian RGB color (warm amber at night → crisp daylight white at noon).
pub fn circadian_rgb_for_minute(now_minutes: u16) -> (u8, u8, u8) {
    let m = (now_minutes % 1440) as f32;
    // Smooth cosine curve peaking at 13:00 (780 min), trough at 01:00 (60 min)
    let phase = ((m - 780.0) / 1440.0) * 2.0 * std::f32::consts::PI;
    let daylight = ((phase.cos() + 1.0) * 0.5).clamp(0.0, 1.0);
    let warm = (255u8, 128u8, 42u8); // ~2700K amber
    let cool = (235u8, 244u8, 255u8); // ~6000K daylight
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * daylight).round() as u8;
    (mix(warm.0, cool.0), mix(warm.1, cool.1), mix(warm.2, cool.2))
}

/// Map a CPU/GPU temperature in °C to a blue (≤35°C) → amber (60°C) → red (≥85°C) RGB gradient.
pub fn temperature_to_rgb(temp_c: f32) -> (u8, u8, u8) {
    let t = ((temp_c - 35.0) / 50.0).clamp(0.0, 1.0);
    if t < 0.5 {
        let u = t * 2.0;
        let r = (30.0 + (245.0 - 30.0) * u).round() as u8;
        let g = (144.0 + (158.0 - 144.0) * u).round() as u8;
        let b = (255.0 + (11.0 - 255.0) * u).round() as u8;
        (r, g, b)
    } else {
        let u = (t - 0.5) * 2.0;
        let r = (245.0 + (239.0 - 245.0) * u).round() as u8;
        let g = (158.0 + (68.0 - 158.0) * u).round() as u8;
        let b = (11.0 + (68.0 - 11.0) * u).round() as u8;
        (r, g, b)
    }
}

