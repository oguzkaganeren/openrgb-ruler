use std::cell::Cell;
use std::collections::HashSet;

use chrono::Local;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        h_flex,
        input::{Input, InputState},
        scroll::ScrollableElement as _,
        slider::{Slider, SliderEvent, SliderState, SliderValue},
        tab::{Tab, TabBar},
        tag::Tag,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::app_state;
use crate::model::{
    DeviceTarget, ProcessMatchMode, RgbAction, Rule, RuleCondition, Trigger, WallpaperColorMode,
    ZoneColorAssignment, ZoneTarget, default_flow_fps, default_flow_speed_ms, format_rgb_hex,
    normalize_hex, parse_hex_rgb, parse_time_hhmm, scale_rgb_brightness, zone_display_label,
};
use crate::openrgb;
use crate::ui::state::{
    AppStore, hex_scaled_to_hsla, hex_to_hsla, hsla_to_hex, push_toast, refresh_hardware_async,
    refresh_wallpaper_async, sample_running_processes,
};
use crate::wallpaper;

const TRIGGER_TYPES: &[(usize, &str)] = &[
    (0, "System Lock"),
    (1, "System Unlock"),
    (8, "Time of Day"),
    (2, "Process Start"),
    (3, "Process Stop"),
    (4, "Session Idle"),
    (5, "Session Active"),
    (6, "Suspend"),
    (7, "Resume"),
    (9, "Wallpaper Changed"),
    (10, "AC Power"),
    (11, "On Battery"),
    (12, "Battery Low"),
    (13, "Theme: Dark"),
    (14, "Theme: Light"),
];

const ACTION_TYPES: &[(usize, &str)] = &[
    (0, "Off"),
    (1, "Color"),
    (2, "Zones"),
    (3, "Wallpaper"),
    (4, "Profile"),
    (6, "Mode"),
    (7, "Flash"),
    (5, "Restore"),
];

const MODE_PRESETS: &[&str] = &[
    "Breathing",
    "Spectrum Cycle",
    "Rainbow",
    "Static",
    "Flashing",
    "Chase",
];

const LED_PRESETS: &[(&str, &str)] = &[
    ("Red", "EF4444"),
    ("Orange", "F97316"),
    ("Amber", "F59E0B"),
    ("Emerald", "22C55E"),
    ("Cyan", "06B6D4"),
    ("Sky", "38BDF8"),
    ("Blue", "3B82F6"),
    ("Indigo", "6366F1"),
    ("Violet", "8B5CF6"),
    ("Pink", "EC4899"),
    ("Warm", "FFD8A8"),
    ("White", "FFFFFF"),
];

const DAY_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

struct EditorZoneRow {
    row_id: usize,
    device_id: u32,
    zone_id: Option<u32>,
    hex: String,
    percent: u8,
    turn_off: bool,
    picker: Entity<ColorPickerState>,
    _sub: Subscription,
}

pub struct RuleEditorView {
    store: Entity<AppStore>,
    editing_rule_id: Option<String>,
    editing_rule_enabled: bool,

    name_input: Entity<InputState>,
    process_input: Entity<InputState>,
    idle_input: Entity<InputState>,
    battery_input: Entity<InputState>,
    time_input: Entity<InputState>,
    color_picker: Entity<ColorPickerState>,
    brightness_slider: Entity<SliderState>,

    triggers: Vec<Trigger>,
    selected_trigger_type: usize,
    process_match_mode: ProcessMatchMode,
    running_processes: Vec<String>,
    selected_days: [bool; 7],

    action_tab: usize,
    color_hex: String,
    brightness: u8,
    transition_input: Entity<InputState>,
    wallpaper_mode: WallpaperColorMode,
    flow_speed_input: Entity<InputState>,
    flow_fps_input: Entity<InputState>,
    mode_name_input: Entity<InputState>,
    mode_use_color: bool,
    mode_speed_input: Entity<InputState>,
    flash_count_input: Entity<InputState>,
    flash_duration_input: Entity<InputState>,
    selected_profile: String,
    zone_rows: Vec<EditorZoneRow>,
    next_zone_row_id: usize,

    specific_devices: bool,
    selected_device_ids: HashSet<u32>,
    selected_zone_targets: HashSet<(u32, u32)>,

    conditions: Vec<RuleCondition>,
    cond_type: usize,
    cond_start_input: Entity<InputState>,
    cond_end_input: Entity<InputState>,
    cond_locked: bool,
    cond_proc_input: Entity<InputState>,
    cond_proc_running: bool,
    cond_proc_mode: ProcessMatchMode,

    stop_on_match: bool,
    run_on_startup: bool,
    delay_input: Entity<InputState>,
    cooldown_input: Entity<InputState>,

    error_message: Option<String>,
    info_message: Option<String>,
    testing_action: bool,

    _subscriptions: Vec<Subscription>,
}

impl RuleEditorView {
    pub fn open_in_sheet(
        store: Entity<AppStore>,
        existing: Option<Rule>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let is_edit = existing.is_some();
        Self::open_sheet_internal(store, existing, is_edit, window, cx);
    }

    pub fn open_draft_in_sheet(
        store: Entity<AppStore>,
        draft: Rule,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::open_sheet_internal(store, Some(draft), false, window, cx);
    }

