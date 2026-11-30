use std::sync::mpsc;

use chrono::Local;
use gpui_kit::{
    App, AsyncApp, Context, Entity, Global, Hsla, Rgba, Window,
    component::{WindowExt as _, notification::Notification},
};

use crate::app_state::{self, SharedRules};
use crate::model::{DeviceTarget, RgbAction, RgbDevice, Rule, parse_hex_rgb, scale_rgb_brightness};
use crate::openrgb;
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
    pub devices: Vec<RgbDevice>,
    pub profiles: Vec<String>,
    pub openrgb_available: bool,
    pub hardware_refreshing: bool,
    pub activity: Vec<ActivityEntry>,
    pub last_event_summary: String,
}

#[derive(Clone)]
pub struct GlobalStore(pub Entity<AppStore>);

impl Global for GlobalStore {}

impl AppStore {
    pub fn new(rules: SharedRules) -> Self {
        Self {
            rules,
            devices: Vec::new(),
            profiles: Vec::new(),
            openrgb_available: openrgb::is_available(),
            hardware_refreshing: false,
            activity: Vec::new(),
            last_event_summary: "Watchers active".to_string(),
        }
    }

    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalStore>().0.clone()
    }

    pub fn all_rules(&self) -> Vec<Rule> {
        app_state::get_rules(&self.rules)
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
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let available = openrgb::is_available();
            let (devices, dev_err) = match openrgb::refresh_devices() {
                Ok(d) => (d, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let (profiles, prof_err) = match openrgb::refresh_profiles() {
                Ok(p) => (p, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let _ = tx.send((available, devices, profiles, dev_err.or(prof_err)));
        });

        let result = cx
            .background_executor()
            .spawn(async move { rx.recv().ok() })
            .await;

        let Some((available, devices, profiles, err)) = result else {
            return;
        };

        cx.update(|cx| {
            let dev_count = devices.len();
            let prof_count = profiles.len();
            store.update(cx, |s, cx| {
                s.hardware_refreshing = false;
                s.openrgb_available = available;
                s.devices = devices;
                s.profiles = profiles;
                cx.notify();
            });

            if notify_toast {
                if let Some(win) = window {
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
            }
        });
    })
    .detach();
}

/// Run an OpenRGB action on a worker thread, log it in `AppStore`, and optionally push a toast.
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

    cx.spawn(async move |cx: &mut AsyncApp| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = openrgb::execute_action(&action, &target);
            let timestamp = Local::now().format("%H:%M:%S").to_string();
            let _ = tx.send((timestamp, res));
        });

        let result = cx
            .background_executor()
            .spawn(async move { rx.recv().ok() })
            .await;

        let Some((timestamp, res)) = result else {
            return;
        };

        cx.update(|cx| {
            let err_opt = res.as_ref().err().cloned();
            store.update(cx, |s, cx| {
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
