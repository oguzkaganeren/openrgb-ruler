use super::*;

// ── Mode Selection & Application ─────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SdkMode {
    pub(super) name: String,
    pub(super) value: i32,
    pub(super) flags: u32,
    pub(super) speed_min: u32,
    pub(super) speed_max: u32,
    pub(super) brightness_min: u32,
    pub(super) brightness_max: u32,
    pub(super) colors_min: u32,
    pub(super) colors_max: u32,
    pub(super) speed: u32,
    pub(super) brightness: u32,
    pub(super) direction: u32,
    pub(super) color_mode: u32,
    pub(super) colors: Vec<[u8; 4]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SdkZone {
    pub(super) name: String,
    pub(super) leds_min: u32,
    pub(super) leds_max: u32,
    pub(super) leds_count: u32,
}

#[derive(Clone, Debug)]
pub(super) struct SdkController {
    pub(super) name: String,
    pub(super) active_mode: i32,
    pub(super) modes: Vec<SdkMode>,
    pub(super) zones: Vec<SdkZone>,
    pub(super) num_leds: usize,
    pub(super) led_colors: Vec<[u8; 4]>,
}

impl SdkController {
    pub(super) fn into_rgb_device(self, id: u32) -> RgbDevice {
        let mut offset = 0usize;
        let zones = self
            .zones
            .into_iter()
            .enumerate()
            .map(|(z_idx, z)| {
                let count = z.leds_count as usize;
                let current_hex = if count > 0 && offset < self.led_colors.len() {
                    let end = (offset + count).min(self.led_colors.len());
                    let slice = &self.led_colors[offset..end];
                    let rep = slice
                        .iter()
                        .copied()
                        .find(|c| c[0] != 0 || c[1] != 0 || c[2] != 0)
                        .or_else(|| slice.first().copied());
                    rep.map(|[r, g, b, _]| format_rgb_hex(r, g, b))
                } else {
                    None
                };
                offset = offset.saturating_add(count);
                RgbZone {
                    id: z_idx as u32,
                    name: z.name,
                    leds_count: z.leds_count,
                    leds_min: z.leds_min,
                    leds_max: z.leds_max,
                    current_hex,
                }
            })
            .collect();

        RgbDevice {
            id,
            name: self.name,
            zones,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectedMode {
    NativeOff(usize),
    Color(usize),
}

pub(super) fn mode_supports_color(mode: &SdkMode) -> bool {
    (mode.flags & (MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_MODE_SPECIFIC_COLOR)) != 0
}

pub(super) fn mode_supports_per_led(mode: &SdkMode) -> bool {
    (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0
}

pub(super) fn select_mode_for_color(ctrl: &SdkController) -> Option<usize> {
    let find_named = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_color(m))
    };

    // Prefer Static (hardware-backed solid color) -> Direct (instant per-LED) -> Custom -> active -> any color-capable mode
    if let Some(idx) = find_named("Static") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Custom") {
        return Some(idx);
    }
    if let Ok(active) = usize::try_from(ctrl.active_mode)
        && ctrl.modes.get(active).is_some_and(mode_supports_color) {
            return Some(active);
        }
    if let Some(idx) = ctrl.modes.iter().position(mode_supports_per_led) {
        return Some(idx);
    }
    ctrl.modes
        .iter()
        .position(|m| (m.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0)
}

/// Prefer a mode that supports per-LED colors so individual RGB headers/zones
/// can each have their own independent color.
pub(super) fn select_mode_for_per_led_color(ctrl: &SdkController) -> Option<usize> {
    let find_named = |target: &str| {
        ctrl.modes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(target) && mode_supports_per_led(m))
    };

    if let Some(idx) = find_named("Static") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Direct") {
        return Some(idx);
    }
    if let Some(idx) = find_named("Custom") {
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

pub(super) fn select_mode_for_off(ctrl: &SdkController) -> Option<SelectedMode> {
    if let Some(idx) = ctrl
        .modes
        .iter()
        .position(|m| m.name.eq_ignore_ascii_case("Off"))
    {
        return Some(SelectedMode::NativeOff(idx));
    }
    select_mode_for_color(ctrl).map(SelectedMode::Color)
}

pub(super) fn apply_turn_off(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    match select_mode_for_off(ctrl) {
        Some(SelectedMode::NativeOff(idx)) => {
            let mode = &ctrl.modes[idx];
            client.update_mode(device_id, idx as i32, mode)?;
            if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 && ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [0, 0, 0, 0])?;
            }
            Ok(())
        }
        Some(SelectedMode::Color(idx)) => {
            apply_color_with_mode(client, device_id, ctrl, idx, 0, 0, 0, false, force_mode_update)
        }
        None => {
            if ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [0, 0, 0, 0])?;
            }
            Ok(())
        }
    }
}

