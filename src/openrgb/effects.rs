use super::*;

// ── Smooth Transitions, Hardware Modes & Notification Flash ──────────────────

pub(super) const FADE_STEP_INTERVAL: Duration = Duration::from_millis(40); // ~25 FPS
pub(super) const MODE_SPECIFIC_MIN_INTERVAL: Duration = Duration::from_millis(500); // max 2 Hz to protect SMBus/EEPROM

pub(super) fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let mix = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

pub(super) fn representative_controller_rgb(ctrl: &SdkController) -> (u8, u8, u8) {
    if let Some([r, g, b, _]) = ctrl.led_colors.first().copied() {
        return (r, g, b);
    }
    if let Ok(idx) = usize::try_from(ctrl.active_mode)
        && let Some(mode) = ctrl.modes.get(idx)
            && let Some([r, g, b, _]) = mode.colors.first().copied() {
                return (r, g, b);
            }
    (0, 0, 0)
}

pub(super) fn apply_fade_color_sdk(
    client: &mut SdkClient,
    device_ids: &[u32],
    target_rgb: (u8, u8, u8),
    transition_ms: u32,
    force_mode_update: bool,
    my_gen: u64,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let duration_ms = transition_ms.clamp(100, 10_000) as u64;
    let steps = (duration_ms / FADE_STEP_INTERVAL.as_millis() as u64).max(2);

    struct FadeDevice {
        id: u32,
        start_rgb: (u8, u8, u8),
        slot: FlowSlot,
        last_mode_write: Option<Instant>,
    }

    let mut devices = Vec::with_capacity(device_ids.len());
    for &id in device_ids {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let start_rgb = representative_controller_rgb(&ctrl);
        let Some(mode_idx) = select_mode_for_direct_animation(&ctrl) else {
            apply_set_color(
                client,
                id,
                &ctrl,
                target_rgb.0,
                target_rgb.1,
                target_rgb.2,
                force_mode_update,
            )?;
            continue;
        };
        let mut mode = ctrl.modes[mode_idx].clone();
        if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
            && mode.brightness_max > mode.brightness_min
            && mode.brightness != mode.brightness_max
        {
            mode.brightness = mode.brightness_max;
        }
        if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 && ctrl.num_leds > 0 {
            if force_mode_update
                || ctrl.active_mode != mode_idx as i32
                || mode.color_mode != MODE_COLORS_PER_LED
            {
                mode.color_mode = MODE_COLORS_PER_LED;
                client.update_mode(id, mode_idx as i32, &mode)?;
            }
            devices.push(FadeDevice {
                id,
                start_rgb,
                slot: FlowSlot::PerLedDevice {
                    device_id: id,
                    num_leds: ctrl.num_leds,
                },
                last_mode_write: None,
            });
        } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
            mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
            if mode.colors.is_empty() {
                mode.colors.push([start_rgb.0, start_rgb.1, start_rgb.2, 0]);
            }
            devices.push(FadeDevice {
                id,
                start_rgb,
                slot: FlowSlot::ModeSpecificDevice {
                    device_id: id,
                    mode_idx: mode_idx as i32,
                    mode_template: mode,
                },
                last_mode_write: None,
            });
        }
    }

    for step in 1..=steps {
        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            break;
        }
        let is_final = step == steps;
        let t = if is_final {
            1.0
        } else {
            smoothstep(step as f32 / steps as f32)
        };
        let now = Instant::now();
        for dev in &mut devices {
            let (r, g, b) = lerp_rgb(dev.start_rgb, target_rgb, t);
            match &dev.slot {
                FlowSlot::PerLedDevice { num_leds, .. } => {
                    client.update_leds(dev.id, *num_leds, [r, g, b, 0])?;
                }
                FlowSlot::ModeSpecificDevice {
                    mode_idx,
                    mode_template,
                    ..
                } => {
                    let allow = is_final
                        || dev
                            .last_mode_write
                            .is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(250));
                    if allow {
                        let mut mode = mode_template.clone();
                        mode.colors.fill([r, g, b, 0]);
                        client.update_mode(dev.id, *mode_idx, &mode)?;
                        dev.last_mode_write = Some(now);
                    }
                }
                FlowSlot::PerLedZone { .. } => {}
            }
        }
        client.flush()?;
        if !is_final {
            thread::sleep(FADE_STEP_INTERVAL);
        }
    }
    Ok(())
}

