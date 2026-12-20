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