    fn open_sheet_internal(
        store: Entity<AppStore>,
        existing: Option<Rule>,
        is_edit: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = cx.new(|cx| Self::new(store, existing, is_edit, window, cx));
        let editor_for_footer = editor.clone();
        let editor_for_body = editor.clone();
        let initial_focus = Cell::new(true);

        window.open_sheet(cx, move |sheet, window, cx| {
            if initial_focus.replace(false) {
                let focus_handle = editor_for_body.read(cx).name_input.focus_handle(cx);
                focus_handle.focus(window, cx);
            }

            let testing = editor_for_footer.read(cx).testing_action;
            let e_test = editor_for_footer.clone();
            let e_save = editor_for_footer.clone();

            sheet
                .size(px(580.))
                .resizable(false)
                .overlay(true)
                .overlay_closable(true)
                .title(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(if is_edit {
                                IconName::Pencil
                            } else {
                                IconName::Sparkles
                            })
                            .small()
                            .text_color(cx.theme().primary),
                        )
                        .child(if is_edit {
                            "Edit Automation Rule"
                        } else {
                            "Create Automation Rule"
                        }),
                )
                .child(editor_for_body.clone())
                .footer(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("editor-test-btn")
                                .secondary()
                                .icon(IconName::Play)
                                .label(if testing {
                                    "Testing..."
                                } else {
                                    "Test Action"
                                })
                                .loading(testing)
                                .disabled(testing)
                                .on_click(move |_, window, cx| {
                                    e_test.update(cx, |ed, cx| ed.run_test_action(window, cx));
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("editor-cancel-btn")
                                        .ghost()
                                        .label("Cancel")
                                        .on_click(|_, window, cx| {
                                            window.close_sheet(cx);
                                        }),
                                )
                                .child(
                                    Button::new("editor-save-btn")
                                        .primary()
                                        .icon(IconName::Check)
                                        .label(if is_edit { "Update Rule" } else { "Save Rule" })
                                        .on_click(move |_, window, cx| {
                                            e_save.update(cx, |ed, cx| ed.save_rule(window, cx));
                                        }),
                                ),
                        ),
                )
        });
    }

    fn new(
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
            if this.selected_profile.is_empty() {
                if let Some(first) = store.read(cx).profiles.first() {
                    this.selected_profile = first.clone();
                }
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
            time_input,
            color_picker,
            brightness_slider,
            triggers: initial_triggers,
            selected_trigger_type: 0,
            process_match_mode: ProcessMatchMode::Exact,
            running_processes: sample_running_processes(),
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
            error_message: None,
            info_message: None,
            testing_action: false,
            _subscriptions: subscriptions,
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

        view
    }

    #[allow(clippy::too_many_arguments)]
    fn push_zone_row(
        &mut self,
        device_id: u32,
        zone_id: Option<u32>,
        hex: String,
        percent: u8,
        turn_off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .zone_rows
            .iter()
            .any(|r| r.device_id == device_id && r.zone_id == zone_id)
        {
            return;
        }
        let row_id = self.next_zone_row_id;
        self.next_zone_row_id += 1;

        let initial_hsla = hex_to_hsla(&hex);
        let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_hsla));
        let sub = cx.subscribe(&picker, move |this, _, event: &ColorPickerEvent, cx| {
            let ColorPickerEvent::Change(Some(hsla)) = event else {
                return;
            };
            if let Some(row) = this.zone_rows.iter_mut().find(|r| r.row_id == row_id) {
                row.hex = hsla_to_hex(*hsla);
                row.turn_off = false;
                cx.notify();
            }
        });
        self.zone_rows.push(EditorZoneRow {
            row_id,
            device_id,
            zone_id,
            hex,
            percent,
            turn_off,
            picker,
            _sub: sub,
        });
    }

    fn add_all_zones_for_device(
        &mut self,
        device_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zones = self
            .store
            .read(cx)
            .devices
            .iter()
            .find(|d| d.id == device_id)
            .map(|d| d.zones.clone())
            .unwrap_or_default();

        const DEFAULTS: [&str; 6] = ["EF4444", "06B6D4", "8B5CF6", "22C55E", "F59E0B", "EC4899"];
        for (i, z) in zones.into_iter().enumerate() {
            let initial_hex = z
                .current_hex
                .as_deref()
                .filter(|h| !h.eq_ignore_ascii_case("000000"))
                .and_then(normalize_hex)
                .unwrap_or_else(|| DEFAULTS[i % DEFAULTS.len()].to_string());
            self.push_zone_row(device_id, Some(z.id), initial_hex, 100, false, window, cx);
        }
        self.error_message = None;
        cx.notify();
    }

    fn add_current_trigger(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error_message = None;
        self.info_message = None;

        let trigger = match self.selected_trigger_type {
            0 => Trigger::SystemLock,
            1 => Trigger::SystemUnlock,
            2 => {
                let name = self.process_input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    self.error_message = Some("Enter a process name (e.g. steam).".to_string());
                    cx.notify();
                    return;
                }
                Trigger::ProcessStart {
                    process_name: name,
                    match_mode: self.process_match_mode,
                }
            }
            3 => {
                let name = self.process_input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    self.error_message = Some("Enter a process name (e.g. steam).".to_string());
                    cx.notify();
                    return;
                }
                Trigger::ProcessStop {
                    process_name: name,
                    match_mode: self.process_match_mode,
                }
            }
            4 => {
                let raw = self.idle_input.read(cx).value().to_string();
                let Ok(secs) = raw.trim().parse::<u64>() else {
                    self.error_message =
                        Some("Idle timeout must be a valid number of seconds (1–86400).".into());
                    cx.notify();
                    return;
                };
                if !(1..=86400).contains(&secs) {
                    self.error_message =
                        Some("Idle timeout must be between 1 and 86400 seconds.".into());
                    cx.notify();
                    return;
                }
                Trigger::SessionIdle { seconds: secs }
            }
            5 => Trigger::SessionActive,
            6 => Trigger::Suspend,
            7 => Trigger::Resume,
            8 => {
                let raw = self.time_input.read(cx).value().to_string();
                let Some(normalized) = parse_time_hhmm(&raw) else {
                    self.error_message = Some(
                        "Time must be in 24-hour HH:MM format (e.g. 08:00 or 22:30).".into(),
                    );
                    cx.notify();
                    return;
                };
                self.time_input.update(cx, |input, cx| {
                    input.set_value(normalized.clone(), window, cx);
                });
                let days: Vec<u8> = self
                    .selected_days
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &active)| active.then_some(i as u8))
                    .collect();
                Trigger::TimeOfDay {
                    time: normalized,
                    days,
                }
            }
            9 => Trigger::WallpaperChanged,
            10 => Trigger::PowerAc,
            11 => Trigger::PowerBattery,
            12 => {
                let raw = self.battery_input.read(cx).value().to_string();
                let Ok(threshold) = raw.trim().parse::<u8>() else {
                    self.error_message =
                        Some("Battery threshold must be between 1 and 99%.".into());
                    cx.notify();
                    return;
                };
                if !(1..=99).contains(&threshold) {
                    self.error_message =
                        Some("Battery threshold must be between 1 and 99%.".into());
                    cx.notify();
                    return;
                }
                Trigger::BatteryLow { threshold }
            }
            13 => Trigger::ThemeDark,
            14 => Trigger::ThemeLight,
            _ => return,
        };

        if self.triggers.contains(&trigger) {
            self.error_message = Some("That exact trigger is already added to this rule.".into());
            cx.notify();
            return;
        }
        self.triggers.push(trigger);
        cx.notify();
    }

    fn adjust_idle(&mut self, delta: i64, window: &mut Window, cx: &mut Context<Self>) {
        let current: i64 = self
            .idle_input
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(60);
        let next = (current + delta).clamp(1, 86400);
        self.idle_input.update(cx, |input, cx| {
            input.set_value(next.to_string(), window, cx);
        });
        cx.notify();
    }

    fn set_idle_value(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let val = value.to_string();
        self.idle_input.update(cx, |input, cx| {
            input.set_value(val, window, cx);
        });
        cx.notify();
    }

    fn select_preset_color(&mut self, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.color_hex = hex.to_uppercase();
        let hsla = hex_to_hsla(&self.color_hex);
        self.color_picker.update(cx, |picker, cx| {
            picker.set_value(hsla, window, cx);
        });
        cx.notify();
    }

    fn build_action(&self, cx: &Context<Self>) -> Result<RgbAction, String> {
        match self.action_tab {
            0 => Ok(RgbAction::TurnOff),
            1 => {
                let hex = normalize_hex(&self.color_hex)
                    .ok_or_else(|| "Pick a valid RGB color before continuing.".to_string())?;
                let raw_ms = self.transition_input.read(cx).value().trim().to_string();
                let transition_ms = if raw_ms.is_empty() {
                    0
                } else {
                    raw_ms
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| v <= 10_000)
                        .ok_or_else(|| "Fade duration must be between 0 and 10000 ms.".to_string())?
                };
                Ok(RgbAction::SetColor {
                    hex,
                    percent: self.brightness.clamp(1, 100),
                    transition_ms,
                })
            }
            2 => {
                if self.zone_rows.is_empty() {
                    return Err(
                        "Add at least one device or RGB zone color assignment before continuing."
                            .into(),
                    );
                }
                let known_devices = self.store.read(cx).devices.clone();
                let mut assignments = Vec::with_capacity(self.zone_rows.len());
                for row in &self.zone_rows {
                    let hex = if row.turn_off {
                        "000000".to_string()
                    } else {
                        normalize_hex(&row.hex).ok_or_else(|| {
                            format!("Invalid hex color \"{}\" on device #{}", row.hex, row.device_id)
                        })?
                    };
                    let dev = known_devices.iter().find(|d| d.id == row.device_id);
                    let device_name = dev.map(|d| d.name.clone());
                    let zone_name = row.zone_id.and_then(|zid| {
                        dev.and_then(|d| d.zones.iter().find(|z| z.id == zid))
                            .map(|z| z.name.clone())
                    });
                    assignments.push(ZoneColorAssignment {
                        device_id: row.device_id,
                        zone_id: row.zone_id,
                        hex,
                        percent: row.percent.clamp(1, 100),
                        turn_off: row.turn_off,
                        device_name,
                        zone_name,
                    });
                }
                Ok(RgbAction::SetZoneColors { assignments })
            }
            3 => {
                let raw_spd = self.flow_speed_input.read(cx).value().trim().to_string();
                let flow_speed_ms = if raw_spd.is_empty() {
                    default_flow_speed_ms()
                } else {
                    raw_spd
                        .parse::<u32>()
                        .ok()
                        .filter(|&v| (500..=30_000).contains(&v))
                        .ok_or_else(|| {
                            "Flow speed must be between 500 and 30000 ms per color.".to_string()
                        })?
                };
                let raw_fps = self.flow_fps_input.read(cx).value().trim().to_string();
                let flow_fps = if raw_fps.is_empty() {
                    default_flow_fps()
                } else {
                    raw_fps
                        .parse::<u8>()
                        .ok()
                        .filter(|&v| (1..=60).contains(&v))
                        .ok_or_else(|| "Flow FPS must be between 1 and 60.".to_string())?
                };
                Ok(RgbAction::MatchWallpaper {
                    mode: self.wallpaper_mode,
                    percent: self.brightness.clamp(1, 100),
                    flow_speed_ms,
                    flow_fps,
                })
            }
            4 => {
                let name = self.selected_profile.trim().to_string();
                if name.is_empty() {
                    return Err(
                        "Select an OpenRGB profile first (or create one in OpenRGB).".into(),
                    );
                }
                Ok(RgbAction::LoadProfile { name })
            }
            5 => Ok(RgbAction::RestorePrevious),
            6 => {
                let mode_name = self.mode_name_input.read(cx).value().trim().to_string();
                if mode_name.is_empty() {
                    return Err("Enter a hardware mode name (e.g. Breathing, Rainbow).".into());
                }
                let hex = if self.mode_use_color {
                    Some(
                        normalize_hex(&self.color_hex)
                            .ok_or_else(|| "Pick a valid RGB color for the mode.".to_string())?,
                    )
                } else {
                    None
                };
                let raw_spd = self.mode_speed_input.read(cx).value().trim().to_string();
                let speed = if raw_spd.is_empty() {
                    None
                } else {
                    Some(
                        raw_spd
                            .parse::<u8>()
                            .ok()
                            .filter(|&v| v <= 100)
                            .ok_or_else(|| "Mode speed must be between 0 and 100%.".to_string())?,
                    )
                };
                Ok(RgbAction::SetMode {
                    mode_name,
                    hex,
                    percent: self.brightness.clamp(1, 100),
                    speed,
                })
            }
            7 => {
                let hex = normalize_hex(&self.color_hex)
                    .ok_or_else(|| "Pick a valid RGB color for the flash.".to_string())?;
                let count = self
                    .flash_count_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|&v| (1..=10).contains(&v))
                    .ok_or_else(|| "Flash count must be between 1 and 10.".to_string())?;
                let duration_ms = self
                    .flash_duration_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| (150..=3000).contains(&v))
                    .ok_or_else(|| "Flash duration must be between 150 and 3000 ms.".to_string())?;
                Ok(RgbAction::Flash {
                    hex,
                    percent: self.brightness.clamp(1, 100),
                    count,
                    duration_ms,
                })
            }
            _ => Err("Unknown action type selected.".into()),
        }
    }

    fn build_target(&self, cx: &Context<Self>) -> Result<DeviceTarget, String> {
        // Zone Colors carries explicit per-row targets; Load Profile and Restore apply globally.
        if self.action_tab == 2
            || self.action_tab == 4
            || self.action_tab == 5
            || !self.specific_devices
        {
            return Ok(DeviceTarget::All);
        }
        let known_devices = self.store.read(cx).devices.clone();
        let mut ids: Vec<u32> = self.selected_device_ids.iter().copied().collect();
        ids.sort_unstable();
        let device_names: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                known_devices
                    .iter()
                    .find(|d| d.id == *id)
                    .map(|d| d.name.clone())
            })
            .collect();
        let paired_names = if device_names.len() == ids.len() {
            device_names
        } else {
            Vec::new()
        };
        let mut zones: Vec<ZoneTarget> = self
            .selected_zone_targets
            .iter()
            .filter(|(dev_id, _)| !self.selected_device_ids.contains(dev_id))
            .map(|&(dev_id, zone_id)| ZoneTarget::from_known(dev_id, zone_id, &known_devices))
            .collect();
        zones.sort();
        if ids.is_empty() && zones.is_empty() {
            return Err(
                "Select at least one target device or RGB zone, or switch to All Devices.".into(),
            );
        }
        Ok(DeviceTarget::Specific {
            ids,
            zones,
            device_names: paired_names,
        })
    }

    fn add_condition(&mut self, cx: &mut Context<Self>) {
        self.error_message = None;
        let cond = match self.cond_type {
            0 => {
                let Some(start) = parse_time_hhmm(&self.cond_start_input.read(cx).value()) else {
                    self.error_message = Some("Condition start time must be HH:MM (24-hour).".into());
                    cx.notify();
                    return;
                };
                let Some(end) = parse_time_hhmm(&self.cond_end_input.read(cx).value()) else {
                    self.error_message = Some("Condition end time must be HH:MM (24-hour).".into());
                    cx.notify();
                    return;
                };
                RuleCondition::TimeRange { start, end }
            }
            1 => RuleCondition::SessionLocked {
                locked: self.cond_locked,
            },
            2 => {
                let name = self.cond_proc_input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    self.error_message = Some("Enter a process name for the condition.".into());
                    cx.notify();
                    return;
                }
                RuleCondition::ProcessRunning {
                    process_name: name,
                    running: self.cond_proc_running,
                    match_mode: self.cond_proc_mode,
                }
            }
            _ => return,
        };
        if !self.conditions.contains(&cond) {
            self.conditions.push(cond);
        }
        cx.notify();
    }

    fn run_test_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.error_message = None;
        self.info_message = None;

        let action = match self.build_action(cx) {
            Ok(a) => a,
            Err(e) => {
                self.error_message = Some(e);
                cx.notify();
                return;
            }
        };
        let target = match self.build_target(cx) {
            Ok(t) => t,
            Err(e) => {
                self.error_message = Some(e);
                cx.notify();
                return;
            }
        };

        self.testing_action = true;
        cx.notify();
        cx.refresh_windows();

        let store = self.store.clone();
        let action_label = action.summary();
        let action_cache = action.clone();
        let target_cache = target.clone();
        let is_wallpaper_action = matches!(action, RgbAction::MatchWallpaper { .. });
        let rule_name = {
            let n = self.name_input.read(cx).value().trim().to_string();
            if n.is_empty() {
                "Editor Test".to_string()
            } else {
                n
            }
        };

        cx.spawn(async move |this, cx| {
            let (timestamp, res, refreshed_palette) = cx
                .background_executor()
                .spawn(async move {
                    let res = openrgb::execute_action(&action, &target);
                    let palette = if is_wallpaper_action && res.is_ok() {
                        wallpaper::current_wallpaper_palette().ok()
                    } else {
                        None
                    };
                    let timestamp = Local::now().format("%H:%M:%S").to_string();
                    (timestamp, res, palette)
                })
                .await;

            cx.update(|cx| {
                let err_opt = res.as_ref().err().cloned();
                store.update(cx, |s, cx| {
                    if let Some(palette) = refreshed_palette {
                        s.wallpaper_palette = Some(palette);
                        s.wallpaper_error = None;
                    }
                    if res.is_ok() {
                        s.apply_cached_action_colors(&action_cache, &target_cache, cx);
                        s.hardware_generation = s.hardware_generation.wrapping_add(1);
                    }
                    s.record_activity(
                        timestamp,
                        rule_name,
                        "Editor Test".to_string(),
                        action_label.clone(),
                        err_opt.clone(),
                        cx,
                    );
                });

                let _ = this.update(cx, |ed, cx| {
                    ed.testing_action = false;
                    match res {
                        Ok(()) => {
                            ed.info_message = Some(format!("Action executed: {action_label}"));
                            ed.error_message = None;
                        }
                        Err(e) => {
                            ed.error_message = Some(e);
                            ed.info_message = None;
                        }
                    }
                    cx.notify();
                });
                cx.refresh_windows();
            });
        })
        .detach();
    }

    fn save_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error_message = None;

        let name = self.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error_message = Some("Rule name cannot be empty.".into());
            cx.notify();
            return;
        }

        if self.triggers.is_empty() {
            self.error_message =
                Some("Add at least one trigger using '+ Add Trigger to Rule' before saving.".into());
            cx.notify();
            return;
        }

        let action = match self.build_action(cx) {
            Ok(a) => a,
            Err(e) => {
                self.error_message = Some(e);
                cx.notify();
                return;
            }
        };

        let device_target = match self.build_target(cx) {
            Ok(t) => t,
            Err(e) => {
                self.error_message = Some(e);
                cx.notify();
                return;
            }
        };

        let delay_raw = self.delay_input.read(cx).value().trim().to_string();
        let delay_secs = if delay_raw.is_empty() {
            0
        } else {
            match delay_raw.parse::<u64>() {
                Ok(v) if v <= 3600 => v,
                _ => {
                    self.error_message = Some("Delay must be between 0 and 3600 seconds.".into());
                    cx.notify();
                    return;
                }
            }
        };

        let cooldown_raw = self.cooldown_input.read(cx).value().trim().to_string();
        let cooldown_secs = if cooldown_raw.is_empty() {
            0
        } else {
            match cooldown_raw.parse::<u64>() {
                Ok(v) if v <= 86400 => v,
                _ => {
                    self.error_message =
                        Some("Cooldown must be between 0 and 86400 seconds.".into());
                    cx.notify();
                    return;
                }
            }
        };

        let is_edit = self.editing_rule_id.is_some();
        let id = self
            .editing_rule_id
            .clone()
            .unwrap_or_else(app_state::generate_id);
        let rule = Rule {
            id,
            name: name.clone(),
            enabled: self.editing_rule_enabled,
            triggers: self.triggers.clone(),
            action,
            device_target,
            conditions: self.conditions.clone(),
            stop_on_match: self.stop_on_match,
            run_on_startup: self.run_on_startup,
            delay_secs,
            cooldown_secs,
        };

        let rules_handle = self.store.read(cx).rules.clone();
        let save_res = if is_edit {
            app_state::update_rule(&rules_handle, rule)
        } else {
            app_state::add_rule(&rules_handle, rule)
        };

        match save_res {
            Ok(()) => {
                self.store.update(cx, |_, cx| cx.notify());
                window.close_sheet(cx);
                let msg = if is_edit {
                    format!("Updated rule \"{name}\"")
                } else {
                    format!("Created rule \"{name}\"")
                };
                push_toast(window, msg, false, cx);
            }
            Err(e) => {
                self.error_message = Some(format!("Failed to save rule: {e}"));
                cx.notify();
            }
        }
    }

    fn render_triggers_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.triggers.len();
        let badge_text = if count == 0 {
            "None added yet".to_string()
        } else if count == 1 {
            "1 trigger active".to_string()
        } else {
            format!("{count} triggers (any matches)")
        };

        v_flex()
            .gap_3()
            .p_3p5()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.32))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("TRIGGERS"),
                    )
                    .child(if count == 0 {
                        Tag::warning().outline().small().child(badge_text)
                    } else {
                        Tag::info().outline().small().child(badge_text)
                    }),
            )
            .when(!self.triggers.is_empty(), |this| {
                this.child(
                    v_flex().gap_1p5().children(
                        self.triggers.iter().enumerate().map(|(idx, trig)| {
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2p5()
                                .py_1p5()
                                .rounded(theme.radius_tokens().md)
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            Icon::new(IconName::Zap)
                                                .xsmall()
                                                .text_color(theme.info),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .truncate()
                                                .text_color(theme.foreground)
                                                .child(trig.label()),
                                        ),
                                )
                                .child(
                                    Button::new(("remove-trig", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if idx < this.triggers.len() {
                                                this.triggers.remove(idx);
                                                cx.notify();
                                            }
                                        })),
                                )
                        }),
                    ),
                )
            })
            .child(v_flex().gap_1p5().children(TRIGGER_TYPES.chunks(3).enumerate().map(
                |(row_idx, row)| {
                    h_flex()
                        .id(("trig-grid-row", row_idx))
                        .gap_1p5()
                        .children(row.iter().map(|&(type_id, label)| {
                            let selected = self.selected_trigger_type == type_id;
                            let btn = Button::new(("trig-type", type_id))
                                .small()
                                .flex_1()
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_trigger_type = type_id;
                                    this.error_message = None;
                                    cx.notify();
                                }));
                            if selected { btn.primary() } else { btn.outline() }
                        }))
                },
            )))
            .when(
                self.selected_trigger_type == 2 || self.selected_trigger_type == 3,
                |this| {
                    this.child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&self.process_input).small()))
                                    .child(
                                        Button::new("scan-procs")
                                            .outline()
                                            .small()
                                            .icon(IconName::RefreshCw)
                                            .label("Scan")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.running_processes = sample_running_processes();
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("Match:"),
                                    )
                                    .child(
                                        TabBar::new("proc-match-mode")
                                            .segmented()
                                            .xsmall()
                                            .selected_index(self.process_match_mode.index())
                                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                this.process_match_mode =
                                                    ProcessMatchMode::from_index(*ix);
                                                cx.notify();
                                            }))
                                            .child(Tab::new().label("Exact"))
                                            .child(Tab::new().label("Ignore Case"))
                                            .child(Tab::new().label("Contains")),
                                    ),
                            )
                            .when(!self.running_processes.is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Running processes (click to fill):"),
                                        )
                                        .child(
                                            h_flex().flex_wrap().gap_1().children(
                                                self.running_processes.iter().enumerate().map(
                                                    |(i, proc_name)| {
                                                        let pname = proc_name.clone();
                                                        Button::new(("proc-chip", i))
                                                            .outline()
                                                            .xsmall()
                                                            .label(proc_name.clone())
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let p = pname.clone();
                                                                    this.process_input.update(
                                                                        cx,
                                                                        |input, cx| {
                                                                            input.set_value(
                                                                                p, window, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            ))
                                                    },
                                                ),
                                            ),
                                        ),
                                )
                            }),
                    )
                },
            )
            .when(self.selected_trigger_type == 12, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Fire when battery drops to or below (%):"),
                        )
                        .child(div().w(px(76.)).child(Input::new(&self.battery_input).small())),
                )
            })
            .when(self.selected_trigger_type == 4, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Idle seconds:"),
                                )
                                .child(Button::new("idle-m10").outline().xsmall().label("-10").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(-10, window, cx)),
                                ))
                                .child(Button::new("idle-m1").outline().xsmall().label("-1").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(-1, window, cx)),
                                ))
                                .child(div().w(px(88.)).child(Input::new(&self.idle_input).small()))
                                .child(Button::new("idle-p1").outline().xsmall().label("+1").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(1, window, cx)),
                                ))
                                .child(Button::new("idle-p10").outline().xsmall().label("+10").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(10, window, cx)),
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Presets:"),
                                )
                                .children(
                                    [
                                        ("30s", "30"),
                                        ("1m", "60"),
                                        ("5m", "300"),
                                        ("10m", "600"),
                                        ("30m", "1800"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(p_idx, (lbl, secs))| {
                                        Button::new(("idle-preset", p_idx))
                                            .ghost()
                                            .xsmall()
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_idle_value(secs, window, cx);
                                            }))
                                    }),
                                ),
                        ),
                )
            })
            .when(self.selected_trigger_type == 8, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("24h Time (HH:MM):"),
                                )
                                .child(div().w(px(96.)).child(Input::new(&self.time_input).small()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Unchecked = every day"),
                                ),
                        )
                        .child(h_flex().gap_1().children(DAY_NAMES.iter().enumerate().map(
                            |(day_idx, name)| {
                                let active = self.selected_days[day_idx];
                                let btn = Button::new(("day-pill", day_idx))
                                    .xsmall()
                                    .flex_1()
                                    .label(*name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_days[day_idx] = !this.selected_days[day_idx];
                                        cx.notify();
                                    }));
                                if active { btn.primary() } else { btn.outline() }
                            },
                        ))),
                )
            })
            .when(self.selected_trigger_type == 9, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .px_2p5()
                        .py_2()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::Sparkles)
                                .xsmall()
                                .text_color(theme.primary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Fires automatically whenever your desktop wallpaper or solid background color changes."),
                        ),
                )
            })
            .child(
                h_flex().justify_end().child(
                    Button::new("add-trigger-btn")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("Add Trigger to Rule")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_current_trigger(window, cx);
                        })),
                ),
            )
    }

    fn render_action_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let profiles = store_snap.profiles.clone();
        let devices = store_snap.devices.clone();
        let refreshing = store_snap.hardware_refreshing;
        let wp_palette = store_snap.wallpaper_palette.clone();
        let wp_error = store_snap.wallpaper_error.clone();
        let wp_refreshing = store_snap.wallpaper_refreshing;

        let base_hsla = hex_to_hsla(&self.color_hex);
        let scaled_hsla = hex_scaled_to_hsla(&self.color_hex, self.brightness);
        let (r, g, b) = parse_hex_rgb(&self.color_hex).unwrap_or((99, 102, 241));
        let (sr, sg, sb) = scale_rgb_brightness(r, g, b, self.brightness);
        let scaled_hex = format_rgb_hex(sr, sg, sb);

        v_flex()
            .gap_3()
            .p_3p5()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.32))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child("RGB ACTION"),
            )
            .child(h_flex().flex_wrap().gap_1().children(
                ACTION_TYPES.iter().map(|&(idx, label)| {
                    let selected = self.action_tab == idx;
                    let btn = Button::new(("ed-action-pill", idx))
                        .xsmall()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_tab = idx;
                            this.error_message = None;
                            cx.notify();
                        }));
                    if selected {
                        btn.primary()
                    } else {
                        btn.outline()
                    }
                }),
            ))
            .when(self.action_tab == 0, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::Power)
                                .small()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Turns off LEDs on the targeted OpenRGB devices or RGB zones."),
                        ),
                )
            })
            .when(self.action_tab == 1, |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            ColorPicker::new(&self.color_picker)
                                                .small()
                                                .label(format!("#{}", self.color_hex)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Palette & HSLA picker"),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .px_2()
                                        .py_1()
                                        .rounded(theme.radius_tokens().md)
                                        .bg(theme.secondary.opacity(0.6))
                                        .border_1()
                                        .border_color(theme.border)
                                        .child(
                                            div()
                                                .size(px(14.))
                                                .rounded_full()
                                                .bg(base_hsla)
                                                .border_1()
                                                .border_color(theme.border),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("→"),
                                        )
                                        .child(
                                            div()
                                                .size(px(14.))
                                                .rounded_full()
                                                .bg(scaled_hsla)
                                                .border_1()
                                                .border_color(theme.border),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.foreground)
                                                .child(format!("#{scaled_hex}")),
                                        ),
                                ),
                        )
                        .child(
                            h_flex().gap_1p5().flex_wrap().children(
                                LED_PRESETS.iter().enumerate().map(|(p_idx, &(_, hex))| {
                                    let is_selected = self.color_hex.eq_ignore_ascii_case(hex);
                                    let swatch_color = hex_to_hsla(hex);
                                    div()
                                        .id(("led-preset", p_idx))
                                        .cursor_pointer()
                                        .size(px(24.))
                                        .rounded(theme.radius_tokens().sm)
                                        .bg(swatch_color)
                                        .border_2()
                                        .border_color(if is_selected {
                                            theme.foreground
                                        } else {
                                            theme.border
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_preset_color(hex, window, cx);
                                        }))
                                }),
                            ),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.muted_foreground)
                                                .child("Brightness Scaling"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(format!("{}%", self.brightness)),
                                        ),
                                )
                                .child(Slider::new(&self.brightness_slider)),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Smooth fade (ms, 0 = instant):"),
                                )
                                .child(div().w(px(88.)).child(Input::new(&self.transition_input).small())),
                        ),
                )
            })
            .when(self.action_tab == 2, |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Assign independent colors (or Off) to each RGB header/zone or device:"),
                                )
                                .child(
                                    Button::new("ed-refresh-zones")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
                                        .loading(refreshing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            refresh_hardware_async(
                                                this.store.clone(),
                                                Some(window.window_handle()),
                                                true,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when(!self.zone_rows.is_empty(), |this| {
                            this.child(
                                v_flex().gap_1p5().children(self.zone_rows.iter().map(|row| {
                                    let row_id = row.row_id;
                                    let target_label = match row.zone_id {
                                        Some(zid) => zone_display_label(row.device_id, zid, &devices),
                                        None => devices
                                            .iter()
                                            .find(|d| d.id == row.device_id)
                                            .map(|d| format!("#{} {}", d.id, d.name))
                                            .unwrap_or_else(|| format!("Device #{}", row.device_id)),
                                    };
                                    let badge = match row.zone_id {
                                        Some(zid) => format!("Z{zid}"),
                                        None => "All".to_string(),
                                    };
                                    let picker = row.picker.clone();
                                    let hex_label = format!("#{}", row.hex);
                                    let turn_off = row.turn_off;

                                    h_flex()
                                        .id(("zc-row", row_id))
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(theme.radius_tokens().md)
                                        .bg(theme.secondary.opacity(0.28))
                                        .border_1()
                                        .border_color(theme.border)
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    Tag::secondary().xsmall().child(badge),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .truncate()
                                                        .text_color(theme.foreground)
                                                        .child(target_label),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .when(!turn_off, |this| {
                                                    this.child(
                                                        ColorPicker::new(&picker)
                                                            .xsmall()
                                                            .anchor(Anchor::TopRight)
                                                            .label(hex_label),
                                                    )
                                                })
                                                .when(turn_off, |this| {
                                                    this.child(
                                                        Tag::secondary().xsmall().child("Off"),
                                                    )
                                                })
                                                .child(
                                                    Button::new(("zc-off-toggle", row_id))
                                                        .outline()
                                                        .xsmall()
                                                        .icon(IconName::Power)
                                                        .label(if turn_off { "Color" } else { "Off" })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(r) = this
                                                                    .zone_rows
                                                                    .iter_mut()
                                                                    .find(|r| r.row_id == row_id)
                                                                {
                                                                    r.turn_off = !r.turn_off;
                                                                    cx.notify();
                                                                }
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(("zc-remove", row_id))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::X)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.zone_rows.retain(|r| {
                                                                    r.row_id != row_id
                                                                });
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                })),
                            )
                        })
                        .when(devices.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_2p5()
                                    .rounded(theme.radius_tokens().md)
                                    .bg(theme.secondary.opacity(0.2))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No OpenRGB devices detected yet. Click Refresh to discover devices and RGB headers."),
                            )
                        })
                        .when(!devices.is_empty(), |this| {
                            this.child(
                                v_flex()
                                    .gap_2()
                                    .pt_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(theme.muted_foreground)
                                            .child("Click a device or RGB header to add:"),
                                    )
                                    .children(devices.iter().map(|dev| {
                                        let dev_id = dev.id;
                                        let dev_added = self.zone_rows.iter().any(|r| {
                                            r.device_id == dev_id && r.zone_id.is_none()
                                        });
                                        let has_multi_zones = dev.zones.len() > 1;
                                        let dev_default_hex = dev
                                            .zones
                                            .iter()
                                            .find_map(|z| {
                                                z.current_hex
                                                    .as_deref()
                                                    .filter(|h| !h.eq_ignore_ascii_case("000000"))
                                            })
                                            .unwrap_or("6366F1")
                                            .to_string();

                                        v_flex()
                                            .gap_1p5()
                                            .p_2()
                                            .rounded(theme.radius_tokens().md)
                                            .bg(theme.secondary.opacity(0.18))
                                            .border_1()
                                            .border_color(theme.border.opacity(0.7))
                                            .child(
                                                h_flex()
                                                    .justify_between()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .truncate()
                                                            .text_color(theme.foreground)
                                                            .child(format!(
                                                                "#{} {}",
                                                                dev.id, dev.name
                                                            )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap_1()
                                                            .when(has_multi_zones, |this| {
                                                                this.child(
                                                                    Button::new((
                                                                        "zc-add-all-z",
                                                                        dev_id as usize,
                                                                    ))
                                                                    .outline()
                                                                    .xsmall()
                                                                    .icon(IconName::Plus)
                                                                    .label("All Zones")
                                                                    .on_click(cx.listener(
                                                                        move |this,
                                                                              _,
                                                                              window,
                                                                              cx| {
                                                                            this.add_all_zones_for_device(
                                                                                dev_id,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                Button::new((
                                                                    "zc-add-dev",
                                                                    dev_id as usize,
                                                                ))
                                                                .outline()
                                                                .xsmall()
                                                                .disabled(dev_added)
                                                                .label(if dev_added {
                                                                    "Added"
                                                                } else if has_multi_zones {
                                                                    "+ Whole"
                                                                } else {
                                                                    "+ Add"
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.push_zone_row(
                                                                            dev_id,
                                                                            None,
                                                                            dev_default_hex.clone(),
                                                                            100,
                                                                            false,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                        this.error_message = None;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            )
                                            .when(has_multi_zones, |this| {
                                                this.child(
                                                    h_flex().flex_wrap().gap_1().children(
                                                        dev.zones.iter().map(|z| {
                                                            let zid = z.id;
                                                            let already =
                                                                self.zone_rows.iter().any(|r| {
                                                                    r.device_id == dev_id
                                                                        && r.zone_id == Some(zid)
                                                                });
                                                            let z_hex = z
                                                                .current_hex
                                                                .as_deref()
                                                                .filter(|h| {
                                                                    !h.eq_ignore_ascii_case(
                                                                        "000000",
                                                                    )
                                                                })
                                                                .unwrap_or("06B6D4")
                                                                .to_string();
                                                            let btn_label = if already {
                                                                format!("✓ {}", z.name)
                                                            } else {
                                                                format!("+ {}", z.name)
                                                            };
                                                            Button::new((
                                                                "zc-add-z",
                                                                (dev_id as usize) * 100
                                                                    + zid as usize,
                                                            ))
                                                            .outline()
                                                            .xsmall()
                                                            .disabled(already)
                                                            .label(btn_label)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.push_zone_row(
                                                                        dev_id,
                                                                        Some(zid),
                                                                        z_hex.clone(),
                                                                        100,
                                                                        false,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                    this.error_message = None;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                        }),
                                                    ),
                                                )
                                            })
                                    })),
                            )
                        }),
                )
            })
            .when(self.action_tab == 3, |this| {
                let active_mode = self.wallpaper_mode;
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    v_flex()
                                        .gap_0p5()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(match &wp_palette {
                                                    Some(p) => format!("Current Wallpaper: {}", p.source_label),
                                                    None => "Desktop Wallpaper Preview".to_string(),
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(match (&wp_palette, &wp_error) {
                                                    (Some(p), _) => format!(
                                                        "Vibrant #{} · Dominant #{} · {} palette colors",
                                                        p.vibrant,
                                                        p.dominant,
                                                        p.colors.len()
                                                    ),
                                                    (None, Some(err)) => err.clone(),
                                                    (None, None) => "Detecting active desktop wallpaper...".to_string(),
                                                }),
                                        ),
                                )
                                .child(
                                    Button::new("ed-refresh-wp")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
                                        .loading(wp_refreshing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            refresh_wallpaper_async(
                                                this.store.clone(),
                                                Some(window.window_handle()),
                                                true,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when_some(wp_palette.clone(), |this, palette| {
                            let preview_hexes: Vec<String> = match active_mode {
                                WallpaperColorMode::Vibrant => vec![palette.vibrant.clone()],
                                WallpaperColorMode::Dominant => vec![palette.dominant.clone()],
                                WallpaperColorMode::Palette | WallpaperColorMode::Flow => {
                                    palette.colors.clone()
                                }
                            };
                            this.child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .items_center()
                                    .children(preview_hexes.into_iter().enumerate().map(
                                        |(idx, hex)| {
                                            let swatch_hsla = hex_to_hsla(&hex);
                                            h_flex()
                                                .id(("ed-wp-swatch", idx))
                                                .gap_1p5()
                                                .items_center()
                                                .px_2()
                                                .py_1()
                                                .rounded(theme.radius_tokens().md)
                                                .bg(theme.secondary.opacity(0.45))
                                                .border_1()
                                                .border_color(theme.border)
                                                .child(
                                                    div()
                                                        .size(px(14.))
                                                        .rounded_full()
                                                        .bg(swatch_hsla)
                                                        .border_1()
                                                        .border_color(theme.border),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.foreground)
                                                        .child(format!("#{hex}")),
                                                )
                                        },
                                    )),
                            )
                        })
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(theme.muted_foreground)
                                        .child("Color Extraction Mode"),
                                )
                                .child(v_flex().gap_1p5().children(
                                    [
                                        [
                                            (
                                                WallpaperColorMode::Vibrant,
                                                "Vibrant",
                                                "Best vivid accent color",
                                            ),
                                            (
                                                WallpaperColorMode::Dominant,
                                                "Dominant",
                                                "Main background hue",
                                            ),
                                        ],
                                        [
                                            (
                                                WallpaperColorMode::Palette,
                                                "Palette",
                                                "Spread colors across zones",
                                            ),
                                            (
                                                WallpaperColorMode::Flow,
                                                "Color Flow",
                                                "Smooth live color transition",
                                            ),
                                        ],
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(row_idx, row)| {
                                        h_flex().gap_1p5().children(row.into_iter().enumerate().map(
                                            |(col_idx, (mode, title, desc))| {
                                                let selected = active_mode == mode;
                                                v_flex()
                                                    .id(("ed-wp-mode", row_idx * 2 + col_idx))
                                                    .flex_1()
                                                    .cursor_pointer()
                                                    .gap_0p5()
                                                    .px_2p5()
                                                    .py_2()
                                                    .rounded(theme.radius_tokens().md)
                                                    .bg(if selected {
                                                        theme.primary.opacity(0.14)
                                                    } else {
                                                        theme.secondary.opacity(0.24)
                                                    })
                                                    .border_1()
                                                    .border_color(if selected {
                                                        theme.primary
                                                    } else {
                                                        theme.border
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.wallpaper_mode = mode;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .text_color(theme.foreground)
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(desc),
                                                    )
                                            },
                                        ))
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.muted_foreground)
                                                .child("Brightness Scaling"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(format!("{}%", self.brightness)),
                                        ),
                                )
                                .child(Slider::new(&self.brightness_slider)),
                        )
                        .when(active_mode == WallpaperColorMode::Flow, |this| {
                            this.child(
                                h_flex()
                                    .gap_4()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child("ms / color:"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(84.))
                                                    .child(Input::new(&self.flow_speed_input).small()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child("FPS (1–60):"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(68.))
                                                    .child(Input::new(&self.flow_fps_input).small()),
                                            ),
                                    ),
                            )
                        }),
                )
            })
            .when(self.action_tab == 4, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Select an OpenRGB profile:"),
                                )
                                .child(
                                    Button::new("ed-refresh-profiles")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
                                        .loading(refreshing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            refresh_hardware_async(
                                                this.store.clone(),
                                                Some(window.window_handle()),
                                                true,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when(profiles.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_3()
                                    .rounded(theme.radius_tokens().md)
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No OpenRGB profiles found. Save a profile in OpenRGB first, then click Refresh."),
                            )
                        })
                        .children(profiles.into_iter().enumerate().map(|(idx, prof)| {
                            let selected = prof == self.selected_profile;
                            let p_clone = prof.clone();
                            h_flex()
                                .id(("ed-prof-row", idx))
                                .cursor_pointer()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded(theme.radius_tokens().md)
                                .bg(if selected {
                                    theme.primary.opacity(0.14)
                                } else {
                                    theme.background
                                })
                                .border_1()
                                .border_color(if selected {
                                    theme.primary
                                } else {
                                    theme.border
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_profile = p_clone.clone();
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Layers)
                                        .xsmall()
                                        .text_color(if selected {
                                            theme.primary
                                        } else {
                                            theme.muted_foreground
                                        }),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(theme.foreground)
                                        .child(prof),
                                )
                        })),
                )
            })
            .when(self.action_tab == 5, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::RefreshCw)
                                .small()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Restores the controller modes and LED colors captured right before the previous action ran (requires OpenRGB SDK server)."),
                        ),
                )
            })
            .when(self.action_tab == 6, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().flex_1().child(Input::new(&self.mode_name_input).small()))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Speed %:"),
                                        )
                                        .child(
                                            div()
                                                .w(px(72.))
                                                .child(Input::new(&self.mode_speed_input).small()),
                                        ),
                                ),
                        )
                        .child(h_flex().flex_wrap().gap_1().children(
                            MODE_PRESETS.iter().enumerate().map(|(i, &preset)| {
                                Button::new(("mode-preset", i))
                                    .outline()
                                    .xsmall()
                                    .label(preset)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.mode_name_input.update(cx, |input, cx| {
                                            input.set_value(preset.to_string(), window, cx);
                                        });
                                        cx.notify();
                                    }))
                            }),
                        ))
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .child(
                                    Checkbox::new("mode-use-color")
                                        .checked(self.mode_use_color)
                                        .label("Include custom color")
                                        .on_change(cx.listener(|this, next: &bool, _, cx| {
                                            this.mode_use_color = *next;
                                            cx.notify();
                                        })),
                                )
                                .when(self.mode_use_color, |this| {
                                    this.child(
                                        ColorPicker::new(&self.color_picker)
                                            .small()
                                            .label(format!("#{}", self.color_hex)),
                                    )
                                }),
                        ),
                )
            })
            .when(self.action_tab == 7, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    ColorPicker::new(&self.color_picker)
                                        .small()
                                        .label(format!("#{}", self.color_hex)),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Pulses:"),
                                        )
                                        .child(
                                            div()
                                                .w(px(64.))
                                                .child(Input::new(&self.flash_count_input).small()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Duration (ms):"),
                                        )
                                        .child(
                                            div()
                                                .w(px(80.))
                                                .child(Input::new(&self.flash_duration_input).small()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Flashes the chosen color briefly and automatically restores the previous RGB state."),
                        ),
                )
            })
    }

    fn render_devices_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let devices = store_snap.devices.clone();
        let refreshing = store_snap.hardware_refreshing;

        v_flex()
            .gap_3()
            .p_3p5()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.32))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("TARGET DEVICES & ZONES"),
                    )
                    .when(self.specific_devices, |this| {
                        this.child(
                            Button::new("ed-refresh-devs")
                                .outline()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .label("Refresh")
                                .loading(refreshing)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    refresh_hardware_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        true,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
            .child(
                TabBar::new("editor-device-tabs")
                    .segmented()
                    .small()
                    .selected_index(if self.specific_devices { 1 } else { 0 })
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.specific_devices = *ix == 1;
                        cx.notify();
                    }))
                    .child(Tab::new().label("All Devices"))
                    .child(Tab::new().label("Specific Devices & Zones")),
            )
            .when(self.specific_devices, |this| {
                this.child(
                    v_flex()
                        .gap_1p5()
                        .when(devices.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_3()
                                    .rounded(theme.radius_tokens().md)
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No OpenRGB devices detected. Ensure OpenRGB has device permissions, then click Refresh."),
                            )
                        })
                        .children(devices.into_iter().map(|dev| {
                            let dev_id = dev.id;
                            let whole_checked = self.selected_device_ids.contains(&dev_id);
                            let has_multi_zones = dev.zones.len() > 1;
                            let any_zone_checked = !whole_checked
                                && self
                                    .selected_zone_targets
                                    .iter()
                                    .any(|(d, _)| *d == dev_id);
                            let all_zone_ids: Vec<u32> = dev.zones.iter().map(|z| z.id).collect();

                            v_flex()
                                .gap_1p5()
                                .px_3()
                                .py_2()
                                .rounded(theme.radius_tokens().md)
                                .bg(if whole_checked || any_zone_checked {
                                    theme.primary.opacity(0.08)
                                } else {
                                    theme.background
                                })
                                .border_1()
                                .border_color(if whole_checked || any_zone_checked {
                                    theme.primary
                                } else {
                                    theme.border
                                })
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            Checkbox::new(("ed-dev-chk", dev_id as usize))
                                                .checked(whole_checked)
                                                .label(format!("#{}  {}", dev.id, dev.name))
                                                .on_change(cx.listener(
                                                    move |this, next: &bool, _, cx| {
                                                        if *next {
                                                            this.selected_device_ids.insert(dev_id);
                                                            this.selected_zone_targets
                                                                .retain(|(d, _)| *d != dev_id);
                                                        } else {
                                                            this.selected_device_ids
                                                                .remove(&dev_id);
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        )
                                        .when(has_multi_zones, |this| {
                                            this.child(
                                                Tag::secondary()
                                                    .xsmall()
                                                    .child(format!("{} zones", dev.zones.len())),
                                            )
                                        }),
                                )
                                .when(has_multi_zones, |this| {
                                    this.child(
                                        h_flex().pl_6().flex_wrap().gap_1p5().children(
                                            dev.zones.into_iter().map(|z| {
                                                let zid = z.id;
                                                let zt = (dev_id, zid);
                                                let z_checked = whole_checked
                                                    || self.selected_zone_targets.contains(&zt);
                                                let sibling_zones = all_zone_ids.clone();
                                                let btn = Button::new((
                                                    "ed-zone-pill",
                                                    (dev_id as usize) * 100 + zid as usize,
                                                ))
                                                .xsmall()
                                                .label(format!("Z{zid} · {}", z.name))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.selected_device_ids.contains(&dev_id) {
                                                        // Transition from whole-device to all zones except this one.
                                                        this.selected_device_ids.remove(&dev_id);
                                                        for other in &sibling_zones {
                                                            if *other != zid {
                                                                this.selected_zone_targets
                                                                    .insert((dev_id, *other));
                                                            }
                                                        }
                                                    } else if this
                                                        .selected_zone_targets
                                                        .contains(&zt)
                                                    {
                                                        this.selected_zone_targets.remove(&zt);
                                                    } else {
                                                        this.selected_zone_targets.insert(zt);
                                                    }
                                                    cx.notify();
                                                }));
                                                if z_checked {
                                                    btn.primary()
                                                } else {
                                                    btn.outline()
                                                }
                                            }),
                                        ),
                                    )
                                })
                        })),
                )
            })
    }
}

