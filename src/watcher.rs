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
static RULE_LAST_FIRED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static PROCESS_POLL_MS: AtomicU64 = AtomicU64::new(1000);
static WALLPAPER_POLL_MS: AtomicU64 = AtomicU64::new(1500);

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

    fn inhibit(
        &self,
        what: &str,
        who: &str,
        why: &str,
        mode: &str,
    ) -> zbus::Result<zbus::OwnedFd>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower"
)]
trait UPower {
    #[zbus(property)]
    fn on_battery(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower.Device",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/devices/DisplayDevice"
)]
trait UPowerDevice {
    #[zbus(property)]
    fn percentage(&self) -> zbus::Result<f64>;

    #[zbus(property)]
    fn is_present(&self) -> zbus::Result<bool>;

    /// 2 = Battery in UPower spec.
    #[zbus(property, name = "Type")]
    fn device_type(&self) -> zbus::Result<u32>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Settings",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait PortalSettings {
    #[zbus(signal)]
    fn setting_changed(
        &self,
        namespace: &str,
        key: &str,
        value: zbus::Variant<'_>,
    ) -> zbus::Result<()>;

    fn read(&self, namespace: &str, key: &str) -> zbus::Result<zbus::OwnedVariant>;
}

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
    tokio::spawn(active_window_watcher(rules.clone(), event_tx.clone()));
    tokio::spawn(reconcile_on_startup(rules, event_tx));
}

// ── Rule evaluator ────────────────────────────────────────────────────────────

struct MatchedRule {
    id: String,
    name: String,
    action: RgbAction,
    target: DeviceTarget,
    delay_secs: u64,
    cooldown_secs: u64,
}

pub fn matches_process_name(running_name: &str, pattern: &str, mode: ProcessMatchMode) -> bool {
    if pattern.is_empty() {
        return false;
    }
    match mode {
        ProcessMatchMode::Exact => running_name == pattern,
        ProcessMatchMode::CaseInsensitive => running_name.eq_ignore_ascii_case(pattern),
        ProcessMatchMode::Contains => running_name
            .to_ascii_lowercase()
            .contains(&pattern.to_ascii_lowercase()),
    }
}

fn any_process_matches(running: &HashSet<String>, pattern: &str, mode: ProcessMatchMode) -> bool {
    running
        .iter()
        .any(|name| matches_process_name(name, pattern, mode))
}

fn conditions_hold(
    conditions: &[RuleCondition],
    now_min: u16,
    is_locked: bool,
    running_procs: Option<&HashSet<String>>,
) -> bool {
    conditions.iter().all(|cond| match cond {
        RuleCondition::TimeRange { start, end } => time_in_range(now_min, start, end),
        RuleCondition::SessionLocked { locked } => is_locked == *locked,
        RuleCondition::ProcessRunning {
            process_name,
            running,
            match_mode,
        } => {
            let found = running_procs
                .is_some_and(|set| any_process_matches(set, process_name, *match_mode));
            found == *running
        }
    })
}

