use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::model::Rule;

fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("openrgb-ruler")
}

fn rules_path() -> PathBuf {
    config_dir().join("rules.json")
}

fn zone_sizes_path() -> PathBuf {
    config_dir().join("zone_sizes.json")
}

pub fn zone_size_key(device_name: &str, zone_name: &str) -> String {
    format!("{}::{}", device_name.trim(), zone_name.trim())
}

pub fn load_rules() -> Result<Vec<Rule>, String> {
    let path = rules_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read rules file: {}", e))?;
    serde_json::from_str(&content)
        .map_err(|e| format!("Failed to parse rules file: {}", e))
}

pub fn save_rules(rules: &[Rule]) -> Result<(), String> {
    let dir = config_dir();
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create config dir: {}", e))?;
    let content = serde_json::to_string_pretty(rules)
        .map_err(|e| format!("Failed to serialize rules: {}", e))?;
    fs::write(rules_path(), content)
        .map_err(|e| format!("Failed to write rules file: {}", e))
}

pub fn load_zone_sizes() -> BTreeMap<String, u32> {
    let path = zone_sizes_path();
    if !path.exists() {
        return BTreeMap::new();
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_zone_size(device_name: &str, zone_name: &str, leds_count: u32) -> Result<(), String> {
    let mut map = load_zone_sizes();
    let key = zone_size_key(device_name, zone_name);
    if leds_count == 0 {
        map.remove(&key);
    } else {
        map.insert(key, leds_count);
    }
    let dir = config_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let content = serde_json::to_string_pretty(&map)
        .map_err(|e| format!("Failed to serialize zone sizes: {e}"))?;
    fs::write(zone_sizes_path(), content)
        .map_err(|e| format!("Failed to write zone sizes file: {e}"))
}
