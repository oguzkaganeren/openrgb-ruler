use std::cell::Cell;
use std::collections::HashSet;

use chrono::Local;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        collapsible::Collapsible,
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        h_flex,
        input::{Input, InputState},
        scroll::ScrollableElement as _,
        separator::Separator,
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


mod actions;
mod options;
mod targets;
mod triggers;

const TRIGGER_SESSION: &[(usize, &str)] = &[
    (0, "System Lock"),
    (1, "System Unlock"),
    (4, "Session Idle"),
    (5, "Session Active"),
    (6, "Suspend"),
    (7, "Resume"),
];

const TRIGGER_APP_TIME: &[(usize, &str)] = &[
    (8, "Time of Day"),
    (2, "Process Start"),
    (3, "Process Stop"),
    (20, "Active Window"),
    (9, "Wallpaper"),
];

const TRIGGER_POWER_THEME: &[(usize, &str)] = &[
    (10, "AC Power"),
    (11, "On Battery"),
    (12, "Battery Low"),
    (13, "Dark Theme"),
    (14, "Light Theme"),
    (15, "Temp Above"),
    (16, "Media Playing"),
    (17, "Media Paused"),
    (18, "Camera On"),
    (19, "Camera Off"),
];

const ACTION_TYPES: &[(usize, &str)] = &[
    (0, "Off"),
    (1, "Color"),
    (2, "Zones"),
    (3, "Wallpaper"),
    (4, "Profile"),
    (6, "Mode"),
    (7, "Flash"),
    (8, "Breathe"),
    (9, "Wave"),
    (10, "Battery"),
    (11, "Ambient"),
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
    temp_input: Entity<InputState>,
    time_input: Entity<InputState>,
    color_picker: Entity<ColorPickerState>,
    brightness_slider: Entity<SliderState>,

    triggers: Vec<Trigger>,
    trigger_category: usize,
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
    breathe_period_input: Entity<InputState>,
    wave_hex_b_input: Entity<InputState>,
    ambient_interval_input: Entity<InputState>,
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
    group_input: Entity<InputState>,
    advanced_open: bool,

    error_message: Option<String>,
    info_message: Option<String>,
    testing_action: bool,
    preview_tick: u64,

    _subscriptions: Vec<Subscription>,
    _preview_task: Task<()>,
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
                .size(px(540.))
                .resizable(false)
                .overlay(true)
                .overlay_closable(true)
                .title(if is_edit { "Edit Rule" } else { "New Rule" })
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

    fn refresh_running_processes(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let procs = cx
                .background_executor()
                .spawn(async { sample_running_processes() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.running_processes = procs;
                cx.notify();
            });
        })
        .detach();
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
            15 => {
                let raw = self.temp_input.read(cx).value().to_string();
                let Ok(threshold_c) = raw.trim().parse::<u8>() else {
                    self.error_message =
                        Some("Temperature threshold must be between 30 and 120°C.".into());
                    cx.notify();
                    return;
                };
                if !(30..=120).contains(&threshold_c) {
                    self.error_message =
                        Some("Temperature threshold must be between 30 and 120°C.".into());
                    cx.notify();
                    return;
                }
                Trigger::TemperatureAbove { threshold_c }
            }
            16 => Trigger::MediaPlaying,
            17 => Trigger::MediaPaused,
            18 => Trigger::CameraActive,
            19 => Trigger::CameraInactive,
            20 => {
                let pattern = self.process_input.read(cx).value().trim().to_string();
                if pattern.is_empty() {
                    self.error_message = Some("Enter a window class or title pattern.".into());
                    cx.notify();
                    return;
                }
                Trigger::ActiveWindowMatch {
                    pattern,
                    match_mode: self.process_match_mode,
                }
            }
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
            8 => {
                let hex = normalize_hex(&self.color_hex)
                    .ok_or_else(|| "Select a valid #RRGGBB color.".to_string())?;
                let period_ms = self
                    .breathe_period_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| (800..=15_000).contains(&v))
                    .ok_or_else(|| {
                        "Breathing period must be between 800 and 15000 ms.".to_string()
                    })?;
                Ok(RgbAction::Breathe {
                    hex,
                    percent: self.brightness.clamp(1, 100),
                    period_ms,
                })
            }
            9 => {
                let hex_a = normalize_hex(&self.color_hex)
                    .ok_or_else(|| "Select a valid start #RRGGBB color.".to_string())?;
                let raw_b = self.wave_hex_b_input.read(cx).value().to_string();
                let hex_b = normalize_hex(&raw_b)
                    .ok_or_else(|| "Enter a valid second #RRGGBB color.".to_string())?;
                let period_ms = self
                    .breathe_period_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| (800..=30_000).contains(&v))
                    .ok_or_else(|| "Wave cycle must be between 800 and 30000 ms.".to_string())?;
                Ok(RgbAction::GradientWave {
                    hex_a,
                    hex_b,
                    percent: self.brightness.clamp(1, 100),
                    period_ms,
                })
            }
            10 => Ok(RgbAction::BatteryGradient {
                percent: self.brightness.clamp(1, 100),
            }),
            11 => {
                let interval_ms = self
                    .ambient_interval_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| (400..=10_000).contains(&v))
                    .ok_or_else(|| {
                        "Ambient interval must be between 400 and 10000 ms.".to_string()
                    })?;
                Ok(RgbAction::AmbientSync {
                    percent: self.brightness.clamp(1, 100),
                    interval_ms,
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
                Some("Add at least one trigger using '+ Add Trigger' before saving.".into());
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
            group: {
                let g = self.group_input.read(cx).value().trim().to_string();
                if g.is_empty() { None } else { Some(g) }
            },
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
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child("Name"),
                    )
                    .child(Input::new(&self.name_input)),
            )
            .child(Separator::horizontal())
            .child(self.render_triggers_section(cx))
            .child(Separator::horizontal())
            .child(self.render_action_section(cx))
            .when(show_target_section, |this| {
                this.child(Separator::horizontal())
                    .child(self.render_devices_section(cx))
            })
            .child(Separator::horizontal())
            .child(self.render_options_section(cx))
    }
}