pub(super) fn apply_hardware_mode_sdk(
    client: &mut SdkClient,
    device_ids: &[u32],
    mode_name: &str,
    hex: Option<&str>,
    percent: u8,
    speed: Option<u8>,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let requested = mode_name.trim();
    if requested.is_empty() {
        return Err(SdkError::Logical("Mode name cannot be empty".into()));
    }
    let parsed_rgb = match hex.map(str::trim).filter(|s| !s.is_empty()) {
        Some(h) => {
            let (r, g, b) = parse_hex_rgb(h)
                .ok_or_else(|| SdkError::Logical(format!("Invalid hex color: {h}")))?;
            Some(if percent >= 100 {
                (r, g, b)
            } else {
                scale_rgb_brightness(r, g, b, percent)
            })
        }
        None => None,
    };

    let mut applied = 0usize;
    for &id in device_ids {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let mode_idx = ctrl
            .modes
            .iter()
            .position(|m| m.name.trim().eq_ignore_ascii_case(requested))
            .or_else(|| {
                let req_lower = requested.to_ascii_lowercase();
                ctrl.modes
                    .iter()
                    .position(|m| m.name.to_ascii_lowercase().contains(&req_lower))
            });
        let Some(mode_idx) = mode_idx else {
            continue;
        };
        let mut mode = ctrl.modes[mode_idx].clone();
        if let Some(spd) = speed
            && (mode.flags & MODE_FLAG_HAS_SPEED) != 0 {
                mode.speed = map_percent_to_range(spd, mode.speed_min, mode.speed_max);
            }
        if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0 {
            mode.brightness =
                map_percent_to_range(percent, mode.brightness_min, mode.brightness_max);
        }
        if let Some((r, g, b)) = parsed_rgb
            && (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let min_len = (mode.colors_min as usize).max(1);
                if mode.colors.len() < min_len {
                    mode.colors.resize(min_len, [r, g, b, 0]);
                } else {
                    mode.colors.fill([r, g, b, 0]);
                }
            }
        client.update_mode(id, mode_idx as i32, &mode)?;
        if let Some((r, g, b)) = parsed_rgb
            && (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0
                && mode.color_mode == MODE_COLORS_PER_LED
                && ctrl.num_leds > 0
            {
                client.update_leds(id, ctrl.num_leds, [r, g, b, 0])?;
            }
        applied += 1;
    }

    if applied == 0 && !device_ids.is_empty() {
        return Err(SdkError::Logical(format!(
            "No targeted device supports mode \"{requested}\""
        )));
    }
    client.flush()?;
    Ok(())
}

pub(super) fn apply_flash_sdk(
    client: &mut SdkClient,
    resolved: &ResolvedTargets,
    rgb: (u8, u8, u8),
    count: u8,
    duration_ms: u32,
    my_gen: u64,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let pre_snapshot = capture_all_snapshots_sdk(client)?;
    let pulses = count.clamp(1, 10) as usize;
    let half_ms = (duration_ms.clamp(150, 3000) / 2).max(60) as u64;
    let mut controllers: Vec<(u32, SdkController)> = Vec::new();
    for &id in &resolved.whole_devices {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        controllers.push((id, ctrl));
    }

    let mut interrupted = false;
    for _ in 0..pulses {
        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            interrupted = true;
            break;
        }
        for (id, ctrl) in &controllers {
            apply_set_color(client, *id, ctrl, rgb.0, rgb.1, rgb.2, false)?;
        }
        client.flush()?;
        thread::sleep(Duration::from_millis(half_ms));

        if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
            interrupted = true;
            break;
        }
        for (id, ctrl) in &controllers {
            apply_turn_off(client, *id, ctrl, false)?;
        }
        client.flush()?;
        thread::sleep(Duration::from_millis(half_ms));
    }

    if !interrupted {
        restore_snapshots_sdk(client, &pre_snapshot)?;
    }
    Ok(())
}