fn select_matching_rules(
    rules: &[Rule],
    event: &Trigger,
    now_min: u16,
    is_locked: bool,
    running_procs: Option<&HashSet<String>>,
    now_instant: Instant,
    last_fired: &HashMap<String, Instant>,
) -> Vec<MatchedRule> {
    let mut selected = Vec::new();
    for r in rules {
        if !r.enabled || !r.triggers.iter().any(|t| triggers_match(t, event)) {
            continue;
        }
        if !conditions_hold(&r.conditions, now_min, is_locked, running_procs) {
            continue;
        }
        if r.cooldown_secs > 0
            && let Some(&prev) = last_fired.get(&r.id)
                && now_instant.saturating_duration_since(prev) < Duration::from_secs(r.cooldown_secs)
                {
                    continue;
                }
        selected.push(MatchedRule {
            id: r.id.clone(),
            name: r.name.clone(),
            action: r.action.clone(),
            target: r.device_target.clone(),
            delay_secs: r.delay_secs,
            cooldown_secs: r.cooldown_secs,
        });
        if r.stop_on_match {
            break;
        }
    }
    selected
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimulationOutcome {
    WouldFire,
    Disabled,
    ConditionFailed(String),
    OnCooldown(u64),
    StoppedBy(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimulatedRule {
    pub rule_name: String,
    pub action_summary: String,
    pub group: Option<String>,
    pub outcome: SimulationOutcome,
}

fn first_failing_condition(
    conditions: &[RuleCondition],
    now_min: u16,
    is_locked: bool,
    running_procs: Option<&HashSet<String>>,
) -> Option<String> {
    for cond in conditions {
        let ok = match cond {
            RuleCondition::TimeRange { start, end } => time_in_range(now_min, start, end),
            RuleCondition::SessionLocked { locked } => is_locked == *locked,
            RuleCondition::ProcessRunning {
                process_name,
                running,
                match_mode,
            } => {
                let found = running_procs
                    .is_some_and(|set| any_process_matches(set, process_name, *match_mode));
                found == *running
            }
        };
        if !ok {
            return Some(cond.label());
        }
    }
    None
}

fn simulate_trigger_with_state(
    rules: &[Rule],
    event: &Trigger,
    now_min: u16,
    is_locked: bool,
    running_procs: Option<&HashSet<String>>,
    now_instant: Instant,
    last_fired: &HashMap<String, Instant>,
) -> Vec<SimulatedRule> {
    let mut results = Vec::new();
    let mut stopped_by: Option<String> = None;

    for r in rules {
        if !r.triggers.iter().any(|t| triggers_match(t, event)) {
            continue;
        }
        let outcome = if let Some(ref blocker) = stopped_by {
            SimulationOutcome::StoppedBy(blocker.clone())
        } else if !r.enabled {
            SimulationOutcome::Disabled
        } else if let Some(reason) =
            first_failing_condition(&r.conditions, now_min, is_locked, running_procs)
        {
            SimulationOutcome::ConditionFailed(reason)
        } else if r.cooldown_secs > 0
            && let Some(&prev) = last_fired.get(&r.id)
            && now_instant.saturating_duration_since(prev) < Duration::from_secs(r.cooldown_secs)
        {
            let elapsed = now_instant.saturating_duration_since(prev).as_secs();
            SimulationOutcome::OnCooldown(r.cooldown_secs.saturating_sub(elapsed))
        } else {
            if r.stop_on_match {
                stopped_by = Some(r.name.clone());
            }
            SimulationOutcome::WouldFire
        };

        results.push(SimulatedRule {
            rule_name: r.name.clone(),
            action_summary: r.action.summary(),
            group: r.group.clone(),
            outcome,
        });
    }

    results
}

/// Evaluate `event` against `rules` using current local time, lock state, cooldowns, and running processes
/// without executing any OpenRGB actions.
pub fn simulate_trigger_now(rules: &[Rule], event: &Trigger) -> Vec<SimulatedRule> {
    let now = Local::now();
    let now_min = (now.hour() * 60 + now.minute()) as u16;
    let is_locked = IS_LOCKED.load(Ordering::Relaxed);
    let need_procs = rules.iter().any(|r| {
        r.triggers.iter().any(|t| triggers_match(t, event))
            && r.conditions
                .iter()
                .any(|c| matches!(c, RuleCondition::ProcessRunning { .. }))
    });
    let running_procs = if need_procs {
        Some(get_running_processes())
    } else {
        None
    };
    let last_fired = RULE_LAST_FIRED
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    simulate_trigger_with_state(
        rules,
        event,
        now_min,
        is_locked,
        running_procs.as_ref(),
        Instant::now(),
        &last_fired,
    )
}

async fn run_matched_rule(
    name: String,
    action: RgbAction,
    target: DeviceTarget,
    trigger_label: String,
    force_mode: bool,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let action_label = action.summary();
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
            log::error!("OpenRGB action failed: {e}");
            Some(e)
        }
        Err(e) => {
            let msg = format!("OpenRGB worker panicked: {e}");
            log::error!("{msg}");
            Some(msg)
        }
    };
    let timestamp = Local::now().format("%H:%M:%S").to_string();
    let notify_summary = if error.is_some() {
        format!("Rule failed: {name}")
    } else {
        format!("Rule fired: {name}")
    };
    let notify_body = match error {
        Some(ref err) => format!("{trigger_label} → {err}"),
        None => format!("{trigger_label} → {action_label}"),
    };
    let is_err = error.is_some();
    tokio::spawn(crate::notify::send_if_enabled(
        notify_summary,
        notify_body,
        is_err,
    ));
    let _ = event_tx.send(WatcherEvent::RuleFired {
        rule_name: name,
        trigger_label,
        action_label,
        timestamp,
        error,
    });
}

async fn evaluate_trigger(
    event: &Trigger,
    rules: &RwLock<Vec<Rule>>,
    event_tx: &UnboundedSender<WatcherEvent>,
) {
    match event {
        Trigger::SystemLock => IS_LOCKED.store(true, Ordering::Relaxed),
        Trigger::SystemUnlock => IS_LOCKED.store(false, Ordering::Relaxed),
        _ => {}
    }

    let now_instant = Instant::now();
    if is_duplicate_trigger(event, now_instant) {
        return;
    }

    let snapshot = {
        let Ok(guard) = rules.read() else { return };
        guard.clone()
    };

    let needs_procs = snapshot.iter().any(|r| {
        r.enabled
            && r.triggers.iter().any(|t| triggers_match(t, event))
            && r.conditions
                .iter()
                .any(|c| matches!(c, RuleCondition::ProcessRunning { .. }))
    });
    let running_procs = if needs_procs {
        Some(
            tokio::task::spawn_blocking(get_running_processes)
                .await
                .unwrap_or_default(),
        )
    } else {
        None
    };

    let now_local = Local::now();
    let now_min = (now_local.hour() * 60 + now_local.minute()) as u16;
    let is_locked = IS_LOCKED.load(Ordering::Relaxed);

    let cooldown_map = RULE_LAST_FIRED.get_or_init(|| Mutex::new(HashMap::new()));
    let matched = {
        let mut guard = cooldown_map.lock().unwrap_or_else(|e| e.into_inner());
        let list = select_matching_rules(
            &snapshot,
            event,
            now_min,
            is_locked,
            running_procs.as_ref(),
            now_instant,
            &guard,
        );
        for item in &list {
            if item.cooldown_secs > 0 {
                guard.insert(item.id.clone(), now_instant);
            }
        }
        list
    };

    let trigger_label = event.label();
    let force_mode = matches!(event, Trigger::Resume);
    let allow_delay = !matches!(event, Trigger::Suspend);

    for item in matched {
        if allow_delay && item.delay_secs > 0 {
            let tx = event_tx.clone();
            let label = trigger_label.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(item.delay_secs)).await;
                run_matched_rule(item.name, item.action, item.target, label, force_mode, tx).await;
            });
        } else {
            run_matched_rule(
                item.name,
                item.action,
                item.target,
                trigger_label.clone(),
                force_mode,
                event_tx.clone(),
            )
            .await;
        }
    }
}

/// Minutes elapsed since the most recent occurrence of `(time, days)` at `(now_weekday, now_min)`.
fn minutes_since_schedule(now_weekday: u8, now_min: u16, time: &str, days: &[u8]) -> Option<u32> {
    let sched_min = parse_time_minutes(time)?;
    for days_ago in 0..7u8 {
        let day = (now_weekday + 7 - days_ago) % 7;
        if !days.is_empty() && !days.contains(&day) {
            continue;
        }
        if days_ago == 0 {
            if sched_min <= now_min {
                return Some((now_min - sched_min) as u32);
            }
        } else {
            let mins = (days_ago as u32 - 1) * 1440 + (1440 - sched_min as u32) + now_min as u32;
            return Some(mins);
        }
    }
    None
}

