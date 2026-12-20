use super::*;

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
    /// Map current CPU/GPU temperature (`/sys/class/hwmon`) to a blue → amber → red gradient.
    ThermalGradient {
        #[serde(default = "default_brightness")]
        percent: u8,
    },
    /// Set LED color temperature based on local time of day (warm amber at night, crisp white at midday).
    CircadianTemp {
        #[serde(default = "default_brightness")]
        percent: u8,
    },
    /// Match the desktop portal accent color (`org.freedesktop.appearance` → `accent-color`).
    MatchAccentColor {
        #[serde(default = "default_brightness")]
        percent: u8,
    },
    /// Scale currently displayed LED colors by `percent` (`1..=100`) without changing their hue.
    Dim {
        #[serde(default = "default_dim_percent")]
        percent: u8,
    },
    /// Execute a sequence of RGB actions with optional delays between steps.
    Sequence {
        steps: Vec<SequenceStep>,
    },
    /// React to audio output level using `parec` (PulseAudio/PipeWire) when available.
    AudioReactive {
        #[serde(default = "default_brightness")]
        percent: u8,
        #[serde(default = "default_audio_interval_ms")]
        interval_ms: u32,
    },
}

fn default_dim_percent() -> u8 {
    30
}

fn default_audio_interval_ms() -> u32 {
    120
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SequenceStep {
    pub action: Box<RgbAction>,
    /// Delay in milliseconds before running the next step.
    #[serde(default)]
    pub delay_ms: u64,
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
            RgbAction::ThermalGradient { percent } => format!("Thermal Gradient · {percent}%"),
            RgbAction::CircadianTemp { percent } => format!("Circadian Temp · {percent}%"),
            RgbAction::MatchAccentColor { percent } => format!("System Accent · {percent}%"),
            RgbAction::Dim { percent } => format!("Dim LEDs · {percent}%"),
            RgbAction::Sequence { steps } => format!("Sequence · {} step(s)", steps.len()),
            RgbAction::AudioReactive {
                percent,
                interval_ms,
            } => format!("Audio Reactive · {percent}% ({interval_ms}ms)"),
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

