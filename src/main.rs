mod app_state;
mod autostart;
mod config;
mod instance;
mod model;
mod openrgb;
mod tray;
mod ui;
mod wallpaper;
mod watcher;

use std::env;
use std::time::Duration;

use app_state::new_shared_rules;
use instance::InstanceAcquire;
use tokio::sync::mpsc;
use tray::{AppTray, TrayCmd};

#[cfg(unix)]
fn spawn_signal_handler(tray_tx: mpsc::UnboundedSender<TrayCmd>) {
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};

        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();

        let wait_term = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        let wait_int = async {
            if let Some(ref mut s) = sigint {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        let sig_name = tokio::select! {
            _ = wait_term => "SIGTERM",
            _ = wait_int => "SIGINT",
        };
        eprintln!("[signal] Received {sig_name}, shutting down...");

        let _ = tokio::task::spawn_blocking(openrgb::shutdown).await;
        let _ = tray_tx.send(TrayCmd::Quit);

        // Fallback exit if the UI event loop does not quit promptly (e.g. compositor gone).
        tokio::time::sleep(Duration::from_millis(1500)).await;
        std::process::exit(0);
    });
}

fn main() {
    let start_in_tray = env::args().any(|a| a == "--tray");

    let mut _instance_guard = match instance::acquire_or_notify(start_in_tray) {
        Ok(InstanceAcquire::Primary(guard)) => Some(guard),
        Ok(InstanceAcquire::AlreadyRunning { notified }) => {
            if start_in_tray {
                eprintln!("OpenRGB Ruler is already running.");
            } else if notified {
                eprintln!("OpenRGB Ruler is already running; focusing existing window.");
            } else {
                eprintln!("OpenRGB Ruler is already running (could not reach IPC socket).");
            }
            return;
        }
        Err(err) => {
            eprintln!("[instance] Warning: {err}");
            None
        }
    };

    let (rules, startup_warning) = new_shared_rules();
    let (tray_tx, tray_rx) = mpsc::unbounded_channel();
    let (watcher_tx, watcher_rx) = mpsc::unbounded_channel::<watcher::WatcherEvent>();

    if let Some(ref mut guard) = _instance_guard {
        guard.spawn_listener(tray_tx.clone());
    }

    // ksni runs the system tray on its own D-Bus thread
    ksni::TrayService::new(AppTray::new(tray_tx.clone())).spawn();

    // Background Tokio runtime runs all DBus, process, idle, schedule, and signal handlers
    let rules_for_watchers = rules.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        rt.block_on(async move {
            #[cfg(unix)]
            spawn_signal_handler(tray_tx);
            watcher::start_watchers(rules_for_watchers, watcher_tx);
            std::future::pending::<()>().await
        });
    });

    ui::run_app(start_in_tray, rules, startup_warning, tray_rx, watcher_rx);
    openrgb::shutdown();
}