// ── Smooth Wallpaper Color Flow Animator ──────────────────────────────────────

pub(super) const FLOW_ZONE_PHASE_OFFSET: f32 = 0.35;

#[derive(Clone, Debug)]
pub(super) enum FlowSlot {
    PerLedDevice {
        device_id: u32,
        num_leds: usize,
    },
    PerLedZone {
        device_id: u32,
        zone_id: u32,
        num_leds: usize,
    },
    ModeSpecificDevice {
        device_id: u32,
        mode_idx: i32,
        mode_template: SdkMode,
    },
}

pub(super) fn build_flow_keyframes(palette: &WallpaperPalette, percent: u8) -> Vec<(u8, u8, u8)> {
    let mut keys: Vec<(u8, u8, u8)> = palette
        .colors
        .iter()
        .map(|h| scale_hex_rgb(h, percent))
        .collect();
    if keys.is_empty() {
        keys.push(scale_hex_rgb(&palette.vibrant, percent));
    }
    if keys.len() == 1 {
        // Generate a subtle breathing/harmonizing transition loop for single-color wallpapers.
        let (r, g, b) = keys[0];
        let lift = |c: u8| ((c as f32 * 1.18).min(255.0)) as u8;
        let dim = |c: u8| ((c as f32 * 0.52).max(0.0)) as u8;
        keys.push((lift(r), lift(g), lift(b)));
        keys.push((dim(r), dim(g), dim(b)));
    }
    keys
}

/// Smoothly sample an RGB color along a cyclic keyframe list using cosine easing.
pub(super) fn sample_flow_color(keyframes: &[(u8, u8, u8)], phase: f32) -> (u8, u8, u8) {
    let n = keyframes.len();
    if n == 0 {
        return (0, 0, 0);
    }
    if n == 1 {
        return keyframes[0];
    }
    let wrapped = phase.rem_euclid(n as f32);
    let idx = (wrapped.floor() as usize) % n;
    let next = (idx + 1) % n;
    let frac = wrapped - wrapped.floor();
    let ease = 0.5 - 0.5 * (std::f32::consts::PI * frac).cos();

    let (r0, g0, b0) = keyframes[idx];
    let (r1, g1, b1) = keyframes[next];
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * ease).round().clamp(0.0, 255.0) as u8;
    (lerp(r0, r1), lerp(g0, g1), lerp(b0, b1))
}

/// Prefer `Direct` mode for smooth real-time LED transitions (avoids flash/NVRAM writes on boards
/// that persist `Static`), falling back to `Custom`, `Static`, or any color-capable mode.
pub(super) fn select_mode_for_direct_animation(ctrl: &SdkController) -> Option<usize> {
    let find_named_per_led = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_per_led(m))
    };

    if let Some(idx) = find_named_per_led("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named_per_led("Custom") {
        return Some(idx);
    }
    if let Some(idx) = find_named_per_led("Static") {
        return Some(idx);
    }
    if let Ok(active) = usize::try_from(ctrl.active_mode)
        && ctrl.modes.get(active).is_some_and(mode_supports_per_led) {
            return Some(active);
        }
    if let Some(idx) = ctrl.modes.iter().position(mode_supports_per_led) {
        return Some(idx);
    }
    select_mode_for_color(ctrl)
}

