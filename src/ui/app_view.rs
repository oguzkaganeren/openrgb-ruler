use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, Theme, ThemeMode,
        TitleBar, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        separator::Separator,
        sidebar::{
            Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
            SidebarMenuItem,
        },
        switch::Switch,
        tab::{Tab, TabBar},
        tag::Tag,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::app_state;
use crate::autostart;
use crate::config::AppSettings;
use crate::model::{
    DeviceTarget, RgbAction, RgbDevice, Rule, Trigger, WallpaperColorMode, ZoneTarget,
    default_flow_fps, default_flow_speed_ms,
};
use crate::openrgb;
use crate::ui::rule_editor::RuleEditorView;
use crate::ui::state::{
    AppStore, execute_action_async, hex_scaled_to_hsla, hex_to_hsla, hsla_to_hex, push_toast,
    refresh_hardware_async, refresh_wallpaper_async, resize_zone_async, save_settings_async,
};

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

impl RuleFilter {
    fn index(self) -> usize {
        match self {
            RuleFilter::All => 0,
            RuleFilter::Active => 1,
            RuleFilter::Paused => 2,
        }
    }

    fn from_index(ix: usize) -> Self {
        match ix {
            1 => RuleFilter::Active,
            2 => RuleFilter::Paused,
            _ => RuleFilter::All,
        }
    }
}

