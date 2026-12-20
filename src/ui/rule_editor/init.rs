use super::*;

impl RuleEditorView {
    pub(super) fn new(
        store: Entity<AppStore>,
        existing: Option<Rule>,
        is_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_name = existing
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let initial_triggers = existing
            .as_ref()
            .map(|r| r.triggers.clone())
            .unwrap_or_default();
        let editing_rule_id = if is_edit {
            existing.as_ref().map(|r| r.id.clone())
        } else {
            None
        };
        let editing_rule_enabled = existing.as_ref().map(|r| r.enabled).unwrap_or(true);

        let default_profile = store
            .read(cx)
            .profiles
            .first()
            .cloned()
            .unwrap_or_default();

        let (
            action_tab,
            color_hex,
            brightness,
            wallpaper_mode,
            selected_profile,
            initial_assignments,
        ) = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::TurnOff) | None => (
                0,
                "6366F1".to_string(),
                100u8,
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::SetColor { hex, percent, .. }) => (
                1,
                normalize_hex(hex).unwrap_or_else(|| "6366F1".to_string()),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::SetZoneColors { assignments }) => (
                2,
                "6366F1".to_string(),
                100u8,
                WallpaperColorMode::Vibrant,
                default_profile,
                assignments.clone(),
            ),
            Some(RgbAction::MatchWallpaper { mode, percent, .. }) => (
                3,
                "6366F1".to_string(),
                (*percent).clamp(1, 100),
                *mode,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::LoadProfile { name }) => (
                4,
                "6366F1".to_string(),
                100u8,
                WallpaperColorMode::Vibrant,
                name.clone(),
                Vec::new(),
            ),
            Some(RgbAction::RestorePrevious) => (
                5,
                "6366F1".to_string(),
                100u8,
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::SetMode { hex, percent, .. }) => (
                6,
                hex.as_deref()
                    .and_then(normalize_hex)
                    .unwrap_or_else(|| "6366F1".to_string()),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::Flash { hex, percent, .. }) => (
                7,
                normalize_hex(hex).unwrap_or_else(|| "EF4444".to_string()),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::Breathe { hex, percent, .. }) => (
                8,
                normalize_hex(hex).unwrap_or_else(|| "06B6D4".to_string()),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::GradientWave {
                hex_a, percent, ..
            }) => (
                9,
                normalize_hex(hex_a).unwrap_or_else(|| "06B6D4".to_string()),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::BatteryGradient { percent }) => (
                10,
                "22C55E".to_string(),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::AmbientSync { percent, .. }) => (
                11,
                "06B6D4".to_string(),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::ThermalGradient { percent })
            | Some(RgbAction::CircadianTemp { percent })
            | Some(RgbAction::MatchAccentColor { percent })
            | Some(RgbAction::Dim { percent })
            | Some(RgbAction::AudioReactive { percent, .. }) => (
                1,
                "06B6D4".to_string(),
                (*percent).clamp(1, 100),
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
            Some(RgbAction::Sequence { .. }) => (
                0,
                "06B6D4".to_string(),
                100u8,
                WallpaperColorMode::Vibrant,
                default_profile,
                Vec::new(),
            ),
        };

        let (specific_devices, selected_device_ids, selected_zone_targets) =
            match existing.as_ref().map(|r| &r.device_target) {
                Some(DeviceTarget::Specific { ids, zones, .. }) => (
                    true,
                    ids.iter().copied().collect(),
                    zones.iter().map(|z| (z.device_id, z.zone_id)).collect(),
                ),
                _ => (false, HashSet::new(), HashSet::new()),
            };