async fn reconcile_on_startup(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let snapshot = {
        let Ok(guard) = rules.read() else { return };
        guard.clone()
    };
    let startup_rules: Vec<&Rule> = snapshot
        .iter()
        .filter(|r| r.enabled && r.run_on_startup)
        .collect();
    if startup_rules.is_empty() {
        return;
    }

    let now_local = Local::now();
    let now_weekday = now_local.weekday().num_days_from_sunday() as u8;
    let now_min = (now_local.hour() * 60 + now_local.minute()) as u16;
    let is_locked = IS_LOCKED.load(Ordering::Relaxed);

    let needs_procs = startup_rules.iter().any(|r| {
        r.triggers
            .iter()
            .any(|t| matches!(t, Trigger::ProcessStart { .. }))
            || r.conditions
                .iter()
                .any(|c| matches!(c, RuleCondition::ProcessRunning { .. }))
    });
    let running_procs = if needs_procs {
        Some(
            tokio::task::spawn_blocking(get_running_processes)
                .await
                .unwrap_or_default(),
        )
    } else {
        None
    };

    // Find the single most recently elapsed TimeOfDay startup rule.
    let best_time_rule_id: Option<String> = startup_rules
        .iter()
        .filter_map(|r| {
            let min_age = r
                .triggers
                .iter()
                .filter_map(|t| match t {
                    Trigger::TimeOfDay { time, days } => {
                        minutes_since_schedule(now_weekday, now_min, time, days)
                    }
                    _ => None,
                })
                .min()?;
            Some((min_age, r.id.clone()))
        })
        .min_by_key(|(age, _)| *age)
        .map(|(_, id)| id);

    for r in startup_rules {
        if !conditions_hold(&r.conditions, now_min, is_locked, running_procs.as_ref()) {
            continue;
        }
        let reason = r.triggers.iter().find_map(|t| match t {
            Trigger::WallpaperChanged => Some("Startup · Wallpaper".to_string()),
            Trigger::ProcessStart {
                process_name,
                match_mode,
            } => running_procs
                .as_ref()
                .filter(|set| any_process_matches(set, process_name, *match_mode))
                .map(|_| format!("Startup · Running: {process_name}")),
            Trigger::TimeOfDay { time, .. }
                if best_time_rule_id.as_deref() == Some(r.id.as_str()) =>
            {
                Some(format!("Startup · Schedule {time}"))
            }
            _ => None,
        });
        if let Some(label) = reason {
            run_matched_rule(
                r.name.clone(),
                r.action.clone(),
                r.device_target.clone(),
                label,
                false,
                event_tx.clone(),
            )
            .await;
            if r.stop_on_match {
                break;
            }
        }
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
        (Trigger::PowerAc, Trigger::PowerAc) => true,
        (Trigger::PowerBattery, Trigger::PowerBattery) => true,
        (Trigger::BatteryLow { threshold: a }, Trigger::BatteryLow { threshold: b }) => a == b,
        (
            Trigger::TemperatureAbove { threshold_c: a },
            Trigger::TemperatureAbove { threshold_c: b },
        ) => a == b,
        (Trigger::ThemeDark, Trigger::ThemeDark) => true,
        (Trigger::ThemeLight, Trigger::ThemeLight) => true,
        (Trigger::MediaPlaying, Trigger::MediaPlaying) => true,
        (Trigger::MediaPaused, Trigger::MediaPaused) => true,
        (Trigger::CameraActive, Trigger::CameraActive) => true,
        (Trigger::CameraInactive, Trigger::CameraInactive) => true,
        (
            Trigger::ActiveWindowMatch {
                pattern: p1,
                match_mode: m1,
            },
            Trigger::ActiveWindowMatch {
                pattern: p2,
                match_mode: m2,
            },
        ) => p1 == p2 && m1 == m2,
        (Trigger::SessionIdle { seconds: a }, Trigger::SessionIdle { seconds: b }) => a == b,
        (
            Trigger::ProcessStart {
                process_name: a,
                match_mode: ma,
            },
            Trigger::ProcessStart {
                process_name: b,
                match_mode: mb,
            },
        ) => a == b && ma == mb,
        (
            Trigger::ProcessStop {
                process_name: a,
                match_mode: ma,
            },
            Trigger::ProcessStop {
                process_name: b,
                match_mode: mb,
            },
        ) => a == b && ma == mb,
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
        if *args.active() {
            evaluate_trigger(&Trigger::SystemLock, &rules, &event_tx).await;
        } else {
            // Emit both so SystemUnlock works even on compositors where login1 doesn't send Unlock;
            // duplicate triggers are suppressed by `is_duplicate_trigger`.
            evaluate_trigger(&Trigger::SystemUnlock, &rules, &event_tx).await;
            evaluate_trigger(&Trigger::SessionActive, &rules, &event_tx).await;
        }
    }

    Ok(())
}

// ── DBus: login1 Session (systemd-logind lock state, DE-agnostic) ─────────────

async fn resolve_own_session_path(
    manager: &zbus::Proxy<'_>,
) -> zbus::Result<zbus::OwnedObjectPath> {
    let pid = std::process::id();
    if let Ok(path) = manager.call("GetSessionByPID", &(pid,)).await {
        return Ok(path);
    }

    if let Ok(session_id) = std::env::var("XDG_SESSION_ID")
        && let Ok(path) = manager
            .call::<_, _, zbus::OwnedObjectPath>("GetSession", &(session_id,))
            .await
        {
            return Ok(path);
        }

    #[allow(clippy::type_complexity)]
    let sessions: Vec<(String, u32, String, String, zbus::OwnedObjectPath)> =
        manager.call("ListSessions", &()).await?;

    let my_uid = instance::current_uid();
    let connection = manager.connection();
    for (_id, uid, _user, seat, path) in &sessions {
        if seat.is_empty() || my_uid.is_some_and(|u| *uid != u) {
            continue;
        }
        let props = zbus::Proxy::new(
            connection,
            "org.freedesktop.login1",
            path.clone(),
            "org.freedesktop.login1.Session",
        )
        .await?;
        if let Ok(active) = props.get_property::<bool>("Active").await
            && active {
                return Ok(path.clone());
            }
    }

    sessions
        .into_iter()
        .find(|(_, uid, _, seat, _)| !seat.is_empty() && my_uid.is_none_or(|u| *uid == u))
        .map(|(_, _, _, _, path)| path)
        .ok_or_else(|| zbus::Error::Failure("no seat-bound logind session found for current user".into()))
}

async fn login1_session_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = login1_session_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

