use super::*;

// ── Rule evaluator ────────────────────────────────────────────────────────────

pub(super) struct MatchedRule {
    pub(super) id: String,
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

pub(super) fn any_process_matches(running: &HashSet<String>, pattern: &str, mode: ProcessMatchMode) -> bool {
    running
        .iter()
        .any(|name| matches_process_name(name, pattern, mode))
}

pub(super) fn conditions_hold(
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

pub(super) fn select_matching_rules(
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

pub(super) fn first_failing_condition(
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

pub(super) fn simulate_trigger_with_state(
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

pub(super) async fn run_matched_rule(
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

pub(super) async fn evaluate_trigger(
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
pub(super) fn minutes_since_schedule(now_weekday: u8, now_min: u16, time: &str, days: &[u8]) -> Option<u32> {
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

pub(super) async fn reconcile_on_startup(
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

pub(super) fn triggers_match(rule_trigger: &Trigger, event: &Trigger) -> bool {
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

