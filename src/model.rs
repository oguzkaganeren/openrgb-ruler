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
        }
    }
}

fn default_brightness() -> u8 {
    100
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ZoneColorAssignment {
    pub device_id: u32,
    /// `None` targets the whole device; `Some(zone_id)` targets a specific RGB zone/header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<u32>,
    /// 6-char hex RGB color (e.g. `"06B6D4"`). Ignored when `turn_off` is `true`.
    #[serde(default)]
    pub hex: String,
    /// Brightness scaling percentage `1..=100`.
    #[serde(default = "default_brightness")]
    pub percent: u8,
    /// When `true`, turns off LEDs on this device or zone instead of setting a color.
    #[serde(default)]
    pub turn_off: bool,
    /// Optional device name for index-shift resilience.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Optional zone name for index-shift resilience.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_name: Option<String>,
}

impl ZoneColorAssignment {
    pub fn target_label(&self, known_devices: &[RgbDevice]) -> String {
        match self.zone_id {
            Some(zone_id) => zone_display_label(self.device_id, zone_id, known_devices),
            None => known_devices
                .iter()
                .find(|d| d.id == self.device_id)
                .map(|d| format!("#{} {}", d.id, d.name))
                .unwrap_or_else(|| format!("Device #{}", self.device_id)),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WallpaperColorMode {
    /// Pick the most vibrant prominent accent color from the wallpaper (best for LEDs).
    #[default]
    Vibrant,
    /// Pick the largest dominant color area from the wallpaper.
    Dominant,
    /// Distribute extracted palette colors across targeted devices and RGB zones.
    Palette,
    /// Continuously and smoothly transition through the wallpaper's color palette across devices/zones.
    Flow,
}

impl WallpaperColorMode {
    pub fn label(self) -> &'static str {
        match self {
            WallpaperColorMode::Vibrant => "Vibrant",
            WallpaperColorMode::Dominant => "Dominant",
            WallpaperColorMode::Palette => "Palette",
            WallpaperColorMode::Flow => "Color Flow",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum RgbAction {
    TurnOff,
    SetColor {
        hex: String,
        percent: u8,
        /// Optional smooth fade transition duration in milliseconds (`0` = instant).
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        transition_ms: u32,
    },
    SetZoneColors {
        assignments: Vec<ZoneColorAssignment>,
    },
    LoadProfile {
        name: String,
    },
    /// Extract colors from the current desktop wallpaper and apply them to targeted devices/zones.
    MatchWallpaper {
        #[serde(default)]
        mode: WallpaperColorMode,
        #[serde(default = "default_brightness")]
        percent: u8,
        /// Milliseconds per color step when `mode == Flow` (default 3500).
        #[serde(
            default = "default_flow_speed_ms",
            skip_serializing_if = "is_default_flow_speed_ms"
        )]
        flow_speed_ms: u32,
        /// Target update rate in FPS when `mode == Flow` (default 20, clamped 1..=60).
        #[serde(default = "default_flow_fps", skip_serializing_if = "is_default_flow_fps")]
        flow_fps: u8,
    },
    /// Restore the RGB controller state captured right before the previous action ran.
    RestorePrevious,
    /// Apply a built-in OpenRGB hardware effect mode (e.g. `Breathing`, `Spectrum Cycle`, `Rainbow`).
    SetMode {
        mode_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hex: Option<String>,
        #[serde(default = "default_brightness")]
        percent: u8,
        /// Optional mode speed as `0..=100` percentage mapped to controller `speed_min..=speed_max`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<u8>,
    },
    /// Briefly flash/pulse LEDs in a notification color, then restore the previous state.
    Flash {
        hex: String,
        #[serde(default = "default_brightness")]
        percent: u8,
        #[serde(default = "default_flash_count")]
        count: u8,
        #[serde(default = "default_flash_duration_ms")]
        duration_ms: u32,
    },
    /// Smooth software-driven breathing/pulsing effect using the persistent SDK worker.
    Breathe {
        hex: String,
        #[serde(default = "default_brightness")]
        percent: u8,
        #[serde(default = "default_breathe_period_ms")]
        period_ms: u32,
    },
    /// Smooth two-color software gradient wave reusing the persistent SDK Color Flow worker.
    GradientWave {
        hex_a: String,
        hex_b: String,
        #[serde(default = "default_brightness")]
        percent: u8,
        #[serde(default = "default_breathe_period_ms")]
        period_ms: u32,
    },
    /// Set LED color mapped to current battery percentage (red → amber → green).
    BatteryGradient {
        #[serde(default = "default_brightness")]
        percent: u8,
    },
    /// Low-FPS ambient screen color sync via `grim` (Wayland) or `import` (X11).
    AmbientSync {
        #[serde(default = "default_brightness")]
        percent: u8,
        #[serde(default = "default_ambient_interval_ms")]
        interval_ms: u32,
    },
}

impl RgbAction {
    pub fn summary(&self) -> String {
        match self {
            RgbAction::TurnOff => "Turn Off LEDs".to_string(),
            RgbAction::SetColor {
                hex,
                percent,
                transition_ms,
            } => {
                let h = normalize_hex(hex).unwrap_or_else(|| hex.to_uppercase());
                if *transition_ms > 0 {
                    format!("#{h} · {percent}% · fade {transition_ms}ms")
                } else {
                    format!("#{h} · {percent}%")
                }
            }
            RgbAction::SetZoneColors { assignments } => {
                let n = assignments.len();
                if n == 1 {
                    let a = &assignments[0];
                    if a.turn_off {
                        "1 zone · Off".to_string()
                    } else {
                        format!(
                            "1 zone · #{} ({}%)",
                            normalize_hex(&a.hex).unwrap_or_else(|| a.hex.to_uppercase()),
                            a.percent
                        )
                    }
                } else {
                    format!("Custom · {n} zones")
                }
            }
            RgbAction::LoadProfile { name } => format!("Profile: {name}"),
            RgbAction::MatchWallpaper {
                mode,
                percent,
                flow_speed_ms,
                flow_fps,
            } => {
                if *mode == WallpaperColorMode::Flow
                    && (*flow_speed_ms != default_flow_speed_ms()
                        || *flow_fps != default_flow_fps())
                {
                    format!(
                        "Wallpaper · {} · {percent}% ({:.1}s, {flow_fps}fps)",
                        mode.label(),
                        *flow_speed_ms as f32 / 1000.0
                    )
                } else {
                    format!("Wallpaper · {} · {}%", mode.label(), percent)
                }
            }
            RgbAction::RestorePrevious => "Restore Previous State".to_string(),
            RgbAction::SetMode {
                mode_name,
                hex,
                speed,
                ..
            } => {
                let mut parts = vec![format!("Mode: {mode_name}")];
                if let Some(h) = hex.as_deref().and_then(normalize_hex) {
                    parts.push(format!("#{h}"));
                }
                if let Some(s) = speed {
                    parts.push(format!("{s}% spd"));
                }
                parts.join(" · ")
            }
            RgbAction::Flash {
                hex,
                count,
                duration_ms,
                ..
            } => {
                let h = normalize_hex(hex).unwrap_or_else(|| hex.to_uppercase());
                format!("Flash #{h} · {count}× ({duration_ms}ms)")
            }
            RgbAction::Breathe {
                hex,
                percent,
                period_ms,
            } => {
                let h = normalize_hex(hex).unwrap_or_else(|| hex.to_uppercase());
                format!("Breathe #{h} · {percent}% ({period_ms}ms)")
            }
            RgbAction::GradientWave {
                hex_a,
                hex_b,
                percent,
                period_ms,
            } => {
                let a = normalize_hex(hex_a).unwrap_or_else(|| hex_a.to_uppercase());
                let b = normalize_hex(hex_b).unwrap_or_else(|| hex_b.to_uppercase());
                format!("Wave #{a}→#{b} · {percent}% ({period_ms}ms)")
            }
            RgbAction::BatteryGradient { percent } => format!("Battery Gradient · {percent}%"),
            RgbAction::AmbientSync {
                percent,
                interval_ms,
            } => format!("Ambient Sync · {percent}% ({interval_ms}ms)"),
        }
    }

    pub fn target_summary_override(&self, known_devices: &[RgbDevice]) -> Option<String> {
        let RgbAction::SetZoneColors { assignments } = self else {
            return None;
        };
        if assignments.is_empty() {
            return Some("No zones assigned".to_string());
        }
        if assignments.len() == 1 {
            return Some(assignments[0].target_label(known_devices));
        }
        let first_dev = assignments[0].device_id;
        if assignments.iter().all(|a| a.device_id == first_dev) {
            let dev_label = known_devices
                .iter()
                .find(|d| d.id == first_dev)
                .map(|d| format!("#{} {}", d.id, d.name))
                .unwrap_or_else(|| format!("Device #{first_dev}"));
            Some(format!("{dev_label} ({} targets)", assignments.len()))
        } else {
            let mut dev_ids: Vec<u32> = assignments.iter().map(|a| a.device_id).collect();
            dev_ids.sort_unstable();
            dev_ids.dedup();
            Some(format!(
                "{} devices · {} targets",
                dev_ids.len(),
                assignments.len()
            ))
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_brightness_scaling() {
        assert_eq!(parse_hex_rgb("813d9c"), Some((129, 61, 156)));
        assert_eq!(parse_hex_rgb("#06B6D4"), Some((6, 182, 212)));
        assert_eq!(format_rgb_hex(6, 182, 212), "06B6D4");
        assert_eq!(scale_rgb_brightness(200, 100, 50, 50), (100, 50, 25));
        assert_eq!(parse_hex_rgb("nothex"), None);
    }

    #[test]
    fn time_hhmm_validation() {
        assert_eq!(parse_time_hhmm("08:00"), Some("08:00".into()));
        assert_eq!(parse_time_hhmm("8:05"), Some("08:05".into()));
        assert_eq!(parse_time_hhmm("23:59"), Some("23:59".into()));
        assert_eq!(parse_time_hhmm("00:00"), Some("00:00".into()));
        assert_eq!(parse_time_hhmm("24:00"), None);
        assert_eq!(parse_time_hhmm("12:60"), None);
        assert_eq!(parse_time_hhmm("12:5"), None);
        assert_eq!(parse_time_hhmm("abc"), None);
    }

    #[test]
    fn legacy_single_trigger_deserialization() {
        let json = r#"{
            "id": "r1",
            "name": "Legacy",
            "enabled": true,
            "trigger": { "type": "SystemLock" },
            "action": { "type": "TurnOff" }
        }"#;
        let rule: Rule = serde_json::from_str(json).expect("parse legacy rule");
        assert_eq!(rule.triggers, vec![Trigger::SystemLock]);
        assert_eq!(rule.device_target, DeviceTarget::All);
    }

    #[test]
    fn legacy_specific_devices_without_zones_deserializes_cleanly() {
        let json = r#"{
            "id": "r2",
            "name": "Legacy Specific",
            "enabled": true,
            "triggers": [{ "type": "SystemUnlock" }],
            "action": { "type": "SetColor", "hex": "06B6D4", "percent": 100 },
            "device_target": { "type": "Specific", "ids": [0, 3] }
        }"#;
        let rule: Rule = serde_json::from_str(json).expect("parse legacy specific rule");
        assert_eq!(
            rule.device_target,
            DeviceTarget::Specific {
                ids: vec![0, 3],
                zones: vec![],
                device_names: vec![],
            }
        );
    }

    #[test]
    fn zone_target_and_zone_colors_roundtrip_and_summary() {
        let devices = vec![RgbDevice {
            id: 3,
            name: "MSI PRO Z790-A MAX WIFI".into(),
            zones: vec![
                RgbZone {
                    id: 0,
                    name: "JRGB1".into(),
                    leds_count: 1,
                    leds_min: 1,
                    leds_max: 1,
                    current_hex: Some("EF4444".into()),
                },
                RgbZone {
                    id: 1,
                    name: "JARGB_V2_1".into(),
                    leds_count: 12,
                    leds_min: 0,
                    leds_max: 240,
                    current_hex: Some("06B6D4".into()),
                },
            ],
        }];

        let target = DeviceTarget::Specific {
            ids: vec![],
            zones: vec![ZoneTarget::new(3, 1)],
            device_names: vec![],
        };
        assert_eq!(target.summary(&devices), "#3 · JARGB_V2_1");

        let action = RgbAction::SetZoneColors {
            assignments: vec![
                ZoneColorAssignment {
                    device_id: 3,
                    zone_id: Some(0),
                    hex: "EF4444".into(),
                    percent: 100,
                    turn_off: false,
                    device_name: None,
                    zone_name: None,
                },
                ZoneColorAssignment {
                    device_id: 3,
                    zone_id: Some(1),
                    hex: "06B6D4".into(),
                    percent: 80,
                    turn_off: false,
                    device_name: None,
                    zone_name: None,
                },
            ],
        };
        let encoded = serde_json::to_string(&action).expect("serialize");
        let decoded: RgbAction = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, action);
        assert_eq!(action.summary(), "Custom · 2 zones");
        assert_eq!(
            action.target_summary_override(&devices).as_deref(),
            Some("#3 MSI PRO Z790-A MAX WIFI (2 targets)")
        );
    }

    #[test]
    fn wallpaper_trigger_and_action_roundtrip() {
        let rule = Rule {
            id: "wp-1".into(),
            name: "Wallpaper Sync".into(),
            enabled: true,
            triggers: vec![Trigger::WallpaperChanged],
            action: RgbAction::MatchWallpaper {
                mode: WallpaperColorMode::Palette,
                percent: 85,
                flow_speed_ms: default_flow_speed_ms(),
                flow_fps: default_flow_fps(),
            },
            device_target: DeviceTarget::All,
            conditions: vec![],
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
        };
        let encoded = serde_json::to_string(&rule).expect("serialize wallpaper rule");
        let decoded: Rule = serde_json::from_str(&encoded).expect("deserialize wallpaper rule");
        assert_eq!(decoded, rule);
        assert_eq!(Trigger::WallpaperChanged.label(), "Wallpaper Changed");
        assert_eq!(rule.action.summary(), "Wallpaper · Palette · 85%");

        let flow_action = RgbAction::MatchWallpaper {
            mode: WallpaperColorMode::Flow,
            percent: 90,
            flow_speed_ms: default_flow_speed_ms(),
            flow_fps: default_flow_fps(),
        };
        assert_eq!(flow_action.summary(), "Wallpaper · Color Flow · 90%");
    }

    #[test]
    fn phase4_triggers_actions_and_range_mapping() {
        assert_eq!(map_percent_to_range(0, 0, 100), 0);
        assert_eq!(map_percent_to_range(50, 10, 30), 20);
        assert_eq!(map_percent_to_range(100, 10, 30), 30);
        // Inverted OpenRGB speed range (higher = slower)
        assert_eq!(map_percent_to_range(0, 100, 0), 100);
        assert_eq!(map_percent_to_range(75, 100, 0), 25);

        let mode = RgbAction::SetMode {
            mode_name: "Breathing".into(),
            hex: Some("06b6d4".into()),
            percent: 80,
            speed: Some(60),
        };
        assert_eq!(mode.summary(), "Mode: Breathing · #06B6D4 · 60% spd");

        let flash = RgbAction::Flash {
            hex: "EF4444".into(),
            percent: 100,
            count: 3,
            duration_ms: 500,
        };
        assert_eq!(flash.summary(), "Flash #EF4444 · 3× (500ms)");

        let breathe = RgbAction::Breathe {
            hex: "06B6D4".into(),
            percent: 70,
            period_ms: 2400,
        };
        assert_eq!(breathe.summary(), "Breathe #06B6D4 · 70% (2400ms)");

        let wave = RgbAction::GradientWave {
            hex_a: "06B6D4".into(),
            hex_b: "EC4899".into(),
            percent: 80,
            period_ms: 3000,
        };
        assert_eq!(wave.summary(), "Wave #06B6D4→#EC4899 · 80% (3000ms)");
        assert_eq!(
            RgbAction::BatteryGradient { percent: 60 }.summary(),
            "Battery Gradient · 60%"
        );
        assert_eq!(
            RgbAction::AmbientSync {
                percent: 90,
                interval_ms: 1200,
            }
            .summary(),
            "Ambient Sync · 90% (1200ms)"
        );

        assert_eq!(Trigger::BatteryLow { threshold: 15 }.label(), "Battery Low (≤15%)");
        assert_eq!(
            Trigger::TemperatureAbove { threshold_c: 82 }.label(),
            "Temp ≥ 82°C"
        );
        assert_eq!(Trigger::MediaPlaying.label(), "Media Playing");
        assert_eq!(Trigger::CameraActive.label(), "Camera Active (On Air)");
    }

    #[test]
    fn time_in_range_handles_daytime_and_overnight() {
        assert!(time_in_range(9 * 60, "08:00", "17:00"));
        assert!(!time_in_range(18 * 60, "08:00", "17:00"));
        assert!(time_in_range(23 * 60, "22:00", "07:00"));
        assert!(time_in_range(2 * 60, "22:00", "07:00"));
        assert!(!time_in_range(12 * 60, "22:00", "07:00"));
        assert!(!time_in_range(12 * 60, "invalid", "07:00"));
    }

    #[test]
    fn rule_conditions_and_options_roundtrip_and_default() {
        let legacy = r#"{
            "id": "old",
            "name": "Legacy Proc",
            "enabled": true,
            "triggers": [{ "type": "ProcessStart", "process_name": "steam" }],
            "action": { "type": "TurnOff" }
        }"#;
        let parsed: Rule = serde_json::from_str(legacy).expect("parse legacy");
        assert!(parsed.conditions.is_empty());
        assert!(!parsed.stop_on_match);
        assert!(!parsed.run_on_startup);
        assert_eq!(parsed.delay_secs, 0);
        assert_eq!(parsed.cooldown_secs, 0);
        assert_eq!(
            parsed.triggers[0],
            Trigger::ProcessStart {
                process_name: "steam".into(),
                match_mode: ProcessMatchMode::Exact,
            }
        );

        let restore = RgbAction::RestorePrevious;
        let enc = serde_json::to_string(&restore).unwrap();
        assert_eq!(serde_json::from_str::<RgbAction>(&enc).unwrap(), restore);
    }
}
