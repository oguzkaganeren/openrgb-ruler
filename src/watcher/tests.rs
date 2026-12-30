use super::*;

#[test]
fn triggers_match_all_variants() {
    assert!(triggers_match(&Trigger::SystemLock, &Trigger::SystemLock));
    assert!(!triggers_match(&Trigger::SystemLock, &Trigger::SystemUnlock));
    assert!(triggers_match(
        &Trigger::WallpaperChanged,
        &Trigger::WallpaperChanged
    ));
    assert!(!triggers_match(
        &Trigger::WallpaperChanged,
        &Trigger::SystemUnlock
    ));
    assert!(triggers_match(
        &Trigger::SessionIdle { seconds: 60 },
        &Trigger::SessionIdle { seconds: 60 }
    ));
    assert!(!triggers_match(
        &Trigger::SessionIdle { seconds: 60 },
        &Trigger::SessionIdle { seconds: 120 }
    ));
    assert!(triggers_match(
        &Trigger::ProcessStart {
            process_name: "steam".into(),
            match_mode: ProcessMatchMode::Exact,
        },
        &Trigger::ProcessStart {
            process_name: "steam".into(),
            match_mode: ProcessMatchMode::Exact,
        }
    ));
    assert!(triggers_match(
        &Trigger::TimeOfDay {
            time: "08:00".into(),
            days: vec![]
        },
        &Trigger::TimeOfDay {
            time: "08:00".into(),
            days: vec![3]
        }
    ));
    assert!(!triggers_match(
        &Trigger::TimeOfDay {
            time: "08:00".into(),
            days: vec![1, 2]
        },
        &Trigger::TimeOfDay {
            time: "08:00".into(),
            days: vec![5]
        }
    ));
}

#[test]
fn backoff_doubles_and_caps_at_max() {
    assert_eq!(next_backoff(Duration::from_secs(1)), Duration::from_secs(2));
    assert_eq!(next_backoff(Duration::from_secs(16)), MAX_BACKOFF);
    assert_eq!(next_backoff(MAX_BACKOFF), MAX_BACKOFF);
    assert_eq!(millis_until_next_minute(0, 0), 60_025);
    assert_eq!(millis_until_next_minute(59, 500_000_000), 525);
}

#[test]
fn deduplicates_rapid_duplicate_lock_events() {
    let base = Instant::now();
    assert!(!is_duplicate_trigger(&Trigger::SystemLock, base));
    // Duplicate within dedup window is suppressed
    assert!(is_duplicate_trigger(
        &Trigger::SystemLock,
        base + Duration::from_millis(200)
    ));
    // Different trigger is NOT suppressed
    assert!(!is_duplicate_trigger(
        &Trigger::SystemUnlock,
        base + Duration::from_millis(250)
    ));
    // Same trigger after window expires is allowed again
    assert!(!is_duplicate_trigger(
        &Trigger::SystemLock,
        base + TRIGGER_DEDUP_WINDOW + Duration::from_millis(50)
    ));
}

#[test]
fn does_not_deduplicate_rapid_wallpaper_changes() {
    let base = Instant::now();
    assert!(!is_duplicate_trigger(&Trigger::WallpaperChanged, base));
    // Rapid consecutive wallpaper changes are already deduplicated by fingerprint in wallpaper_watcher
    assert!(!is_duplicate_trigger(
        &Trigger::WallpaperChanged,
        base + Duration::from_millis(200)
    ));
}

#[test]
fn extract_process_names_handles_wine_proton_scripts_and_comm() {
    let wine = b"/usr/bin/wine64-preloader\0C:\\Program Files\\Game\\Cyberpunk2077.exe\0-dx12\0";
    let names = extract_process_names(wine, None);
    assert!(names.contains(&"wine64-preloader".to_string()));
    assert!(names.contains(&"Cyberpunk2077.exe".to_string()));

    let direct_win = b"Z:\\home\\user\\MyGame.exe\0";
    assert_eq!(extract_process_names(direct_win, None), vec!["MyGame.exe"]);

    let py = b"/usr/bin/python3\0/opt/tools/sync_rgb.py\0--fast\0";
    let py_names = extract_process_names(py, None);
    assert!(py_names.contains(&"python3".to_string()));
    assert!(py_names.contains(&"sync_rgb.py".to_string()));

    let java = b"java\0-Xmx2G\0-jar\0/srv/minecraft.jar\0nogui\0";
    let java_names = extract_process_names(java, None);
    assert!(java_names.contains(&"minecraft.jar".to_string()));

    assert_eq!(extract_process_names(b"", Some("kworker\n")), vec!["kworker"]);

    assert!(matches_process_name("Cyberpunk2077.exe", "cyberpunk2077.exe", ProcessMatchMode::CaseInsensitive));
    assert!(!matches_process_name("Cyberpunk2077.exe", "cyberpunk2077.exe", ProcessMatchMode::Exact));
    assert!(matches_process_name("Cyberpunk2077.exe", "cyberpunk", ProcessMatchMode::Contains));
}