pub(super) fn prepare_flow_slots_sdk(
    client: &mut SdkClient,
    target: &DeviceTarget,
    keyframes: &[(u8, u8, u8)],
    force_mode_update: bool,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<Vec<FlowSlot>, SdkError> {
    let resolved = resolve_targets(client, target)?;
    let mut slots: Vec<FlowSlot> = Vec::new();

    for id in resolved.whole_devices {
        let ctrl = client.request_controller_data(id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
        let mode_idx = select_mode_for_direct_animation(&ctrl);
        let can_per_led = mode_idx.is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

        if let Some(mi) = mode_idx {
            let mut mode = ctrl.modes[mi].clone();
            let mut brightness_adjusted = false;
            if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }
            if can_per_led {
                let need_switch = force_mode_update
                    || ctrl.active_mode != mi as i32
                    || mode.color_mode != MODE_COLORS_PER_LED
                    || brightness_adjusted;
                if need_switch {
                    mode.color_mode = MODE_COLORS_PER_LED;
                    client.update_mode(id, mi as i32, &mode)?;
                }
                let active_zones: Vec<(u32, usize)> = ctrl
                    .zones
                    .iter()
                    .enumerate()
                    .filter(|(_, z)| z.leds_count > 0)
                    .map(|(zi, z)| (zi as u32, z.leds_count as usize))
                    .collect();
                if active_zones.len() > 1 {
                    for (zid, count) in active_zones {
                        slots.push(FlowSlot::PerLedZone {
                            device_id: id,
                            zone_id: zid,
                            num_leds: count,
                        });
                    }
                } else if ctrl.num_leds > 0 {
                    slots.push(FlowSlot::PerLedDevice {
                        device_id: id,
                        num_leds: ctrl.num_leds,
                    });
                }
            } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
                if mode.colors_max > 0 {
                    color_count = color_count.min(mode.colors_max as usize);
                }
                mode.colors = vec![[0, 0, 0, 0]; color_count];
                slots.push(FlowSlot::ModeSpecificDevice {
                    device_id: id,
                    mode_idx: mi as i32,
                    mode_template: mode,
                });
            }
        } else if ctrl.num_leds > 0 {
            slots.push(FlowSlot::PerLedDevice {
                device_id: id,
                num_leds: ctrl.num_leds,
            });
        }
    }

    for (dev_id, zone_ids) in resolved.device_zones {
        let ctrl = client.request_controller_data(dev_id)?;
        let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
        let mode_idx = select_mode_for_direct_animation(&ctrl);
        let can_per_led = mode_idx.is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

        if let Some(mi) = mode_idx {
            let mut mode = ctrl.modes[mi].clone();
            let mut brightness_adjusted = false;
            if (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }
            if can_per_led {
                let need_switch = force_mode_update
                    || ctrl.active_mode != mi as i32
                    || mode.color_mode != MODE_COLORS_PER_LED
                    || brightness_adjusted;
                if need_switch {
                    mode.color_mode = MODE_COLORS_PER_LED;
                    client.update_mode(dev_id, mi as i32, &mode)?;
                }
                for zid in zone_ids {
                    if let Some(z) = ctrl.zones.get(zid as usize)
                        && z.leds_count > 0 {
                            slots.push(FlowSlot::PerLedZone {
                                device_id: dev_id,
                                zone_id: zid,
                                num_leds: z.leds_count as usize,
                            });
                        }
                }
            } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
                mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
                let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
                if mode.colors_max > 0 {
                    color_count = color_count.min(mode.colors_max as usize);
                }
                mode.colors = vec![[0, 0, 0, 0]; color_count];
                slots.push(FlowSlot::ModeSpecificDevice {
                    device_id: dev_id,
                    mode_idx: mi as i32,
                    mode_template: mode,
                });
            }
        }
    }

    // Apply initial frame immediately so the user sees instant feedback.
    let mut initial_state = vec![(None, None); slots.len()];
    render_flow_frame_sdk(client, &slots, keyframes, 0.0, &mut initial_state)?;
    Ok(slots)
}

pub(super) type ModeSpecificState = (Option<Instant>, Option<(u8, u8, u8)>);

