use super::*;
use super::action::SequenceStep;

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
        restore_on_exit: false,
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

#[test]
fn solar_circadian_thermal_and_sequence_helpers() {
    let (rise, set) = compute_sunrise_sunset_minutes(172, 41.0, 29.0, 3.0);
    // Summer solstice in Istanbul: sunrise ~05:30, sunset ~20:40
    assert!((300..=390).contains(&rise), "unexpected sunrise min: {rise}");
    assert!((1180..=1300).contains(&set), "unexpected sunset min: {set}");

    let night = circadian_rgb_for_minute(60);
    let noon = circadian_rgb_for_minute(780);
    assert!(night.0 > night.2, "night should be warmer than cool");
    assert!(noon.2 >= noon.0, "noon should be cooler daylight");

    let cool = temperature_to_rgb(35.0);
    let hot = temperature_to_rgb(85.0);
    assert!(cool.2 > cool.0);
    assert!(hot.0 > hot.2);

    let seq = RgbAction::Sequence {
        steps: vec![SequenceStep {
            action: Box::new(RgbAction::Dim { percent: 40 }),
            delay_ms: 250,
        }],
    };
    let json = serde_json::to_string(&seq).unwrap();
    let decoded: RgbAction = serde_json::from_str(&json).unwrap();
    assert_eq!(seq, decoded);
}
