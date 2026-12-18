use chrono::{Datelike, Local, Timelike};
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Duration, interval};

use crate::model::{Rule, Trigger};
use crate::openrgb;
use crate::wallpaper::{self, WallpaperPalette};

const TRIGGER_DEDUP_WINDOW: Duration = Duration::from_millis(1200);

static RECENT_TRIGGERS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn should_dedup(event: &Trigger) -> bool {
    matches!(
        event,
        Trigger::SystemLock
            | Trigger::SystemUnlock
            | Trigger::SessionActive
            | Trigger::Suspend
            | Trigger::Resume
            | Trigger::WallpaperChanged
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
    if let Some(&last) = guard.get(&key) {
        if now.saturating_duration_since(last) < TRIGGER_DEDUP_WINDOW {
            return true;
        }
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
}

// ── DBus proxies ──────────────────────────────────────────────────────────────

#[zbus::proxy(
    interface = "org.freedesktop.ScreenSaver",
    default_service = "org.freedesktop.ScreenSaver",
    default_path = "/org/freedesktop/ScreenSaver"
)]
trait ScreenSaver {
    #[zbus(signal)]
    fn active_changed(&self, active: bool) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1"
)]
trait Login1Session {
    #[zbus(signal)]
    fn lock(&self) -> zbus::Result<()>;