async fn login1_session_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let manager: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
        .destination("org.freedesktop.login1")
        .path("/org/freedesktop/login1")
        .interface("org.freedesktop.login1.Manager")
        .build()
        .await?;

    let session_path = resolve_own_session_path(&manager).await?;

    let session: Login1SessionProxy<'_> = Login1SessionProxy::builder(connection)
        .path(session_path)
        .build()
        .await?;

    let mut lock_stream = session.receive_lock().await?;
    let mut unlock_stream = session.receive_unlock().await?;
    let mut locked_hint_stream = session.receive_locked_hint_changed().await;
    let mut idle_hint_stream = session.receive_idle_hint_changed().await;

    let mut prev_locked: Option<bool> = None;
    let mut prev_idle: Option<bool> = None;
    let mut pending_idle: Vec<tokio::task::JoinHandle<()>> = Vec::new();

    loop {
        tokio::select! {
            Some(_) = lock_stream.next() => {
                prev_locked = Some(true);
                evaluate_trigger(&Trigger::SystemLock, &rules, &event_tx).await;
            }
            Some(_) = unlock_stream.next() => {
                prev_locked = Some(false);
                evaluate_trigger(&Trigger::SystemUnlock, &rules, &event_tx).await;
            }
            Some(change) = locked_hint_stream.next() => {
                if let Ok(locked) = change.get().await {
                    IS_LOCKED.store(locked, Ordering::Relaxed);
                    let was = prev_locked.replace(locked);
                    if was.is_some() && was != Some(locked) {
                        let trigger = if locked { Trigger::SystemLock } else { Trigger::SystemUnlock };
                        evaluate_trigger(&trigger, &rules, &event_tx).await;
                    }
                }
            }
            Some(change) = idle_hint_stream.next() => {
                if let Ok(idle) = change.get().await {
                    let was = prev_idle.replace(idle);
                    if was == Some(idle) {
                        continue;
                    }
                    for handle in pending_idle.drain(..) {
                        handle.abort();
                    }
                    if was.is_none() {
                        // Skip initial cached property emission at subscription time.
                        continue;
                    }
                    if !idle {
                        evaluate_trigger(&Trigger::SessionActive, &rules, &event_tx).await;
                        continue;
                    }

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
                        pending_idle.push(tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_secs(secs)).await;
                            evaluate_trigger(&Trigger::SessionIdle { seconds: secs }, &rules, &event_tx).await;
                        }));
                    }
                }
            }
            else => break,
        }
    }

    for handle in pending_idle.drain(..) {
        handle.abort();
    }

    Ok(())
}

// ── DBus: login1 Manager (suspend / resume with delay inhibitor) ─────────────

async fn acquire_sleep_inhibitor(
    proxy: &Login1ManagerProxy<'_>,
) -> Option<zbus::OwnedFd> {
    match proxy
        .inhibit(
            "sleep",
            "OpenRGB Ruler",
            "Apply RGB lighting rules before system suspend",
            "delay",
        )
        .await
    {
        Ok(fd) => Some(fd),
        Err(e) => {
            log::warn!("Could not acquire sleep delay inhibitor: {e}");
            None
        }
    }
}

async fn sleep_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = sleep_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

async fn sleep_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let proxy = Login1ManagerProxy::new(connection).await?;
    let mut stream = proxy.receive_prepare_for_sleep().await?;
    let mut inhibitor = acquire_sleep_inhibitor(&proxy).await;

    while let Some(signal) = stream.next().await {
        let args = signal.args()?;
        if *args.start() {
            // Run suspend rule while holding the delay inhibitor so hardware updates finish
            // before systemd freezes the machine.
            if tokio::time::timeout(
                SUSPEND_ACTION_TIMEOUT,
                evaluate_trigger(&Trigger::Suspend, &rules, &event_tx),
            )
            .await
            .is_err()
            {
                log::warn!(
                    "Suspend action timed out after {}s",
                    SUSPEND_ACTION_TIMEOUT.as_secs()
                );
            }
            drop(inhibitor.take());
        } else {
            inhibitor = acquire_sleep_inhibitor(&proxy).await;
            evaluate_trigger(&Trigger::Resume, &rules, &event_tx).await;
        }
    }

    Ok(())
}

// ── DBus: UPower (AC / Battery / Low Battery) ────────────────────────────────

async fn upower_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = upower_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

async fn upower_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let upower = UPowerProxy::new(connection).await?;
    let display = UPowerDeviceProxy::new(connection).await?;

    let mut on_battery_stream = upower.receive_on_battery_changed().await;
    let mut pct_stream = display.receive_percentage_changed().await;

    let mut prev_on_battery: Option<bool> = None;
    let mut low_fired: HashSet<u8> = HashSet::new();
    let has_battery = display.is_present().await.unwrap_or(false)
        && display.device_type().await.unwrap_or(0) == 2;

    loop {
        tokio::select! {
            Some(change) = on_battery_stream.next() => {
                if let Ok(on_bat) = change.get().await {
                    let was = prev_on_battery.replace(on_bat);
                    if !on_bat {
                        low_fired.clear();
                    }
                    if was.is_some() && was != Some(on_bat) {
                        let trigger = if on_bat {
                            Trigger::PowerBattery
                        } else {
                            Trigger::PowerAc
                        };
                        evaluate_trigger(&trigger, &rules, &event_tx).await;
                    }
                }
            }
            Some(change) = pct_stream.next() => {
                if !has_battery || prev_on_battery != Some(true) {
                    continue;
                }
                let Ok(pct) = change.get().await else { continue };
                let pct_u8 = pct.round().clamp(0.0, 100.0) as u8;
                let thresholds: Vec<u8> = {
                    let Ok(guard) = rules.read() else { continue };
                    let mut set = HashSet::new();
                    for r in guard.iter().filter(|r| r.enabled) {
                        for t in &r.triggers {
                            if let Trigger::BatteryLow { threshold } = t {
                                set.insert(*threshold);
                            }
                        }
                    }
                    set.into_iter().collect()
                };
                for threshold in thresholds {
                    if pct_u8 <= threshold {
                        if low_fired.insert(threshold) {
                            evaluate_trigger(
                                &Trigger::BatteryLow { threshold },
                                &rules,
                                &event_tx,
                            )
                            .await;
                        }
                    } else if pct_u8 > threshold.saturating_add(2) {
                        low_fired.remove(&threshold);
                    }
                }
            }
            else => break,
        }
    }

    Ok(())
}

// ── DBus: XDG Desktop Portal Settings (Dark / Light theme) ───────────────────

fn parse_color_scheme_value(val: &zbus::Variant<'_>) -> Option<u32> {
    match val {
        zbus::Variant::U32(v) => Some(*v),
        zbus::Variant::Variant(inner) => parse_color_scheme_value(inner),
        _ => None,
    }
}

async fn theme_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = PortalSettingsProxy::new(&connection).await?;
    let mut stream = proxy.receive_setting_changed().await?;

    let mut prev_scheme: Option<u32> = proxy
        .read("org.freedesktop.appearance", "color-scheme")
        .await
        .ok()
        .and_then(|v| {
            let val: zbus::Variant<'_> = v.into();
            parse_color_scheme_value(&val)
        });

    while let Some(signal) = stream.next().await {
        let Ok(args) = signal.args() else { continue };
        if *args.namespace() != "org.freedesktop.appearance" || *args.key() != "color-scheme" {
            continue;
        }
        let Some(scheme) = parse_color_scheme_value(args.value()) else {
            continue;
        };
        let was = prev_scheme.replace(scheme);
        if was == Some(scheme) {
            continue;
        }
        match scheme {
            1 => evaluate_trigger(&Trigger::ThemeDark, &rules, &event_tx).await,
            2 => evaluate_trigger(&Trigger::ThemeLight, &rules, &event_tx).await,
            0 if was == Some(1) => {
                evaluate_trigger(&Trigger::ThemeLight, &rules, &event_tx).await
            }
            _ => {}
        }
    }

    Ok(())
}