pub(super) fn render_flow_frame_sdk(
    client: &mut SdkClient,
    slots: &[FlowSlot],
    keyframes: &[(u8, u8, u8)],
    base_phase: f32,
    mode_specific_state: &mut [ModeSpecificState],
) -> Result<(), SdkError> {
    let now = Instant::now();
    let mut wrote_any = false;
    for (slot_idx, slot) in slots.iter().enumerate() {
        let phase = base_phase + (slot_idx as f32) * FLOW_ZONE_PHASE_OFFSET;
        let (r, g, b) = sample_flow_color(keyframes, phase);
        match slot {
            FlowSlot::PerLedDevice {
                device_id,
                num_leds,
            } => {
                client.update_leds(*device_id, *num_leds, [r, g, b, 0])?;
                wrote_any = true;
            }
            FlowSlot::PerLedZone {
                device_id,
                zone_id,
                num_leds,
            } => {
                client.update_zone_leds(*device_id, *zone_id, *num_leds, [r, g, b, 0])?;
                wrote_any = true;
            }
            FlowSlot::ModeSpecificDevice {
                device_id,
                mode_idx,
                mode_template,
            } => {
                // Throttle ModeSpecific UPDATE_MODE calls to <= 2 Hz and skip unchanged colors
                // to protect sensitive SMBus/EEPROM motherboard & RAM controllers.
                if let Some((last_time, last_rgb)) = mode_specific_state.get_mut(slot_idx) {
                    let too_soon = last_time
                        .is_some_and(|t| now.duration_since(t) < MODE_SPECIFIC_MIN_INTERVAL);
                    if too_soon || *last_rgb == Some((r, g, b)) {
                        continue;
                    }
                    *last_time = Some(now);
                    *last_rgb = Some((r, g, b));
                }
                let mut mode = mode_template.clone();
                mode.colors.fill([r, g, b, 0]);
                client.update_mode(*device_id, *mode_idx, &mode)?;
                wrote_any = true;
            }
        }
    }
    if wrote_any {
        client.flush()?;
    }
    Ok(())
}

pub(super) fn build_breathe_keyframes(rgb: (u8, u8, u8)) -> Vec<(u8, u8, u8)> {
    // 4-step smooth sinusoidal pulse (low → mid → peak → mid) looping seamlessly.
    let scale = |factor: f32| {
        (
            (rgb.0 as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (rgb.1 as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (rgb.2 as f32 * factor).round().clamp(0.0, 255.0) as u8,
        )
    };
    vec![scale(0.08), scale(0.50), rgb, scale(0.50)]
}

pub(super) fn start_breathe_effect(
    hex: &str,
    percent: u8,
    period_ms: u32,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    let (r, g, b) = parse_hex_rgb(hex).ok_or_else(|| format!("Invalid hex color: {hex}"))?;
    let peak_rgb = if percent >= 100 {
        (r, g, b)
    } else {
        scale_rgb_brightness(r, g, b, percent)
    };
    let keyframes = build_breathe_keyframes(peak_rgb);
    let step_ms = (period_ms.clamp(800, 15_000) / keyframes.len() as u32).max(200);
    let fallback = RgbAction::SetColor {
        hex: hex.to_string(),
        percent,
        transition_ms: 0,
    };
    start_keyframe_flow(keyframes, step_ms, 20, target, force_mode_update, fallback)
}

pub(super) fn start_gradient_wave(
    hex_a: &str,
    hex_b: &str,
    percent: u8,
    period_ms: u32,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    let (ra, ga, ba) = parse_hex_rgb(hex_a).ok_or_else(|| format!("Invalid hex color: {hex_a}"))?;
    let (rb, gb, bb) = parse_hex_rgb(hex_b).ok_or_else(|| format!("Invalid hex color: {hex_b}"))?;
    let a = if percent >= 100 {
        (ra, ga, ba)
    } else {
        scale_rgb_brightness(ra, ga, ba, percent)
    };
    let b = if percent >= 100 {
        (rb, gb, bb)
    } else {
        scale_rgb_brightness(rb, gb, bb, percent)
    };
    let mid = lerp_rgb(a, b, 0.5);
    let keyframes = vec![a, mid, b, mid];
    let step_ms = (period_ms.clamp(800, 30_000) / keyframes.len() as u32).max(200);
    let fallback = RgbAction::SetColor {
        hex: hex_a.to_string(),
        percent,
        transition_ms: 0,
    };
    start_keyframe_flow(keyframes, step_ms, 20, target, force_mode_update, fallback)
}

/// Map battery percentage (`0..=100`) to a red → amber → green RGB color.
pub fn battery_percent_to_rgb(battery_pct: u8) -> (u8, u8, u8) {
    let p = battery_pct.min(100) as f32 / 100.0;
    let red = (239, 68, 68);
    let amber = (245, 158, 11);
    let green = (34, 197, 94);
    if p <= 0.5 {
        lerp_rgb(red, amber, p * 2.0)
    } else {
        lerp_rgb(amber, green, (p - 0.5) * 2.0)
    }
}

pub(super) fn read_system_battery_percent() -> Option<u8> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("BAT") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(entry.path().join("capacity"))
            && let Ok(val) = raw.trim().parse::<u8>()
        {
            return Some(val.min(100));
        }
    }
    None
}