pub struct AppView {
    store: Entity<AppStore>,
    active_tab: ActiveTab,
    filter: RuleFilter,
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
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search rules by name, trigger, or action...")
        });
        let zone_size_input = cx.new(|cx| InputState::new(window, cx).placeholder("16"));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&store, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe(
            &search_input,
            |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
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
            _subscriptions: subscriptions,
        }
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
            if dev.zones.len() > 1 {
                self.expanded_devices.entry(dev_id).or_insert(true);
            }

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
                if hw_refreshed {
                    if let Some(hex) = dev_hex_opt {
                        let hsla = hex_to_hsla(hex);
                        existing_picker.update(cx, |state, cx| state.set_value(hsla, window, cx));
                    }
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
                    if hw_refreshed {
                        if let Some(hex) = zone.current_hex.as_deref() {
                            let hsla = hex_to_hsla(hex);
                            existing_picker
                                .update(cx, |state, cx| state.set_value(hsla, window, cx));
                        }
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
            let _ = cx.update(|cx| {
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

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let openrgb_ok = self.store.read(cx).openrgb_available;
        let is_dark = cx.theme().is_dark();

        TitleBar::new().child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pr_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .bg(linear_gradient(
                                    135.,
                                    linear_color_stop(rgb(0xef4444), 0.0),
                                    linear_color_stop(rgb(0x6366f1), 1.0),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child("OpenRGB Ruler"),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(if openrgb_ok {
                            Tag::success().outline().xsmall().child("OpenRGB Ready")
                        } else {
                            Tag::danger().outline().xsmall().child("OpenRGB Not Found")
                        })
                        .child(
                            Button::new("toggle-theme-btn")
                                .ghost()
                                .xsmall()
                                .icon(if is_dark {
                                    IconName::Sun
                                } else {
                                    IconName::Moon
                                })
                                .tooltip(if is_dark {
                                    "Switch to Light theme"
                                } else {
                                    "Switch to Dark theme"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next_dark = !cx.theme().is_dark();
                                    let next = if next_dark {
                                        ThemeMode::Dark
                                    } else {
                                        ThemeMode::Light
                                    };
                                    Theme::change(next, Some(window), cx);
                                    let mut s = this.store.read(cx).settings.clone();
                                    s.dark_mode = next_dark;
                                    save_settings_async(this.store.clone(), s, cx);
                                })),
                        ),
                ),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let rules = store_snap.all_rules();
        let total_rules = rules.len();
        let active_rules = rules.iter().filter(|r| r.enabled).count();
        let device_count = store_snap.devices.len();
        let activity_count = store_snap.activity.len();
        let openrgb_ok = store_snap.openrgb_available;
        let last_event = store_snap.last_event_summary.clone();

        Sidebar::new("app-sidebar")
            .w(px(248.))
            .collapsible(SidebarCollapsible::None)
            .border_r_1()
            .header(
                SidebarHeader::new().child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .pt_1()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_bold()
                                        .text_color(theme.foreground)
                                        .child("RGB Automation"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{active_rules} / {total_rules} rules active")),
                                ),
                        )
                        .child(
                            Button::new("sidebar-new-rule")
                                .primary()
                                .w_full()
                                .icon(IconName::Plus)
                                .label("New Rule")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    RuleEditorView::open_in_sheet(
                                        this.store.clone(),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                ),
            )
            .child(
                SidebarGroup::new("WORKSPACE").child(
                    SidebarMenu::new()
                        .child(
                            SidebarMenuItem::new("Automation Rules")
                                .icon(IconName::Zap)
                                .active(self.active_tab == ActiveTab::Rules)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(total_rules.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Rules;
                                    cx.notify();
                                })),
                        )
                        .child(
                            SidebarMenuItem::new("Devices & Profiles")
                                .icon(IconName::Cpu)
                                .active(self.active_tab == ActiveTab::Devices)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(device_count.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Devices;
                                    cx.notify();
                                })),
                        )
                        .child(
                            SidebarMenuItem::new("Activity Log")
                                .icon(IconName::Activity)
                                .active(self.active_tab == ActiveTab::Activity)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(activity_count.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Activity;
                                    cx.notify();
                                })),
                        )
                        .child(
                            SidebarMenuItem::new("Settings")
                                .icon(IconName::Settings)
                                .active(self.active_tab == ActiveTab::Settings)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Settings;
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .footer(
                SidebarFooter::new().child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .pb_1()
                        .child(
                            Button::new("sidebar-sync-wp")
                                .outline()
                                .small()
                                .w_full()
                                .icon(IconName::Sparkles)
                                .label("Sync to Wallpaper")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let s = this.store.read(cx).settings.clone();
                                    let mode = this.quick_wallpaper_mode;
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        "Wallpaper Sync".to_string(),
                                        "Manual Sync".to_string(),
                                        RgbAction::MatchWallpaper {
                                            mode,
                                            percent: s.wallpaper_brightness.clamp(1, 100),
                                            flow_speed_ms: s.flow_speed_ms,
                                            flow_fps: s.flow_fps,
                                        },
                                        DeviceTarget::All,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("sidebar-all-off")
                                .danger()
                                .outline()
                                .small()
                                .w_full()
                                .icon(IconName::Power)
                                .label("Turn Off All LEDs")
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
                                })),
                        )
                        .child(
                            v_flex()
                                .gap_2p5()
                                .p_2p5()
                                .rounded(theme.radius_tokens().lg)
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.foreground)
                                                .child("Start on login"),
                                        )
                                        .child(
                                            Switch::new("autostart-switch")
                                                .small()
                                                .checked(self.autostart_enabled)
                                                .on_change(cx.listener(
                                                    |this, checked: &bool, window, cx| {
                                                        match autostart::set_autostart(*checked) {
                                                            Ok(()) => {
                                                                this.autostart_enabled = *checked;
                                                                push_toast(
                                                                    window,
                                                                    if *checked {
                                                                        "Start on login enabled"
                                                                    } else {
                                                                        "Start on login disabled"
                                                                    },
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                this.autostart_enabled =
                                                                    autostart::get_autostart();
                                                                push_toast(
                                                                    window,
                                                                    format!("Autostart error: {e}"),
                                                                    true,
                                                                    cx,
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                )
                                .child(Separator::horizontal())
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().size(px(8.)).rounded_full().bg(if openrgb_ok {
                                            theme.success
                                        } else {
                                            theme.danger
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .truncate()
                                                .flex_1()
                                                .text_color(theme.muted_foreground)
                                                .child(last_event),
                                        ),
                                ),
                        ),
                ),
            )
    }

    fn render_rules_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let all_rules = store_snap.all_rules();
        let known_devices = store_snap.devices.clone();
        let total_count = all_rules.len();

        let query = self.search_query.trim().to_lowercase();
        let can_reorder = query.is_empty() && self.filter == RuleFilter::All;

        let filtered: Vec<(usize, Rule)> = all_rules
            .into_iter()
            .enumerate()
            .filter(|(_, r)| match self.filter {
                RuleFilter::All => true,
                RuleFilter::Active => r.enabled,
                RuleFilter::Paused => !r.enabled,
            })
            .filter(|(_, r)| {
                if query.is_empty() {
                    return true;
                }
                let trig_str: String = r
                    .triggers
                    .iter()
                    .map(Trigger::label)
                    .collect::<Vec<_>>()
                    .join(" ");
                let target_str = r
                    .action
                    .target_summary_override(&known_devices)
                    .unwrap_or_else(|| r.device_target.summary(&known_devices));
                let hay = format!(
                    "{} {} {} {}",
                    r.name,
                    trig_str,
                    r.action.summary(),
                    target_str
                )
                .to_lowercase();
                hay.contains(&query)
            })
            .collect();

        let rule_cards: Vec<AnyElement> = filtered
            .into_iter()
            .map(|(orig_idx, rule)| {
                self.render_rule_card(
                    rule,
                    orig_idx,
                    total_count,
                    can_reorder,
                    &known_devices,
                    cx,
                )
                .into_any_element()
            })
            .collect();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Automation Rules"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Evaluated top to bottom — matching enabled rules run in order unless stopped."),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("import-rules-btn")
                                    .outline()
                                    .small()
                                    .icon(IconName::Download)
                                    .label("Import")
                                    .tooltip("Import rules JSON from clipboard (merges)")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let Some(item) = cx.read_from_clipboard() else {
                                            push_toast(window, "Clipboard is empty", true, cx);
                                            return;
                                        };
                                        let Some(text) = item.text() else {
                                            push_toast(
                                                window,
                                                "Clipboard does not contain text",
                                                true,
                                                cx,
                                            );
                                            return;
                                        };
                                        let handle = this.store.read(cx).rules.clone();
                                        match app_state::import_rules_json(&handle, &text, false) {
                                            Ok(n) => {
                                                this.store.update(cx, |_, cx| cx.notify());
                                                push_toast(
                                                    window,
                                                    format!("Imported {n} rule(s) from clipboard"),
                                                    false,
                                                    cx,
                                                );
                                            }
                                            Err(e) => push_toast(window, e, true, cx),
                                        }
                                    })),
                            )
                            .when(total_count > 0, |this| {
                                this.child(
                                    Button::new("export-rules-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Upload)
                                        .label("Export")
                                        .tooltip("Copy rules JSON to clipboard")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            let count = app_state::get_rules(&handle).len();
                                            match app_state::export_rules_json(&handle) {
                                                Ok(json) => {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(json),
                                                    );
                                                    push_toast(
                                                        window,
                                                        format!(
                                                            "Copied {count} rule(s) JSON to clipboard"
                                                        ),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                            })
                            .when(total_count > 0, |this| {
                                this.child(
                                    Button::new("enable-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Play)
                                        .label("Enable All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, true) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules enabled", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("pause-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Pause)
                                        .label("Pause All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, false) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules paused", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search_input)
                                .small()
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                ),
                        ),
                    )
                    .child(
                        TabBar::new("rule-filter-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.filter.index())
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.filter = RuleFilter::from_index(*ix);
                                cx.notify();
                            }))
                            .child(Tab::new().label("All"))
                            .child(Tab::new().label("Active"))
                            .child(Tab::new().label("Paused")),
                    ),
            )
            .child(if total_count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new()
                            .border_1()
                            .header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .with_variant(EmptyMediaVariant::Icon)
                                            .child(Icon::new(IconName::Zap).large()),
                                    )
                                    .title(EmptyTitle::new().child("No RGB automation rules yet"))
                                    .description(EmptyDescription::new().child(
                                        "Create your first trigger → action rule to automatically turn off LEDs on screen lock, switch colors when a game launches, or follow a daily schedule.",
                                    )),
                            )
                            .child(
                                Button::new("empty-create-rule")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("Create First Rule")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        RuleEditorView::open_in_sheet(
                                            this.store.clone(),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            } else if rule_cards.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Search).large()),
                                )
                                .title(EmptyTitle::new().child("No matching rules"))
                                .description(EmptyDescription::new().child(
                                    "Try clearing your search query or switching the filter to All.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("rules-scroll-area")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2p5()
                    .children(rule_cards)
                    .into_any_element()
            })
    }

    fn render_rule_card(
        &self,
        rule: Rule,
        orig_idx: usize,
        total_count: usize,
        can_reorder: bool,
        known_devices: &[RgbDevice],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_border = theme.primary.opacity(0.55);
        let rule_id = rule.id.clone();
        let rule_name = rule.name.clone();
        let enabled = rule.enabled;
        let can_up = can_reorder && orig_idx > 0;
        let can_down = can_reorder && orig_idx + 1 < total_count;

        let trigger_labels: Vec<String> = rule.triggers.iter().map(Trigger::label).collect();
        let primary_trigger = trigger_labels
            .first()
            .cloned()
            .unwrap_or_else(|| "No triggers".to_string());
        let extra_triggers = trigger_labels.len().saturating_sub(1);
        let all_triggers_str = trigger_labels.join(" · ");

        let action_summary = rule.action.summary();
        let device_summary = rule
            .action
            .target_summary_override(known_devices)
            .unwrap_or_else(|| rule.device_target.summary(known_devices));

        let wp_palette = self.store.read(cx).wallpaper_palette.clone();
        let accent_color = if !enabled {
            theme.border
        } else {
            match &rule.action {
                RgbAction::SetColor { hex, .. } => hex_to_hsla(hex),
                RgbAction::SetZoneColors { assignments } => assignments
                    .iter()
                    .find(|a| !a.turn_off)
                    .map(|a| hex_to_hsla(&a.hex))
                    .unwrap_or(theme.primary),
                RgbAction::MatchWallpaper { mode, .. } => wp_palette
                    .as_ref()
                    .map(|p| hex_to_hsla(p.color_for_mode(*mode)))
                    .unwrap_or(theme.primary),
                RgbAction::LoadProfile { .. }
                | RgbAction::RestorePrevious
                | RgbAction::SetMode { .. } => theme.primary,
                RgbAction::Flash { hex, .. } => hex_to_hsla(hex),
                RgbAction::TurnOff => theme.muted_foreground,
            }
        };

        let id_up = rule_id.clone();
        let id_down = rule_id.clone();
        let id_toggle = rule_id.clone();
        let id_run = rule_id.clone();
        let id_edit = rule_id.clone();
        let id_dup = rule_id.clone();
        let id_del = rule_id.clone();
        let name_del = rule_name.clone();

        h_flex()
            .id(("rule-card", orig_idx))
            .w_full()
            .items_center()
            .gap_3()
            .pl_0()
            .pr_3()
            .py_3()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.28))
            .border_1()
            .border_color(theme.border)
            .hover(move |s| s.border_color(hover_border))
            .overflow_hidden()
            .child(
                div()
                    .w(px(4.))
                    .h_full()
                    .min_h(px(46.))
                    .rounded_r_sm()
                    .bg(accent_color),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        Button::new(("move-up", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronUp)
                            .disabled(!can_up)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_up, -1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    )
                    .child(
                        Button::new(("move-down", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown)
                            .disabled(!can_down)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_down, 1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    ),
            )
            .child(
                Switch::new(("rule-switch", orig_idx))
                    .small()
                    .checked(enabled)
                    .on_change(cx.listener(move |this, _, window, cx| {
                        let handle = this.store.read(cx).rules.clone();
                        match app_state::toggle_rule(&handle, &id_toggle) {
                            Ok(_) => this.store.update(cx, |_, cx| cx.notify()),
                            Err(e) => push_toast(window, e, true, cx),
                        }
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .truncate()
                                    .text_color(if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(rule_name),
                            )
                            .child(if enabled {
                                Tag::success().outline().xsmall().child("Active")
                            } else {
                                Tag::secondary().xsmall().child("Paused")
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Tag::info().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Zap).xsmall())
                                        .child(if extra_triggers > 0 {
                                            format!("{primary_trigger} +{extra_triggers}")
                                        } else {
                                            primary_trigger
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("→"),
                            )
                            .child(match &rule.action {
                                RgbAction::SetColor { hex, percent, .. } => {
                                    let dot = hex_scaled_to_hsla(hex, *percent);
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(10.))
                                                    .rounded_full()
                                                    .bg(dot)
                                                    .border_1()
                                                    .border_color(theme.border),
                                            )
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::SetZoneColors { assignments } => {
                                    let dots: Vec<Hsla> = assignments
                                        .iter()
                                        .take(4)
                                        .map(|a| {
                                            if a.turn_off {
                                                theme.muted_foreground.opacity(0.45)
                                            } else {
                                                hex_scaled_to_hsla(&a.hex, a.percent)
                                            }
                                        })
                                        .collect();
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                h_flex().gap_0p5().items_center().children(
                                                    dots.into_iter().map(|dot| {
                                                        div()
                                                            .size(px(9.))
                                                            .rounded_full()
                                                            .bg(dot)
                                                            .border_1()
                                                            .border_color(theme.border)
                                                    }),
                                                ),
                                            )
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::MatchWallpaper { mode, .. } => {
                                    let dots: Vec<Hsla> = match &wp_palette {
                                        Some(p) => match mode {
                                            WallpaperColorMode::Palette
                                            | WallpaperColorMode::Flow => {
                                                p.colors.iter().take(4).map(|h| hex_to_hsla(h)).collect()
                                            }
                                            _ => vec![hex_to_hsla(p.color_for_mode(*mode))],
                                        },
                                        None => Vec::new(),
                                    };
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .when(dots.is_empty(), |this| {
                                                this.child(Icon::new(IconName::Sparkles).xsmall())
                                            })
                                            .when(!dots.is_empty(), |this| {
                                                this.child(
                                                    h_flex().gap_0p5().items_center().children(
                                                        dots.into_iter().map(|dot| {
                                                            div()
                                                                .size(px(9.))
                                                                .rounded_full()
                                                                .bg(dot)
                                                                .border_1()
                                                                .border_color(theme.border)
                                                        }),
                                                    ),
                                                )
                                            })
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::LoadProfile { .. } => {
                                    Tag::primary().outline().small().child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(Icon::new(IconName::Layers).xsmall())
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::RestorePrevious => {
                                    Tag::primary().outline().small().child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(Icon::new(IconName::RefreshCw).xsmall())
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::SetMode { .. } => Tag::primary().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Sparkles).xsmall())
                                        .child(action_summary),
                                ),
                                RgbAction::Flash { .. } => Tag::primary().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Zap).xsmall())
                                        .child(action_summary),
                                ),
                                RgbAction::TurnOff => Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Power).xsmall())
                                        .child(action_summary),
                                ),
                            })
                            .child(
                                Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Cpu).xsmall())
                                        .child(device_summary),
                                ),
                            ),
                    )
                    .when(extra_triggers > 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(all_triggers_str),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new(("run-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Play)
                            .label("Run")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_run) {
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        r.name,
                                        "Manual Run".to_string(),
                                        r.action,
                                        r.device_target,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("edit-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Pencil)
                            .label("Edit")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_edit) {
                                    RuleEditorView::open_in_sheet(
                                        this.store.clone(),
                                        Some(r),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("dup-rule", orig_idx))
                            .ghost()
                            .small()
                            .icon(IconName::Copy)
                            .tooltip("Duplicate rule")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::duplicate_rule(&handle, &id_dup) {
                                    Ok(Some(copy)) => {
                                        this.store.update(cx, |_, cx| cx.notify());
                                        push_toast(
                                            window,
                                            format!("Duplicated as \"{}\"", copy.name),
                                            false,
                                            cx,
                                        );
                                    }
                                    Ok(None) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    )
                    .child(
                        Button::new(("delete-rule", orig_idx))
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Trash).text_color(theme.danger))
                            .tooltip("Delete rule")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let store = this.store.clone();
                                let del_id = id_del.clone();
                                let del_name = name_del.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let store_ok = store.clone();
                                    let id_ok = del_id.clone();
                                    let name_ok = del_name.clone();
                                    alert
                                        .title("Delete Rule?")
                                        .description(format!(
                                            "Are you sure you want to permanently delete \"{del_name}\"?"
                                        ))
                                        .show_cancel(true)
                                        .ok_text("Delete")
                                        .ok_variant(ButtonVariant::Danger)
                                        .on_ok(move |_, window, cx| {
                                            let handle = store_ok.read(cx).rules.clone();
                                            match app_state::delete_rule(&handle, &id_ok) {
                                                Ok(()) => {
                                                    store_ok.update(cx, |_, cx| cx.notify());
                                                    push_toast(
                                                        window,
                                                        format!("Deleted rule \"{name_ok}\""),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                            true
                                        })
                                });
                            })),
                    ),
            )
    }

    fn render_devices_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let openrgb_ok = store_snap.openrgb_available;
        let refreshing = store_snap.hardware_refreshing;
        let devices = store_snap.devices.clone();
        let profiles = store_snap.profiles.clone();
        let wp_palette = store_snap.wallpaper_palette.clone();
        let wp_error = store_snap.wallpaper_error.clone();
        let wp_refreshing = store_snap.wallpaper_refreshing;
        let quick_wp_mode = self.quick_wallpaper_mode;
        let flow_active = openrgb::is_color_flow_active();
        let quick_wp_mode_idx = match quick_wp_mode {
            WallpaperColorMode::Vibrant => 0,
            WallpaperColorMode::Dominant => 1,
            WallpaperColorMode::Palette => 2,
            WallpaperColorMode::Flow => 3,
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Devices & Profiles"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Inspect connected OpenRGB hardware, assign custom colors per device or RGB zone, or apply saved profiles directly."),
                            ),
                    )
                    .child(
                        Button::new("refresh-hw-btn")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label(if refreshing {
                                "Refreshing..."
                            } else {
                                "Refresh Hardware"
                            })
                            .loading(refreshing)
                            .disabled(refreshing)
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
            .when(!openrgb_ok, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .p_3()
                        .rounded(theme.radius_tokens().lg)
                        .bg(theme.danger.opacity(0.14))
                        .border_1()
                        .border_color(theme.danger)
                        .child(Icon::new(IconName::CircleX).small().text_color(theme.danger))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child("OpenRGB CLI binary was not found in PATH. Install OpenRGB and make sure `openrgb` is available."),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("devices-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_6()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.muted_foreground)
                                                    .child("WALLPAPER COLOR SYNC"),
                                            )
                                            .when_some(wp_palette.as_ref(), |this, p| {
                                                this.child(
                                                    Tag::secondary()
                                                        .xsmall()
                                                        .child(p.source_label.clone()),
                                                )
                                            })
                                            .when(flow_active, |this| {
                                                this.child(
                                                    Tag::success().outline().xsmall().child("Flowing"),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .when(flow_active, |this| {
                                                this.child(
                                                    Button::new("dev-stop-flow")
                                                        .outline()
                                                        .xsmall()
                                                        .icon(IconName::Pause)
                                                        .label("Stop Flow")
                                                        .on_click(cx.listener(|_, _, window, cx| {
                                                            openrgb::stop_color_flow();
                                                            push_toast(
                                                                window,
                                                                "Stopped wallpaper color flow",
                                                                false,
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new("dev-refresh-wp")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::RefreshCw)
                                                    .label("Refresh Wallpaper")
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
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_3()
                                    .p_3p5()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .flex_wrap()
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_semibold()
                                                            .text_color(theme.foreground)
                                                            .child("Match LEDs to Desktop Background"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(match (&wp_palette, &wp_error) {
                                                                (Some(p), _) => format!(
                                                                    "Extracted {} colors (Vibrant #{} · Dominant #{}). Click any swatch to apply, or sync all devices.",
                                                                    p.colors.len(),
                                                                    p.vibrant,
                                                                    p.dominant
                                                                ),
                                                                (None, Some(err)) => err.clone(),
                                                                (None, None) => "Scanning active desktop wallpaper...".to_string(),
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        TabBar::new("quick-wp-mode-tabs")
                                                            .segmented()
                                                            .xsmall()
                                                            .selected_index(quick_wp_mode_idx)
                                                            .on_click(cx.listener(
                                                                |this, ix: &usize, _, cx| {
                                                                    this.quick_wallpaper_mode =
                                                                        match *ix {
                                                                            1 => WallpaperColorMode::Dominant,
                                                                            2 => WallpaperColorMode::Palette,
                                                                            3 => WallpaperColorMode::Flow,
                                                                            _ => WallpaperColorMode::Vibrant,
                                                                        };
                                                                    let mut s = this.store.read(cx).settings.clone();
                                                                    s.wallpaper_mode = this.quick_wallpaper_mode;
                                                                    save_settings_async(this.store.clone(), s, cx);
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(Tab::new().label("Vibrant"))
                                                            .child(Tab::new().label("Dominant"))
                                                            .child(Tab::new().label("Palette"))
                                                            .child(Tab::new().label("Flow")),
                                                    )
                                                    .child(
                                                        Button::new("quick-wp-sync-btn")
                                                            .primary()
                                                            .small()
                                                            .icon(IconName::Sparkles)
                                                            .label("Sync LEDs")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    execute_action_async(
                                                                        this.store.clone(),
                                                                        Some(window.window_handle()),
                                                                        "Wallpaper Sync".to_string(),
                                                                        "Direct Control".to_string(),
                                                                        RgbAction::MatchWallpaper {
                                                                            mode: quick_wp_mode,
                                                                            percent: 100,
                                                                            flow_speed_ms: default_flow_speed_ms(),
                                                                            flow_fps: default_flow_fps(),
                                                                        },
                                                                        DeviceTarget::All,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("quick-wp-rule-btn")
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Plus)
                                                            .label("Auto-Sync Rule")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let draft = Rule {
                                                                        id: String::new(),
                                                                        name: "Wallpaper RGB Sync"
                                                                            .to_string(),
                                                                        enabled: true,
                                                                        triggers: vec![
                                                                            Trigger::WallpaperChanged,
                                                                        ],
                                                                        action: RgbAction::MatchWallpaper {
                                                                            mode: quick_wp_mode,
                                                                            percent: 100,
                                                                            flow_speed_ms: default_flow_speed_ms(),
                                                                            flow_fps: default_flow_fps(),
                                                                        },
                                                                        device_target:
                                                                            DeviceTarget::All,
                                                                        conditions: vec![],
                                                                        stop_on_match: false,
                                                                        run_on_startup: true,
                                                                        delay_secs: 0,
                                                                        cooldown_secs: 0,
                                                                    };
                                                                    RuleEditorView::open_draft_in_sheet(
                                                                        this.store.clone(),
                                                                        draft,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when_some(wp_palette.clone(), |this, palette| {
                                        let active_single = match quick_wp_mode {
                                            WallpaperColorMode::Vibrant => Some(palette.vibrant.clone()),
                                            WallpaperColorMode::Dominant => Some(palette.dominant.clone()),
                                            WallpaperColorMode::Palette | WallpaperColorMode::Flow => None,
                                        };
                                        this.child(
                                            h_flex()
                                                .gap_1p5()
                                                .flex_wrap()
                                                .items_center()
                                                .children(palette.colors.into_iter().enumerate().map(
                                                    |(idx, hex)| {
                                                        let hex_click = hex.clone();
                                                        let is_highlighted = match &active_single {
                                                            Some(target_hex) => {
                                                                target_hex.eq_ignore_ascii_case(&hex)
                                                            }
                                                            None => true,
                                                        };
                                                        let swatch_hsla = hex_to_hsla(&hex);
                                                        h_flex()
                                                            .id(("dev-wp-swatch", idx))
                                                            .cursor_pointer()
                                                            .gap_1p5()
                                                            .items_center()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded(theme.radius_tokens().md)
                                                            .bg(if is_highlighted {
                                                                theme.primary.opacity(0.12)
                                                            } else {
                                                                theme.background
                                                            })
                                                            .border_1()
                                                            .border_color(if is_highlighted {
                                                                theme.primary.opacity(0.75)
                                                            } else {
                                                                theme.border
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    execute_action_async(
                                                                        this.store.clone(),
                                                                        Some(window.window_handle()),
                                                                        "Wallpaper Swatch".to_string(),
                                                                        "Direct Control".to_string(),
                                                                        RgbAction::SetColor {
                                                                            hex: hex_click.clone(),
                                                                            percent: 100,
                                                                            transition_ms: 0,
                                                                        },
                                                                        DeviceTarget::All,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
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
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.muted_foreground)
                                            .child("CONNECTED DEVICES"),
                                    )
                                    .child(
                                        Tag::secondary().xsmall().child(devices.len().to_string()),
                                    ),
                            )
                            .when(devices.is_empty(), |this| {
                                this.child(
                                    div()
                                        .p_6()
                                        .rounded(theme.radius_tokens().lg)
                                        .bg(theme.secondary.opacity(0.25))
                                        .border_1()
                                        .border_dashed()
                                        .border_color(theme.border)
                                        .text_center()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("No RGB devices detected. Ensure OpenRGB has device permissions (udev rules), then click Refresh Hardware."),
                                )
                            })
                            .children(devices.into_iter().map(|dev| {
                                let dev_id = dev.id;
                                let dev_name = dev.name.clone();
                                let name_off = dev_name.clone();
                                let zone_count = dev.zones.len();
                                let has_multi_zones = zone_count > 1;
                                let has_resizable_zero = dev
                                    .zones
                                    .iter()
                                    .any(|z| z.is_resizable() && z.leds_count == 0);
                                let show_zones_section = has_multi_zones || has_resizable_zero;
                                let expanded = self
                                    .expanded_devices
                                    .get(&dev_id)
                                    .copied()
                                    .unwrap_or(show_zones_section);
                                let total_leds = dev.total_leds();
                                let subtitle = if has_multi_zones && total_leds > 0 {
                                    format!(
                                        "OpenRGB device index {dev_id} · {zone_count} zones · {total_leds} LEDs"
                                    )
                                } else if has_multi_zones {
                                    format!("OpenRGB device index {dev_id} · {zone_count} zones")
                                } else if total_leds > 0 {
                                    format!("OpenRGB device index {dev_id} · {total_leds} LEDs")
                                } else {
                                    format!("OpenRGB device index {dev_id}")
                                };
                                let dev_picker = self.device_pickers.get(&dev_id).cloned();

                                v_flex()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .p_3()
                                            .child(
                                                h_flex()
                                                    .gap_3()
                                                    .items_center()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .size(px(34.))
                                                            .rounded(theme.radius_tokens().md)
                                                            .bg(theme.primary.opacity(0.15))
                                                            .text_xs()
                                                            .font_bold()
                                                            .text_color(theme.primary)
                                                            .child(format!("#{dev_id}")),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_semibold()
                                                                    .truncate()
                                                                    .text_color(theme.foreground)
                                                                    .child(dev_name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        theme.muted_foreground,
                                                                    )
                                                                    .child(subtitle),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .when(has_multi_zones, |this| {
                                                        this.child(
                                                            Button::new((
                                                                "dev-toggle-zones",
                                                                dev_id as usize,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(if expanded {
                                                                IconName::ChevronUp
                                                            } else {
                                                                IconName::ChevronDown
                                                            })
                                                            .label(format!("{zone_count} Zones"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let cur = this
                                                                        .expanded_devices
                                                                        .get(&dev_id)
                                                                        .copied()
                                                                        .unwrap_or(true);
                                                                    this.expanded_devices
                                                                        .insert(dev_id, !cur);
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .children(
                                                        [
                                                            (0usize, "EF4444"),
                                                            (1usize, "06B6D4"),
                                                            (2usize, "8B5CF6"),
                                                            (3usize, "FFFFFF"),
                                                        ]
                                                        .into_iter()
                                                        .map(|(dot_i, hex)| {
                                                            let n = dev_name.clone();
                                                            div()
                                                                .id((
                                                                    "dev-dot",
                                                                    (dev_id as usize) * 10 + dot_i,
                                                                ))
                                                                .cursor_pointer()
                                                                .size(px(22.))
                                                                .rounded_full()
                                                                .bg(hex_to_hsla(hex))
                                                                .border_1()
                                                                .border_color(theme.border)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.sync_device_and_zone_pickers(
                                                                            dev_id, None, hex,
                                                                            window, cx,
                                                                        );
                                                                        execute_action_async(
                                                                            this.store.clone(),
                                                                            Some(window.window_handle()),
                                                                            format!("Device: {n}"),
                                                                            "Direct Color Test"
                                                                                .to_string(),
                                                                            RgbAction::SetColor {
                                                                                hex: hex
                                                                                    .to_string(),
                                                                                percent: 100,
                                                                                transition_ms: 0,
                                                                            },
                                                                            DeviceTarget::Specific {
                                                                                ids: vec![dev_id],
                                                                                zones: vec![],
                                                                                device_names: vec![],
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                        }),
                                                    )
                                                    .when_some(dev_picker, |this, picker| {
                                                        this.child(
                                                            ColorPicker::new(&picker)
                                                                .xsmall()
                                                                .anchor(Anchor::TopRight),
                                                        )
                                                    })
                                                    .child(
                                                        Button::new(("dev-off", dev_id as usize))
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Power)
                                                            .label("Off")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.sync_device_and_zone_pickers(
                                                                        dev_id, None, "000000",
                                                                        window, cx,
                                                                    );
                                                                    execute_action_async(
                                                                        this.store.clone(),
                                                                        Some(window.window_handle()),
                                                                        format!(
                                                                            "Device: {name_off}"
                                                                        ),
                                                                        "Direct Control"
                                                                            .to_string(),
                                                                        RgbAction::TurnOff,
                                                                        DeviceTarget::Specific {
                                                                            ids: vec![dev_id],
                                                                            zones: vec![],
                                                                            device_names: vec![],
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when(show_zones_section && expanded, |this| {
                                        this.child(Separator::horizontal()).child(
                                            v_flex()
                                                .px_3()
                                                .py_2p5()
                                                .gap_1p5()
                                                .bg(theme.background.opacity(0.45))
                                                .rounded_b(theme.radius_tokens().lg)
                                                .children(dev.zones.into_iter().map(|zone| {
                                                    let zone_id = zone.id;
                                                    let zone_name = zone.name.clone();
                                                    let dev_label_dot = dev_name.clone();
                                                    let dev_label_off = dev_name.clone();
                                                    let dev_label_resize = dev_name.clone();
                                                    let z_name_off = zone_name.clone();
                                                    let z_name_resize = zone_name.clone();
                                                    let is_resizable = zone.is_resizable();
                                                    let leds_count = zone.leds_count;
                                                    let leds_min = zone.leds_min;
                                                    let leds_max = zone.leds_max;
                                                    let zero_resizable =
                                                        leds_count == 0 && is_resizable;
                                                    let is_editing_size = self.editing_zone_size
                                                        == Some((dev_id, zone_id));
                                                    let zone_picker = self
                                                        .zone_pickers
                                                        .get(&(dev_id, zone_id))
                                                        .cloned();
                                                    let key_base = (dev_id as usize) * 1000
                                                        + (zone_id as usize) * 10;

                                                    let size_presets: Vec<u32> = [8, 12, 16, 24, 30, 60]
                                                        .into_iter()
                                                        .filter(|&p| p >= leds_min && p <= leds_max)
                                                        .collect();

                                                    v_flex()
                                                        .gap_2()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(theme.radius_tokens().md)
                                                        .bg(theme.secondary.opacity(0.22))
                                                        .border_1()
                                                        .border_color(if is_editing_size {
                                                            theme.primary.opacity(0.8)
                                                        } else {
                                                            theme.border.opacity(0.7)
                                                        })
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_3()
                                                                .child(
                                                                    h_flex()
                                                                        .gap_2()
                                                                        .items_center()
                                                                        .min_w_0()
                                                                        .flex_1()
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .px_1p5()
                                                                                .py_0p5()
                                                                                .rounded(
                                                                                    theme
                                                                                        .radius_tokens()
                                                                                        .sm,
                                                                                )
                                                                                .bg(theme.secondary)
                                                                                .text_xs()
                                                                                .font_semibold()
                                                                                .text_color(
                                                                                    theme
                                                                                        .muted_foreground,
                                                                                )
                                                                                .child(format!(
                                                                                    "Z{zone_id}"
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .font_medium()
                                                                                .truncate()
                                                                                .text_color(
                                                                                    theme.foreground,
                                                                                )
                                                                                .child(
                                                                                    zone_name
                                                                                        .clone(),
                                                                                ),
                                                                        )
                                                                        .child(if zero_resizable {
                                                                            Button::new((
                                                                                "zone-set-size",
                                                                                key_base,
                                                                            ))
                                                                            .primary()
                                                                            .outline()
                                                                            .xsmall()
                                                                            .icon(IconName::Pencil)
                                                                            .label("0 LEDs · Set Size")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if this.editing_zone_size
                                                                                        == Some((dev_id, zone_id))
                                                                                    {
                                                                                        this.editing_zone_size = None;
                                                                                        cx.notify();
                                                                                    } else {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            leds_count,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                },
                                                                            ))
                                                                            .into_any_element()
                                                                        } else if is_resizable {
                                                                            Button::new((
                                                                                "zone-edit-size",
                                                                                key_base,
                                                                            ))
                                                                            .ghost()
                                                                            .xsmall()
                                                                            .icon(IconName::Pencil)
                                                                            .label(format!(
                                                                                "{leds_count} LED{}",
                                                                                if leds_count == 1 {
                                                                                    ""
                                                                                } else {
                                                                                    "s"
                                                                                }
                                                                            ))
                                                                            .tooltip("Resize zone LED count")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if this.editing_zone_size
                                                                                        == Some((dev_id, zone_id))
                                                                                    {
                                                                                        this.editing_zone_size = None;
                                                                                        cx.notify();
                                                                                    } else {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            leds_count,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                },
                                                                            ))
                                                                            .into_any_element()
                                                                        } else if leds_count > 0 {
                                                                            Tag::secondary()
                                                                                .xsmall()
                                                                                .child(format!(
                                                                                    "{leds_count} LED{}",
                                                                                    if leds_count == 1
                                                                                    {
                                                                                        ""
                                                                                    } else {
                                                                                        "s"
                                                                                    }
                                                                                ))
                                                                                .into_any_element()
                                                                        } else {
                                                                            Tag::secondary()
                                                                                .xsmall()
                                                                                .child("Zone")
                                                                                .into_any_element()
                                                                        }),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .gap_1p5()
                                                                        .items_center()
                                                                        .children(
                                                                            [
                                                                                (0usize, "EF4444"),
                                                                                (1usize, "06B6D4"),
                                                                                (2usize, "8B5CF6"),
                                                                                (3usize, "FFFFFF"),
                                                                            ]
                                                                            .into_iter()
                                                                            .map(|(dot_i, hex)| {
                                                                                let dn =
                                                                                    dev_label_dot
                                                                                        .clone();
                                                                                let zn = zone_name
                                                                                    .clone();
                                                                                div()
                                                                                    .id((
                                                                                        "zone-dot",
                                                                                        key_base
                                                                                            + dot_i,
                                                                                    ))
                                                                                    .cursor_pointer()
                                                                                    .size(px(18.))
                                                                                    .rounded_full()
                                                                                    .bg(hex_to_hsla(
                                                                                        hex,
                                                                                    ))
                                                                                    .border_1()
                                                                                    .border_color(
                                                                                        theme.border,
                                                                                    )
                                                                                    .on_click(cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              window,
                                                                                              cx| {
                                                                                            if zero_resizable {
                                                                                                this.open_zone_size_editor(
                                                                                                    dev_id,
                                                                                                    zone_id,
                                                                                                    0,
                                                                                                    leds_min,
                                                                                                    leds_max,
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                                push_toast(
                                                                                                    window,
                                                                                                    format!("Set LED count for \"{zn}\" first, then choose a color."),
                                                                                                    false,
                                                                                                    cx,
                                                                                                );
                                                                                                return;
                                                                                            }
                                                                                            this.sync_device_and_zone_pickers(
                                                                                                dev_id,
                                                                                                Some(zone_id),
                                                                                                hex,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                            execute_action_async(
                                                                                                this.store.clone(),
                                                                                                Some(window.window_handle()),
                                                                                                format!("{dn} · {zn}"),
                                                                                                "Zone Color".to_string(),
                                                                                                RgbAction::SetColor {
                                                                                                    hex: hex.to_string(),
                                                                                                    percent: 100,
                                                                                                    transition_ms: 0,
                                                                                                },
                                                                                                DeviceTarget::Specific {
                                                                                                    ids: vec![],
                                                                                                    zones: vec![ZoneTarget::new(
                                                                                                        dev_id,
                                                                                                        zone_id,
                                                                                                    )],
                                                                                                    device_names: vec![],
                                                                                                },
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ))
                                                                            }),
                                                                        )
                                                                        .when_some(
                                                                            zone_picker,
                                                                            |this, picker| {
                                                                                this.child(
                                                                                    ColorPicker::new(
                                                                                        &picker,
                                                                                    )
                                                                                    .xsmall()
                                                                                    .anchor(
                                                                                        Anchor::TopRight,
                                                                                    ),
                                                                                )
                                                                            },
                                                                        )
                                                                        .child(
                                                                            Button::new((
                                                                                "zone-off",
                                                                                key_base,
                                                                            ))
                                                                            .outline()
                                                                            .xsmall()
                                                                            .icon(IconName::Power)
                                                                            .label("Off")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if zero_resizable {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            0,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                        push_toast(
                                                                                            window,
                                                                                            format!("Set LED count for \"{z_name_off}\" first."),
                                                                                            false,
                                                                                            cx,
                                                                                        );
                                                                                        return;
                                                                                    }
                                                                                    this.sync_device_and_zone_pickers(
                                                                                        dev_id,
                                                                                        Some(zone_id),
                                                                                        "000000",
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                    execute_action_async(
                                                                                        this.store.clone(),
                                                                                        Some(window.window_handle()),
                                                                                        format!(
                                                                                            "{dev_label_off} · {z_name_off}"
                                                                                        ),
                                                                                        "Zone Off"
                                                                                            .to_string(),
                                                                                        RgbAction::TurnOff,
                                                                                        DeviceTarget::Specific {
                                                                                            ids: vec![],
                                                                                            zones: vec![ZoneTarget::new(
                                                                                                dev_id,
                                                                                                zone_id,
                                                                                            )],
                                                                                            device_names: vec![],
                                                                                        },
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                        ),
                                                                ),
                                                        )
                                                        .when(is_editing_size, |this| {
                                                            let z_lbl = format!(
                                                                "{dev_label_resize} · {z_name_resize}"
                                                            );
                                                            this.child(Separator::horizontal())
                                                                .child(
                                                                    h_flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .flex_wrap()
                                                                        .child(
                                                                            h_flex()
                                                                                .items_center()
                                                                                .gap_1()
                                                                                .child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(
                                                                                            theme.muted_foreground,
                                                                                        )
                                                                                        .child(format!(
                                                                                            "LEDs ({leds_min}–{leds_max}):"
                                                                                        )),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-m10", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("-10")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(-10, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-m1", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("-1")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(-1, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .w(px(68.))
                                                                                        .child(
                                                                                            Input::new(
                                                                                                &self.zone_size_input,
                                                                                            )
                                                                                            .xsmall(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-p1", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("+1")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(1, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-p10", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("+10")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(10, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .children(
                                                                                    size_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                                                        Button::new(("zsz-pre", key_base + pi))
                                                                                            .ghost()
                                                                                            .xsmall()
                                                                                            .label(preset.to_string())
                                                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                                                this.set_zone_size_input_value(preset, window, cx);
                                                                                            }))
                                                                                    }),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            h_flex()
                                                                                .items_center()
                                                                                .gap_1()
                                                                                .child(
                                                                                    Button::new(("zsz-apply", key_base))
                                                                                        .primary()
                                                                                        .xsmall()
                                                                                        .icon(IconName::Check)
                                                                                        .label("Apply")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.apply_zone_size_edit(
                                                                                                dev_id,
                                                                                                zone_id,
                                                                                                leds_min,
                                                                                                leds_max,
                                                                                                z_lbl.clone(),
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-cancel", key_base))
                                                                                        .ghost()
                                                                                        .xsmall()
                                                                                        .icon(IconName::X)
                                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                                            this.editing_zone_size = None;
                                                                                            cx.notify();
                                                                                        })),
                                                                                ),
                                                                        ),
                                                                )
                                                        })
                                                })),
                                        )
                                    })
                            })),
                    )
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.muted_foreground)
                                            .child("OPENRGB PROFILES"),
                                    )
                                    .child(
                                        Tag::secondary().xsmall().child(profiles.len().to_string()),
                                    ),
                            )
                            .when(profiles.is_empty(), |this| {
                                this.child(
                                    div()
                                        .p_5()
                                        .rounded(theme.radius_tokens().lg)
                                        .bg(theme.secondary.opacity(0.25))
                                        .border_1()
                                        .border_dashed()
                                        .border_color(theme.border)
                                        .text_center()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("No saved OpenRGB profiles found. Create profiles in OpenRGB to apply or automate them here."),
                                )
                            })
                            .children(profiles.into_iter().enumerate().map(|(idx, prof)| {
                                let p_apply = prof.clone();
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .p_3()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .gap_2p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(32.))
                                                    .rounded(theme.radius_tokens().md)
                                                    .bg(theme.primary.opacity(0.15))
                                                    .child(
                                                        Icon::new(IconName::Layers)
                                                            .small()
                                                            .text_color(theme.primary),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(prof),
                                            ),
                                    )
                                    .child(
                                        Button::new(("apply-prof", idx))
                                            .outline()
                                            .small()
                                            .icon(IconName::Play)
                                            .label("Apply Profile")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                execute_action_async(
                                                    this.store.clone(),
                                                    Some(window.window_handle()),
                                                    format!("Profile: {p_apply}"),
                                                    "Direct Apply".to_string(),
                                                    RgbAction::LoadProfile {
                                                        name: p_apply.clone(),
                                                    },
                                                    DeviceTarget::All,
                                                    cx,
                                                );
                                            })),
                                    )
                            })),
                    ),
            )
    }

    fn render_activity_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let entries = self.store.read(cx).activity.clone();
        let has_entries = !entries.is_empty();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Live Activity Log"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Real-time record of triggered rules, manual runs, and OpenRGB execution results."),
                            ),
                    )
                    .child(
                        Button::new("clear-log-btn")
                            .outline()
                            .small()
                            .icon(IconName::Trash)
                            .label("Clear Log")
                            .disabled(!has_entries)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.clear_activity(cx));
                                push_toast(window, "Activity log cleared", false, cx);
                            })),
                    ),
            )
            .child(if !has_entries {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Activity).large()),
                                )
                                .title(EmptyTitle::new().child("No rule executions recorded yet"))
                                .description(EmptyDescription::new().child(
                                    "Background DBus, process, idle, and schedule watchers are active. Events will appear here as rules fire.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("activity-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2()
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        let is_err = entry.error.is_some();
                        v_flex()
                            .id(("act-row", idx))
                            .gap_1p5()
                            .p_3()
                            .rounded(theme.radius_tokens().lg)
                            .bg(theme.secondary.opacity(0.28))
                            .border_1()
                            .border_color(if is_err {
                                theme.danger.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .min_w_0()
                                            .flex_1()
                                            .child(div().size(px(8.)).rounded_full().bg(
                                                if is_err { theme.danger } else { theme.success },
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(entry.timestamp),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .truncate()
                                                    .text_color(theme.foreground)
                                                    .child(entry.rule_name),
                                            ),
                                    )
                                    .child(if is_err {
                                        Tag::danger().outline().xsmall().child("Failed")
                                    } else {
                                        Tag::success().outline().xsmall().child("Executed")
                                    }),
                            )
                            .child(
                                h_flex()
                                    .pl_4()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(entry.trigger_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("→"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(theme.foreground)
                                            .child(entry.action_label),
                                    ),
                            )
                            .when_some(entry.error, |this, err| {
                                this.child(
                                    div()
                                        .ml_4()
                                        .p_2()
                                        .rounded(theme.radius_tokens().sm)
                                        .bg(theme.danger.opacity(0.12))
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child(err),
                                )
                            })
                    }))
                    .into_any_element()
            })
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_device_pickers(window, cx);
        let theme = cx.theme().clone();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_title_bar(cx))
            .child(
                div().w_full().h(px(2.)).bg(linear_gradient(
                    90.,
                    linear_color_stop(rgb(0xef4444), 0.0),
                    linear_color_stop(rgb(0x6366f1), 1.0),
                )),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().h_full().child(match self.active_tab {
                        ActiveTab::Rules => self.render_rules_tab(cx).into_any_element(),
                        ActiveTab::Devices => self.render_devices_tab(cx).into_any_element(),
                        ActiveTab::Activity => self.render_activity_tab(cx).into_any_element(),
                        ActiveTab::Settings => self.render_settings_tab(cx).into_any_element(),
                    })),
            )
    }
}

impl AppView {
    fn save_settings_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.set_host_input.read(cx).value().trim().to_string();
        let host = if host.is_empty() {
            "127.0.0.1".to_string()
        } else {
            host
        };
        let Ok(port) = self.set_port_input.read(cx).value().trim().parse::<u16>() else {
            push_toast(window, "OpenRGB port must be 1–65535.", true, cx);
            return;
        };
        if port == 0 {
            push_toast(window, "OpenRGB port must be 1–65535.", true, cx);
            return;
        }
        let Ok(brightness) = self
            .set_wp_bright_input
            .read(cx)
            .value()
            .trim()
            .parse::<u8>()
        else {
            push_toast(window, "Wallpaper brightness must be 1–100%.", true, cx);
            return;
        };
        let Ok(flow_speed_ms) = self
            .set_flow_speed_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        else {
            push_toast(window, "Flow speed must be 500–30000 ms.", true, cx);
            return;
        };
        let Ok(flow_fps) = self
            .set_flow_fps_input
            .read(cx)
            .value()
            .trim()
            .parse::<u8>()
        else {
            push_toast(window, "Flow FPS must be 1–60.", true, cx);
            return;
        };
        let Ok(process_poll_ms) = self
            .set_proc_poll_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
        else {
            push_toast(window, "Process poll interval must be 250–10000 ms.", true, cx);
            return;
        };
        let Ok(wallpaper_poll_ms) = self
            .set_wp_poll_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
        else {
            push_toast(window, "Wallpaper poll interval must be 500–30000 ms.", true, cx);
            return;
        };

        let mut next = self.store.read(cx).settings.clone();
        next.openrgb_host = host;
        next.openrgb_port = port;
        next.wallpaper_mode = self.quick_wallpaper_mode;
        next.wallpaper_brightness = brightness.clamp(1, 100);
        next.flow_speed_ms = flow_speed_ms.clamp(500, 30_000);
        next.flow_fps = flow_fps.clamp(1, 60);
        next.process_poll_ms = process_poll_ms.clamp(250, 10_000);
        next.wallpaper_poll_ms = wallpaper_poll_ms.clamp(500, 30_000);

        save_settings_async(self.store.clone(), next, cx);
        refresh_hardware_async(self.store.clone(), Some(window.window_handle()), false, cx);
        push_toast(window, "Settings saved", false, cx);
    }

    fn reset_settings_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let def = AppSettings::default();
        self.quick_wallpaper_mode = def.wallpaper_mode;
        self.set_host_input
            .update(cx, |i, cx| i.set_value(def.openrgb_host.clone(), window, cx));
        self.set_port_input
            .update(cx, |i, cx| i.set_value(def.openrgb_port.to_string(), window, cx));
        self.set_wp_bright_input.update(cx, |i, cx| {
            i.set_value(def.wallpaper_brightness.to_string(), window, cx)
        });
        self.set_flow_speed_input.update(cx, |i, cx| {
            i.set_value(def.flow_speed_ms.to_string(), window, cx)
        });
        self.set_flow_fps_input
            .update(cx, |i, cx| i.set_value(def.flow_fps.to_string(), window, cx));
        self.set_proc_poll_input.update(cx, |i, cx| {
            i.set_value(def.process_poll_ms.to_string(), window, cx)
        });
        self.set_wp_poll_input.update(cx, |i, cx| {
            i.set_value(def.wallpaper_poll_ms.to_string(), window, cx)
        });
        Theme::change(ThemeMode::Dark, Some(window), cx);
        save_settings_async(self.store.clone(), def, cx);
        push_toast(window, "Settings reset to defaults", false, cx);
    }

    fn render_settings_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_dark = theme.is_dark();
        let wp_mode_idx = match self.quick_wallpaper_mode {
            WallpaperColorMode::Vibrant => 0,
            WallpaperColorMode::Dominant => 1,
            WallpaperColorMode::Palette => 2,
            WallpaperColorMode::Flow => 3,
        };

        v_flex()
            .id("settings-tab-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Saved automatically to ~/.config/openrgb-ruler/settings.json"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("settings-reset-btn")
                                    .outline()
                                    .small()
                                    .label("Reset Defaults")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_settings_defaults(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("settings-save-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Check)
                                    .label("Save Settings")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_settings_form(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("APPEARANCE"),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .child("Color theme"),
                            )
                            .child(
                                TabBar::new("settings-theme-tabs")
                                    .segmented()
                                    .small()
                                    .selected_index(usize::from(!is_dark))
                                    .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                        let dark = *ix == 0;
                                        Theme::change(
                                            if dark {
                                                ThemeMode::Dark
                                            } else {
                                                ThemeMode::Light
                                            },
                                            Some(window),
                                            cx,
                                        );
                                        let mut s = this.store.read(cx).settings.clone();
                                        s.dark_mode = dark;
                                        save_settings_async(this.store.clone(), s, cx);
                                    }))
                                    .child(Tab::new().label("Dark"))
                                    .child(Tab::new().label("Light")),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("OPENRGB SDK SERVER"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Host"))
                                    .child(Input::new(&self.set_host_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(120.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Port"))
                                    .child(Input::new(&self.set_port_input).small()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("OPENRGB_HOST and OPENRGB_PORT environment variables override these values when set."),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("WALLPAPER SYNC DEFAULTS (TRAY & QUICK SYNC)"),
                    )
                    .child(
                        TabBar::new("settings-wp-mode")
                            .segmented()
                            .small()
                            .selected_index(wp_mode_idx)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.quick_wallpaper_mode = match *ix {
                                    1 => WallpaperColorMode::Dominant,
                                    2 => WallpaperColorMode::Palette,
                                    3 => WallpaperColorMode::Flow,
                                    _ => WallpaperColorMode::Vibrant,
                                };
                                let mut s = this.store.read(cx).settings.clone();
                                s.wallpaper_mode = this.quick_wallpaper_mode;
                                save_settings_async(this.store.clone(), s, cx);
                                cx.notify();
                            }))
                            .child(Tab::new().label("Vibrant"))
                            .child(Tab::new().label("Dominant"))
                            .child(Tab::new().label("Palette"))
                            .child(Tab::new().label("Color Flow")),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .w(px(120.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Brightness (%)"))
                                    .child(Input::new(&self.set_wp_bright_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(130.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Flow ms / color"))
                                    .child(Input::new(&self.set_flow_speed_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(110.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Flow FPS"))
                                    .child(Input::new(&self.set_flow_fps_input).small()),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("WATCHER POLLING INTERVALS"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .w(px(160.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Process scan (ms)"))
                                    .child(Input::new(&self.set_proc_poll_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(160.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Wallpaper check (ms)"))
                                    .child(Input::new(&self.set_wp_poll_input).small()),
                            ),
                    ),
            )
    }
}