        let initial_conditions = existing
            .as_ref()
            .map(|r| r.conditions.clone())
            .unwrap_or_default();
        let initial_stop_on_match = existing.as_ref().is_some_and(|r| r.stop_on_match);
        let initial_run_on_startup = existing.as_ref().is_some_and(|r| r.run_on_startup);
        let initial_delay = existing.as_ref().map(|r| r.delay_secs).unwrap_or(0);
        let initial_cooldown = existing.as_ref().map(|r| r.cooldown_secs).unwrap_or(0);
        let initial_group = existing
            .as_ref()
            .and_then(|r| r.group.clone())
            .unwrap_or_default();
        let has_advanced = !initial_conditions.is_empty()
            || initial_stop_on_match
            || initial_run_on_startup
            || initial_delay > 0
            || initial_cooldown > 0;
        let initial_transition = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::SetColor { transition_ms, .. }) => *transition_ms,
            _ => 0,
        };
        let (initial_flow_speed, initial_flow_fps) = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::MatchWallpaper {
                flow_speed_ms,
                flow_fps,
                ..
            }) => (*flow_speed_ms, *flow_fps),
            _ => (default_flow_speed_ms(), default_flow_fps()),
        };
        let (initial_mode_name, initial_mode_use_color, initial_mode_speed) =
            match existing.as_ref().map(|r| &r.action) {
                Some(RgbAction::SetMode {
                    mode_name,
                    hex,
                    speed,
                    ..
                }) => (
                    mode_name.clone(),
                    hex.as_deref().is_some_and(|s| !s.trim().is_empty()),
                    speed.map(|s| s.to_string()).unwrap_or_default(),
                ),
                _ => ("Breathing".to_string(), false, "50".to_string()),
            };
        let (initial_flash_count, initial_flash_duration) =
            match existing.as_ref().map(|r| &r.action) {
                Some(RgbAction::Flash {
                    count, duration_ms, ..
                }) => (*count, *duration_ms),
                _ => (3u8, 600u32),
            };
        let initial_breathe_period = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::Breathe { period_ms, .. })
            | Some(RgbAction::GradientWave { period_ms, .. }) => *period_ms,
            _ => 2400u32,
        };
        let initial_wave_hex_b = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::GradientWave { hex_b, .. }) => {
                normalize_hex(hex_b).unwrap_or_else(|| "EC4899".to_string())
            }
            _ => "EC4899".to_string(),
        };
        let initial_ambient_interval = match existing.as_ref().map(|r| &r.action) {
            Some(RgbAction::AmbientSync { interval_ms, .. }) => *interval_ms,
            _ => 1200u32,
        };

        let name_input = cx.new(|cx| {
            let s = InputState::new(window, cx)
                .placeholder("e.g. Night Mode, Gaming Profile, Screen Lock Off");
            if initial_name.is_empty() {
                s
            } else {
                s.default_value(initial_name)
            }
        });
        let process_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. steam, obs, Game.exe"));
        let cond_start_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("22:00")
                .default_value("22:00")
        });
        let cond_end_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("07:00")
                .default_value("07:00")
        });
        let cond_proc_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. steam, Game.exe"));
        let delay_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0")
                .default_value(initial_delay.to_string())
        });
        let cooldown_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0")
                .default_value(initial_cooldown.to_string())
        });
        let group_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. Gaming, Work")
                .default_value(initial_group)
        });
        let idle_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("60")
                .default_value("60")
        });
        let battery_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("20")
                .default_value("20")
        });
        let temp_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("80")
                .default_value("80")
        });
        let transition_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0")
                .default_value(initial_transition.to_string())
        });
        let flow_speed_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("3500")
                .default_value(initial_flow_speed.to_string())
        });
        let flow_fps_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("20")
                .default_value(initial_flow_fps.to_string())
        });
        let mode_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Breathing, Rainbow...")
                .default_value(initial_mode_name)
        });
        let mode_speed_input = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("auto");
            if initial_mode_speed.is_empty() {
                s
            } else {
                s.default_value(initial_mode_speed)
            }
        });
        let flash_count_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("3")
                .default_value(initial_flash_count.to_string())
        });
        let flash_duration_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("600")
                .default_value(initial_flash_duration.to_string())
        });
        let breathe_period_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("2400")
                .default_value(initial_breathe_period.to_string())
        });
        let wave_hex_b_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("EC4899")
                .default_value(initial_wave_hex_b)
        });
        let ambient_interval_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1200")
                .default_value(initial_ambient_interval.to_string())
        });
        let time_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("08:00")
                .default_value("08:00")
        });

        let initial_hsla = hex_to_hsla(&color_hex);
        let color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_hsla));
        let brightness_slider = cx.new(|_| {
            SliderState::new()
                .min(1.0)
                .max(100.0)
                .step(1.0)
                .default_value(SliderValue::Single(brightness as f32))
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&store, |this, store, cx| {
            if this.selected_profile.is_empty()
                && let Some(first) = store.read(cx).profiles.first() {
                    this.selected_profile = first.clone();
                }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(
            &color_picker,
            |this, _, event: &ColorPickerEvent, cx| {
                let ColorPickerEvent::Change(Some(hsla)) = event else {
                    return;
                };
                this.color_hex = hsla_to_hex(*hsla);
                cx.notify();
            },
        ));
        subscriptions.push(cx.subscribe(
            &brightness_slider,
            |this, _, event: &SliderEvent, cx| {
                let val = match event {
                    SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
                };
                this.brightness = val.round().clamp(1.0, 100.0) as u8;
                cx.notify();
            },
        ));

        let mut view = Self {
            store,
            editing_rule_id,
            editing_rule_enabled,
            name_input,
            process_input,
            idle_input,
            battery_input,
            temp_input,
            time_input,
            color_picker,
            brightness_slider,
            triggers: initial_triggers,
            trigger_category: 0,
            selected_trigger_type: 0,
            process_match_mode: ProcessMatchMode::Exact,
            running_processes: Vec::new(),
            selected_days: [false; 7],
            action_tab,
            color_hex,
            brightness,
            transition_input,
            wallpaper_mode,
            flow_speed_input,
            flow_fps_input,
            mode_name_input,
            mode_use_color: initial_mode_use_color,
            mode_speed_input,
            flash_count_input,
            flash_duration_input,
            breathe_period_input,
            wave_hex_b_input,
            ambient_interval_input,
            selected_profile,
            zone_rows: Vec::new(),
            next_zone_row_id: 0,
            specific_devices,
            selected_device_ids,
            selected_zone_targets,
            conditions: initial_conditions,
            cond_type: 0,
            cond_start_input,
            cond_end_input,
            cond_locked: false,
            cond_proc_input,
            cond_proc_running: false,
            cond_proc_mode: ProcessMatchMode::Exact,
            stop_on_match: initial_stop_on_match,
            run_on_startup: initial_run_on_startup,
            delay_input,
            cooldown_input,
            group_input,
            advanced_open: has_advanced,
            error_message: None,
            info_message: None,
            testing_action: false,
            preview_tick: 0,
            _subscriptions: subscriptions,
            _preview_task: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(80))
                        .await;
                    let keep_going = this.update(cx, |view, cx| {
                        let is_animated = view.action_tab == 7
                            || view.action_tab == 8
                            || view.action_tab == 9
                            || (view.action_tab == 3
                                && view.wallpaper_mode == WallpaperColorMode::Flow);
                        if is_animated {
                            view.preview_tick = view.preview_tick.wrapping_add(1);
                            cx.notify();
                        }
                    });
                    if keep_going.is_err() {
                        break;
                    }
                }
            }),
        };

        for a in initial_assignments {
            let hex = normalize_hex(&a.hex).unwrap_or_else(|| "6366F1".to_string());
            view.push_zone_row(
                a.device_id,
                a.zone_id,
                hex,
                a.percent.clamp(1, 100),
                a.turn_off,
                window,
                cx,
            );
        }

        view.refresh_running_processes(cx);
        view
    }

}
