use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneTarget {
    pub device_id: u32,
    pub zone_id: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum DeviceTarget {
    /// Apply action to all connected devices.
    All,
    /// Apply action only to the listed device indices and/or specific device zones.
    Specific {
        #[serde(default)]
        ids: Vec<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        zones: Vec<ZoneTarget>,
    },
}

impl Default for DeviceTarget {
    fn default() -> Self {
        DeviceTarget::All
    }
}

impl DeviceTarget {
    pub fn summary(&self, known_devices: &[RgbDevice]) -> String {
        match self {
            DeviceTarget::All => "All Devices".to_string(),
            DeviceTarget::Specific { ids, zones } => {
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
}

impl From<RuleRaw> for Rule {
    fn from(raw: RuleRaw) -> Self {
        let mut triggers = raw.triggers;
        if triggers.is_empty() {
            if let Some(t) = raw.trigger {
                triggers.push(t);
            }
        }
        Rule {
            id: raw.id,
            name: raw.name,
            enabled: raw.enabled,
            triggers,
            action: raw.action,
            device_target: raw.device_target,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum Trigger {
    SystemLock,
    SystemUnlock,
    ProcessStart { process_name: String },
    ProcessStop { process_name: String },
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
}

impl Trigger {
    pub fn label(&self) -> String {
        match self {
            Trigger::SystemLock => "System Lock".to_string(),
            Trigger::SystemUnlock => "System Unlock".to_string(),
            Trigger::ProcessStart { process_name } => format!("Process Start: {process_name}"),
            Trigger::ProcessStop { process_name } => format!("Process Stop: {process_name}"),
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
    SetColor { hex: String, percent: u8 },
    SetZoneColors { assignments: Vec<ZoneColorAssignment> },
    LoadProfile { name: String },
    /// Extract colors from the current desktop wallpaper and apply them to targeted devices/zones.
    MatchWallpaper {
        #[serde(default)]
        mode: WallpaperColorMode,
        #[serde(default = "default_brightness")]
        percent: u8,
    },
}

impl RgbAction {
    pub fn summary(&self) -> String {
        match self {
            RgbAction::TurnOff => "Turn Off LEDs".to_string(),
            RgbAction::SetColor { hex, percent } => {
                format!(
                    "#{} · {}%",
                    normalize_hex(hex).unwrap_or_else(|| hex.to_uppercase()),
                    percent
                )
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
            RgbAction::MatchWallpaper { mode, percent } => {
                format!("Wallpaper · {} · {}%", mode.label(), percent)
            }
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

/// Scale `(r, g, b)` by a brightness percentage `0..=100`.
pub fn scale_rgb_brightness(r: u8, g: u8, b: u8, percent: u8) -> (u8, u8, u8) {
    let p = percent.min(100) as u32;
    (
        ((r as u32 * p) / 100) as u8,
        ((g as u32 * p) / 100) as u8,
        ((b as u32 * p) / 100) as u8,
    )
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
            zones: vec![ZoneTarget {
                device_id: 3,
                zone_id: 1,
            }],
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
                },
                ZoneColorAssignment {
                    device_id: 3,
                    zone_id: Some(1),
                    hex: "06B6D4".into(),
                    percent: 80,
                    turn_off: false,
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
            },
            device_target: DeviceTarget::All,
        };
        let encoded = serde_json::to_string(&rule).expect("serialize wallpaper rule");
        let decoded: Rule = serde_json::from_str(&encoded).expect("deserialize wallpaper rule");
        assert_eq!(decoded, rule);
        assert_eq!(Trigger::WallpaperChanged.label(), "Wallpaper Changed");
        assert_eq!(rule.action.summary(), "Wallpaper · Palette · 85%");

        let flow_action = RgbAction::MatchWallpaper {
            mode: WallpaperColorMode::Flow,
            percent: 90,
        };
        assert_eq!(flow_action.summary(), "Wallpaper · Color Flow · 90%");
    }
}
