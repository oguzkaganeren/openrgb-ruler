use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use uuid::Uuid;

use crate::config;
use crate::model::Rule;

pub type SharedRules = Arc<RwLock<Vec<Rule>>>;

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

pub fn generate_id() -> String {
    Uuid::new_v4().to_string()
}