#[test]
fn minutes_since_schedule_and_multi_rule_selection() {
    // Wednesday (3) 10:30
    assert_eq!(minutes_since_schedule(3, 10 * 60 + 30, "08:00", &[]), Some(150));
    // Scheduled later today -> wraps to yesterday
    assert_eq!(minutes_since_schedule(3, 10 * 60 + 30, "22:00", &[]), Some(12 * 60 + 30));
    // Restricted to Monday (1)
    assert_eq!(
        minutes_since_schedule(3, 10 * 60 + 30, "08:00", &[1]),
        Some(2 * 1440 + 150)
    );

    let make_rule = |id: &str, stop: bool, cooldown: u64, conds: Vec<RuleCondition>| Rule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        triggers: vec![Trigger::SystemLock],
        action: RgbAction::TurnOff,
        device_target: DeviceTarget::All,
        conditions: conds,
        stop_on_match: stop,
        run_on_startup: false,
        delay_secs: 0,
        cooldown_secs: cooldown,
        group: None,
        restore_on_exit: false,
    };

    let now = Instant::now();
    let rules = vec![
        make_rule("r1", false, 60, vec![]),
        make_rule("r2", true, 0, vec![RuleCondition::TimeRange { start: "22:00".into(), end: "07:00".into() }]),
        make_rule("r3", false, 0, vec![]),
    ];

    // At 12:00, r2 fails time guard -> r1 and r3 both match (r2 didn't stop_on_match)
    let last = HashMap::new();
    let m1 = select_matching_rules(&rules, &Trigger::SystemLock, 12 * 60, false, None, now, &last);
    let ids1: Vec<&str> = m1.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids1, vec!["r1", "r3"]);

    // At 23:00 with r1 on cooldown -> r2 matches and stops before r3
    let mut last2 = HashMap::new();
    last2.insert("r1".into(), now - Duration::from_secs(10));
    let m2 = select_matching_rules(&rules, &Trigger::SystemLock, 23 * 60, false, None, now, &last2);
    let ids2: Vec<&str> = m2.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids2, vec!["r2"]);
}