/// Read the highest temperature in °C from `/sys/class/hwmon/hwmon*/temp*_input`.
pub(super) fn read_max_hwmon_temp_c() -> Option<f32> {
    let entries = std::fs::read_dir("/sys/class/hwmon").ok()?;
    let mut max_temp: Option<f32> = None;
    for entry in entries.flatten() {
        let Ok(files) = std::fs::read_dir(entry.path()) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("temp") && name.ends_with("_input")) {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(file.path())
                && let Ok(milli) = raw.trim().parse::<i64>()
            {
                let c = milli as f32 / 1000.0;
                if (0.0..=150.0).contains(&c) {
                    max_temp = Some(max_temp.map_or(c, |m| m.max(c)));
                }
            }
        }
    }
    max_temp
}

/// Lightweight audio-level reactive RGB loop using `parec` (PipeWire/PulseAudio).
/// Reads raw 16-bit mono PCM chunks from the default monitor sink and maps RMS energy to color/brightness.
pub(super) fn start_audio_reactive(
    percent: u8,
    interval_ms: u32,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    if !crate::util::has_binary("parec") {
        return Err(
            "Audio Reactive requires `parec` (pulseaudio-utils / pipewire-pulse) in PATH.".into(),
        );
    }
    let my_gen = FLOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let interval = Duration::from_millis(interval_ms.clamp(50, 2000) as u64);
    let target_owned = target.clone();
    let max_pct = percent.clamp(1, 100);

    thread::spawn(move || {
        let mut child = match std::process::Command::new("parec")
            .args([
                "--format=s16le",
                "--rate=16000",
                "--channels=1",
                "--latency-msec=80",
                "--device=@DEFAULT_MONITOR@",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                log::warn!("Audio Reactive failed to start parec: {e}");
                return;
            }
        };
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        FLOW_ACTIVE.store(true, Ordering::SeqCst);
        let mut buf = [0u8; 2048];
        let mut first = true;
        while FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
            let Ok(n) = stdout.read(&mut buf) else { break };
            if n < 2 {
                break;
            }
            let mut sum_sq = 0.0_f64;
            let samples = n / 2;
            for chunk in buf[..samples * 2].as_chunks::<2>().0 {
                let s = i16::from_le_bytes(*chunk) as f64 / 32768.0;
                sum_sq += s * s;
            }
            let rms = (sum_sq / samples as f64).sqrt();
            let level = (rms * 3.5).clamp(0.05, 1.0) as f32;
            let base = if level < 0.5 {
                lerp_rgb((34, 211, 238), (168, 85, 247), level * 2.0)
            } else {
                lerp_rgb((168, 85, 247), (244, 63, 94), (level - 0.5) * 2.0)
            };
            let brightness = (level * max_pct as f32).round().clamp(5.0, 100.0) as u8;
            let (r, g, b) = scale_rgb_brightness(base.0, base.1, base.2, brightness);
            let action = RgbAction::SetColor {
                hex: format_rgb_hex(r, g, b),
                percent: 100,
                transition_ms: 0,
            };
            if let Ok(mut guard) = backend().lock() {
                let _ = guard.execute_action_sdk(&action, &target_owned, first && force_mode_update);
                first = false;
            }
            thread::sleep(interval);
        }
        let _ = child.kill();
        let _ = child.wait();
        if FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
            FLOW_ACTIVE.store(false, Ordering::SeqCst);
        }
    });
    Ok(())
}

