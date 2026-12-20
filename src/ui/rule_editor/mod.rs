use std::collections::HashSet;

use chrono::Local;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        collapsible::Collapsible,
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        h_flex,
        input::{Input, InputState},
        scroll::ScrollableElement as _,
        slider::{Slider, SliderEvent, SliderState, SliderValue},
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
use crate::ui::palette::{UiPalette, micro_label, segmented_tabs};
use crate::ui::state::{
    AppStore, hex_scaled_to_hsla, hex_to_hsla, hsla_to_hex, push_toast, refresh_hardware_async,
    refresh_wallpaper_async, sample_running_processes,
};
use crate::wallpaper;


mod actions;
mod options;
mod targets;
mod triggers;
mod builder;
mod init;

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

pub enum RuleEditorEvent {
    Close,
}

impl EventEmitter<RuleEditorEvent> for RuleEditorView {}

pub(super) fn trigger_needs_params(type_id: usize) -> bool {
    matches!(type_id, 2 | 3 | 4 | 8 | 12 | 15 | 20)
}

pub(super) fn trigger_to_type_id(type_id: usize) -> Option<Trigger> {
    match type_id {
        0 => Some(Trigger::SystemLock),
        1 => Some(Trigger::SystemUnlock),
        5 => Some(Trigger::SessionActive),
        6 => Some(Trigger::Suspend),
        7 => Some(Trigger::Resume),
        9 => Some(Trigger::WallpaperChanged),
        10 => Some(Trigger::PowerAc),
        11 => Some(Trigger::PowerBattery),
        13 => Some(Trigger::ThemeDark),
        14 => Some(Trigger::ThemeLight),
        16 => Some(Trigger::MediaPlaying),
        17 => Some(Trigger::MediaPaused),
        18 => Some(Trigger::CameraActive),
        19 => Some(Trigger::CameraInactive),
        _ => None,
    }
}

pub(super) fn trigger_icon(type_id: usize) -> IconName {
    match type_id {
        0 => IconName::Lock,
        1 => IconName::LockOpen,
        2 | 3 => IconName::Terminal,
        4 => IconName::Clock,
        5 => IconName::Mouse,
        6 | 7 => IconName::Moon,
        8 => IconName::Calendar,
        9 => IconName::Wallpaper,
        10 | 11 | 12 => IconName::Zap,
        13 => IconName::Moon,
        14 => IconName::Sun,
        15 => IconName::Activity,
        16 | 17 => IconName::Play,
        18 | 19 => IconName::Monitor,
        20 => IconName::LayoutDashboard,
        _ => IconName::Zap,
    }
}

pub(super) fn action_icon(action_tab: usize) -> IconName {
    match action_tab {
        0 => IconName::Power,
        1 => IconName::Lightbulb,
        2 => IconName::Sparkles,
        3 => IconName::Wallpaper,
        4 => IconName::Layers,
        5 => IconName::RefreshCw,
        6 => IconName::SlidersHorizontal,
        7 => IconName::Zap,
        8 => IconName::Activity,
        9 => IconName::Sparkles,
        10 => IconName::Zap,
        11 => IconName::Monitor,
        _ => IconName::Lightbulb,
    }
}

impl RuleEditorView {
    pub fn open_in_sheet(
        store: Entity<AppStore>,
        existing: Option<Rule>,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let is_edit = existing.is_some();
        store.update(cx, |s, cx| {
            s.request_rule_editor(existing, is_edit, cx);
        });
    }

    pub fn open_draft_in_sheet(
        store: Entity<AppStore>,
        draft: Rule,
        _window: &mut Window,
        cx: &mut App,
    ) {
        store.update(cx, |s, cx| {
            s.request_rule_editor(Some(draft), false, cx);
        });
    }

    pub fn create(
        store: Entity<AppStore>,
        existing: Option<Rule>,
        is_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(store, existing, is_edit, window, cx)
    }

    pub fn name_focus_handle(&self, cx: &App) -> FocusHandle {
        self.name_input.focus_handle(cx)
    }

    pub(super) fn palette(&self, cx: &App) -> UiPalette {
        UiPalette::for_mode(cx.theme().is_dark())
    }

    fn live_action_summary(&self) -> String {
        match self.action_tab {
            0 => "Turn Off".to_string(),
            1 => format!("Color #{} ({}%)", self.color_hex, self.brightness),
            2 => {
                let n = self.zone_rows.len();
                if n == 0 {
                    "Zone Colors".to_string()
                } else {
                    format!("{n} Zone Color{}", if n == 1 { "" } else { "s" })
                }
            }
            3 => format!("Wallpaper ({})", self.wallpaper_mode.label()),
            4 => {
                if self.selected_profile.is_empty() {
                    "Load Profile".to_string()
                } else {
                    format!("Profile: {}", self.selected_profile)
                }
            }
            5 => "Restore Previous".to_string(),
            6 => "Set Mode".to_string(),
            7 => format!("Flash #{}", self.color_hex),
            8 => format!("Breathe #{}", self.color_hex),
            9 => "Color Wave".to_string(),
            10 => "Battery Gradient".to_string(),
            11 => "Ambient Sync".to_string(),
            _ => "Action".to_string(),
        }
    }

