use std::sync::{Arc, RwLock};
use uuid::Uuid;

use crate::config;
use crate::model::Rule;

pub type SharedRules = Arc<RwLock<Vec<Rule>>>;

pub fn new_shared_rules() -> SharedRules {
    let rules = config::load_rules().unwrap_or_default();
    Arc::new(RwLock::new(rules))
}

pub fn get_rules(state: &SharedRules) -> Vec<Rule> {
    state.read().unwrap().clone()
}

pub fn get_rule_by_id(state: &SharedRules, id: &str) -> Option<Rule> {
    state.read().unwrap().iter().find(|r| r.id == id).cloned()
}

pub fn add_rule(state: &SharedRules, rule: Rule) -> Result<(), String> {
    let mut rules = state.write().unwrap();
    rules.push(rule);
    config::save_rules(&rules)
}

pub fn delete_rule(state: &SharedRules, id: &str) -> Result<(), String> {
    let mut rules = state.write().unwrap();
    rules.retain(|r| r.id != id);
    config::save_rules(&rules)
}

pub fn toggle_rule(state: &SharedRules, id: &str) -> Result<Option<bool>, String> {
    let mut rules = state.write().unwrap();
    let mut new_state = None;
    if let Some(rule) = rules.iter_mut().find(|r| r.id == id) {
        rule.enabled = !rule.enabled;
        new_state = Some(rule.enabled);
    }
    config::save_rules(&rules)?;
    Ok(new_state)
}

pub fn set_all_enabled(state: &SharedRules, enabled: bool) -> Result<(), String> {
    let mut rules = state.write().unwrap();
    for rule in rules.iter_mut() {
        rule.enabled = enabled;
    }
    config::save_rules(&rules)
}

pub fn move_rule(state: &SharedRules, id: &str, delta: isize) -> Result<bool, String> {
    let mut rules = state.write().unwrap();
    let Some(idx) = rules.iter().position(|r| r.id == id) else {
        return Ok(false);
    };
    let target = idx as isize + delta;
    if target < 0 || target >= rules.len() as isize {
        return Ok(false);
    }
    rules.swap(idx, target as usize);
    config::save_rules(&rules)?;
    Ok(true)
}

pub fn update_rule(state: &SharedRules, rule: Rule) -> Result<(), String> {
    let mut rules = state.write().unwrap();
    if let Some(existing) = rules.iter_mut().find(|r| r.id == rule.id) {
        *existing = rule;
    } else {
        rules.push(rule);
    }
    config::save_rules(&rules)
}

pub fn generate_id() -> String {
    Uuid::new_v4().to_string()
}
