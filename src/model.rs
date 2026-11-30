use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum DeviceTarget {
    /// Apply action to all connected devices.
    All,
    /// Apply action only to the listed device indices.
    Specific { ids: Vec<u32> },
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
            DeviceTarget::Specific { ids } => {
                if ids.is_empty() {
                    "No devices selected".to_string()
                } else if ids.len() == 1 {
                    let id = ids[0];
                    known_devices
                        .iter()
                        .find(|d| d.id == id)
                        .map(|d| format!("#{} {}", d.id, d.name))
                        .unwrap_or_else(|| format!("Device #{id}"))
                } else {
                    format!("{} specific devices", ids.len())
                }
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RgbDevice {
    pub id: u32,
    pub name: String,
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
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum RgbAction {
    TurnOff,
    SetColor { hex: String, percent: u8 },
    LoadProfile { name: String },
}

impl RgbAction {
    pub fn summary(&self) -> String {
        match self {
            RgbAction::TurnOff => "Turn Off LEDs".to_string(),
            RgbAction::SetColor { hex, percent } => {
                format!("#{} · {}%", normalize_hex(hex).unwrap_or_else(|| hex.to_uppercase()), percent)
            }
            RgbAction::LoadProfile { name } => format!("Profile: {name}"),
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
}
