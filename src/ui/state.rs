use chrono::Local;
use gpui_kit::{
    App, AsyncApp, Context, Entity, Global, Hsla, Rgba, Window,
    component::{WindowExt as _, notification::Notification},
};

use crate::app_state::{self, SharedRules};
use crate::config::{self, AppSettings};
use crate::model::{
    DeviceTarget, RgbAction, RgbDevice, Rule, WallpaperColorMode, format_rgb_hex, parse_hex_rgb,
    scale_rgb_brightness,
};
use crate::openrgb;
use crate::tray::AppTray;
use crate::wallpaper::{self, WallpaperPalette};
use crate::watcher;

pub const MAX_ACTIVITY_ENTRIES: usize = 200;

#[derive(Clone, Debug)]
pub struct ActivityEntry {
    pub timestamp: String,
    pub rule_name: String,
    pub trigger_label: String,
    pub action_label: String,
    pub error: Option<String>,
}

pub struct AppStore {
    pub rules: SharedRules,
    pub settings: AppSettings,
    pub tray_handle: Option<ksni::blocking::Handle<AppTray>>,
    pub devices: Vec<RgbDevice>,
    pub profiles: Vec<String>,
    pub openrgb_available: bool,
    pub hardware_refreshing: bool,
    pub hardware_generation: u64,
    pub wallpaper_palette: Option<WallpaperPalette>,
    pub wallpaper_error: Option<String>,
    pub wallpaper_refreshing: bool,
    pub system_dark: Option<bool>,
    pub system_accent: Option<(f64, f64, f64)>,
    pub activity: Vec<ActivityEntry>,
    pub last_event_summary: String,
    pub editor_request: Option<(Option<Rule>, bool)>,
}

#[derive(Clone)]
pub struct GlobalStore(pub Entity<AppStore>);

impl Global for GlobalStore {}

impl AppStore {
    pub fn new(
        rules: SharedRules,
        settings: AppSettings,
        tray_handle: Option<ksni::blocking::Handle<AppTray>>,
    ) -> Self {
        Self {
            rules,
            settings,
            tray_handle,
            devices: Vec::new(),
            profiles: Vec::new(),
            openrgb_available: false,
            hardware_refreshing: false,
            hardware_generation: 0,
            wallpaper_palette: None,
            wallpaper_error: None,
            wallpaper_refreshing: false,
            system_dark: None,
            system_accent: None,
            activity: Vec::new(),
            last_event_summary: "Watchers active".to_string(),
            editor_request: None,
        }
    }