    fn live_subtitle(&self, cx: &App) -> String {
        let trig_summary = if self.triggers.is_empty() {
            "No triggers yet".to_string()
        } else {
            self.triggers
                .iter()
                .map(Trigger::label)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let action_summary = self.live_action_summary();
        let show_target = matches!(self.action_tab, 0 | 1 | 3 | 6 | 7);
        if !show_target {
            return format!("{trig_summary}  →  {action_summary}");
        }
        let target_summary = if !self.specific_devices {
            "All Devices".to_string()
        } else {
            let devs = self.selected_device_ids.len();
            let zones = self.selected_zone_targets.len();
            if devs == 0 && zones == 0 {
                "No devices selected".to_string()
            } else {
                let dev_count = self.store.read(cx).devices.len();
                let mut parts = Vec::new();
                if devs > 0 {
                    parts.push(format!("{devs} device{}", if devs == 1 { "" } else { "s" }));
                }
                if zones > 0 {
                    parts.push(format!("{zones} zone{}", if zones == 1 { "" } else { "s" }));
                }
                if dev_count == 0 && devs == 0 && zones == 0 {
                    "Specific devices".to_string()
                } else {
                    parts.join(", ")
                }
            }
        };
        format!("{trig_summary}  →  {action_summary}  ·  {target_summary}")
    }
}

impl Render for RuleEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let is_edit = self.editing_rule_id.is_some();
        let testing = self.testing_action;
        let show_target_section = matches!(self.action_tab, 0 | 1 | 3 | 6 | 7);
        let subtitle = self.live_subtitle(cx);

        let card = || {
            v_flex()
                .w_full()
                .gap_3p5()
                .p_5()
                .rounded(px(12.))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
        };

        v_flex()
            .id("rule-editor-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .px_7()
            .py_6()
            .gap_5()
            .child(
                // Full-width display header matching Rules / Devices / Activity / Settings tabs
                v_flex()
                    .w_full()
                    .max_w(px(920.))
                    .gap_5()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_end()
                            .gap_4()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        h_flex()
                                            .id("editor-back-btn")
                                            .cursor_pointer()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .hover(move |s| s.text_color(p.text))
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(RuleEditorEvent::Close);
                                            }))
                                            .child(Icon::new(IconName::ArrowLeft).size(px(12.)))
                                            .child("Back to Rules"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(24.))
                                            .font_bold()
                                            .text_color(p.text)
                                            .child(if is_edit { "Edit Rule" } else { "New Rule" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(p.text_muted)
                                            .child(subtitle),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("editor-test-btn")
                                            .outline()
                                            .h(px(34.))
                                            .px_3p5()
                                            .icon(IconName::Play)
                                            .label(if testing { "Testing..." } else { "Test" })
                                            .loading(testing)
                                            .disabled(testing)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.run_test_action(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("editor-cancel-btn")
                                            .ghost()
                                            .h(px(34.))
                                            .px_3p5()
                                            .label("Cancel")
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(RuleEditorEvent::Close);
                                            })),
                                    )
                                    .child(
                                        Button::new("editor-save-btn")
                                            .primary()
                                            .outline()
                                            .h(px(34.))
                                            .px_4()
                                            .icon(IconName::Check)
                                            .label(if is_edit {
                                                "Update Rule"
                                            } else {
                                                "Save Rule"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_rule(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.error_message.clone(), |this, err| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .px_4()
                                .py_3()
                                .rounded(px(12.))
                                .bg(p.danger.opacity(0.12))
                                .border_1()
                                .border_color(p.danger.opacity(0.45))
                                .child(Icon::new(IconName::CircleX).small().text_color(p.danger))
                                .child(div().text_sm().text_color(p.text).child(err)),
                        )
                    })
                    .when_some(self.info_message.clone(), |this, info| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .px_4()
                                .py_3()
                                .rounded(px(12.))
                                .bg(p.success.opacity(0.12))
                                .border_1()
                                .border_color(p.success.opacity(0.45))
                                .child(
                                    Icon::new(IconName::CircleCheck)
                                        .small()
                                        .text_color(p.success),
                                )
                                .child(div().text_sm().text_color(p.text).child(info)),
                        )
                    })
                    .child(
                        // Basic info card: Rule Name + optional Group
                        card().child(
                            h_flex()
                                .gap_4()
                                .items_end()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1p5()
                                        .child(micro_label("Rule Name", p.text_dim))
                                        .child(Input::new(&self.name_input).small()),
                                )
                                .child(
                                    v_flex()
                                        .w(px(240.))
                                        .flex_shrink_0()
                                        .gap_1p5()
                                        .child(micro_label("Group (Optional)", p.text_dim))
                                        .child(Input::new(&self.group_input).small()),
                                ),
                        ),
                    )
                    .child(card().child(self.render_triggers_section(cx)))
                    .child(card().child(self.render_action_section(cx)))
                    .when(show_target_section, |this| {
                        this.child(card().child(self.render_devices_section(cx)))
                    })
                    .child(card().child(self.render_options_section(cx)))
                    .child(
                        // Bottom action row so long forms don't require scrolling back up
                        h_flex()
                            .w_full()
                            .pt_1()
                            .justify_between()
                            .items_center()
                            .child(
                                Button::new("editor-test-btn-bottom")
                                    .outline()
                                    .h(px(34.))
                                    .px_3p5()
                                    .icon(IconName::Play)
                                    .label(if testing { "Testing..." } else { "Test Action" })
                                    .loading(testing)
                                    .disabled(testing)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_test_action(window, cx);
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("editor-cancel-btn-bottom")
                                            .ghost()
                                            .h(px(34.))
                                            .px_3p5()
                                            .label("Cancel")
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(RuleEditorEvent::Close);
                                            })),
                                    )
                                    .child(
                                        Button::new("editor-save-btn-bottom")
                                            .primary()
                                            .outline()
                                            .h(px(34.))
                                            .px_4()
                                            .icon(IconName::Check)
                                            .label(if is_edit {
                                                "Update Rule"
                                            } else {
                                                "Save Rule"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_rule(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }
}
