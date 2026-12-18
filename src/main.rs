mod app_state;
mod autostart;
mod config;
mod model;
mod openrgb;
mod tray;
mod ui;
mod wallpaper;
mod watcher;

use std::env;

use app_state::new_shared_rules;
use tokio::sync::mpsc;
use tray::AppTray;

fn main() {
    let start_in_tray = env::args().any(|a| a == "--tray");

    let (rules, startup_warning) = new_shared_rules();
    let (tray_tx, tray_rx) = mpsc::unbounded_channel();
    let (watcher_tx, watcher_rx) = mpsc::unbounded_channel::<watcher::WatcherEvent>();

    // ksni runs the system tray on its own D-Bus thread
    ksni::TrayService::new(AppTray::new(tray_tx)).spawn();

    // Background Tokio runtime runs all DBus, process, idle, and schedule watchers
    let rules_for_watchers = rules.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        rt.block_on(async move {
            watcher::start_watchers(rules_for_watchers, watcher_tx);
            std::future::pending::<()>().await
        });
    });

    ui::run_app(start_in_tray, rules, startup_warning, tray_rx, watcher_rx);
    openrgb::shutdown();
}
