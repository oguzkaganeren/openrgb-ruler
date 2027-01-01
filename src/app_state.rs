use std::sync::{Arc, Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};
use uuid::Uuid;

use crate::config;
use crate::model::Rule;

pub type SharedRules = Arc<RwLock<Vec<Rule>>>;

const MAX_HISTORY: usize = 30;

#[derive(Default)]
struct HistoryStacks {
    undo: Vec<Vec<Rule>>,
    redo: Vec<Vec<Rule>>,
}

static HISTORY: OnceLock<Mutex<HistoryStacks>> = OnceLock::new();

fn history() -> &'static Mutex<HistoryStacks> {
    HISTORY.get_or_init(|| Mutex::new(HistoryStacks::default()))
}

fn push_undo_snapshot(snapshot: Vec<Rule>) {
    if let Ok(mut h) = history().lock() {
        h.undo.push(snapshot);
        if h.undo.len() > MAX_HISTORY {
            h.undo.remove(0);
        }
        h.redo.clear();
    }
}

pub fn can_undo() -> bool {
    history().lock().is_ok_and(|h| !h.undo.is_empty())
}

pub fn can_redo() -> bool {
    history().lock().is_ok_and(|h| !h.redo.is_empty())
}

pub fn undo_rules(state: &SharedRules) -> Result<bool, String> {
    let prev = {
        let mut h = history().lock().map_err(|_| "History lock poisoned")?;
        h.undo.pop()
    };
    let Some(target) = prev else {
        return Ok(false);
    };
    let mut rules = write_lock(state);
    config::save_rules(&target)?;
    let current = std::mem::replace(&mut *rules, target);
    if let Ok(mut h) = history().lock() {
        h.redo.push(current);
    }
    Ok(true)
}

pub fn redo_rules(state: &SharedRules) -> Result<bool, String> {
    let next_opt = {
        let mut h = history().lock().map_err(|_| "History lock poisoned")?;
        h.redo.pop()
    };
    let Some(target) = next_opt else {
        return Ok(false);
    };
    let mut rules = write_lock(state);
    config::save_rules(&target)?;
    let current = std::mem::replace(&mut *rules, target);
    if let Ok(mut h) = history().lock() {
        h.undo.push(current);
    }
    Ok(true)
}

fn read_lock(state: &SharedRules) -> RwLockReadGuard<'_, Vec<Rule>> {
    state.read().unwrap_or_else(|e| e.into_inner())
}

fn write_lock(state: &SharedRules) -> RwLockWriteGuard<'_, Vec<Rule>> {
    state.write().unwrap_or_else(|e| e.into_inner())
}

/// Apply a mutation on a cloned snapshot, persist it atomically first, and only commit
/// the new state in memory once disk persistence succeeds.
fn mutate_and_save<T, F>(state: &SharedRules, mutate: F) -> Result<T, String>
where
    F: FnOnce(&mut Vec<Rule>) -> (T, bool),
{
    let mut rules = write_lock(state);
    let mut next = rules.clone();
    let (result, changed) = mutate(&mut next);
    if changed {
        config::save_rules(&next)?;
        push_undo_snapshot(rules.clone());
        *rules = next;
    }
    Ok(result)
}

pub fn new_shared_rules() -> (SharedRules, Option<String>) {
    let (rules, warning) = config::load_rules_or_backup();
    (Arc::new(RwLock::new(rules)), warning)
}

pub fn get_rules(state: &SharedRules) -> Vec<Rule> {
    read_lock(state).clone()
}

pub fn get_rule_by_id(state: &SharedRules, id: &str) -> Option<Rule> {
    read_lock(state).iter().find(|r| r.id == id).cloned()
}

pub fn add_rule(state: &SharedRules, rule: Rule) -> Result<(), String> {
    mutate_and_save(state, |rules| {
        rules.push(rule);
        ((), true)
    })
}

pub fn delete_rule(state: &SharedRules, id: &str) -> Result<(), String> {
    mutate_and_save(state, |rules| {
        let before = rules.len();
        rules.retain(|r| r.id != id);
        ((), rules.len() != before)
    })
}

