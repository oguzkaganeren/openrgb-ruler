mod app_view;
mod palette;
mod rule_editor;
mod state;

use std::time::Duration;

use chrono::Local;
use gpui_kit::{
    component::{TitleBar, WindowExt as _, notification::Notification},
    *,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::app_state::{self, SharedRules};
use crate::config::AppSettings;
use crate::model::{DeviceTarget, RgbAction, normalize_hex};
use crate::openrgb;
use crate::tray::{AppTray, TrayCmd};
use crate::watcher::WatcherEvent;

use app_view::AppView;
use state::{
    AppStore, GlobalStore, execute_action_async, refresh_hardware_async, refresh_wallpaper_async,
};

pub fn run_app(
    start_in_tray: bool,
    rules: SharedRules,
    settings: AppSettings,
    startup_warning: Option<String>,
    tray_handle: Option<ksni::blocking::Handle<AppTray>>,
    mut tray_rx: UnboundedReceiver<TrayCmd>,
    mut watcher_rx: UnboundedReceiver<WatcherEvent>,
) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            palette::sync_theme(&settings, None, None, None, cx);

            let store = cx.new(|_| AppStore::new(rules, settings, tray_handle));
            cx.set_global(GlobalStore(store.clone()));

            // Keep the system tray menu in sync whenever rules, profiles, or settings update.
            cx.observe(&store, |store, cx| {
                let visible = !cx.windows().is_empty();
                store.read(cx).sync_tray(visible, cx);
            })
            .detach();

            if let Some(ref warning) = startup_warning {
                let timestamp = Local::now().format("%H:%M:%S").to_string();
                store.update(cx, |s, cx| {
                    s.record_activity(
                        timestamp,
                        "Config Recovery".to_string(),
                        "Startup".to_string(),
                        "Backed up rules.json".to_string(),
                        Some(warning.clone()),
                        cx,
                    );
                });
            }

            // Initial non-blocking hardware & wallpaper discovery
            refresh_hardware_async(store.clone(), None, false, cx);
            refresh_wallpaper_async(store.clone(), None, false, cx);

            if !start_in_tray {
                open_or_focus_main_window(startup_warning.clone(), cx);
            }
            store.read(cx).sync_tray(!start_in_tray, cx);

            // Periodic OpenRGB CLI availability check (every 5 seconds)
            {
                let store_c = store.clone();
                cx.spawn(async move |cx: &mut AsyncApp| loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(5))
                        .await;
                    let available = cx
                        .background_executor()
                        .spawn(async { openrgb::is_available() })
                        .await;
                    cx.update(|cx| {
                        store_c.update(cx, |s, cx| {
                            if s.openrgb_available != available {
                                s.openrgb_available = available;
                                cx.notify();
                            }
                        });
                    });
                })
                .detach();
            }

            // Push-based bridge: Watcher events -> live AppStore activity log
            {
                let store_c = store.clone();
                cx.spawn(async move |cx: &mut AsyncApp| {
                    while let Some(ev) = watcher_rx.recv().await {
                        cx.update(|cx| match ev {
                            WatcherEvent::RuleFired {
                                rule_name,
                                trigger_label,
                                action_label,
                                timestamp,
                                error,
                            } => {
                                store_c.update(cx, |s, cx| {
                                    s.record_activity(
                                        timestamp,
                                        rule_name,
                                        trigger_label,
                                        action_label,
                                        error,
                                        cx,
                                    );
                                });
                            }
                            WatcherEvent::WallpaperUpdated(palette) => {
                                store_c.update(cx, |s, cx| {
                                    s.wallpaper_palette = Some(palette);
                                    s.wallpaper_error = None;
                                    cx.notify();
                                });
                            }
                            WatcherEvent::SystemAppearanceUpdated { dark, accent } => {
                                let settings = store_c.update(cx, |s, cx| {
                                    s.system_dark = dark;
                                    s.system_accent = accent;
                                    cx.notify();
                                    s.settings.clone()
                                });
                                let active_win = cx.windows().into_iter().next();
                                if let Some(win) = active_win {
                                    let _ = win.update(cx, |_, window, cx| {
                                        palette::sync_theme(
                                            &settings,
                                            dark,
                                            accent,
                                            Some(window),
                                            cx,
                                        );
                                    });
                                } else {
                                    palette::sync_theme(&settings, dark, accent, None, cx);
                                }
                            }
                        });
                    }
                })
                .detach();
            }

            // Push-based bridge: System Tray commands -> GPUI App & Window
            {
                let store_c = store.clone();
                cx.spawn(async move |cx: &mut AsyncApp| {
                    while let Some(cmd) = tray_rx.recv().await {
                        cx.update(|cx| match cmd {
                            TrayCmd::Show => {
                                open_or_focus_main_window(None, cx);
                                store_c.read(cx).sync_tray(true, cx);
                            }
                            TrayCmd::Hide => {
                                for win in cx.windows() {
                                    let _ = win.update(cx, |_, window, _| {
                                        window.remove_window();
                                    });
                                }
                                store_c.read(cx).sync_tray(false, cx);
                            }
                            TrayCmd::EnableAll | TrayCmd::DisableAll => {
                                let enabled = matches!(cmd, TrayCmd::EnableAll);
                                let handle = store_c.read(cx).rules.clone();
                                let store_bg = store_c.clone();
                                cx.spawn(async move |cx: &mut AsyncApp| {
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move {
                                            app_state::set_all_enabled(&handle, enabled)
                                        })
                                        .await;
                                    cx.update(|cx| {
                                        let active_win = cx.windows().into_iter().next();
                                        match res {
                                            Ok(()) => {
                                                store_bg.update(cx, |_, cx| cx.notify());
                                                let msg = if enabled {
                                                    "All rules enabled"
                                                } else {
                                                    "All rules paused"
                                                };
                                                if let Some(win) = active_win {
                                                    let _ = win.update(cx, |_, window, cx| {
                                                        window.push_notification(
                                                            Notification::success(msg),
                                                            cx,
                                                        );
                                                    });
                                                }
                                            }
                                            Err(err) => {
                                                log::error!("Failed to update rules from tray: {err}");
                                                if let Some(win) = active_win {
                                                    let _ = win.update(cx, |_, window, cx| {
                                                        window.push_notification(
                                                            Notification::error(err),
                                                            cx,
                                                        );
                                                    });
                                                }
                                            }
                                        }
                                    });
                                })
                                .detach();
                            }
                            TrayCmd::SyncWallpaper => {
                                let active_win = cx.windows().into_iter().next();
                                let s = store_c.read(cx).settings.clone();
                                execute_action_async(
                                    store_c.clone(),
                                    active_win,
                                    "Tray Action".to_string(),
                                    "Wallpaper Sync".to_string(),
                                    RgbAction::MatchWallpaper {
                                        mode: s.wallpaper_mode,
                                        percent: s.wallpaper_brightness.clamp(1, 100),
                                        flow_speed_ms: s.flow_speed_ms,
                                        flow_fps: s.flow_fps,
                                    },
                                    DeviceTarget::All,
                                    cx,
                                );
                            }
                            TrayCmd::TurnOffAll => {
                                let active_win = cx.windows().into_iter().next();
                                execute_action_async(
                                    store_c.clone(),
                                    active_win,
                                    "Tray Action".to_string(),
                                    "Turn Off All".to_string(),
                                    RgbAction::TurnOff,
                                    DeviceTarget::All,
                                    cx,
                                );
                            }
                            TrayCmd::RunRule(query) => {
                                let handle = store_c.read(cx).rules.clone();
                                let all = app_state::get_rules(&handle);
                                if let Some(rule) = all.into_iter().find(|r| {
                                    r.id == query || r.name.eq_ignore_ascii_case(&query)
                                }) {
                                    let active_win = cx.windows().into_iter().next();
                                    execute_action_async(
                                        store_c.clone(),
                                        active_win,
                                        rule.name,
                                        "CLI / IPC".to_string(),
                                        rule.action,
                                        rule.device_target,
                                        cx,
                                    );
                                } else {
                                    log::warn!("IPC rule not found: {query}");
                                }
                            }
                            TrayCmd::ActivateGroup(group) => {
                                let handle = store_c.read(cx).rules.clone();
                                match app_state::activate_group(&handle, &group) {
                                    Ok(n) => {
                                        log::info!(
                                            "Activated group \"{group}\" ({n} rule(s))"
                                        );
                                        store_c.update(cx, |_, cx| cx.notify());
                                    }
                                    Err(e) => {
                                        log::error!("Failed to activate group \"{group}\": {e}");
                                    }
                                }
                            }
                            TrayCmd::LoadProfile(name) => {
                                let active_win = cx.windows().into_iter().next();
                                execute_action_async(
                                    store_c.clone(),
                                    active_win,
                                    format!("Profile: {name}"),
                                    "CLI / IPC".to_string(),
                                    RgbAction::LoadProfile { name },
                                    DeviceTarget::All,
                                    cx,
                                );
                            }
                            TrayCmd::SetColor { hex, percent } => {
                                if let Some(norm) = normalize_hex(&hex) {
                                    let active_win = cx.windows().into_iter().next();
                                    execute_action_async(
                                        store_c.clone(),
                                        active_win,
                                        format!("Color #{norm}"),
                                        "CLI / IPC".to_string(),
                                        RgbAction::SetColor {
                                            hex: norm,
                                            percent: percent.clamp(1, 100),
                                            transition_ms: 0,
                                        },
                                        DeviceTarget::All,
                                        cx,
                                    );
                                }
                            }
                            TrayCmd::Pause(secs) => {
                                crate::watcher::set_paused_for_secs(secs);
                                let msg = if secs == 0 {
                                    "Automation resumed".to_string()
                                } else {
                                    format!("Automation paused for {} min", secs.div_ceil(60))
                                };
                                log::info!("{msg}");
                                if let Some(win) = cx.windows().into_iter().next() {
                                    let _ = win.update(cx, |_, window, cx| {
                                        window.push_notification(Notification::success(msg), cx);
                                    });
                                }
                            }
                            TrayCmd::ToggleRule(query) => {
                                let handle = store_c.read(cx).rules.clone();
                                let found = app_state::get_rules(&handle)
                                    .into_iter()
                                    .find(|r| {
                                        r.id == query || r.name.eq_ignore_ascii_case(&query)
                                    });
                                if let Some(rule) = found
                                    && let Ok(Some(next)) =
                                        app_state::toggle_rule(&handle, &rule.id)
                                {
                                    store_c.update(cx, |_, cx| cx.notify());
                                    let msg = format!(
                                        "Rule \"{}\" {}",
                                        rule.name,
                                        if next { "enabled" } else { "paused" }
                                    );
                                    if let Some(win) = cx.windows().into_iter().next() {
                                        let _ = win.update(cx, |_, window, cx| {
                                            window.push_notification(
                                                Notification::success(msg),
                                                cx,
                                            );
                                        });
                                    }
                                }
                            }
                            TrayCmd::Quit => {
                                openrgb::shutdown();
                                cx.quit();
                            }
                        });
                    }
                })
                .detach();
            }
        });
}