// ── Process watcher (poll /proc every 1 s when process rules are active) ──────

async fn process_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev: Option<HashSet<String>> = None;

    loop {
        let wait_ms = PROCESS_POLL_MS.load(Ordering::Relaxed).clamp(250, 10_000);
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;

        type WatchedPattern = (String, ProcessMatchMode);
        let (watched_start, watched_stop): (Vec<WatchedPattern>, Vec<WatchedPattern>) = {
            let Ok(guard) = rules.read() else { continue };
            let mut starts = Vec::new();
            let mut stops = Vec::new();
            for r in guard.iter().filter(|r| r.enabled) {
                for t in &r.triggers {
                    match t {
                        Trigger::ProcessStart {
                            process_name,
                            match_mode,
                        } => {
                            let pair = (process_name.clone(), *match_mode);
                            if !starts.contains(&pair) {
                                starts.push(pair);
                            }
                        }
                        Trigger::ProcessStop {
                            process_name,
                            match_mode,
                        } => {
                            let pair = (process_name.clone(), *match_mode);
                            if !stops.contains(&pair) {
                                stops.push(pair);
                            }
                        }
                        _ => {}
                    }
                }
            }
            (starts, stops)
        };

        if watched_start.is_empty() && watched_stop.is_empty() {
            prev = None;
            continue;
        }

        let current = tokio::task::spawn_blocking(get_running_processes)
            .await
            .unwrap_or_default();

        if let Some(ref previous) = prev {
            for (pattern, mode) in &watched_start {
                if !any_process_matches(previous, pattern, *mode)
                    && any_process_matches(&current, pattern, *mode)
                {
                    evaluate_trigger(
                        &Trigger::ProcessStart {
                            process_name: pattern.clone(),
                            match_mode: *mode,
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }

            for (pattern, mode) in &watched_stop {
                if any_process_matches(previous, pattern, *mode)
                    && !any_process_matches(&current, pattern, *mode)
                {
                    evaluate_trigger(
                        &Trigger::ProcessStop {
                            process_name: pattern.clone(),
                            match_mode: *mode,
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

// ── Time-of-day watcher (sleeps until the next minute boundary) ──────────────

fn millis_until_next_minute(second: u32, nanosecond: u32) -> u64 {
    let secs_left = 59u64.saturating_sub(second.min(59) as u64);
    let nanos_left = 1_000_000_000u64.saturating_sub(nanosecond.min(999_999_999) as u64);
    (secs_left * 1000 + nanos_left / 1_000_000 + 25).max(50)
}

async fn time_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut last_fired = String::new();

    loop {
        let now = Local::now();
        let has_time_rule = {
            let Ok(guard) = rules.read() else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            guard.iter().any(|r| {
                r.enabled
                    && r.triggers
                        .iter()
                        .any(|t| matches!(t, Trigger::TimeOfDay { .. }))
            })
        };
        if has_time_rule {
            let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
            if time_str != last_fired {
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

        let after = Local::now();
        let wait_ms = millis_until_next_minute(after.second(), after.nanosecond());
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    }
}

// ── Wallpaper watcher (poll lightweight fingerprint when active) ─────────────

async fn wallpaper_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev_fingerprint: Option<String> = None;

    loop {
        let wait_ms = WALLPAPER_POLL_MS.load(Ordering::Relaxed).clamp(500, 30_000);
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;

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
            Some(prev) => {
                let palette = match tokio::task::spawn_blocking(
                    wallpaper::current_wallpaper_palette_fresh,
                )
                .await
                {
                    Ok(Ok(palette)) => palette,
                    Ok(Err(e)) => {
                        log::warn!(
                            "Wallpaper changed (fp={fp}), but palette refresh failed: {e}; will retry"
                        );
                        continue;
                    }
                    Err(e) => {
                        log::warn!("Wallpaper palette refresh task failed: {e}; will retry");
                        continue;
                    }
                };
                if palette.fingerprint == prev {
                    continue;
                }
                prev_fingerprint = Some(palette.fingerprint.clone());
                let _ = event_tx.send(WatcherEvent::WallpaperUpdated(palette));
                evaluate_trigger(&Trigger::WallpaperChanged, &rules, &event_tx).await;
            }
        }
    }
}

/// Extract a filename splitting on both POSIX `/` and Windows `\` separators (for Wine/Proton).
fn cross_platform_basename(raw: &str) -> &str {
    raw.trim()
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

/// Extract searchable process names from `/proc/<pid>/cmdline` (and optional `/proc/<pid>/comm`).
fn extract_process_names(cmdline: &[u8], comm: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let args: Vec<&str> = cmdline
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok())
        .collect();

    if let Some(first) = args.first() {
        let base = cross_platform_basename(first);
        if !base.is_empty() {
            out.push(base.to_string());
        }
        let lower = base.to_ascii_lowercase();
        let is_wine = matches!(
            lower.as_str(),
            "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "start.exe" | "explorer.exe"
        );
        let is_interpreter = matches!(
            lower.as_str(),
            "python" | "python3" | "bash" | "sh" | "zsh" | "node" | "nodejs" | "ruby" | "perl"
        ) || lower.starts_with("python3.");

        if is_wine {
            for arg in args.iter().skip(1) {
                let candidate = cross_platform_basename(arg);
                let cand_lower = candidate.to_ascii_lowercase();
                if cand_lower.ends_with(".exe")
                    && !matches!(cand_lower.as_str(), "start.exe" | "explorer.exe" | "conhost.exe")
                    && !out.iter().any(|s| s == candidate)
                {
                    out.push(candidate.to_string());
                }
            }
        } else if lower == "java" {
            let mut iter = args.iter().skip(1);
            while let Some(arg) = iter.next() {
                if *arg == "-jar" {
                    if let Some(jar) = iter.next() {
                        let candidate = cross_platform_basename(jar);
                        if !candidate.is_empty() && !out.iter().any(|s| s == candidate) {
                            out.push(candidate.to_string());
                        }
                    }
                    break;
                }
            }
        } else if is_interpreter {
            for arg in args.iter().skip(1) {
                if arg.starts_with('-') {
                    if matches!(*arg, "-c" | "-e" | "-m") {
                        break;
                    }
                    continue;
                }
                let candidate = cross_platform_basename(arg);
                if !candidate.is_empty() && !out.iter().any(|s| s == candidate) {
                    out.push(candidate.to_string());
                }
                break;
            }
        }
    } else if let Some(c) = comm {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }

    out
}

/// Inspect `/proc` and return the set of currently running process names (including Wine/Proton `.exe` and scripts).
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

        let cmdline = std::fs::read(path.join("cmdline")).unwrap_or_default();
        let comm = if cmdline.is_empty() {
            std::fs::read_to_string(path.join("comm")).ok()
        } else {
            None
        };
        for name in extract_process_names(&cmdline, comm.as_deref()) {
            names.insert(name);
        }
    }

    names
}

/// Read the highest plausible sensor temperature (°C) under `hwmon_root` (typically `/sys/class/hwmon`).
/// Ignores malformed values or implausible spikes outside `0..=150°C`.
fn read_max_hwmon_temp_c(hwmon_root: &std::path::Path) -> Option<u8> {
    let entries = std::fs::read_dir(hwmon_root).ok()?;
    let mut max_c: Option<u8> = None;

    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name_str = name.to_string_lossy();
            if !(name_str.starts_with("temp") && name_str.ends_with("_input")) {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(file.path()) else {
                continue;
            };
            let Ok(milli_c) = raw.trim().parse::<i64>() else {
                continue;
            };
            let deg_c = milli_c / 1000;
            if (0..=150).contains(&deg_c) {
                let c = deg_c as u8;
                max_c = Some(max_c.map_or(c, |prev| prev.max(c)));
            }
        }
    }

    max_c
}

/// Collect unique `TemperatureAbove` thresholds configured on currently enabled rules.
fn active_temp_thresholds(rules: &RwLock<Vec<Rule>>) -> Vec<u8> {
    let guard = rules.read().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for rule in guard.iter().filter(|r| r.enabled) {
        for trigger in &rule.triggers {
            if let Trigger::TemperatureAbove { threshold_c } = *trigger
                && !out.contains(&threshold_c)
            {
                out.push(threshold_c);
            }
        }
    }
    out
}

async fn temperature_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    let mut triggered: HashSet<u8> = HashSet::new();

    loop {
        interval.tick().await;
        let thresholds = active_temp_thresholds(&rules);
        if thresholds.is_empty() {
            triggered.clear();
            continue;
        }
        let max_temp = tokio::task::spawn_blocking(|| {
            read_max_hwmon_temp_c(std::path::Path::new("/sys/class/hwmon"))
        })
        .await
        .ok()
        .flatten();
        let Some(temp_c) = max_temp else {
            continue;
        };

        // Prune thresholds that are no longer configured.
        triggered.retain(|t| thresholds.contains(t));

        for threshold_c in thresholds {
            if temp_c >= threshold_c {
                if triggered.insert(threshold_c) {
                    evaluate_trigger(
                        &Trigger::TemperatureAbove { threshold_c },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            } else if temp_c <= threshold_c.saturating_sub(3) {
                triggered.remove(&threshold_c);
            }
        }
    }
}

fn has_enabled_trigger<F: Fn(&Trigger) -> bool>(rules: &RwLock<Vec<Rule>>, predicate: F) -> bool {
    let guard = rules.read().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .filter(|r| r.enabled)
        .flat_map(|r| r.triggers.iter())
        .any(predicate)
}

fn is_video_device_path(target: &str) -> bool {
    target
        .strip_prefix("/dev/video")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

fn scan_camera_in_use(proc_root: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name
            .to_string_lossy()
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let fd_dir = entry.path().join("fd");
        let Ok(fds) = std::fs::read_dir(fd_dir) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(target) = std::fs::read_link(fd.path())
                && is_video_device_path(&target.to_string_lossy())
            {
                return true;
            }
        }
    }
    false
}

async fn camera_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    let mut was_active: Option<bool> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::CameraActive | Trigger::CameraInactive)
        });
        if !needed {
            was_active = None;
            continue;
        }
        let active = tokio::task::spawn_blocking(|| {
            scan_camera_in_use(std::path::Path::new("/proc"))
        })
        .await
        .unwrap_or(false);

        if let Some(prev) = was_active
            && prev != active
        {
            let ev = if active {
                Trigger::CameraActive
            } else {
                Trigger::CameraInactive
            };
            evaluate_trigger(&ev, &rules, &event_tx).await;
        }
        was_active = Some(active);
    }
}

