use chrono::{Datelike, Local, Timelike};
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Duration;

use crate::instance;
use crate::model::{
    DeviceTarget, ProcessMatchMode, RgbAction, Rule, RuleCondition, Trigger, parse_time_minutes,
    time_in_range,
};
use crate::openrgb;
use crate::wallpaper::{self, WallpaperPalette};

static IS_LOCKED: AtomicBool = AtomicBool::new(false);
static PAUSED_UNTIL_UNIX: AtomicU64 = AtomicU64::new(0);
static RULE_LAST_FIRED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static PROCESS_POLL_MS: AtomicU64 = AtomicU64::new(1000);
static WALLPAPER_POLL_MS: AtomicU64 = AtomicU64::new(1500);
static SOLAR_COORDS: OnceLock<RwLock<(f64, f64)>> = OnceLock::new();

/// Pause (snooze) automatic rule evaluation for `seconds` from now (`0` clears pause).
pub fn set_paused_for_secs(seconds: u64) {
    if seconds == 0 {
        PAUSED_UNTIL_UNIX.store(0, Ordering::Relaxed);
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    PAUSED_UNTIL_UNIX.store(now.saturating_add(seconds), Ordering::Relaxed);
}

#[allow(dead_code)]
pub fn clear_pause() {
    PAUSED_UNTIL_UNIX.store(0, Ordering::Relaxed);
}

pub fn paused_remaining_secs() -> u64 {
    let until = PAUSED_UNTIL_UNIX.load(Ordering::Relaxed);
    if until == 0 {
        return 0;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    until.saturating_sub(now)
}

pub fn is_paused() -> bool {
    paused_remaining_secs() > 0
}

/// Configure latitude/longitude for sunrise/sunset triggers (degrees).
pub fn configure_location(latitude: f64, longitude: f64) {
    let cell = SOLAR_COORDS.get_or_init(|| RwLock::new((41.0082, 28.9784)));
    if let Ok(mut g) = cell.write() {
        *g = (latitude.clamp(-65.0, 65.0), longitude.clamp(-180.0, 180.0));
    }
}

pub(super) fn solar_coords() -> (f64, f64) {
    SOLAR_COORDS
        .get()
        .and_then(|c| c.read().ok())
        .map(|g| *g)
        .unwrap_or((41.0082, 28.9784))
}

/// Update polling intervals for the `/proc` process watcher and wallpaper fingerprint watcher.
pub fn configure_poll_intervals(process_ms: u64, wallpaper_ms: u64) {
    PROCESS_POLL_MS.store(process_ms.clamp(250, 10_000), Ordering::Relaxed);
    WALLPAPER_POLL_MS.store(wallpaper_ms.clamp(500, 30_000), Ordering::Relaxed);
}

const TRIGGER_DEDUP_WINDOW: Duration = Duration::from_millis(1200);
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const HEALTHY_RUN_RESET: Duration = Duration::from_secs(30);
const SUSPEND_ACTION_TIMEOUT: Duration = Duration::from_secs(4);

type SharedSystemBus = Arc<tokio::sync::Mutex<Option<zbus::Connection>>>;

fn next_backoff(current: Duration) -> Duration {
    current.saturating_mul(2).min(MAX_BACKOFF)
}

async fn get_system_connection(bus: &SharedSystemBus) -> zbus::Result<zbus::Connection> {
    let mut guard = bus.lock().await;
    if let Some(ref conn) = *guard {
        return Ok(conn.clone());
    }
    let conn = zbus::Connection::system().await?;
    *guard = Some(conn.clone());
    Ok(conn)
}

async fn invalidate_system_connection(bus: &SharedSystemBus, failed: &zbus::Connection) {
    let mut guard = bus.lock().await;
    if guard.as_ref().is_some_and(|c| c.unique_name() == failed.unique_name()) {
        *guard = None;
    }
}

async fn run_with_backoff<F, Fut>(name: &'static str, mut task: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = zbus::Result<()>>,
{
    let mut backoff = INITIAL_BACKOFF;
    loop {
        let started = Instant::now();
        let outcome = task().await;
        if started.elapsed() >= HEALTHY_RUN_RESET {
            backoff = INITIAL_BACKOFF;
        }
        match outcome {
            Ok(()) => {
                log::warn!(
                    "{name} stream ended; reconnecting in {}s",
                    backoff.as_secs()
                );
            }
            Err(e) => {
                log::warn!(
                    "{name} DBus error: {e}; retrying in {}s",
                    backoff.as_secs()
                );
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = next_backoff(backoff);
    }
}

static RECENT_TRIGGERS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn should_dedup(event: &Trigger) -> bool {
    matches!(
        event,
        Trigger::SystemLock
            | Trigger::SystemUnlock
            | Trigger::SessionActive
            | Trigger::Suspend
            | Trigger::Resume
            | Trigger::PowerAc
            | Trigger::PowerBattery
            | Trigger::ThemeDark
            | Trigger::ThemeLight
            | Trigger::MediaPlaying
            | Trigger::MediaPaused
            | Trigger::CameraActive
            | Trigger::CameraInactive
            | Trigger::MicActive
            | Trigger::MicInactive
            | Trigger::SystemStartup
            | Trigger::SystemShutdown
    )
}

/// Returns `true` if this event should be suppressed because an identical event
/// was already processed within `TRIGGER_DEDUP_WINDOW` (e.g. when both
/// `org.freedesktop.ScreenSaver` and `login1` emit Lock simultaneously).
fn is_duplicate_trigger(event: &Trigger, now: Instant) -> bool {
    if !should_dedup(event) {
        return false;
    }
    let map = RECENT_TRIGGERS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = map.lock() else {
        return false;
    };
    let key = event.label();
    if let Some(&last) = guard.get(&key)
        && now.saturating_duration_since(last) < TRIGGER_DEDUP_WINDOW {
            return true;
        }
    guard.insert(key, now);
    false
}

#[derive(Debug, Clone)]
pub enum WatcherEvent {
    RuleFired {
        rule_name: String,
        trigger_label: String,
        action_label: String,
        timestamp: String,
        error: Option<String>,
    },
    WallpaperUpdated(WallpaperPalette),
    SystemAppearanceUpdated {
        dark: Option<bool>,
        accent: Option<(f64, f64, f64)>,
    },
}


mod dbus;
mod evaluator;
mod system;
#[cfg(test)]
mod tests;

use dbus::*;
pub use evaluator::{SimulatedRule, SimulationOutcome, matches_process_name, simulate_trigger_now};
use evaluator::*;
pub use system::get_running_processes;
use system::*;

// ── Public entry point ────────────────────────────────────────────────────────

/// Spawn all background watcher tasks. Called once at app startup.
pub fn start_watchers(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let system_bus: SharedSystemBus = Arc::new(tokio::sync::Mutex::new(None));

    {
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("ScreenSaver", || screensaver_watcher(r.clone(), tx.clone())).await;
        });
    }

    {
        let bus = system_bus.clone();
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("login1-session", || {
                login1_session_watcher(bus.clone(), r.clone(), tx.clone())
            })
            .await;
        });
    }

    {
        let bus = system_bus.clone();
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("login1-sleep", || {
                sleep_watcher(bus.clone(), r.clone(), tx.clone())
            })
            .await;
        });
    }

    {
        let bus = system_bus;
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("UPower", || {
                upower_watcher(bus.clone(), r.clone(), tx.clone())
            })
            .await;
        });
    }

    {
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("PortalTheme", || theme_watcher(r.clone(), tx.clone())).await;
        });
    }

    tokio::spawn(process_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(time_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(wallpaper_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(temperature_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(media_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(camera_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(mic_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(solar_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(device_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(active_window_watcher(rules.clone(), event_tx.clone()));
    {
        let r = rules.clone();
        let tx = event_tx.clone();
        tokio::spawn(async move {
            run_with_backoff("Notifications", || notification_watcher(r.clone(), tx.clone())).await;
        });
    }
    tokio::spawn(reconcile_on_startup(rules, event_tx));
}

/// Evaluate `Trigger::SystemShutdown` synchronously-friendly right before app exit.
pub async fn fire_shutdown_trigger(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    evaluate_trigger(&Trigger::SystemShutdown, &rules, &event_tx).await;
}