    #[zbus(signal)]
    fn unlock(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn locked_hint(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn idle_hint(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1Manager {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Spawn all background watcher tasks. Called once at app startup.
pub fn start_watchers(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let r1 = rules.clone();
    let tx1 = event_tx.clone();
    let r2 = rules.clone();
    let tx2 = event_tx.clone();
    let r3 = rules.clone();
    let tx3 = event_tx.clone();
    let r4 = rules.clone();
    let tx4 = event_tx.clone();
    let r5 = rules.clone();
    let tx5 = event_tx.clone();
    let r6 = rules.clone();
    let tx6 = event_tx.clone();
    let r7 = rules;
    let tx7 = event_tx;

    tokio::spawn(async move {
        if let Err(e) = screensaver_watcher(r1, tx1).await {
            eprintln!("[watcher] ScreenSaver DBus error: {e}");
        }
    });

    tokio::spawn(async move {
        if let Err(e) = login1_watcher(r2, tx2).await {
            eprintln!("[watcher] login1 DBus error: {e}");
        }
    });

    tokio::spawn(async move {
        if let Err(e) = sleep_watcher(r3, tx3).await {
            eprintln!("[watcher] login1 sleep DBus error: {e}");
        }
    });

    tokio::spawn(process_watcher(r4, tx4));
    tokio::spawn(time_watcher(r5, tx5));
    tokio::spawn(wallpaper_watcher(r7, tx7));

    tokio::spawn(async move {
        if let Err(e) = idle_watcher(r6, tx6).await {
            eprintln!("[watcher] login1 idle DBus error: {e}");
        }
    });
}

// ── Rule evaluator ────────────────────────────────────────────────────────────

async fn evaluate_trigger(
    event: &Trigger,
    rules: &RwLock<Vec<Rule>>,
    event_tx: &UnboundedSender<WatcherEvent>,
) {
    if is_duplicate_trigger(event, Instant::now()) {
        return;
    }

    let matched = {
        let Ok(guard) = rules.read() else { return };
        guard
            .iter()
            .find(|r| r.enabled && r.triggers.iter().any(|t| triggers_match(t, event)))
            .map(|r| (r.action.clone(), r.device_target.clone(), r.name.clone()))
    }; // lock released before the openrgb call

    if let Some((action, target, name)) = matched {
        let action_label = action.summary();
        let trigger_label = event.label();
        let force_mode = matches!(event, Trigger::Resume);

        let res = tokio::task::spawn_blocking(move || {
            if force_mode {
                openrgb::execute_action_sync_mode(&action, &target)
            } else {
                openrgb::execute_action(&action, &target)
            }
        })
        .await;

        let error = match res {
            Ok(Ok(())) => None,
            Ok(Err(e)) => {
                eprintln!("[watcher] openrgb action failed: {e}");
                Some(e)
            }
            Err(e) => {
                let msg = format!("OpenRGB worker panicked: {e}");
                eprintln!("[watcher] {msg}");
                Some(msg)
            }
        };
        let timestamp = Local::now().format("%H:%M:%S").to_string();
        let _ = event_tx.send(WatcherEvent::RuleFired {
            rule_name: name,
            trigger_label,
            action_label,
            timestamp,
            error,
        });
    }
}

fn triggers_match(rule_trigger: &Trigger, event: &Trigger) -> bool {
    match (rule_trigger, event) {
        (Trigger::SystemLock, Trigger::SystemLock) => true,
        (Trigger::SystemUnlock, Trigger::SystemUnlock) => true,
        (Trigger::SessionActive, Trigger::SessionActive) => true,
        (Trigger::Suspend, Trigger::Suspend) => true,
        (Trigger::Resume, Trigger::Resume) => true,
        (Trigger::WallpaperChanged, Trigger::WallpaperChanged) => true,
        (Trigger::SessionIdle { seconds: a }, Trigger::SessionIdle { seconds: b }) => a == b,
        (
            Trigger::ProcessStart { process_name: a },
            Trigger::ProcessStart { process_name: b },
        ) => a == b,
        (
            Trigger::ProcessStop { process_name: a },
            Trigger::ProcessStop { process_name: b },
        ) => a == b,
        (
            Trigger::TimeOfDay {
                time: rule_time,
                days: rule_days,
            },
            Trigger::TimeOfDay {
                time: event_time,
                days: event_days,
            },
        ) => {
            rule_time == event_time
                && (rule_days.is_empty() || event_days.iter().any(|d| rule_days.contains(d)))
        }
        _ => false,
    }
}

// ── DBus: ScreenSaver (primary lock/unlock source) ────────────────────────────

async fn screensaver_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = ScreenSaverProxy::new(&connection).await?;
    let mut stream = proxy.receive_active_changed().await?;

    while let Some(signal) = stream.next().await {
        let args = signal.args()?;
        let trigger = if *args.active() {
            Trigger::SystemLock
        } else {
            Trigger::SessionActive
        };
        evaluate_trigger(&trigger, &rules, &event_tx).await;
    }

    Ok(())
}

// ── DBus: login1 Session (systemd-logind lock state, DE-agnostic) ─────────────

async fn resolve_own_session_path(
    manager: &zbus::Proxy<'_>,
) -> zbus::Result<zbus::zvariant::OwnedObjectPath> {
    let pid = std::process::id();
    if let Ok(path) = manager.call("GetSessionByPID", &(pid,)).await {
        return Ok(path);
    }

    if let Ok(session_id) = std::env::var("XDG_SESSION_ID") {
        if let Ok(path) = manager
            .call::<_, _, zbus::zvariant::OwnedObjectPath>("GetSession", &(session_id,))
            .await
        {
            return Ok(path);
        }
    }

    #[allow(clippy::type_complexity)]
    let sessions: Vec<(String, u32, String, String, zbus::zvariant::OwnedObjectPath)> =
        manager.call("ListSessions", &()).await?;

    let connection = manager.connection();
    for (_id, _uid, _user, seat, path) in &sessions {
        if seat.is_empty() {
            continue;
        }
        let props = zbus::Proxy::new(
            connection,
            "org.freedesktop.login1",
            path.clone(),
            "org.freedesktop.login1.Session",
        )
        .await?;
        if let Ok(active) = props.get_property::<bool>("Active").await {
            if active {
                return Ok(path.clone());
            }
        }
    }

    sessions
        .into_iter()
        .find(|(_, _, _, seat, _)| !seat.is_empty())
        .map(|(_, _, _, _, path)| path)
        .ok_or_else(|| zbus::Error::Failure("no seat-bound logind session found".into()))
}

async fn login1_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;

    let manager: zbus::Proxy<'_> = zbus::proxy::Builder::new(&connection)
        .destination("org.freedesktop.login1")?
        .path("/org/freedesktop/login1")?
        .interface("org.freedesktop.login1.Manager")?
        .build()
        .await?;

    let session_path = resolve_own_session_path(&manager).await?;

    let session: Login1SessionProxy<'_> = Login1SessionProxy::builder(&connection)
        .path(session_path)?
        .build()
        .await?;

    let mut lock_stream = session.receive_lock().await?;
    let mut unlock_stream = session.receive_unlock().await?;
    let mut locked_hint_stream = session.receive_locked_hint_changed().await;

    loop {
        tokio::select! {
            Some(_) = lock_stream.next() => {
                evaluate_trigger(&Trigger::SystemLock, &rules, &event_tx).await;
            }
            Some(_) = unlock_stream.next() => {
                evaluate_trigger(&Trigger::SystemUnlock, &rules, &event_tx).await;
            }
            Some(change) = locked_hint_stream.next() => {
                if let Ok(locked) = change.get().await {
                    let trigger = if locked { Trigger::SystemLock } else { Trigger::SystemUnlock };
                    evaluate_trigger(&trigger, &rules, &event_tx).await;
                }
            }
            else => break,
        }
    }

    Ok(())
}

// ── DBus: login1 Manager (suspend / resume) ───────────────────────────────────

async fn sleep_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;
    let proxy = Login1ManagerProxy::new(&connection).await?;
    let mut stream = proxy.receive_prepare_for_sleep().await?;

    while let Some(signal) = stream.next().await {
        let args = signal.args()?;
        let trigger = if *args.start() {
            Trigger::Suspend
        } else {
            Trigger::Resume
        };
        evaluate_trigger(&trigger, &rules, &event_tx).await;
    }

    Ok(())
}

// ── DBus: login1 Session IdleHint (approximate session-idle duration) ────────

async fn idle_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;

    let manager: zbus::Proxy<'_> = zbus::proxy::Builder::new(&connection)
        .destination("org.freedesktop.login1")?
        .path("/org/freedesktop/login1")?
        .interface("org.freedesktop.login1.Manager")?
        .build()
        .await?;

    let session_path = resolve_own_session_path(&manager).await?;

    let session: Login1SessionProxy<'_> = Login1SessionProxy::builder(&connection)
        .path(session_path)?
        .build()
        .await?;

    let mut idle_hint_stream = session.receive_idle_hint_changed().await;
    let mut pending: Vec<tokio::task::JoinHandle<()>> = Vec::new();

    while let Some(change) = idle_hint_stream.next().await {
        for handle in pending.drain(..) {
            handle.abort();
        }

        let Ok(true) = change.get().await else {
            continue;
        };

        let thresholds: HashSet<u64> = {
            let Ok(guard) = rules.read() else { continue };
            guard
                .iter()
                .filter(|r| r.enabled)
                .flat_map(|r| {
                    r.triggers.iter().filter_map(|t| match t {
                        Trigger::SessionIdle { seconds } => Some(*seconds),
                        _ => None,
                    })
                })
                .collect()
        };

        for secs in thresholds {
            let rules = rules.clone();
            let event_tx = event_tx.clone();
            pending.push(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs)).await;
                evaluate_trigger(&Trigger::SessionIdle { seconds: secs }, &rules, &event_tx).await;
            }));
        }
    }

    Ok(())
}