fn open_or_focus_main_window(startup_warning: Option<String>, cx: &mut App) {
    if let Some(existing) = cx.windows().into_iter().next() {
        let _ = existing.update(cx, |_, window, _| {
            window.activate_window();
        });
        cx.activate(true);
        return;
    }

    let bounds = Bounds::centered(None, size(px(1120.), px(720.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(880.), px(560.))),
        app_id: Some("openrgb-ruler".to_string()),
        ..TitleBar::window_options()
    };

    let store = AppStore::global(cx);
    let store_on_close = store.clone();
    let store_on_open = store.clone();
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("OpenRGB Ruler");
        window.on_window_should_close(cx, move |_, cx| {
            store_on_close.read(cx).sync_tray(false, cx);
            true
        });
        cx.new(|cx| AppView::new(store, window, cx))
    });
    cx.spawn(async move |cx: &mut AsyncApp| match task.await {
        Ok((win, _)) => {
            cx.update(|cx| {
                store_on_open.read(cx).sync_tray(true, cx);
                if let Some(warning) = startup_warning {
                    let _ = win.update(cx, |_, window, cx| {
                        window.push_notification(Notification::error(warning), cx);
                    });
                }
            });
        }
        Err(err) => {
            log::error!("Failed to open OpenRGB Ruler window: {err}");
        }
    })
    .detach();
    cx.activate(true);
}