/// Parse binary P6 PPM bytes and return the average `(R, G, B)` color.
pub(super) fn average_rgb_from_ppm(bytes: &[u8]) -> Option<(u8, u8, u8)> {
    if !bytes.starts_with(b"P6") {
        return None;
    }
    let mut idx = 2usize;
    let mut tokens = Vec::with_capacity(3);
    while tokens.len() < 3 && idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx < bytes.len() && bytes[idx] == b'#' {
            while idx < bytes.len() && bytes[idx] != b'\n' {
                idx += 1;
            }
            continue;
        }
        let start = idx;
        while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx > start {
            let tok = std::str::from_utf8(&bytes[start..idx]).ok()?;
            tokens.push(tok.parse::<usize>().ok()?);
        }
    }
    if tokens.len() < 3 || idx >= bytes.len() {
        return None;
    }
    // Single whitespace byte separates header from binary pixel data.
    idx += 1;
    let pixels = &bytes[idx..];
    if pixels.len() < 3 {
        return None;
    }
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    // Sample sparsely for huge screenshots so CPU cost stays negligible.
    let total_px = pixels.len() / 3;
    let stride = (total_px / 256).max(1);
    let mut px = 0usize;
    while px < total_px {
        let off = px * 3;
        sum_r += pixels[off] as u64;
        sum_g += pixels[off + 1] as u64;
        sum_b += pixels[off + 2] as u64;
        count += 1;
        px += stride;
    }
    if count == 0 {
        return None;
    }
    Some((
        (sum_r / count) as u8,
        (sum_g / count) as u8,
        (sum_b / count) as u8,
    ))
}

fn capture_screen_average_rgb() -> Result<(u8, u8, u8), String> {
    if crate::util::has_binary("grim") {
        let out = std::process::Command::new("grim")
            .args(["-t", "ppm", "-"])
            .output()
            .map_err(|e| format!("Failed to run grim: {e}"))?;
        if out.status.success()
            && let Some(rgb) = average_rgb_from_ppm(&out.stdout)
        {
            return Ok(rgb);
        }
    }
    if crate::util::has_binary("import") {
        let out = std::process::Command::new("import")
            .args(["-window", "root", "-resize", "16x16", "ppm:-"])
            .output()
            .map_err(|e| format!("Failed to run import: {e}"))?;
        if out.status.success()
            && let Some(rgb) = average_rgb_from_ppm(&out.stdout)
        {
            return Ok(rgb);
        }
    }
    Err("Ambient Sync requires `grim` (Wayland) or ImageMagick `import` (X11) in PATH.".into())
}

pub(super) fn start_ambient_sync(
    percent: u8,
    interval_ms: u32,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    // Verify capture works before spawning the background loop.
    let initial = capture_screen_average_rgb()?;
    let my_gen = FLOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let interval = Duration::from_millis(interval_ms.clamp(400, 10_000) as u64);
    let target_owned = target.clone();

    let apply_rgb = move |rgb: (u8, u8, u8), force: bool| -> Result<(), String> {
        let scaled = if percent >= 100 {
            rgb
        } else {
            scale_rgb_brightness(rgb.0, rgb.1, rgb.2, percent)
        };
        let hex = format_rgb_hex(scaled.0, scaled.1, scaled.2);
        let action = RgbAction::SetColor {
            hex,
            percent: 100,
            transition_ms: 0,
        };
        let mut guard = backend()
            .lock()
            .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
        guard
            .execute_action_sdk(&action, &target_owned, force)
            .map_err(BackendError::into_message)
    };

    apply_rgb(initial, force_mode_update)?;
    FLOW_ACTIVE.store(true, Ordering::SeqCst);

    let _ = thread::Builder::new()
        .name("openrgb-ambient".to_string())
        .spawn(move || {
            while FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
                thread::sleep(interval);
                if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                if let Ok(rgb) = capture_screen_average_rgb()
                    && FLOW_GENERATION.load(Ordering::SeqCst) == my_gen
                {
                    let _ = apply_rgb(rgb, false);
                }
            }
            if FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
                FLOW_ACTIVE.store(false, Ordering::SeqCst);
            }
        });

    Ok(())
}

