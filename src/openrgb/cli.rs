use super::*;

// ── CLI Fallback (only used if SDK server is completely unavailable) ─────────

pub(super) fn resize_zone_cli(device_id: u32, zone_id: u32, new_size: u32) -> Result<(), String> {
    let output = Command::new("openrgb")
        .args([
            "--noautoconnect",
            "--device",
            &device_id.to_string(),
            "--zone",
            &zone_id.to_string(),
            "--size",
            &new_size.to_string(),
        ])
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
        Err(format!("OpenRGB resize error: {detail}"))
    }
}

pub(super) fn format_scaled_hex(hex: &str, percent: u8) -> String {
    if let Some((r, g, b)) = parse_hex_rgb(hex) {
        if percent >= 100 {
            format_rgb_hex(r, g, b)
        } else {
            let (sr, sg, sb) = scale_rgb_brightness(r, g, b, percent);
            format_rgb_hex(sr, sg, sb)
        }
    } else {
        hex.trim().trim_start_matches('#').to_uppercase()
    }
}

pub(super) fn execute_action_cli(action: &RgbAction, target: &DeviceTarget) -> Result<(), String> {
    if matches!(action, RgbAction::RestorePrevious) {
        return Err("Restore Previous State requires the OpenRGB SDK server".into());
    }
    if matches!(action, RgbAction::Flash { .. }) {
        return Err("Flash notification action requires the OpenRGB SDK server".into());
    }
    if let RgbAction::MatchWallpaper { mode, percent, .. } = action {
        let palette = wallpaper::current_wallpaper_palette()?;
        if *mode == WallpaperColorMode::Palette
            && let DeviceTarget::Specific { ids, zones, .. } = target {
                let mut assignments = Vec::new();
                let mut idx = 0usize;
                for &dev_id in ids {
                    assignments.push(ZoneColorAssignment {
                        device_id: dev_id,
                        zone_id: None,
                        hex: palette.palette_color_at(idx).to_string(),
                        percent: *percent,
                        turn_off: false,
                        device_name: None,
                        zone_name: None,
                    });
                    idx += 1;
                }
                for z in zones {
                    if ids.contains(&z.device_id) {
                        continue;
                    }
                    assignments.push(ZoneColorAssignment {
                        device_id: z.device_id,
                        zone_id: Some(z.zone_id),
                        hex: palette.palette_color_at(idx).to_string(),
                        percent: *percent,
                        turn_off: false,
                        device_name: None,
                        zone_name: None,
                    });
                    idx += 1;
                }
                if !assignments.is_empty() {
                    return execute_action_cli(
                        &RgbAction::SetZoneColors { assignments },
                        &DeviceTarget::All,
                    );
                }
            }
        return execute_action_cli(
            &RgbAction::SetColor {
                hex: palette.color_for_mode(*mode).to_string(),
                percent: *percent,
                transition_ms: 0,
            },
            target,
        );
    }

    let mut cmd = Command::new("openrgb");
    cmd.arg("--noautoconnect");

    if let RgbAction::SetZoneColors { assignments } = action {
        if assignments.is_empty() {
            return Err("Add at least one device or zone color assignment".into());
        }
        for ZoneColorAssignment {
            device_id,
            zone_id,
            hex,
            percent,
            turn_off,
            ..
        } in assignments
        {
            cmd.args(["--device", &device_id.to_string()]);
            if let Some(z) = zone_id {
                cmd.args(["--zone", &z.to_string()]);
                let color_hex = if *turn_off {
                    "000000".to_string()
                } else {
                    format_scaled_hex(hex, *percent)
                };
                cmd.args(["-m", "Static", "-c", &color_hex]);
            } else if *turn_off {
                cmd.args(["-m", "Off"]);
            } else {
                let color_hex = format_scaled_hex(hex, *percent);
                cmd.args(["-m", "Static", "-c", &color_hex]);
            }
        }
    } else {
        let args = action_to_args(action);
        match target {
            DeviceTarget::All => {
                cmd.args(&args);
            }
            DeviceTarget::Specific { ids, zones, .. } => {
                if matches!(action, RgbAction::LoadProfile { .. })
                    || (ids.is_empty() && zones.is_empty())
                {
                    cmd.args(&args);
                } else {
                    for id in ids {
                        cmd.args(["--device", &id.to_string()]);
                        cmd.args(&args);
                    }
                    for z in zones {
                        if ids.contains(&z.device_id) {
                            continue;
                        }
                        cmd.args([
                            "--device",
                            &z.device_id.to_string(),
                            "--zone",
                            &z.zone_id.to_string(),
                        ]);
                        match action {
                            // Never switch the whole controller to `-m Off` when targeting a single zone.
                            RgbAction::TurnOff => {
                                cmd.args(["-m", "Static", "-c", "000000"]);
                            }
                            _ => {
                                cmd.args(&args);
                            }
                        }
                    }
                }
            }
        }
    }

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

pub(super) fn refresh_devices_cli() -> Result<Vec<RgbDevice>, String> {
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

pub(super) fn refresh_profiles_cli() -> Result<Vec<String>, String> {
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

pub(super) fn parse_devices_output(stdout: &str) -> Vec<RgbDevice> {
    let mut devices: Vec<RgbDevice> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(zones_str) = trimmed.strip_prefix("Zones:") {
            if let Some(last_dev) = devices.last_mut() {
                for (z_idx, raw) in zones_str.split(',').enumerate() {
                    let z_name = raw.trim().trim_matches('\'').trim().to_string();
                    if !z_name.is_empty() {
                        last_dev.zones.push(RgbZone {
                            id: z_idx as u32,
                            name: z_name,
                            leds_count: 0,
                            leds_min: 0,
                            leds_max: 0,
                            current_hex: None,
                        });
                    }
                }
            }
            continue;
        }
        if let Some(colon) = trimmed.find(": ") {
            let idx_str = &trimmed[..colon];
            if let Ok(id) = idx_str.trim().parse::<u32>() {
                let name = trimmed[colon + 2..].trim().to_string();
                if !name.is_empty() {
                    devices.push(RgbDevice {
                        id,
                        name,
                        zones: Vec::new(),
                    });
                }
            }
        }
    }
    devices
}

pub(super) fn parse_profiles_output(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

pub(super) fn action_to_args(action: &RgbAction) -> Vec<String> {
    match action {
        RgbAction::TurnOff => vec!["-m".to_string(), "Off".to_string()],
        RgbAction::SetColor { hex, percent, .. } => {
            let scaled_hex = format_scaled_hex(hex, *percent);
            vec![
                "-m".to_string(),
                "Static".to_string(),
                "-c".to_string(),
                scaled_hex,
            ]
        }
        RgbAction::SetZoneColors { .. }
        | RgbAction::MatchWallpaper { .. }
        | RgbAction::RestorePrevious
        | RgbAction::Flash { .. }
        | RgbAction::Breathe { .. }
        | RgbAction::GradientWave { .. }
        | RgbAction::BatteryGradient { .. }
        | RgbAction::AmbientSync { .. }
        | RgbAction::ThermalGradient { .. }
        | RgbAction::CircadianTemp { .. }
        | RgbAction::MatchAccentColor { .. }
        | RgbAction::Dim { .. }
        | RgbAction::Sequence { .. }
        | RgbAction::AudioReactive { .. } => Vec::new(),
        RgbAction::SetMode {
            mode_name,
            hex,
            percent,
            ..
        } => {
            let mut args = vec!["-m".to_string(), mode_name.clone()];
            if let Some(h) = hex.as_deref().filter(|s| !s.trim().is_empty()) {
                args.push("-c".to_string());
                args.push(format_scaled_hex(h, *percent));
            }
            args
        }
        RgbAction::LoadProfile { name } => vec!["-p".to_string(), name.clone()],
    }
}

