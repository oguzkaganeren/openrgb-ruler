use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, TitleBar,
        WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        collapsible::Collapsible,
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        separator::Separator,
        switch::Switch,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::app_state;
use crate::autostart;
use crate::config::{AppSettings, ThemePreference};
use crate::model::{
    DeviceTarget, RgbAction, RgbDevice, Rule, Trigger, WallpaperColorMode, ZoneTarget,
    default_flow_fps, default_flow_speed_ms,
};
use crate::openrgb;
use crate::ui::palette::{
    UiPalette, accent_to_hex, accent_to_hsla, active_palette, ambient_color, device_icon,
    micro_label, segmented_tabs, sync_theme,
};
use crate::ui::rule_editor::{RuleEditorEvent, RuleEditorView};
use crate::ui::state::{
    AppStore, execute_action_async, hex_scaled_to_hsla, hex_to_hsla, hsla_to_hex, push_toast,
    refresh_hardware_async, refresh_wallpaper_async, resize_zone_async, save_settings_async,
};

mod activity_tab;
mod devices_tab;
mod rule_card;
mod rules_tab;
mod settings_tab;


#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Rules,
    Devices,
    Activity,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleFilter {
    All,
    Active,
    Paused,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivityFilter {
    All,
    Ok,
    Errors,
}

pub struct AppView {
    store: Entity<AppStore>,
    active_tab: ActiveTab,
    filter: RuleFilter,
    activity_filter: ActivityFilter,
    rules_grid: bool,
    search_input: Entity<InputState>,
    search_query: String,
    autostart_enabled: bool,
    expanded_devices: HashMap<u32, bool>,
    device_pickers: HashMap<u32, Entity<ColorPickerState>>,
    zone_pickers: HashMap<(u32, u32), Entity<ColorPickerState>>,
    pending_picker_tasks: HashMap<(u32, Option<u32>), Task<()>>,
    editing_zone_size: Option<(u32, u32)>,
    zone_size_input: Entity<InputState>,
    synced_hw_gen: u64,
    quick_wallpaper_mode: WallpaperColorMode,
    set_host_input: Entity<InputState>,
    set_port_input: Entity<InputState>,
    set_wp_bright_input: Entity<InputState>,
    set_flow_speed_input: Entity<InputState>,
    set_flow_fps_input: Entity<InputState>,
    set_proc_poll_input: Entity<InputState>,
    set_wp_poll_input: Entity<InputState>,
    settings_advanced_open: bool,
    sim_last_trigger: Option<String>,
    sim_results: Vec<crate::watcher::SimulatedRule>,
    active_editor: Option<Entity<RuleEditorView>>,
    _editor_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search rules, devices, profiles...")
        });
        let zone_size_input = cx.new(|cx| InputState::new(window, cx).placeholder("16"));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&store, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe(
            &search_input,
            |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    if !this.search_query.trim().is_empty() && this.active_tab == ActiveTab::Settings
                    {
                        this.active_tab = ActiveTab::Rules;
                    }
                    cx.notify();
                }
            },
        ));

        let init_settings = store.read(cx).settings.clone();
        let set_host_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("127.0.0.1")
                .default_value(init_settings.openrgb_host.clone())
        });
        let set_port_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("6742")
                .default_value(init_settings.openrgb_port.to_string())
        });
        let set_wp_bright_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("100")
                .default_value(init_settings.wallpaper_brightness.to_string())
        });
        let set_flow_speed_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("3500")
                .default_value(init_settings.flow_speed_ms.to_string())
        });
        let set_flow_fps_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("20")
                .default_value(init_settings.flow_fps.to_string())
        });
        let set_proc_poll_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1000")
                .default_value(init_settings.process_poll_ms.to_string())
        });
        let set_wp_poll_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1500")
                .default_value(init_settings.wallpaper_poll_ms.to_string())
        });

        Self {
            store,
            active_tab: ActiveTab::Rules,
            filter: RuleFilter::All,
            activity_filter: ActivityFilter::All,
            rules_grid: false,
            search_input,
            search_query: String::new(),
            autostart_enabled: autostart::get_autostart(),
            expanded_devices: HashMap::new(),
            device_pickers: HashMap::new(),
            zone_pickers: HashMap::new(),
            pending_picker_tasks: HashMap::new(),
            editing_zone_size: None,
            zone_size_input,
            synced_hw_gen: 0,
            quick_wallpaper_mode: init_settings.wallpaper_mode,
            set_host_input,
            set_port_input,
            set_wp_bright_input,
            set_flow_speed_input,
            set_flow_fps_input,
            set_proc_poll_input,
            set_wp_poll_input,
            settings_advanced_open: false,
            sim_last_trigger: None,
            sim_results: Vec::new(),
            active_editor: None,
            _editor_sub: None,
            _subscriptions: subscriptions,
        }
    }

    fn process_editor_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let req = self.store.update(cx, |s, _| s.editor_request.take());
        let Some((existing, is_edit)) = req else {
            return;
        };
        let store = self.store.clone();
        let editor = cx.new(|cx| RuleEditorView::create(store, existing, is_edit, window, cx));
        let focus_handle = editor.read(cx).name_focus_handle(cx);
        focus_handle.focus(window, cx);
        let sub = cx.subscribe(&editor, |this, _, event: &RuleEditorEvent, cx| {
            if matches!(event, RuleEditorEvent::Close) {
                this.active_editor = None;
                this._editor_sub = None;
                cx.notify();
            }
        });
        self.active_editor = Some(editor);
        self._editor_sub = Some(sub);
    }

    pub(super) fn toggle_autostart(
        &mut self,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match autostart::set_autostart(checked) {
            Ok(()) => {
                self.autostart_enabled = checked;
                push_toast(
                    window,
                    if checked {
                        "Start on login enabled"
                    } else {
                        "Start on login disabled"
                    },
                    false,
                    cx,
                );
            }
            Err(e) => {
                self.autostart_enabled = autostart::get_autostart();
                push_toast(window, format!("Autostart error: {e}"), true, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn sync_wallpaper_now(&self, trigger: &str, window: &mut Window, cx: &mut App) {
        let s = self.store.read(cx).settings.clone();
        let mode = self.quick_wallpaper_mode;
        execute_action_async(
            self.store.clone(),
            Some(window.window_handle()),
            "Wallpaper Sync".to_string(),
            trigger.to_string(),
            RgbAction::MatchWallpaper {
                mode,
                percent: s.wallpaper_brightness.clamp(1, 100),
                flow_speed_ms: s.flow_speed_ms,
                flow_fps: s.flow_fps,
            },
            DeviceTarget::All,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_zone_size_editor(
        &mut self,
        dev_id: u32,
        zone_id: u32,
        current: u32,
        min: u32,
        max: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let suggested = if current > 0 {
            current
        } else {
            16u32.clamp(min.max(1).min(max), max)
        };
        self.editing_zone_size = Some((dev_id, zone_id));
        self.zone_size_input.update(cx, |input, cx| {
            input.set_value(suggested.to_string(), window, cx);
        });
        let focus = self.zone_size_input.focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    fn set_zone_size_input_value(
        &mut self,
        value: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zone_size_input.update(cx, |input, cx| {
            input.set_value(value.to_string(), window, cx);
        });
        cx.notify();
    }

    fn adjust_zone_size_input(
        &mut self,
        delta: i32,
        min: u32,
        max: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur: i64 = self
            .zone_size_input
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(min as i64);
        let next = (cur + delta as i64).clamp(min as i64, max as i64) as u32;
        self.set_zone_size_input_value(next, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_zone_size_edit(
        &mut self,
        dev_id: u32,
        zone_id: u32,
        min: u32,
        max: u32,
        zone_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.zone_size_input.read(cx).value().trim().to_string();
        let Ok(new_size) = raw.parse::<u32>() else {
            push_toast(
                window,
                format!("Enter a valid LED count between {min} and {max}."),
                true,
                cx,
            );
            return;
        };
        if new_size < min || new_size > max {
            push_toast(
                window,
                format!("LED count must be between {min} and {max}."),
                true,
                cx,
            );
            return;
        }
        self.editing_zone_size = None;
        cx.notify();
        resize_zone_async(
            self.store.clone(),
            Some(window.window_handle()),
            dev_id,
            zone_id,
            zone_label,
            new_size,
            cx,
        );
    }

    fn sync_device_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (devices, hw_gen) = {
            let s = self.store.read(cx);
            (s.devices.clone(), s.hardware_generation)
        };
        let hw_refreshed = hw_gen != self.synced_hw_gen;
        self.synced_hw_gen = hw_gen;

        for dev in &devices {
            let dev_id = dev.id;

            let dev_hex_opt = dev
                .zones
                .iter()
                .find_map(|z| {
                    z.current_hex
                        .as_deref()
                        .filter(|h| !h.eq_ignore_ascii_case("000000"))
                })
                .or_else(|| dev.zones.first().and_then(|z| z.current_hex.as_deref()));

            if let Some(existing_picker) = self.device_pickers.get(&dev_id) {
                if hw_refreshed
                    && let Some(hex) = dev_hex_opt {
                        let hsla = hex_to_hsla(hex);
                        existing_picker.update(cx, |state, cx| state.set_value(hsla, window, cx));
                    }
            } else {
                let initial_hsla = hex_to_hsla(dev_hex_opt.unwrap_or("6366F1"));
                let picker =
                    cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_hsla));
                let sub = cx.subscribe_in(
                    &picker,
                    window,
                    move |this, _, event: &ColorPickerEvent, window, cx| {
                        let ColorPickerEvent::Change(Some(hsla)) = event else {
                            return;
                        };
                        let hex = hsla_to_hex(*hsla);
                        this.sync_zone_pickers_for_device(dev_id, *hsla, window, cx);
                        this.schedule_picker_apply(dev_id, None, hex, window, cx);
                    },
                );
                self._subscriptions.push(sub);
                self.device_pickers.insert(dev_id, picker);
            }

            for zone in &dev.zones {
                let key = (dev_id, zone.id);
                if let Some(existing_picker) = self.zone_pickers.get(&key) {
                    if hw_refreshed
                        && let Some(hex) = zone.current_hex.as_deref() {
                            let hsla = hex_to_hsla(hex);
                            existing_picker
                                .update(cx, |state, cx| state.set_value(hsla, window, cx));
                        }
                } else {
                    let initial_hex = zone.current_hex.as_deref().unwrap_or("6366F1");
                    let initial_hsla = hex_to_hsla(initial_hex);
                    let picker =
                        cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_hsla));
                    let zone_id = zone.id;
                    let sub = cx.subscribe_in(
                        &picker,
                        window,
                        move |this, _, event: &ColorPickerEvent, window, cx| {
                            let ColorPickerEvent::Change(Some(hsla)) = event else {
                                return;
                            };
                            let hex = hsla_to_hex(*hsla);
                            this.schedule_picker_apply(dev_id, Some(zone_id), hex, window, cx);
                        },
                    );
                    self._subscriptions.push(sub);
                    self.zone_pickers.insert(key, picker);
                }
            }
        }
    }

    fn sync_zone_pickers_for_device(
        &self,
        dev_id: u32,
        hsla: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (&(d, _), picker) in &self.zone_pickers {
            if d == dev_id {
                picker.update(cx, |state, cx| state.set_value(hsla, window, cx));
            }
        }
    }

    fn sync_device_and_zone_pickers(
        &self,
        dev_id: u32,
        zone_id: Option<u32>,
        hex: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hsla = hex_to_hsla(hex);
        match zone_id {
            Some(zid) => {
                if let Some(picker) = self.zone_pickers.get(&(dev_id, zid)) {
                    picker.update(cx, |state, cx| state.set_value(hsla, window, cx));
                }
            }
            None => {
                if let Some(picker) = self.device_pickers.get(&dev_id) {
                    picker.update(cx, |state, cx| state.set_value(hsla, window, cx));
                }
                self.sync_zone_pickers_for_device(dev_id, hsla, window, cx);
            }
        }
    }

    fn schedule_picker_apply(
        &mut self,
        dev_id: u32,
        zone_id: Option<u32>,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // If the user picked a color for a resizable 0-LED zone, open its inline size editor directly.
        if let Some(zid) = zone_id {
            let zero_resizable = self
                .store
                .read(cx)
                .devices
                .iter()
                .find(|d| d.id == dev_id)
                .and_then(|d| d.zones.iter().find(|z| z.id == zid))
                .filter(|z| z.leds_count == 0 && z.is_resizable())
                .map(|z| (z.name.clone(), z.leds_min, z.leds_max));
            if let Some((zname, zmin, zmax)) = zero_resizable {
                self.open_zone_size_editor(dev_id, zid, 0, zmin, zmax, window, cx);
                push_toast(
                    window,
                    format!("Set LED count for \"{zname}\" first, then pick its color."),
                    false,
                    cx,
                );
                return;
            }
        }

        let store = self.store.clone();
        let win_handle = window.window_handle();
        let (label, target) = {
            let devices = &self.store.read(cx).devices;
            let dev_name = devices
                .iter()
                .find(|d| d.id == dev_id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("Device #{dev_id}"));
            match zone_id {
                Some(zid) => {
                    let z_name = devices
                        .iter()
                        .find(|d| d.id == dev_id)
                        .and_then(|d| d.zones.iter().find(|z| z.id == zid))
                        .map(|z| z.name.clone())
                        .unwrap_or_else(|| format!("Zone #{zid}"));
                    (
                        format!("{dev_name} · {z_name}"),
                        DeviceTarget::Specific {
                            ids: vec![],
                            zones: vec![ZoneTarget::new(dev_id, zid)],
                            device_names: vec![],
                        },
                    )
                }
                None => (
                    format!("Device: {dev_name}"),
                    DeviceTarget::Specific {
                        ids: vec![dev_id],
                        zones: vec![],
                        device_names: vec![],
                    },
                ),
            }
        };

        let task = cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            cx.update(|cx| {
                execute_action_async(
                    store,
                    Some(win_handle),
                    label,
                    "Custom Color".to_string(),
                    RgbAction::SetColor {
                        hex,
                        percent: 100,
                        transition_ms: 0,
                    },
                    target,
                    cx,
                );
            });
        });
        self.pending_picker_tasks.insert((dev_id, zone_id), task);
    }

    pub(super) fn palette(&self, cx: &App) -> UiPalette {
        active_palette(cx)
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let refreshing = self.store.read(cx).hardware_refreshing;
        let wp_palette = self.store.read(cx).wallpaper_palette.clone();
        let amb = ambient_color(wp_palette.as_ref(), p.accent);

        TitleBar::new().h(px(40.)).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_4()
                .pr_2()
                .child(
                    h_flex()
                        .w(px(196.))
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(20.))
                                .rounded(px(6.))
                                .bg(linear_gradient(
                                    135.,
                                    linear_color_stop(p.accent, 0.0),
                                    linear_color_stop(amb, 1.0),
                                ))
                                .child(Icon::new(IconName::Sparkles).size(px(11.)).text_color(rgb(0xffffff))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(p.text)
                                .child("OpenRGB Ruler"),
                        ),
                )
                .child(
                    div().flex_1().flex().justify_center().child(
                        div().w_full().max_w(px(380.)).child(
                            Input::new(&self.search_input)
                                .xsmall()
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .size(px(12.))
                                        .text_color(p.text_dim),
                                ),
                        ),
                    ),
                )
                .child(
                    h_flex()
                        .w(px(196.))
                        .flex_shrink_0()
                        .justify_end()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("title-refresh-btn")
                                .ghost()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .loading(refreshing)
                                .tooltip("Refresh hardware")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    refresh_hardware_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        true,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("toggle-theme-btn")
                                .ghost()
                                .xsmall()
                                .icon(if p.is_dark {
                                    IconName::Sun
                                } else {
                                    IconName::Moon
                                })
                                .tooltip(if p.is_dark {
                                    "Switch to Light theme"
                                } else {
                                    "Switch to Dark theme"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next_dark = !cx.theme().is_dark();
                                    let (mut s, sys_dark, sys_accent) = {
                                        let store = this.store.read(cx);
                                        (store.settings.clone(), store.system_dark, store.system_accent)
                                    };
                                    s.dark_mode = next_dark;
                                    s.theme_mode = Some(if next_dark {
                                        ThemePreference::Dark
                                    } else {
                                        ThemePreference::Light
                                    });
                                    sync_theme(&s, sys_dark, sys_accent, Some(window), cx);
                                    save_settings_async(this.store.clone(), s, cx);
                                })),
                        ),
                ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_nav_item(
        &self,
        id: &'static str,
        label: &'static str,
        icon: IconName,
        tab: ActiveTab,
        count: Option<usize>,
        p: UiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_tab == tab && self.active_editor.is_none();
        h_flex()
            .id(id)
            .cursor_pointer()
            .items_center()
            .justify_between()
            .gap_2()
            .h(px(34.))
            .pl_1()
            .pr_2p5()
            .rounded(px(8.))
            .bg(if active {
                p.surface_hover
            } else {
                gpui_kit::transparent_black()
            })
            .hover(move |s| {
                if active {
                    s.bg(p.surface_hover)
                } else {
                    s.bg(p.surface.opacity(0.65))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_tab = tab;
                this.active_editor = None;
                this._editor_sub = None;
                cx.notify();
            }))
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(if active {
                                p.accent
                            } else {
                                gpui_kit::transparent_black()
                            }),
                    )
                    .child(Icon::new(icon).size(px(15.)).text_color(if active {
                        p.accent
                    } else {
                        p.text_muted
                    }))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_medium()
                            .text_color(if active { p.text } else { p.text_muted })
                            .child(label),
                    ),
            )
            .when_some(count.filter(|&n| n > 0), |this, n| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .text_color(if active { p.text_muted } else { p.text_dim })
                        .child(n.to_string()),
                )
            })
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let store_snap = self.store.read(cx);
        let total_rules = store_snap.all_rules().len();
        let device_count = store_snap.devices.len();
        let activity_count = store_snap.activity.len();
        let profiles: Vec<String> = store_snap.profiles.iter().take(5).cloned().collect();
        let wp_swatch = store_snap
            .wallpaper_palette
            .as_ref()
            .map(|wp| hex_to_hsla(&wp.vibrant))
            .unwrap_or(p.accent);

        v_flex()
            .w(px(214.))
            .flex_shrink_0()
            .h_full()
            .bg(p.sidebar_bg)
            .border_r_1()
            .border_color(p.border)
            .px_2p5()
            .py_3()
            .gap_5()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(self.render_nav_item(
                        "nav-rules",
                        "Rules",
                        IconName::Zap,
                        ActiveTab::Rules,
                        Some(total_rules),
                        p,
                        cx,
                    ))
                    .child(self.render_nav_item(
                        "nav-devices",
                        "Devices",
                        IconName::Cpu,
                        ActiveTab::Devices,
                        Some(device_count),
                        p,
                        cx,
                    ))
                    .child(self.render_nav_item(
                        "nav-activity",
                        "Activity",
                        IconName::Activity,
                        ActiveTab::Activity,
                        Some(activity_count),
                        p,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(div().px_2p5().pb_0p5().child(micro_label("Quick Actions", p.text_dim)))
                    .child(
                        h_flex()
                            .id("sb-sync-wp")
                            .cursor_pointer()
                            .items_center()
                            .gap_2p5()
                            .h(px(32.))
                            .px_2p5()
                            .rounded(px(8.))
                            .hover(move |s| s.bg(p.surface.opacity(0.65)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sync_wallpaper_now("Manual Sync", window, cx);
                            }))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(4.))
                                    .bg(wp_swatch)
                                    .border_1()
                                    .border_color(p.border_strong),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_muted)
                                    .child("Sync Wallpaper"),
                            ),
                    )
                    .child(
                        h_flex()
                            .id("sb-all-off")
                            .cursor_pointer()
                            .items_center()
                            .gap_2p5()
                            .h(px(32.))
                            .px_2p5()
                            .rounded(px(8.))
                            .hover(move |s| s.bg(p.surface.opacity(0.65)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                execute_action_async(
                                    this.store.clone(),
                                    Some(window.window_handle()),
                                    "Quick Action".to_string(),
                                    "Manual Turn Off".to_string(),
                                    RgbAction::TurnOff,
                                    DeviceTarget::All,
                                    cx,
                                );
                            }))
                            .child(Icon::new(IconName::Power).size(px(14.)).text_color(p.text_muted))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_muted)
                                    .child("Turn Off All"),
                            ),
                    ),
            )
            .when(!profiles.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .child(div().px_2p5().pb_0p5().child(micro_label("Profiles", p.text_dim)))
                        .children(profiles.into_iter().enumerate().map(|(i, prof)| {
                            let p_apply = prof.clone();
                            h_flex()
                                .id(("sb-prof", i))
                                .cursor_pointer()
                                .items_center()
                                .gap_2p5()
                                .h(px(30.))
                                .px_2p5()
                                .rounded(px(8.))
                                .hover(move |s| s.bg(p.surface.opacity(0.65)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        format!("Profile: {p_apply}"),
                                        "Sidebar Apply".to_string(),
                                        RgbAction::LoadProfile {
                                            name: p_apply.clone(),
                                        },
                                        DeviceTarget::All,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(18.))
                                        .rounded(px(5.))
                                        .bg(p.surface)
                                        .border_1()
                                        .border_color(p.border)
                                        .child(
                                            Icon::new(IconName::Layers)
                                                .size(px(10.))
                                                .text_color(p.text_muted),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .flex_1()
                                        .text_color(p.text_muted)
                                        .child(prof),
                                )
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                v_flex()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.border)
                    .child(self.render_nav_item(
                        "nav-settings",
                        "Settings",
                        IconName::Settings,
                        ActiveTab::Settings,
                        None,
                        p,
                        cx,
                    )),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let snap = self.store.read(cx);
        let rules = snap.all_rules();
        let active_rules = rules.iter().filter(|r| r.enabled).count();
        let total_rules = rules.len();
        let dev_count = snap.devices.len();
        let total_leds: u32 = snap.devices.iter().map(|d| d.total_leds()).sum();
        let openrgb_ok = snap.openrgb_available;
        let last_event = snap.last_event_summary.clone();
        let flow_active = openrgb::is_color_flow_active();

        h_flex()
            .h(px(26.))
            .flex_shrink_0()
            .w_full()
            .items_center()
            .justify_between()
            .px_3()
            .gap_4()
            .bg(p.status_bar_bg)
            .border_t_1()
            .border_color(p.border)
            .text_size(px(11.))
            .text_color(p.text_dim)
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(6.)).rounded_full().bg(if openrgb_ok {
                                p.success
                            } else {
                                p.danger
                            }))
                            .child(
                                div()
                                    .text_color(p.text_muted)
                                    .child(if openrgb_ok {
                                        "OpenRGB Ready"
                                    } else {
                                        "OpenRGB Offline"
                                    }),
                            ),
                    )
                    .child(format!("{active_rules}/{total_rules} rules"))
                    .child(format!("{dev_count} devices"))
                    .when(total_leds > 0, |this| this.child(format!("{total_leds} LEDs"))),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .when(flow_active, |this| {
                        this.child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .text_color(p.accent)
                                .child(div().size(px(5.)).rounded_full().bg(p.accent))
                                .child("Flowing"),
                        )
                    })
                    .child(div().truncate().max_w(px(280.)).child(last_event))
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_device_pickers(window, cx);
        self.process_editor_request(window, cx);
        let p = self.palette(cx);
        let wp_palette = self.store.read(cx).wallpaper_palette.clone();
        let amb = ambient_color(wp_palette.as_ref(), p.accent);
        let wash_alpha = if p.is_dark { 0.13 } else { 0.065 };

        v_flex()
            .size_full()
            .bg(p.canvas_bg)
            .text_color(p.text)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(p.canvas_bg)
                            .overflow_hidden()
                            .child(
                                // Kopuz-style subtle atmospheric ambient wash tinted by active wallpaper
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(220.))
                                    .bg(linear_gradient(
                                        180.,
                                        linear_color_stop(amb.opacity(wash_alpha), 0.0),
                                        linear_color_stop(amb.opacity(0.0), 1.0),
                                    )),
                            )
                            .child(div().relative().size_full().child(
                                if let Some(editor) = self.active_editor.clone() {
                                    editor.into_any_element()
                                } else {
                                    match self.active_tab {
                                        ActiveTab::Rules => {
                                            self.render_rules_tab(cx).into_any_element()
                                        }
                                        ActiveTab::Devices => {
                                            self.render_devices_tab(cx).into_any_element()
                                        }
                                        ActiveTab::Activity => {
                                            self.render_activity_tab(cx).into_any_element()
                                        }
                                        ActiveTab::Settings => {
                                            self.render_settings_tab(cx).into_any_element()
                                        }
                                    }
                                },
                            )),
                    ),
            )
            .child(self.render_status_bar(cx))
    }
}
