mod app_view;
mod rule_editor;
mod state;

use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{
    component::{Theme, ThemeMode, TitleBar, WindowExt as _, notification::Notification},
    *,
};

use crate::app_state::{self, SharedRules};
use crate::model::{DeviceTarget, RgbAction, WallpaperColorMode};
use crate::openrgb;
use crate::tray::TrayCmd;
use crate::watcher::WatcherEvent;

use app_view::AppView;
use state::{
    AppStore, GlobalStore, execute_action_async, refresh_hardware_async, refresh_wallpaper_async,
};

pub fn run_app(
    start_in_tray: bool,
    rules: SharedRules,
    tray_rx: mpsc::Receiver<TrayCmd>,
    watcher_rx: mpsc::Receiver<WatcherEvent>,
) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            let store = cx.new(|_| AppStore::new(rules));
            cx.set_global(GlobalStore(store.clone()));

            // Initial non-blocking hardware & wallpaper discovery
            refresh_hardware_async(store.clone(), None, false, cx);
            refresh_wallpaper_async(store.clone(), None, false, cx);

            if !start_in_tray {
                open_or_focus_main_window(cx);
            }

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
                let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<WatcherEvent>();
                std::thread::spawn(move || {
                    while let Ok(ev) = watcher_rx.recv() {
                        if ev_tx.send(ev).is_err() {
                            break;
                        }
                    }
                });

                cx.spawn(async move |cx: &mut AsyncApp| {
                    while let Some(ev) = ev_rx.recv().await {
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
                        });
                    }
                })
                .detach();
            }

            // Push-based bridge: System Tray commands -> GPUI App & Window
            {
                let store_c = store.clone();
                let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<TrayCmd>();
                std::thread::spawn(move || {
                    while let Ok(cmd) = tray_rx.recv() {
                        if cmd_tx.send(cmd).is_err() {
                            break;
                        }
                    }
                });

                cx.spawn(async move |cx: &mut AsyncApp| {
                    while let Some(cmd) = cmd_rx.recv().await {
                        cx.update(|cx| match cmd {
                            TrayCmd::Show => {
                                open_or_focus_main_window(cx);
                            }
                            TrayCmd::Hide => {
                                for win in cx.windows() {
                                    let _ = win.update(cx, |_, window, _| {
                                        window.remove_window();
                                    });
                                }
                            }
                            TrayCmd::EnableAll => {
                                let handle = store_c.read(cx).rules.clone();
                                if app_state::set_all_enabled(&handle, true).is_ok() {
                                    store_c.update(cx, |_, cx| cx.notify());
                                    if let Some(win) = cx.windows().into_iter().next() {
                                        let _ = win.update(cx, |_, window, cx| {
                                            window.push_notification(
                                                Notification::success("All rules enabled"),
                                                cx,
                                            );
                                        });
                                    }
                                }
                            }
                            TrayCmd::DisableAll => {
                                let handle = store_c.read(cx).rules.clone();
                                if app_state::set_all_enabled(&handle, false).is_ok() {
                                    store_c.update(cx, |_, cx| cx.notify());
                                    if let Some(win) = cx.windows().into_iter().next() {
                                        let _ = win.update(cx, |_, window, cx| {
                                            window.push_notification(
                                                Notification::success("All rules paused"),
                                                cx,
                                            );
                                        });
                                    }
                                }
                            }
                            TrayCmd::SyncWallpaper => {
                                let active_win = cx.windows().into_iter().next();
                                execute_action_async(
                                    store_c.clone(),
                                    active_win,
                                    "Tray Action".to_string(),
                                    "Wallpaper Sync".to_string(),
                                    RgbAction::MatchWallpaper {
                                        mode: WallpaperColorMode::Vibrant,
                                        percent: 100,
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

fn open_or_focus_main_window(cx: &mut App) {
    if let Some(existing) = cx.windows().into_iter().next() {
        let _ = existing.update(cx, |_, window, _| {
            window.activate_window();
        });
        cx.activate(true);
        return;
    }

    let bounds = Bounds::centered(None, size(px(1080.), px(700.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(860.), px(560.))),
        app_id: Some("openrgb-ruler".to_string()),
        ..TitleBar::window_options()
    };

    let store = AppStore::global(cx);
    if let Err(err) = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("OpenRGB Ruler");
        cx.new(|cx| AppView::new(store, window, cx))
    }) {
        eprintln!("Failed to open OpenRGB Ruler window: {err}");
        return;
    }
    cx.activate(true);
}