// ── Process watcher (poll /proc every 1 s when process rules are active) ──────

async fn process_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev: Option<HashSet<String>> = None;
    let mut ticker = interval(Duration::from_secs(1));
    ticker.tick().await;

    loop {
        ticker.tick().await;

        let watched: HashSet<String> = {
            let Ok(guard) = rules.read() else { continue };
            guard
                .iter()
                .filter(|r| r.enabled)
                .flat_map(|r| {
                    r.triggers.iter().filter_map(|t| match t {
                        Trigger::ProcessStart { process_name }
                        | Trigger::ProcessStop { process_name } => Some(process_name.clone()),
                        _ => None,
                    })
                })
                .collect()
        };

        if watched.is_empty() {
            prev = None;
            continue;
        }

        let current = tokio::task::spawn_blocking(get_running_processes)
            .await
            .unwrap_or_default();

        if let Some(ref previous) = prev {
            for name in current.difference(previous) {
                if watched.contains(name) {
                    evaluate_trigger(
                        &Trigger::ProcessStart {
                            process_name: name.clone(),
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }

            for name in previous.difference(&current) {
                if watched.contains(name) {
                    evaluate_trigger(
                        &Trigger::ProcessStop {
                            process_name: name.clone(),
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }
        }

        prev = Some(current);
    }
}

// ── Time-of-day watcher (poll every 1 s, fire once per minute on :00) ────────

async fn time_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut last_fired = String::new();
    let mut ticker = interval(Duration::from_secs(1));
    ticker.tick().await;

    loop {
        ticker.tick().await;

        let has_time_rule = {
            let Ok(guard) = rules.read() else { continue };
            guard.iter().any(|r| {
                r.enabled
                    && r.triggers
                        .iter()
                        .any(|t| matches!(t, Trigger::TimeOfDay { .. }))
            })
        };
        if !has_time_rule {
            continue;
        }

        let now = Local::now();
        let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
        if time_str == last_fired {
            continue;
        }
        last_fired = time_str.clone();

        let weekday = now.weekday().num_days_from_sunday() as u8;
        evaluate_trigger(
            &Trigger::TimeOfDay {
                time: time_str,
                days: vec![weekday],
            },
            &rules,
            &event_tx,
        )
        .await;
    }
}

// ── Wallpaper watcher (poll lightweight fingerprint every 1.5 s when active) ─

async fn wallpaper_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev_fingerprint: Option<String> = None;
    let mut ticker = interval(Duration::from_millis(1500));
    ticker.tick().await;

    loop {
        ticker.tick().await;

        let has_wallpaper_rule = {
            let Ok(guard) = rules.read() else { continue };
            guard.iter().any(|r| {
                r.enabled
                    && r.triggers
                        .iter()
                        .any(|t| matches!(t, Trigger::WallpaperChanged))
            })
        };

        if !has_wallpaper_rule {
            prev_fingerprint = None;
            continue;
        }

        let current_fp = tokio::task::spawn_blocking(wallpaper::detect_wallpaper_fingerprint)
            .await
            .ok()
            .and_then(|res| res.ok());

        let Some(fp) = current_fp else {
            continue;
        };

        match prev_fingerprint.as_deref() {
            None => {
                // Record baseline wallpaper without firing spuriously on startup/enabling.
                prev_fingerprint = Some(fp);
            }
            Some(prev) if prev == fp => {}
            Some(_) => {
                prev_fingerprint = Some(fp);
                if let Ok(Ok(palette)) =
                    tokio::task::spawn_blocking(wallpaper::current_wallpaper_palette_fresh).await
                {
                    let _ = event_tx.send(WatcherEvent::WallpaperUpdated(palette));
                }
                evaluate_trigger(&Trigger::WallpaperChanged, &rules, &event_tx).await;
            }
        }
    }
}

/// Inspect `/proc` and return the set of currently running process basenames.
pub fn get_running_processes() -> HashSet<String> {
    let mut names = HashSet::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return names;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !dir_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let Ok(data) = std::fs::read(path.join("cmdline")) else {
            continue;
        };
        let exe = data
            .split(|&b| b == 0)
            .next()
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("")
            .to_string();

        let basename = std::path::Path::new(&exe)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        if !basename.is_empty() {
            names.insert(basename);
        }
    }

    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_match_all_variants() {
        assert!(triggers_match(&Trigger::SystemLock, &Trigger::SystemLock));
        assert!(!triggers_match(&Trigger::SystemLock, &Trigger::SystemUnlock));
        assert!(triggers_match(
            &Trigger::WallpaperChanged,
            &Trigger::WallpaperChanged
        ));
        assert!(!triggers_match(
            &Trigger::WallpaperChanged,
            &Trigger::SystemUnlock
        ));
        assert!(triggers_match(
            &Trigger::SessionIdle { seconds: 60 },
            &Trigger::SessionIdle { seconds: 60 }
        ));
        assert!(!triggers_match(
            &Trigger::SessionIdle { seconds: 60 },
            &Trigger::SessionIdle { seconds: 120 }
        ));
        assert!(triggers_match(
            &Trigger::ProcessStart {
                process_name: "steam".into()
            },
            &Trigger::ProcessStart {
                process_name: "steam".into()
            }
        ));
        assert!(triggers_match(
            &Trigger::TimeOfDay {
                time: "08:00".into(),
                days: vec![]
            },
            &Trigger::TimeOfDay {
                time: "08:00".into(),
                days: vec![3]
            }
        ));
        assert!(!triggers_match(
            &Trigger::TimeOfDay {
                time: "08:00".into(),
                days: vec![1, 2]
            },
            &Trigger::TimeOfDay {
                time: "08:00".into(),
                days: vec![5]
            }
        ));
    }

    #[test]
    fn deduplicates_rapid_duplicate_lock_events() {
        let base = Instant::now();
        assert!(!is_duplicate_trigger(&Trigger::SystemLock, base));
        // Duplicate within dedup window is suppressed
        assert!(is_duplicate_trigger(
            &Trigger::SystemLock,
            base + Duration::from_millis(200)
        ));
        // Different trigger is NOT suppressed
        assert!(!is_duplicate_trigger(
            &Trigger::SystemUnlock,
            base + Duration::from_millis(250)
        ));
        // Same trigger after window expires is allowed again
        assert!(!is_duplicate_trigger(
            &Trigger::SystemLock,
            base + TRIGGER_DEDUP_WINDOW + Duration::from_millis(50)
        ));
    }
}