pub(super) fn apply_set_color(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    r: u8,
    g: u8,
    b: u8,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    match select_mode_for_color(ctrl) {
        Some(idx) => {
            apply_color_with_mode(client, device_id, ctrl, idx, r, g, b, true, force_mode_update)
        }
        None => {
            if ctrl.num_leds > 0 {
                client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_zone_color(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    zone_id: u32,
    r: u8,
    g: u8,
    b: u8,
    ensure_nonzero_brightness: bool,
    force_mode_update: bool,
    error_on_zero_leds: bool,
    mode_already_synced: &mut bool,
) -> Result<(), SdkError> {
    let Some(zone) = ctrl.zones.get(zone_id as usize) else {
        return Err(SdkError::Logical(format!(
            "Zone #{zone_id} not found on device #{device_id} \"{}\" (has {} zone(s))",
            ctrl.name,
            ctrl.zones.len()
        )));
    };

    if zone.leds_count == 0 {
        if error_on_zero_leds {
            return Err(SdkError::Logical(format!(
                "Zone \"{}\" on {} has 0 LEDs configured — click \"Set Size\" on this zone to configure its LED count",
                zone.name, ctrl.name
            )));
        }
        return Ok(());
    }

    match select_mode_for_per_led_color(ctrl) {
        Some(mode_idx) => {
            let mut mode = ctrl.modes[mode_idx].clone();
            let mut brightness_adjusted = false;

            if ensure_nonzero_brightness
                && (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
                && mode.brightness == 0
                && mode.brightness_max > 0
            {
                mode.brightness = mode.brightness_max;
                brightness_adjusted = true;
            }

            if mode_supports_per_led(&mode) {
                if !*mode_already_synced {
                    let need_mode_switch = force_mode_update
                        || ctrl.active_mode != mode_idx as i32
                        || mode.color_mode != MODE_COLORS_PER_LED
                        || brightness_adjusted;
                    if need_mode_switch {
                        mode.color_mode = MODE_COLORS_PER_LED;
                        client.update_mode(device_id, mode_idx as i32, &mode)?;
                    }
                    *mode_already_synced = true;
                }
                client.update_zone_leds(device_id, zone_id, zone.leds_count as usize, [r, g, b, 0])
            } else {
                // Controller has no per-LED color support; fall back to mode-specific color.
                *mode_already_synced = true;
                apply_color_with_mode(
                    client,
                    device_id,
                    ctrl,
                    mode_idx,
                    r,
                    g,
                    b,
                    ensure_nonzero_brightness,
                    force_mode_update,
                )
            }
        }
        None => client.update_zone_leds(device_id, zone_id, zone.leds_count as usize, [r, g, b, 0]),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_color_with_mode(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: &SdkController,
    mode_idx: usize,
    r: u8,
    g: u8,
    b: u8,
    ensure_nonzero_brightness: bool,
    force_mode_update: bool,
) -> Result<(), SdkError> {
    let mut mode = ctrl.modes[mode_idx].clone();
    let mut brightness_adjusted = false;

    if ensure_nonzero_brightness
        && (mode.flags & MODE_FLAG_HAS_BRIGHTNESS) != 0
        && mode.brightness == 0
        && mode.brightness_max > 0
    {
        mode.brightness = mode.brightness_max;
        brightness_adjusted = true;
    }

    if (mode.flags & MODE_FLAG_HAS_PER_LED_COLOR) != 0 {
        let need_mode_switch = force_mode_update
            || ctrl.active_mode != mode_idx as i32
            || mode.color_mode != MODE_COLORS_PER_LED
            || brightness_adjusted;
        if need_mode_switch {
            mode.color_mode = MODE_COLORS_PER_LED;
            client.update_mode(device_id, mode_idx as i32, &mode)?;
        }
        if ctrl.num_leds > 0 {
            client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
        }
        Ok(())
    } else if (mode.flags & MODE_FLAG_HAS_MODE_SPECIFIC_COLOR) != 0 {
        mode.color_mode = MODE_COLORS_MODE_SPECIFIC;
        let mut color_count = mode.colors.len().max(mode.colors_min as usize).max(1);
        if mode.colors_max > 0 {
            color_count = color_count.min(mode.colors_max as usize);
        }
        mode.colors = vec![[r, g, b, 0]; color_count];
        client.update_mode(device_id, mode_idx as i32, &mode)
    } else {
        if force_mode_update || ctrl.active_mode != mode_idx as i32 {
            client.update_mode(device_id, mode_idx as i32, &mode)?;
        }
        if ctrl.num_leds > 0 {
            client.update_leds(device_id, ctrl.num_leds, [r, g, b, 0])?;
        }
        Ok(())
    }
}

