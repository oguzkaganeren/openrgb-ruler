use std::process::Command;

use crate::model::{
    DeviceTarget, RgbAction, RgbDevice, format_rgb_hex, parse_hex_rgb, scale_rgb_brightness,
};

pub fn is_available() -> bool {
    Command::new("openrgb")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn execute_action(action: &RgbAction, target: &DeviceTarget) -> Result<(), String> {
    let mut cmd = Command::new("openrgb");
    cmd.arg("--noautoconnect");
    if let DeviceTarget::Specific { ids } = target {
        for id in ids {
            cmd.args(["--device", &id.to_string()]);
        }
    }
    cmd.args(action_to_args(action));
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exited with status {}", output.status)
        };
        Err(format!("OpenRGB error: {detail}"))
    }
}

/// Parse `openrgb --noautoconnect --list-devices` output.
/// Lines like `0: Corsair K70 RGB` are extracted.
pub fn refresh_devices() -> Result<Vec<RgbDevice>, String> {
    let output = Command::new("openrgb")
        .args(["--noautoconnect", "--list-devices"])
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty() {
            return Err(format!("OpenRGB device scan failed: {stderr}"));
        }
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_devices_output(&stdout))
}

pub fn refresh_profiles() -> Result<Vec<String>, String> {
    let output = Command::new("openrgb")
        .args(["--noautoconnect", "--list-profiles"])
        .output()
        .map_err(|e| format!("Failed to run openrgb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty() {
            return Err(format!("OpenRGB profile scan failed: {stderr}"));
        }
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_profiles_output(&stdout))
}

fn parse_devices_output(stdout: &str) -> Vec<RgbDevice> {
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if let Some(colon) = line.find(": ") {
            let idx_str = &line[..colon];
            if let Ok(id) = idx_str.trim().parse::<u32>() {
                let name = line[colon + 2..].trim().to_string();
                if !name.is_empty() {
                    devices.push(RgbDevice { id, name });
                }
            }
        }
    }
    devices
}

fn parse_profiles_output(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn action_to_args(action: &RgbAction) -> Vec<String> {
    match action {
        RgbAction::TurnOff => vec!["-m".to_string(), "Off".to_string()],
        RgbAction::SetColor { hex, percent } => {
            let scaled_hex = if let Some((r, g, b)) = parse_hex_rgb(hex) {
                if *percent >= 100 {
                    format_rgb_hex(r, g, b)
                } else {
                    let (sr, sg, sb) = scale_rgb_brightness(r, g, b, *percent);
                    format_rgb_hex(sr, sg, sb)
                }
            } else {
                hex.trim().trim_start_matches('#').to_uppercase()
            };
            vec![
                "-m".to_string(),
                "Static".to_string(),
                "-c".to_string(),
                scaled_hex,
            ]
        }
        RgbAction::LoadProfile { name } => vec!["-p".to_string(), name.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_to_args_scales_brightness_safely() {
        let args = action_to_args(&RgbAction::SetColor {
            hex: "FF8040".into(),
            percent: 50,
        });
        assert_eq!(args, vec!["-m", "Static", "-c", "7F4020"]);

        let args_turnoff = action_to_args(&RgbAction::TurnOff);
        assert_eq!(args_turnoff, vec!["-m", "Off"]);

        let args_profile = action_to_args(&RgbAction::LoadProfile {
            name: "Gaming".into(),
        });
        assert_eq!(args_profile, vec!["-p", "Gaming"]);

        // Malformed short hex must never panic
        let args_short = action_to_args(&RgbAction::SetColor {
            hex: "abc".into(),
            percent: 50,
        });
        assert_eq!(args_short, vec!["-m", "Static", "-c", "ABC"]);
    }

    #[test]
    fn parses_openrgb_device_and_profile_output() {
        let dev_out = "\
Attempting to connect to local OpenRGB server.
0: Corsair Vengeance RGB DDR5
1: Palit GeForce RTX 5070 Ti GamingPro-S
  Type: GPU
2: MSI PRO Z790-A MAX WIFI (MS-7E07)
";
        let devices = parse_devices_output(dev_out);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].id, 0);
        assert_eq!(devices[0].name, "Corsair Vengeance RGB DDR5");
        assert_eq!(devices[2].id, 2);

        let prof_out = "Gaming\n\nNightMode\n  Work  \n";
        let profiles = parse_profiles_output(prof_out);
        assert_eq!(profiles, vec!["Gaming", "NightMode", "Work"]);
    }
}