pub fn toggle_rule(state: &SharedRules, id: &str) -> Result<Option<bool>, String> {
    mutate_and_save(state, |rules| {
        if let Some(rule) = rules.iter_mut().find(|r| r.id == id) {
            rule.enabled = !rule.enabled;
            (Some(rule.enabled), true)
        } else {
            (None, false)
        }
    })
}

pub fn set_all_enabled(state: &SharedRules, enabled: bool) -> Result<(), String> {
    mutate_and_save(state, |rules| {
        let mut changed = false;
        for rule in rules.iter_mut() {
            if rule.enabled != enabled {
                rule.enabled = enabled;
                changed = true;
            }
        }
        ((), changed)
    })
}

pub fn move_rule(state: &SharedRules, id: &str, delta: isize) -> Result<bool, String> {
    mutate_and_save(state, |rules| {
        let Some(idx) = rules.iter().position(|r| r.id == id) else {
            return (false, false);
        };
        let target = idx as isize + delta;
        if target < 0 || target >= rules.len() as isize || target as usize == idx {
            return (false, false);
        }
        rules.swap(idx, target as usize);
        (true, true)
    })
}

pub fn update_rule(state: &SharedRules, rule: Rule) -> Result<(), String> {
    mutate_and_save(state, |rules| {
        if let Some(existing) = rules.iter_mut().find(|r| r.id == rule.id) {
            *existing = rule;
        } else {
            rules.push(rule);
        }
        ((), true)
    })
}

pub fn duplicate_rule(state: &SharedRules, id: &str) -> Result<Option<Rule>, String> {
    mutate_and_save(state, |rules| {
        let Some(idx) = rules.iter().position(|r| r.id == id) else {
            return (None, false);
        };
        let mut copy = rules[idx].clone();
        copy.id = generate_id();
        copy.name = format!("{} (Copy)", copy.name);
        rules.insert(idx + 1, copy.clone());
        (Some(copy), true)
    })
}

pub fn export_rules_json(state: &SharedRules) -> Result<String, String> {
    let rules = read_lock(state);
    serde_json::to_string_pretty(&*rules)
        .map_err(|e| format!("Failed to serialize rules for export: {e}"))
}

pub fn merge_imported_rules(
    existing: &mut Vec<Rule>,
    json: &str,
    replace: bool,
) -> Result<usize, String> {
    let incoming: Vec<Rule> =
        serde_json::from_str(json).map_err(|e| format!("Invalid rules JSON: {e}"))?;
    let count = incoming.len();
    if replace {
        existing.clear();
    }
    let mut used_ids: std::collections::HashSet<String> =
        existing.iter().map(|r| r.id.clone()).collect();
    for mut rule in incoming {
        if rule.id.trim().is_empty() || !used_ids.insert(rule.id.clone()) {
            rule.id = generate_id();
            used_ids.insert(rule.id.clone());
        }
        existing.push(rule);
    }
    Ok(count)
}

pub fn import_rules_json(state: &SharedRules, json: &str, replace: bool) -> Result<usize, String> {
    let mut rules = write_lock(state);
    let mut next = rules.clone();
    let count = merge_imported_rules(&mut next, json, replace)?;
    if count > 0 || replace {
        config::save_rules(&next)?;
        push_undo_snapshot(rules.clone());
        *rules = next;
    }
    Ok(count)
}

pub fn generate_id() -> String {
    Uuid::new_v4().to_string()
}

pub fn list_groups(state: &SharedRules) -> Vec<String> {
    let rules = read_lock(state);
    let mut by_lower: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for g in rules
        .iter()
        .filter_map(|r| r.group.as_deref())
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        by_lower
            .entry(g.to_ascii_lowercase())
            .or_insert_with(|| g.to_string());
    }
    by_lower.into_values().collect()
}