#[test]
fn read_max_hwmon_temp_c_picks_highest_plausible_sensor() {
    let base = std::env::temp_dir().join(format!(
        "openrgb_ruler_hwmon_{}_{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let h0 = base.join("hwmon0");
    let h1 = base.join("hwmon1");
    std::fs::create_dir_all(&h0).unwrap();
    std::fs::create_dir_all(&h1).unwrap();

    std::fs::write(h0.join("temp1_input"), "45000\n").unwrap();
    std::fs::write(h0.join("temp2_input"), "invalid\n").unwrap();
    std::fs::write(h0.join("fan1_input"), "1200\n").unwrap();
    std::fs::write(h1.join("temp1_input"), "78500\n").unwrap();
    std::fs::write(h1.join("temp3_input"), "999000\n").unwrap(); // implausible spike ignored

    assert_eq!(read_max_hwmon_temp_c(&base), Some(78));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn video_device_path_detection() {
    assert!(is_video_device_path("/dev/video0"));
    assert!(is_video_device_path("/dev/video12"));
    assert!(!is_video_device_path("/dev/video"));
    assert!(!is_video_device_path("/dev/video0 (deleted)"));
    assert!(!is_video_device_path("/dev/null"));
}

#[test]
fn simulate_trigger_reports_all_outcomes() {
    let make = |id: &str, enabled: bool, stop: bool, cooldown: u64, conds: Vec<RuleCondition>| Rule {
        id: id.into(),
        name: id.into(),
        enabled,
        triggers: vec![Trigger::SystemLock],
        action: RgbAction::TurnOff,
        device_target: DeviceTarget::All,
        conditions: conds,
        stop_on_match: stop,
        run_on_startup: false,
        delay_secs: 0,
        cooldown_secs: cooldown,
        group: None,
        restore_on_exit: false,
    };
    let now = Instant::now();
    let mut last = HashMap::new();
    last.insert("cool".into(), now - Duration::from_secs(10));

    let rules = vec![
        make("off", false, false, 0, vec![]),
        make(
            "guarded",
            true,
            false,
            0,
            vec![RuleCondition::TimeRange {
                start: "22:00".into(),
                end: "06:00".into(),
            }],
        ),
        make("cool", true, false, 60, vec![]),
        make("winner", true, true, 0, vec![]),
        make("blocked", true, false, 0, vec![]),
    ];

    let sim = simulate_trigger_with_state(&rules, &Trigger::SystemLock, 12 * 60, false, None, now, &last);
    assert_eq!(sim.len(), 5);
    assert_eq!(sim[0].outcome, SimulationOutcome::Disabled);
    assert!(matches!(sim[1].outcome, SimulationOutcome::ConditionFailed(_)));
    assert!(matches!(sim[2].outcome, SimulationOutcome::OnCooldown(_)));
    assert_eq!(sim[3].outcome, SimulationOutcome::WouldFire);
    assert_eq!(sim[4].outcome, SimulationOutcome::StoppedBy("winner".into()));
}

#[test]
fn parses_hyprland_and_sway_active_window_json() {
    let hypr = r#"{"class": "kitty", "title": "nvim main.rs"}"#;
    assert_eq!(
        parse_hyprland_active_window(hypr),
        Some(("kitty".into(), "nvim main.rs".into()))
    );
    assert_eq!(parse_hyprland_active_window("{}"), None);

    let sway = r#"{"nodes":[{"focused":false,"nodes":[{"focused":true,"app_id":"firefox","name":"GitHub"}]}]}"#;
    assert_eq!(
        parse_sway_focused_window(sway),
        Some(("firefox".into(), "GitHub".into()))
    );

    assert_eq!(
        parse_xprop_wm_class(r#"WM_CLASS(STRING) = "code", "Code""#),
        Some("Code".into())
    );
    assert_eq!(
        parse_xprop_wm_name(r#"_NET_WM_NAME(UTF8_STRING) = "main.rs - OpenRGB Ruler""#),
        Some("main.rs - OpenRGB Ruler".into())
    );
}

#[test]
fn parses_portal_color_scheme_and_accent_color() {
    assert_eq!(color_scheme_to_dark(Some(1)), Some(true));
    assert_eq!(color_scheme_to_dark(Some(2)), Some(false));
    assert_eq!(color_scheme_to_dark(Some(0)), None);
    assert_eq!(color_scheme_to_dark(None), None);

    let tuple = zbus::Variant::from((0.2f64, 0.6f64, 1.5f64));
    assert_eq!(parse_accent_color_value(&tuple), Some((0.2, 0.6, 1.0)));

    let nested = zbus::Variant::Variant(Box::new(zbus::Variant::from((0.1f64, 0.2f64, 0.3f64))));
    assert_eq!(parse_accent_color_value(&nested), Some((0.1, 0.2, 0.3)));

    let invalid = zbus::Variant::from((f64::NAN, 0.2f64, 0.3f64));
    assert_eq!(parse_accent_color_value(&invalid), None);
}

#[test]
fn active_group_condition_checks_enabled_rules_in_group() {
    let make = |id: &str, group: Option<&str>, enabled: bool| Rule {
        id: id.into(),
        name: id.into(),
        enabled,
        triggers: vec![Trigger::WallpaperChanged],
        action: RgbAction::TurnOff,
        device_target: DeviceTarget::All,
        conditions: vec![],
        stop_on_match: false,
        run_on_startup: true,
        delay_secs: 0,
        cooldown_secs: 0,
        group: group.map(ToString::to_string),
        restore_on_exit: false,
    };

    let rules = vec![
        make("work", Some("Work"), false),
        make("gaming", Some("Gaming"), true),
    ];
    let gaming_cond = [RuleCondition::ActiveGroup {
        group: "gaming".into(),
    }];
    let work_cond = [RuleCondition::ActiveGroup {
        group: "Work".into(),
    }];

    assert!(conditions_hold_with_rules(&gaming_cond, 12 * 60, false, None, &rules));
    assert!(!conditions_hold_with_rules(&work_cond, 12 * 60, false, None, &rules));
    assert!(!conditions_hold_with_rules(&gaming_cond, 12 * 60, false, None, &[]));
}
