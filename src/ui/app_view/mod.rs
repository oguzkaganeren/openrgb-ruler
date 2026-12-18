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

mod activity_tab;
mod devices_tab;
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