pub(super) fn start_wallpaper_flow(
    percent: u8,
    flow_speed_ms: u32,
    flow_fps: u8,
    target: &DeviceTarget,
    force_mode_update: bool,
) -> Result<(), String> {
    let palette = wallpaper::current_wallpaper_palette()?;
    let keyframes = build_flow_keyframes(&palette, percent);
    let fallback = RgbAction::MatchWallpaper {
        mode: WallpaperColorMode::Palette,
        percent,
        flow_speed_ms,
        flow_fps,
    };
    start_keyframe_flow(
        keyframes,
        flow_speed_ms,
        flow_fps,
        target,
        force_mode_update,
        fallback,
    )
}

fn start_keyframe_flow(
    keyframes: Vec<(u8, u8, u8)>,
    flow_speed_ms: u32,
    flow_fps: u8,
    target: &DeviceTarget,
    force_mode_update: bool,
    cli_fallback: RgbAction,
) -> Result<(), String> {
    let my_gen = FLOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let saved_sizes = config::load_zone_sizes();
    let fps = flow_fps.clamp(1, 60) as u64;
    let frame_interval = Duration::from_millis((1000 / fps).max(16));
    let seconds_per_color = flow_speed_ms.clamp(200, 30_000) as f32 / 1000.0;

    let slots = {
        let mut guard = backend()
            .lock()
            .map_err(|_| "OpenRGB backend lock poisoned".to_string())?;
        let mut flow_snapshot: Option<Vec<ControllerSnapshot>> = None;
        let flow_res = guard.with_reconnect(|client| {
            if flow_snapshot.is_none()
                && let Ok(snaps) = capture_all_snapshots_sdk(client) {
                    flow_snapshot = Some(snaps);
                }
            prepare_flow_slots_sdk(client, target, &keyframes, force_mode_update, &saved_sizes)
        });
        if flow_res.is_ok()
            && let Some(snaps) = flow_snapshot {
                guard.last_snapshot = Some(snaps);
            }
        match flow_res {
            Ok(slots) => slots,
            Err(BackendError::Unavailable(sdk_err)) if has_openrgb_binary() => {
                // Fallback to static action via CLI when SDK is unavailable.
                return execute_action_cli(&cli_fallback, target)
                    .map_err(|cli_err| format!("{cli_err} ({sdk_err})"));
            }
            Err(err) => return Err(err.into_message()),
        }
    };

    if slots.is_empty() {
        return Ok(());
    }

    FLOW_ACTIVE.store(true, Ordering::SeqCst);
    let _ = thread::Builder::new()
        .name("openrgb-flow".to_string())
        .spawn(move || {
            let start = Instant::now();
            let mut mode_specific_state = vec![(None, None); slots.len()];
            loop {
                thread::sleep(frame_interval);
                if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let elapsed = start.elapsed().as_secs_f32();
                let base_phase = elapsed / seconds_per_color;

                let frame_res = {
                    let Ok(mut guard) = backend().lock() else {
                        break;
                    };
                    if FLOW_GENERATION.load(Ordering::SeqCst) != my_gen {
                        break;
                    }
                    guard.with_reconnect(|client| {
                        render_flow_frame_sdk(
                            client,
                            &slots,
                            &keyframes,
                            base_phase,
                            &mut mode_specific_state,
                        )
                    })
                };

                if frame_res.is_err() {
                    break;
                }
            }
            if FLOW_GENERATION.load(Ordering::SeqCst) == my_gen {
                FLOW_ACTIVE.store(false, Ordering::SeqCst);
            }
        });

    Ok(())
}