/// Pure helper to toggle rules belonging to `target_group` on and other named groups off.
/// Global rules (`group: None`) are left untouched. Returns `Err` without mutating any rule
/// when `target_group` is blank or matches no configured rule group.
fn apply_group_activation(
    rules: &mut [Rule],
    target_group: &str,
) -> Result<(usize, bool), String> {
    let target = target_group.trim();
    if target.is_empty() {
        return Err("Group name cannot be empty".to_string());
    }
    let has_target = rules.iter().any(|rule| {
        rule.group
            .as_deref()
            .map(str::trim)
            .is_some_and(|g| !g.is_empty() && g.eq_ignore_ascii_case(target))
    });
    if !has_target {
        return Err(format!("Group \"{target}\" not found"));
    }
    let mut enabled_count = 0usize;
    let mut changed = false;
    for rule in rules.iter_mut() {
        let Some(ref g) = rule.group else {
            continue;
        };
        let g_trimmed = g.trim();
        if g_trimmed.is_empty() {
            continue;
        }
        let should_enable = g_trimmed.eq_ignore_ascii_case(target);
        if should_enable {
            enabled_count += 1;
        }
        if rule.enabled != should_enable {
            rule.enabled = should_enable;
            changed = true;
        }
    }
    Ok((enabled_count, changed))
}

/// Enable all rules belonging to `target_group` and pause rules belonging to any other named group.
/// Rules with `group: None` (global rules) are left untouched.
pub fn activate_group(state: &SharedRules, target_group: &str) -> Result<usize, String> {
    let mut rules = write_lock(state);
    let mut next = rules.clone();
    let (enabled_count, changed) = apply_group_activation(&mut next, target_group)?;
    if changed {
        config::save_rules(&next)?;
        push_undo_snapshot(rules.clone());
        *rules = next;
    }
    Ok(enabled_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeviceTarget, RgbAction, Trigger};

    #[test]
    fn merge_imported_rules_deduplicates_ids_and_replaces() {
        let make = |id: &str, name: &str| Rule {
            id: id.into(),
            name: name.into(),
            enabled: true,
            triggers: vec![Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: vec![],
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        };
        let mut existing = vec![make("same-id", "First")];
        let payload = serde_json::to_string(&vec![make("same-id", "Imported")]).unwrap();

        let n = merge_imported_rules(&mut existing, &payload, false).unwrap();
        assert_eq!(n, 1);
        assert_eq!(existing.len(), 2);
        assert_ne!(existing[0].id, existing[1].id);

        let n2 = merge_imported_rules(&mut existing, &payload, true).unwrap();
        assert_eq!(n2, 1);
        assert_eq!(existing.len(), 1);
        assert_eq!(existing[0].name, "Imported");
    }

    #[test]
    fn activate_group_toggles_only_named_groups() {
        let make = |id: &str, group: Option<&str>, enabled: bool| Rule {
            id: id.into(),
            name: id.into(),
            enabled,
            triggers: vec![Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: vec![],
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: group.map(ToString::to_string),
            restore_on_exit: false,
        };
        let mut rules = vec![
            make("global", None, true),
            make("work-1", Some("Work"), true),
            make("game-1", Some("Gaming"), false),
        ];

        let (count, changed) = apply_group_activation(&mut rules, "gaming").unwrap();
        assert_eq!(count, 1);
        assert!(changed);
        assert!(rules[0].enabled, "global rule must remain untouched");
        assert!(!rules[1].enabled, "other group should be paused");
        assert!(rules[2].enabled, "target group should be enabled");

        // Unknown or blank groups must error without pausing existing active groups.
        let snapshot = rules.clone();
        assert!(apply_group_activation(&mut rules, "nonexistent").is_err());
        assert!(apply_group_activation(&mut rules, "   ").is_err());
        assert_eq!(rules, snapshot);

        let shared = Arc::new(RwLock::new(vec![
            make("w1", Some("Work"), true),
            make("w2", Some("work"), false),
            make("g1", Some("Gaming"), true),
        ]));
        assert_eq!(
            list_groups(&shared),
            vec!["Gaming".to_string(), "Work".to_string()]
        );
    }
}