async fn is_any_mpris_playing(conn: &zbus::Connection) -> zbus::Result<bool> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let names = dbus.list_names().await?;
    for name in names {
        let s = name.as_str();
        if !s.starts_with("org.mpris.MediaPlayer2.") {
            continue;
        }
        let Ok(proxy) = zbus::Proxy::new(
            conn,
            name.clone(),
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
        )
        .await
        else {
            continue;
        };
        if let Ok(status) = proxy.get_property::<String>("PlaybackStatus").await
            && status == "Playing"
        {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn media_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    let mut conn: Option<zbus::Connection> = None;
    let mut was_playing: Option<bool> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::MediaPlaying | Trigger::MediaPaused)
        });
        if !needed {
            was_playing = None;
            continue;
        }
        if conn.is_none() {
            match zbus::Connection::session().await {
                Ok(c) => conn = Some(c),
                Err(e) => {
                    log::debug!("MPRIS session bus unavailable: {e}");
                    continue;
                }
            }
        }
        let Some(ref c) = conn else { continue };
        let playing = match is_any_mpris_playing(c).await {
            Ok(p) => p,
            Err(e) => {
                log::debug!("MPRIS query failed: {e}");
                conn = None;
                continue;
            }
        };

        if let Some(prev) = was_playing
            && prev != playing
        {
            let ev = if playing {
                Trigger::MediaPlaying
            } else {
                Trigger::MediaPaused
            };
            evaluate_trigger(&ev, &rules, &event_tx).await;
        }
        was_playing = Some(playing);
    }
}

fn parse_hyprland_active_window(json: &str) -> Option<(String, String)> {
    let val: serde_json::Value = serde_json::from_str(json).ok()?;
    let class = val
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if class.is_empty() && title.is_empty() {
        None
    } else {
        Some((class, title))
    }
}