    pub fn request_rule_editor(
        &mut self,
        existing: Option<Rule>,
        is_edit: bool,
        cx: &mut Context<Self>,
    ) {
        self.editor_request = Some((existing, is_edit));
        cx.notify();
    }

    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalStore>().0.clone()
    }

    pub fn all_rules(&self) -> Vec<Rule> {
        app_state::get_rules(&self.rules)
    }

    pub fn sync_tray(&self, window_visible: bool, cx: &App) {
        let Some(handle) = self.tray_handle.clone() else {
            return;
        };
        let rules = app_state::get_rules(&self.rules);
        let total_rules = rules.len();
        let active_rules = rules.iter().filter(|r| r.enabled).count();
        let profiles = self.profiles.clone();
        let groups = app_state::list_groups(&self.rules);
        let mode_label = self.settings.wallpaper_mode.label().to_string();
        cx.background_executor()
            .spawn(async move {
                handle.update(|tray| {
                    tray.window_visible = window_visible;
                    tray.active_rules = active_rules;
                    tray.total_rules = total_rules;
                    tray.profiles = profiles;
                    tray.groups = groups;
                    tray.wallpaper_mode_label = mode_label;
                });
            })
            .detach();
    }

    pub fn record_activity(
        &mut self,
        timestamp: String,
        rule_name: String,
        trigger_label: String,
        action_label: String,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.last_event_summary = if error.is_some() {
            format!("{timestamp} · Failed: {rule_name}")
        } else {
            format!("{timestamp} · {rule_name}")
        };

        self.activity.insert(
            0,
            ActivityEntry {
                timestamp,
                rule_name,
                trigger_label,
                action_label,
                error,
            },
        );
        if self.activity.len() > MAX_ACTIVITY_ENTRIES {
            self.activity.truncate(MAX_ACTIVITY_ENTRIES);
        }
        cx.notify();
    }

    pub fn clear_activity(&mut self, cx: &mut Context<Self>) {
        self.activity.clear();
        cx.notify();
    }

    /// Optimistically update cached `current_hex` on discovered devices/zones after an action succeeds.
    pub fn apply_cached_action_colors(
        &mut self,
        action: &RgbAction,
        target: &DeviceTarget,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        match action {
            RgbAction::TurnOff => {
                let black = Some("000000".to_string());
                changed |= self.set_cached_target_hex(target, &black);
            }
            RgbAction::SetColor { hex, percent, .. } => {
                let effective = parse_hex_rgb(hex).map(|(r, g, b)| {
                    let (sr, sg, sb) = if *percent >= 100 {
                        (r, g, b)
                    } else {
                        scale_rgb_brightness(r, g, b, *percent)
                    };
                    crate::model::format_rgb_hex(sr, sg, sb)
                });
                if effective.is_some() {
                    changed |= self.set_cached_target_hex(target, &effective);
                }
            }
            RgbAction::SetZoneColors { assignments } => {
                for a in assignments {
                    let hex_opt = if a.turn_off {
                        Some("000000".to_string())
                    } else {
                        parse_hex_rgb(&a.hex).map(|(r, g, b)| {
                            let (sr, sg, sb) = if a.percent >= 100 {
                                (r, g, b)
                            } else {
                                scale_rgb_brightness(r, g, b, a.percent)
                            };
                            crate::model::format_rgb_hex(sr, sg, sb)
                        })
                    };
                    if let Some(dev) = self.devices.iter_mut().find(|d| d.id == a.device_id) {
                        for z in &mut dev.zones {
                            if (a.zone_id.is_none() || a.zone_id == Some(z.id))
                                && (z.leds_count > 0 || z.current_hex.is_some()) {
                                    z.current_hex = hex_opt.clone();
                                    changed = true;
                                }
                        }
                    }
                }
            }
            RgbAction::LoadProfile { .. }
            | RgbAction::RestorePrevious
            | RgbAction::SetMode { .. }
            | RgbAction::Flash { .. }
            | RgbAction::Breathe { .. }
            | RgbAction::GradientWave { .. }
            | RgbAction::BatteryGradient { .. }
            | RgbAction::AmbientSync { .. } => {}
            RgbAction::MatchWallpaper { mode, percent, .. } => {
                let Some(palette) = self.wallpaper_palette.clone() else {
                    return;
                };
                let scale_hex = |hex: &str| {
                    parse_hex_rgb(hex).map(|(r, g, b)| {
                        let (sr, sg, sb) = if *percent >= 100 {
                            (r, g, b)
                        } else {
                            scale_rgb_brightness(r, g, b, *percent)
                        };
                        format_rgb_hex(sr, sg, sb)
                    })
                };
                match mode {
                    WallpaperColorMode::Vibrant | WallpaperColorMode::Dominant => {
                        let effective = scale_hex(palette.color_for_mode(*mode));
                        if effective.is_some() {
                            changed |= self.set_cached_target_hex(target, &effective);
                        }
                    }
                    WallpaperColorMode::Palette | WallpaperColorMode::Flow => {
                        let mut color_idx = 0usize;
                        let mut next_hex = || {
                            let h = scale_hex(palette.palette_color_at(color_idx));
                            color_idx += 1;
                            h
                        };
                        match target {
                            DeviceTarget::All => {
                                for dev in &mut self.devices {
                                    let active_count = dev
                                        .zones
                                        .iter()
                                        .filter(|z| z.leds_count > 0 || z.current_hex.is_some())
                                        .count();
                                    if active_count > 1 {
                                        for z in &mut dev.zones {
                                            if z.leds_count > 0 || z.current_hex.is_some() {
                                                z.current_hex = next_hex();
                                                changed = true;
                                            }
                                        }
                                    } else {
                                        let h = next_hex();
                                        for z in &mut dev.zones {
                                            if z.leds_count > 0 || z.current_hex.is_some() {
                                                z.current_hex = h.clone();
                                                changed = true;
                                            }
                                        }
                                    }
                                }
                            }
                            DeviceTarget::Specific { ids, zones, .. } => {
                                for dev in &mut self.devices {
                                    let whole = ids.contains(&dev.id);
                                    if whole {
                                        let active_count = dev
                                            .zones
                                            .iter()
                                            .filter(|z| z.leds_count > 0 || z.current_hex.is_some())
                                            .count();
                                        if active_count > 1 {
                                            for z in &mut dev.zones {
                                                if z.leds_count > 0 || z.current_hex.is_some() {
                                                    z.current_hex = next_hex();
                                                    changed = true;
                                                }
                                            }
                                        } else {
                                            let h = next_hex();
                                            for z in &mut dev.zones {
                                                if z.leds_count > 0 || z.current_hex.is_some() {
                                                    z.current_hex = h.clone();
                                                    changed = true;
                                                }
                                            }
                                        }
                                    } else {
                                        for z in &mut dev.zones {
                                            let matched = zones.iter().any(|zt| {
                                                zt.device_id == dev.id && zt.zone_id == z.id
                                            });
                                            if matched
                                                && (z.leds_count > 0 || z.current_hex.is_some())
                                            {
                                                z.current_hex = next_hex();
                                                changed = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            RgbAction::ThermalGradient { .. }
            | RgbAction::CircadianTemp { .. }
            | RgbAction::MatchAccentColor { .. }
            | RgbAction::Dim { .. }
            | RgbAction::Sequence { .. }
            | RgbAction::AudioReactive { .. } => {}
        }
        if changed {
            cx.notify();
        }
    }

    fn set_cached_target_hex(&mut self, target: &DeviceTarget, hex: &Option<String>) -> bool {
        let mut changed = false;
        match target {
            DeviceTarget::All => {
                for dev in &mut self.devices {
                    for z in &mut dev.zones {
                        if z.leds_count > 0 || z.current_hex.is_some() {
                            z.current_hex = hex.clone();
                            changed = true;
                        }
                    }
                }
            }
            DeviceTarget::Specific { ids, zones, .. } => {
                for dev in &mut self.devices {
                    let whole = ids.contains(&dev.id);
                    for z in &mut dev.zones {
                        let matched = whole
                            || zones
                                .iter()
                                .any(|zt| zt.device_id == dev.id && zt.zone_id == z.id);
                        if matched && (z.leds_count > 0 || z.current_hex.is_some()) {
                            z.current_hex = hex.clone();
                            changed = true;
                        }
                    }
                }
            }
        }
        changed
    }
}

/// Persist updated settings asynchronously and apply runtime hooks (endpoint + poll intervals).
pub fn save_settings_async(store: Entity<AppStore>, next: AppSettings, cx: &mut App) {
    let host = next.openrgb_host.clone();
    let port = next.openrgb_port;
    let proc_ms = next.process_poll_ms;
    let wp_ms = next.wallpaper_poll_ms;
    let notifications = next.desktop_notifications;
    store.update(cx, |s, cx| {
        s.settings = next.clone();
        cx.notify();
    });
    let visible = !cx.windows().is_empty();
    store.read(cx).sync_tray(visible, cx);

    watcher::configure_poll_intervals(proc_ms, wp_ms);
    crate::notify::set_enabled(notifications);
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor()
            .spawn(async move {
                openrgb::configure_endpoint(host, port);
                if let Err(e) = config::save_settings(&next) {
                    log::error!("Failed to save settings.json: {e}");
                }
            })
            .await;
    })
    .detach();
}

/// Trigger an asynchronous OpenRGB device + profile discovery and update `AppStore`.
pub fn refresh_hardware_async(
    store: Entity<AppStore>,
    window: Option<gpui_kit::AnyWindowHandle>,
    notify_toast: bool,
    cx: &mut App,
) {
    store.update(cx, |s, cx| {
        s.hardware_refreshing = true;
        cx.notify();
    });

    cx.spawn(async move |cx: &mut AsyncApp| {
        let (available, devices, profiles, err) = cx
            .background_executor()
            .spawn(async { openrgb::refresh_hardware() })
            .await;

        cx.update(|cx| {
            let dev_count = devices.len();
            let prof_count = profiles.len();
            store.update(cx, |s, cx| {
                s.hardware_refreshing = false;
                s.openrgb_available = available;
                s.devices = devices;
                s.profiles = profiles;
                s.hardware_generation = s.hardware_generation.wrapping_add(1);
                cx.notify();
            });

            if notify_toast
                && let Some(win) = window {
                    let _ = win.update(cx, |_, window, cx| {
                        if let Some(e) = err {
                            window.push_notification(Notification::error(e), cx);
                        } else {
                            window.push_notification(
                                Notification::success(format!(
                                    "Found {dev_count} device(s) and {prof_count} profile(s)"
                                )),
                                cx,
                            );
                        }
                    });
                }
        });
    })
    .detach();
}

/// Trigger an asynchronous desktop wallpaper detection + palette extraction and update `AppStore`.
pub fn refresh_wallpaper_async(
    store: Entity<AppStore>,
    window: Option<gpui_kit::AnyWindowHandle>,
    notify_toast: bool,
    cx: &mut App,
) {
    store.update(cx, |s, cx| {
        s.wallpaper_refreshing = true;
        cx.notify();
    });

    cx.spawn(async move |cx: &mut AsyncApp| {
        let res = cx
            .background_executor()
            .spawn(async { wallpaper::current_wallpaper_palette_fresh() })
            .await;

        cx.update(|cx| {
            let toast_info = match &res {
                Ok(p) => Ok(format!(
                    "Wallpaper detected: {} ({} colors)",
                    p.source_label,
                    p.colors.len()
                )),
                Err(e) => Err(e.clone()),
            };

            store.update(cx, |s, cx| {
                s.wallpaper_refreshing = false;
                match res {
                    Ok(palette) => {
                        s.wallpaper_palette = Some(palette);
                        s.wallpaper_error = None;
                    }
                    Err(e) => {
                        s.wallpaper_error = Some(e);
                    }
                }
                cx.notify();
            });

            if notify_toast
                && let Some(win) = window {
                    let _ = win.update(cx, |_, window, cx| match toast_info {
                        Ok(msg) => window.push_notification(Notification::success(msg), cx),
                        Err(e) => window.push_notification(Notification::error(e), cx),
                    });
                }
        });
    })
    .detach();
}

/// Run an OpenRGB action on a background executor thread, log it in `AppStore`, and optionally push a toast.
pub fn execute_action_async(
    store: Entity<AppStore>,
    window: Option<gpui_kit::AnyWindowHandle>,
    rule_name: String,
    trigger_label: String,
    action: RgbAction,
    target: DeviceTarget,
    cx: &mut App,
) {
    let action_label = action.summary();
    let action_cache = action.clone();
    let target_cache = target.clone();
    let is_wallpaper_action = matches!(action, RgbAction::MatchWallpaper { .. });

    cx.spawn(async move |cx: &mut AsyncApp| {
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
                    rule_name.clone(),
                    trigger_label,
                    action_label.clone(),
                    err_opt.clone(),
                    cx,
                );
            });

            if let Some(win) = window {
                let _ = win.update(cx, |_, window, cx| match res {
                    Ok(()) => {
                        window.push_notification(
                            Notification::success(format!("{rule_name}: {action_label}")),
                            cx,
                        );
                    }
                    Err(e) => {
                        window.push_notification(Notification::error(e), cx);
                    }
                });
            }
        });
    })
    .detach();
}

/// Resize an OpenRGB zone asynchronously, update the cached device in `AppStore`, and push a toast.
pub fn resize_zone_async(
    store: Entity<AppStore>,
    window: Option<gpui_kit::AnyWindowHandle>,
    device_id: u32,
    zone_id: u32,
    zone_label: String,
    new_size: u32,
    cx: &mut App,
) {
    let action_label = format!(
        "Resize to {new_size} LED{}",
        if new_size == 1 { "" } else { "s" }
    );

    cx.spawn(async move |cx: &mut AsyncApp| {
        let (timestamp, res) = cx
            .background_executor()
            .spawn(async move {
                let res = openrgb::resize_zone(device_id, zone_id, new_size);
                let timestamp = Local::now().format("%H:%M:%S").to_string();
                (timestamp, res)
            })
            .await;

        cx.update(|cx| {
            let err_opt = res.as_ref().err().cloned();
            store.update(cx, |s, cx| {
                if let Ok(ref updated_dev) = res {
                    if let Some(slot) = s.devices.iter_mut().find(|d| d.id == updated_dev.id) {
                        *slot = updated_dev.clone();
                    }
                    s.hardware_generation = s.hardware_generation.wrapping_add(1);
                }
                s.record_activity(
                    timestamp,
                    zone_label.clone(),
                    "Zone Resize".to_string(),
                    action_label.clone(),
                    err_opt.clone(),
                    cx,
                );
            });

            if let Some(win) = window {
                let _ = win.update(cx, |_, window, cx| match res {
                    Ok(_) => {
                        window.push_notification(
                            Notification::success(format!("{zone_label}: {action_label}")),
                            cx,
                        );
                    }
                    Err(e) => {
                        window.push_notification(Notification::error(e), cx);
                    }
                });
            }
        });
    })
    .detach();
}

pub fn push_toast(window: &mut Window, message: impl Into<String>, is_error: bool, cx: &mut App) {
    let msg = message.into();
    let note = if is_error {
        Notification::error(msg)
    } else {
        Notification::success(msg)
    };
    window.push_notification(note, cx);
}

pub fn hex_to_hsla(hex: &str) -> Hsla {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((99, 102, 241));
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

pub fn hex_scaled_to_hsla(hex: &str, brightness: u8) -> Hsla {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((99, 102, 241));
    let (sr, sg, sb) = scale_rgb_brightness(r, g, b, brightness);
    Rgba {
        r: sr as f32 / 255.0,
        g: sg as f32 / 255.0,
        b: sb as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

pub fn hsla_to_hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{:02X}{:02X}{:02X}", ch(rgba.r), ch(rgba.g), ch(rgba.b))
}

/// Sample real running user processes from `/proc` for quick selection in the editor.
pub fn sample_running_processes() -> Vec<String> {
    const IGNORED: &[&str] = &[
        "systemd",
        "dbus-daemon",
        "dbus-broker",
        "dbus-broker-launch",
        "pipewire",
        "pipewire-pulse",
        "wireplumber",
        "bash",
        "sh",
        "zsh",
        "fish",
        "sudo",
        "su",
        "login",
        "agetty",
        "init",
        "xdg-desktop-portal",
        "at-spi-bus-launcher",
        "at-spi2-registryd",
        "gvfsd",
        "openrgb-ruler",
    ];

    let mut list: Vec<String> = watcher::get_running_processes()
        .into_iter()
        .filter(|name| {
            !name.starts_with('-')
                && name.len() >= 2
                && name.len() <= 24
                && !IGNORED.contains(&name.as_str())
                && !name.starts_with("xdg-")
                && !name.starts_with("gvfs")
                && !name.starts_with("kworker")
                && !name.starts_with("systemd-")
        })
        .collect();
    list.sort();
    list.truncate(8);
    list
}
