use uuid::Uuid;

use crate::model::{
    DeviceTarget, RgbAction, Rule, Trigger, WallpaperColorMode, default_flow_fps,
    default_flow_speed_ms,
};

#[derive(Clone, Copy, Debug)]
pub struct RuleTemplate {
    pub id: &'static str,
    pub name: &'static str,
    #[allow(dead_code)]
    pub description: &'static str,
}

pub const RULE_TEMPLATES: &[RuleTemplate] = &[
    RuleTemplate {
        id: "lock-off",
        name: "Lock Screen Off",
        description: "Turn off all LEDs when the session locks or suspends",
    },
    RuleTemplate {
        id: "idle-dim",
        name: "Idle Dim (5m)",
        description: "Dim LEDs to soft blue after 5 minutes of inactivity",
    },
    RuleTemplate {
        id: "night-mode",
        name: "Night Warmth (22:00)",
        description: "Fade LEDs to low warm amber every night at 22:00",
    },
    RuleTemplate {
        id: "battery-low",
        name: "Battery Low Alert",
        description: "Flash red 3 times when battery drops to 20% or below",
    },
    RuleTemplate {
        id: "wallpaper-flow",
        name: "Wallpaper Flow",
        description: "Sync LEDs smoothly to your desktop wallpaper palette",
    },
    RuleTemplate {
        id: "dark-theme-sync",
        name: "Dark Theme Calm",
        description: "Fade to cool indigo when desktop switches to dark theme",
    },
];

pub fn build_template_rule(template_id: &str) -> Option<Rule> {
    let id = Uuid::new_v4().to_string();
    let rule = match template_id {
        "lock-off" => Rule {
            id,
            name: "Lock Screen Off".to_string(),
            enabled: true,
            triggers: vec![Trigger::SystemLock, Trigger::Suspend],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: true,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        },
        "idle-dim" => Rule {
            id,
            name: "Idle Dim".to_string(),
            enabled: true,
            triggers: vec![Trigger::SessionIdle { seconds: 300 }],
            action: RgbAction::SetColor {
                hex: "3B82F6".to_string(),
                percent: 20,
                transition_ms: 800,
            },
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 5,
            group: None,
            restore_on_exit: false,
        },
        "night-mode" => Rule {
            id,
            name: "Night Warmth".to_string(),
            enabled: true,
            triggers: vec![Trigger::TimeOfDay {
                time: "22:00".to_string(),
                days: Vec::new(),
            }],
            action: RgbAction::SetColor {
                hex: "F59E0B".to_string(),
                percent: 25,
                transition_ms: 1500,
            },
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: false,
            run_on_startup: true,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        },
        "battery-low" => Rule {
            id,
            name: "Battery Low Alert".to_string(),
            enabled: true,
            triggers: vec![Trigger::BatteryLow { threshold: 20 }],
            action: RgbAction::Flash {
                hex: "EF4444".to_string(),
                percent: 80,
                count: 3,
                duration_ms: 500,
            },
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 60,
            group: None,
            restore_on_exit: false,
        },
        "wallpaper-flow" => Rule {
            id,
            name: "Wallpaper Flow".to_string(),
            enabled: true,
            triggers: vec![Trigger::WallpaperChanged],
            action: RgbAction::MatchWallpaper {
                mode: WallpaperColorMode::Flow,
                percent: 75,
                flow_speed_ms: default_flow_speed_ms(),
                flow_fps: default_flow_fps(),
            },
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: false,
            run_on_startup: true,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        },
        "dark-theme-sync" => Rule {
            id,
            name: "Dark Theme Calm".to_string(),
            enabled: true,
            triggers: vec![Trigger::ThemeDark],
            action: RgbAction::SetColor {
                hex: "6366F1".to_string(),
                percent: 55,
                transition_ms: 900,
            },
            device_target: DeviceTarget::All,
            conditions: Vec::new(),
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        },
        _ => return None,
    };
    Some(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_templates_build_valid_unique_rules() {
        let mut ids = std::collections::HashSet::new();
        for tpl in RULE_TEMPLATES {
            let rule = build_template_rule(tpl.id).expect("template should build");
            assert!(!rule.name.is_empty());
            assert!(!rule.triggers.is_empty());
            assert!(ids.insert(rule.id.clone()), "template rule IDs must be unique");

            let json = serde_json::to_string(&rule).expect("serialize template rule");
            let back: Rule = serde_json::from_str(&json).expect("deserialize template rule");
            assert_eq!(back.name, rule.name);
            assert_eq!(back.triggers, rule.triggers);
        }
    }

    #[test]
    fn unknown_template_returns_none() {
        assert!(build_template_rule("does-not-exist").is_none());
    }
}