impl Render for RuleEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let show_target_section = matches!(self.action_tab, 0 | 1 | 3 | 6 | 7);
        v_flex()
            .id("rule-editor-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .pr_2()
            .gap_4()
            .when_some(self.error_message.clone(), |this, err| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.danger.opacity(0.14))
                        .border_1()
                        .border_color(theme.danger)
                        .child(Icon::new(IconName::CircleX).small().text_color(theme.danger))
                        .child(div().text_sm().text_color(theme.foreground).child(err)),
                )
            })
            .when_some(self.info_message.clone(), |this, info| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .p_3()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.success.opacity(0.14))
                        .border_1()
                        .border_color(theme.success)
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .small()
                                .text_color(theme.success),
                        )
                        .child(div().text_sm().text_color(theme.foreground).child(info)),
                )
            })
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("RULE NAME"),
                    )
                    .child(Input::new(&self.name_input)),
            )
            .child(self.render_triggers_section(cx))
            .child(self.render_action_section(cx))
            .when(show_target_section, |this| {
                this.child(self.render_devices_section(cx))
            })
            .child(self.render_options_section(cx))
    }
}

impl RuleEditorView {
    fn render_options_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_3()
            .p_3()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.35))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child("CONDITIONS & OPTIONS"),
            )
            .child(
                v_flex()
                    .gap_2()
                    .p_2p5()
                    .rounded(theme.radius_tokens().md)
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.foreground)
                            .child("Guard conditions (all must match)"),
                    )
                    .when(!self.conditions.is_empty(), |this| {
                        this.child(h_flex().flex_wrap().gap_1p5().children(
                            self.conditions.iter().enumerate().map(|(idx, cond)| {
                                Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(cond.label())
                                        .child(
                                            Button::new(("rm-cond", idx))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Close)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if idx < this.conditions.len() {
                                                        this.conditions.remove(idx);
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                )
                            }),
                        ))
                    })
                    .child(
                        TabBar::new("cond-type-tabs")
                            .segmented()
                            .xsmall()
                            .selected_index(self.cond_type)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.cond_type = *ix;
                                cx.notify();
                            }))
                            .child(Tab::new().label("Time Range"))
                            .child(Tab::new().label("Session Lock"))
                            .child(Tab::new().label("Process")),
                    )
                    .when(self.cond_type == 0, |this| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().w(px(86.)).child(Input::new(&self.cond_start_input).small()))
                                .child(div().text_xs().text_color(theme.muted_foreground).child("to"))
                                .child(div().w(px(86.)).child(Input::new(&self.cond_end_input).small()))
                                .child(
                                    Button::new("add-cond-time")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("Add")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_condition(cx);
                                        })),
                                ),
                        )
                    })
                    .when(self.cond_type == 1, |this| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    TabBar::new("cond-lock-state")
                                        .segmented()
                                        .xsmall()
                                        .selected_index(usize::from(self.cond_locked))
                                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                            this.cond_locked = *ix == 1;
                                            cx.notify();
                                        }))
                                        .child(Tab::new().label("Unlocked"))
                                        .child(Tab::new().label("Locked")),
                                )
                                .child(
                                    Button::new("add-cond-lock")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("Add")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_condition(cx);
                                        })),
                                ),
                        )
                    })
                    .when(self.cond_type == 2, |this| {
                        this.child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&self.cond_proc_input).small()),
                                        )
                                        .child(
                                            Button::new("add-cond-proc")
                                                .outline()
                                                .small()
                                                .icon(IconName::Plus)
                                                .label("Add")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.add_condition(cx);
                                                })),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            TabBar::new("cond-proc-state")
                                                .segmented()
                                                .xsmall()
                                                .selected_index(usize::from(self.cond_proc_running))
                                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                    this.cond_proc_running = *ix == 1;
                                                    cx.notify();
                                                }))
                                                .child(Tab::new().label("Not running"))
                                                .child(Tab::new().label("Running")),
                                        )
                                        .child(
                                            TabBar::new("cond-proc-mode")
                                                .segmented()
                                                .xsmall()
                                                .selected_index(self.cond_proc_mode.index())
                                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                    this.cond_proc_mode =
                                                        ProcessMatchMode::from_index(*ix);
                                                    cx.notify();
                                                }))
                                                .child(Tab::new().label("Exact"))
                                                .child(Tab::new().label("Ignore Case"))
                                                .child(Tab::new().label("Contains")),
                                        ),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Checkbox::new("opt-run-on-startup")
                            .checked(self.run_on_startup)
                            .label("Apply on startup if active")
                            .on_change(cx.listener(|this, next: &bool, _, cx| {
                                this.run_on_startup = *next;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("opt-stop-on-match")
                            .checked(self.stop_on_match)
                            .label("Stop matching later rules")
                            .on_change(cx.listener(|this, next: &bool, _, cx| {
                                this.stop_on_match = *next;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Delay (s):"),
                            )
                            .child(div().w(px(76.)).child(Input::new(&self.delay_input).small())),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Cooldown (s):"),
                            )
                            .child(div().w(px(76.)).child(Input::new(&self.cooldown_input).small())),
                    ),
            )
    }
}