fn find_sway_focused(node: &serde_json::Value) -> Option<(String, String)> {
    if node.get("focused").and_then(|v| v.as_bool()) == Some(true) {
        let app_id = node
            .get("app_id")
            .and_then(|v| v.as_str())
            .or_else(|| {
                node.get("window_properties")
                    .and_then(|wp| wp.get("class"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or_default()
            .to_string();
        let name = node
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !app_id.is_empty() || !name.is_empty() {
            return Some((app_id, name));
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(|v| v.as_array()) {
            for child in children {
                if let Some(found) = find_sway_focused(child) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn parse_sway_focused_window(json: &str) -> Option<(String, String)> {
    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    find_sway_focused(&root)
}

fn parse_xprop_wm_class(output: &str) -> Option<String> {
    // Format: WM_CLASS(STRING) = "instance", "Class"
    let (_, rhs) = output.split_once('=')?;
    let mut parts = rhs.split('"').skip(1).step_by(2);
    let first = parts.next();
    let second = parts.next();
    second
        .or(first)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn parse_xprop_wm_name(output: &str) -> Option<String> {
    // Format: _NET_WM_NAME(UTF8_STRING) = "Window Title"
    let (_, rhs) = output.split_once('=')?;
    let trimmed = rhs.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn query_x11_active_window() -> Option<(String, String)> {
    if !crate::util::has_binary("xprop") {
        return None;
    }
    let root_out = std::process::Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
        .ok()?;
    if !root_out.status.success() {
        return None;
    }
    let root_text = String::from_utf8(root_out.stdout).ok()?;
    let win_id = root_text.split_whitespace().last()?.trim();
    if win_id.is_empty() || win_id == "0x0" {
        return None;
    }
    let prop_out = std::process::Command::new("xprop")
        .args(["-id", win_id, "WM_CLASS", "_NET_WM_NAME"])
        .output()
        .ok()?;
    if !prop_out.status.success() {
        return None;
    }
    let prop_text = String::from_utf8(prop_out.stdout).ok()?;
    let mut class = String::new();
    let mut title = String::new();
    for line in prop_text.lines() {
        if line.starts_with("WM_CLASS")
            && let Some(c) = parse_xprop_wm_class(line)
        {
            class = c;
        } else if line.starts_with("_NET_WM_NAME")
            && let Some(t) = parse_xprop_wm_name(line)
        {
            title = t;
        }
    }
    if class.is_empty() && title.is_empty() {
        None
    } else {
        Some((class, title))
    }
}

fn query_active_window() -> Option<(String, String)> {
    if crate::util::has_binary("hyprctl")
        && let Ok(out) = std::process::Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
        && let Some(win) = parse_hyprland_active_window(&text)
    {
        return Some(win);
    }
    if crate::util::has_binary("swaymsg")
        && let Ok(out) = std::process::Command::new("swaymsg")
            .args(["-t", "get_tree"])
            .output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
        && let Some(win) = parse_sway_focused_window(&text)
    {
        return Some(win);
    }
    query_x11_active_window()
}

async fn active_window_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(1500));
    let mut last_matched: HashSet<(String, u8)> = HashSet::new();

    loop {
        interval.tick().await;
        let targets: Vec<(String, ProcessMatchMode)> = {
            let guard = rules.read().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for r in guard.iter().filter(|r| r.enabled) {
                for t in &r.triggers {
                    if let Trigger::ActiveWindowMatch {
                        pattern,
                        match_mode,
                    } = t
                    {
                        let pair = (pattern.clone(), *match_mode);
                        if !out.contains(&pair) {
                            out.push(pair);
                        }
                    }
                }
            }
            out
        };
        if targets.is_empty() {
            last_matched.clear();
            continue;
        }
        let Some((class, title)) = tokio::task::spawn_blocking(query_active_window)
            .await
            .ok()
            .flatten()
        else {
            continue;
        };

        let mut now_matched = HashSet::new();
        for (pattern, match_mode) in targets {
            let hit = matches_process_name(&class, &pattern, match_mode)
                || matches_process_name(&title, &pattern, match_mode);
            let key = (pattern.clone(), match_mode.index() as u8);
            if hit {
                now_matched.insert(key.clone());
                if !last_matched.contains(&key) {
                    evaluate_trigger(
                        &Trigger::ActiveWindowMatch {
                            pattern,
                            match_mode,
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }
        }
        last_matched = now_matched;
    }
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
                process_name: "steam".into(),
                match_mode: ProcessMatchMode::Exact,
            },
            &Trigger::ProcessStart {
                process_name: "steam".into(),
                match_mode: ProcessMatchMode::Exact,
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
    fn backoff_doubles_and_caps_at_max() {
        assert_eq!(next_backoff(Duration::from_secs(1)), Duration::from_secs(2));
        assert_eq!(next_backoff(Duration::from_secs(16)), MAX_BACKOFF);
        assert_eq!(next_backoff(MAX_BACKOFF), MAX_BACKOFF);
        assert_eq!(millis_until_next_minute(0, 0), 60_025);
        assert_eq!(millis_until_next_minute(59, 500_000_000), 525);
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

    #[test]
    fn does_not_deduplicate_rapid_wallpaper_changes() {
        let base = Instant::now();
        assert!(!is_duplicate_trigger(&Trigger::WallpaperChanged, base));
        // Rapid consecutive wallpaper changes are already deduplicated by fingerprint in wallpaper_watcher
        assert!(!is_duplicate_trigger(
            &Trigger::WallpaperChanged,
            base + Duration::from_millis(200)
        ));
    }

    #[test]
    fn extract_process_names_handles_wine_proton_scripts_and_comm() {
        let wine = b"/usr/bin/wine64-preloader\0C:\\Program Files\\Game\\Cyberpunk2077.exe\0-dx12\0";
        let names = extract_process_names(wine, None);
        assert!(names.contains(&"wine64-preloader".to_string()));
        assert!(names.contains(&"Cyberpunk2077.exe".to_string()));

        let direct_win = b"Z:\\home\\user\\MyGame.exe\0";
        assert_eq!(extract_process_names(direct_win, None), vec!["MyGame.exe"]);

        let py = b"/usr/bin/python3\0/opt/tools/sync_rgb.py\0--fast\0";
        let py_names = extract_process_names(py, None);
        assert!(py_names.contains(&"python3".to_string()));
        assert!(py_names.contains(&"sync_rgb.py".to_string()));

        let java = b"java\0-Xmx2G\0-jar\0/srv/minecraft.jar\0nogui\0";
        let java_names = extract_process_names(java, None);
        assert!(java_names.contains(&"minecraft.jar".to_string()));

        assert_eq!(extract_process_names(b"", Some("kworker\n")), vec!["kworker"]);

        assert!(matches_process_name("Cyberpunk2077.exe", "cyberpunk2077.exe", ProcessMatchMode::CaseInsensitive));
        assert!(!matches_process_name("Cyberpunk2077.exe", "cyberpunk2077.exe", ProcessMatchMode::Exact));
        assert!(matches_process_name("Cyberpunk2077.exe", "cyberpunk", ProcessMatchMode::Contains));
    }

    #[test]
    fn minutes_since_schedule_and_multi_rule_selection() {
        // Wednesday (3) 10:30
        assert_eq!(minutes_since_schedule(3, 10 * 60 + 30, "08:00", &[]), Some(150));
        // Scheduled later today -> wraps to yesterday
        assert_eq!(minutes_since_schedule(3, 10 * 60 + 30, "22:00", &[]), Some(12 * 60 + 30));
        // Restricted to Monday (1)
        assert_eq!(
            minutes_since_schedule(3, 10 * 60 + 30, "08:00", &[1]),
            Some(2 * 1440 + 150)
        );

        let make_rule = |id: &str, stop: bool, cooldown: u64, conds: Vec<RuleCondition>| Rule {
            id: id.into(),
            name: id.into(),
            enabled: true,
            triggers: vec![Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: conds,
            stop_on_match: stop,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: cooldown,
            group: None,
        };

        let now = Instant::now();
        let rules = vec![
            make_rule("r1", false, 60, vec![]),
            make_rule("r2", true, 0, vec![RuleCondition::TimeRange { start: "22:00".into(), end: "07:00".into() }]),
            make_rule("r3", false, 0, vec![]),
        ];

        // At 12:00, r2 fails time guard -> r1 and r3 both match (r2 didn't stop_on_match)
        let last = HashMap::new();
        let m1 = select_matching_rules(&rules, &Trigger::SystemLock, 12 * 60, false, None, now, &last);
        let ids1: Vec<&str> = m1.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids1, vec!["r1", "r3"]);

        // At 23:00 with r1 on cooldown -> r2 matches and stops before r3
        let mut last2 = HashMap::new();
        last2.insert("r1".into(), now - Duration::from_secs(10));
        let m2 = select_matching_rules(&rules, &Trigger::SystemLock, 23 * 60, false, None, now, &last2);
        let ids2: Vec<&str> = m2.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids2, vec!["r2"]);
    }

    #[test]
    fn read_max_hwmon_temp_c_picks_highest_plausible_sensor() {
        let base = std::env::temp_dir().join(format!(
            "openrgb_ruler_hwmon_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let h0 = base.join("hwmon0");
        let h1 = base.join("hwmon1");
        std::fs::create_dir_all(&h0).unwrap();
        std::fs::create_dir_all(&h1).unwrap();

        std::fs::write(h0.join("temp1_input"), "45000\n").unwrap();
        std::fs::write(h0.join("temp2_input"), "invalid\n").unwrap();
        std::fs::write(h0.join("fan1_input"), "1200\n").unwrap();
        std::fs::write(h1.join("temp1_input"), "78500\n").unwrap();
        std::fs::write(h1.join("temp3_input"), "999000\n").unwrap(); // implausible spike ignored

        assert_eq!(read_max_hwmon_temp_c(&base), Some(78));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn video_device_path_detection() {
        assert!(is_video_device_path("/dev/video0"));
        assert!(is_video_device_path("/dev/video12"));
        assert!(!is_video_device_path("/dev/video"));
        assert!(!is_video_device_path("/dev/video0 (deleted)"));
        assert!(!is_video_device_path("/dev/null"));
    }

    #[test]
    fn simulate_trigger_reports_all_outcomes() {
        let make = |id: &str, enabled: bool, stop: bool, cooldown: u64, conds: Vec<RuleCondition>| Rule {
            id: id.into(),
            name: id.into(),
            enabled,
            triggers: vec![Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: conds,
            stop_on_match: stop,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: cooldown,
            group: None,
        };
        let now = Instant::now();
        let mut last = HashMap::new();
        last.insert("cool".into(), now - Duration::from_secs(10));

        let rules = vec![
            make("off", false, false, 0, vec![]),
            make(
                "guarded",
                true,
                false,
                0,
                vec![RuleCondition::TimeRange {
                    start: "22:00".into(),
                    end: "06:00".into(),
                }],
            ),
            make("cool", true, false, 60, vec![]),
            make("winner", true, true, 0, vec![]),
            make("blocked", true, false, 0, vec![]),
        ];

        let sim = simulate_trigger_with_state(&rules, &Trigger::SystemLock, 12 * 60, false, None, now, &last);
        assert_eq!(sim.len(), 5);
        assert_eq!(sim[0].outcome, SimulationOutcome::Disabled);
        assert!(matches!(sim[1].outcome, SimulationOutcome::ConditionFailed(_)));
        assert!(matches!(sim[2].outcome, SimulationOutcome::OnCooldown(_)));
        assert_eq!(sim[3].outcome, SimulationOutcome::WouldFire);
        assert_eq!(sim[4].outcome, SimulationOutcome::StoppedBy("winner".into()));
    }

    #[test]
    fn parses_hyprland_and_sway_active_window_json() {
        let hypr = r#"{"class": "kitty", "title": "nvim main.rs"}"#;
        assert_eq!(
            parse_hyprland_active_window(hypr),
            Some(("kitty".into(), "nvim main.rs".into()))
        );
        assert_eq!(parse_hyprland_active_window("{}"), None);

        let sway = r#"{"nodes":[{"focused":false,"nodes":[{"focused":true,"app_id":"firefox","name":"GitHub"}]}]}"#;
        assert_eq!(
            parse_sway_focused_window(sway),
            Some(("firefox".into(), "GitHub".into()))
        );

        assert_eq!(
            parse_xprop_wm_class(r#"WM_CLASS(STRING) = "code", "Code""#),
            Some("Code".into())
        );
        assert_eq!(
            parse_xprop_wm_name(r#"_NET_WM_NAME(UTF8_STRING) = "main.rs - OpenRGB Ruler""#),
            Some("main.rs - OpenRGB Ruler".into())
        );
    }
}
