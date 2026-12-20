use super::*;

pub(super) fn scale_hex_rgb(hex: &str, percent: u8) -> (u8, u8, u8) {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((99, 102, 241));
    if percent >= 100 {
        (r, g, b)
    } else {
        scale_rgb_brightness(r, g, b, percent)
    }
}

pub(super) fn apply_wallpaper_palette_sdk(
    client: &mut SdkClient,
    palette: &WallpaperPalette,
    mode: WallpaperColorMode,
    percent: u8,
    target: &DeviceTarget,
    force_mode_update: bool,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<(), SdkError> {
    let resolved = resolve_targets(client, target)?;

    match mode {
        WallpaperColorMode::Vibrant | WallpaperColorMode::Dominant => {
            let (r, g, b) = scale_hex_rgb(palette.color_for_mode(mode), percent);
            for id in resolved.whole_devices {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
                apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
            }
            let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
            for (dev_id, zone_ids) in resolved.device_zones {
                let ctrl = client.request_controller_data(dev_id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
                let mut mode_synced = false;
                for zone_id in zone_ids {
                    apply_zone_color(
                        client,
                        dev_id,
                        &ctrl,
                        zone_id,
                        r,
                        g,
                        b,
                        true,
                        force_mode_update,
                        single_zone_only,
                        &mut mode_synced,
                    )?;
                }
            }
        }
        WallpaperColorMode::Palette | WallpaperColorMode::Flow => {
            let scaled_colors: Vec<(u8, u8, u8)> = if palette.colors.is_empty() {
                vec![scale_hex_rgb(&palette.vibrant, percent)]
            } else {
                palette
                    .colors
                    .iter()
                    .map(|hex| scale_hex_rgb(hex, percent))
                    .collect()
            };
            let mut color_idx = 0usize;
            let mut next_rgb = || {
                let c = scaled_colors[color_idx % scaled_colors.len()];
                color_idx += 1;
                c
            };

            for id in resolved.whole_devices {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, saved_sizes)?;
                let active_zones: Vec<u32> = ctrl
                    .zones
                    .iter()
                    .enumerate()
                    .filter(|(_, z)| z.leds_count > 0)
                    .map(|(zi, _)| zi as u32)
                    .collect();
                let can_per_zone = active_zones.len() > 1
                    && select_mode_for_per_led_color(&ctrl)
                        .is_some_and(|mi| mode_supports_per_led(&ctrl.modes[mi]));

                if can_per_zone {
                    let mut mode_synced = false;
                    for zone_id in active_zones {
                        let (r, g, b) = next_rgb();
                        apply_zone_color(
                            client,
                            id,
                            &ctrl,
                            zone_id,
                            r,
                            g,
                            b,
                            true,
                            force_mode_update,
                            false,
                            &mut mode_synced,
                        )?;
                    }
                } else {
                    let (r, g, b) = next_rgb();
                    apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
                }
            }

            let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
            for (dev_id, zone_ids) in resolved.device_zones {
                let ctrl = client.request_controller_data(dev_id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, saved_sizes)?;
                let mut mode_synced = false;
                for zone_id in zone_ids {
                    let (r, g, b) = next_rgb();
                    apply_zone_color(
                        client,
                        dev_id,
                        &ctrl,
                        zone_id,
                        r,
                        g,
                        b,
                        true,
                        force_mode_update,
                        single_zone_only,
                        &mut mode_synced,
                    )?;
                }
            }
        }
    }

    client.flush()?;
    Ok(())
}

/// If the controller has any resizable zone currently at 0 LEDs whose size was saved in
/// `zone_sizes.json`, automatically send `PKT_RESIZE_ZONE` and re-read controller data.
pub(super) fn maybe_restore_saved_zone_sizes(
    client: &mut SdkClient,
    device_id: u32,
    ctrl: SdkController,
    saved_sizes: &BTreeMap<String, u32>,
) -> Result<SdkController, SdkError> {
    if saved_sizes.is_empty() {
        return Ok(ctrl);
    }
    let mut resized = false;
    for (z_idx, z) in ctrl.zones.iter().enumerate() {
        if z.leds_count == 0 && z.leds_max > z.leds_min {
            let key = config::zone_size_key(&ctrl.name, &z.name);
            if let Some(&saved) = saved_sizes.get(&key)
                && saved > 0 && saved >= z.leds_min && saved <= z.leds_max {
                    client.resize_zone(device_id, z_idx as u32, saved)?;
                    resized = true;
                }
        }
    }
    if resized {
        client.flush()?;
        client.request_controller_data(device_id)
    } else {
        Ok(ctrl)
    }
}

/// Wait briefly after spawning a brand-new `openrgb --server` so hardware detection
/// registers the RGB controllers before we return the initial device list or run an action.
pub(super) fn wait_for_initial_devices(client: &mut SdkClient) {
    let start = Instant::now();
    let max_wait_zero = Duration::from_secs(4);
    let settle_window = Duration::from_millis(350);

    let mut last_count = 0u32;
    let mut last_change = Instant::now();

    loop {
        let count = match client.request_controller_count() {
            Ok(c) => c,
            Err(_) => return,
        };

        if count != last_count {
            last_count = count;
            last_change = Instant::now();
        }

        if count > 0 && last_change.elapsed() >= settle_window {
            return;
        }
        if count == 0 && start.elapsed() >= max_wait_zero {
            return;
        }
        if start.elapsed() >= Duration::from_secs(6) {
            return;
        }

        thread::sleep(Duration::from_millis(100));
    }
}

pub(super) struct ResolvedTargets {
    pub(super) whole_devices: Vec<u32>,
    pub(super) device_zones: BTreeMap<u32, Vec<u32>>,
    pub(super) has_whole_devices: bool,
    pub(super) zone_only_count: usize,
}

/// Resolve a preferred device index, preferring a matching `device_name` when indices shift.
pub(super) fn resolve_device_index(
    controllers: &[(u32, String)],
    preferred_id: u32,
    name: Option<&str>,
) -> Option<u32> {
    let trimmed = name.map(str::trim).filter(|s| !s.is_empty());
    if let Some(target_name) = trimmed {
        // Fast path: keep preferred_id if its name still matches (handles duplicate models).
        if let Some((id, n)) = controllers.iter().find(|(id, _)| *id == preferred_id)
            && n.trim().eq_ignore_ascii_case(target_name) {
                return Some(*id);
            }
        if let Some((id, _)) = controllers
            .iter()
            .find(|(_, n)| n.trim().eq_ignore_ascii_case(target_name))
        {
            return Some(*id);
        }
    }
    controllers
        .iter()
        .find(|(id, _)| *id == preferred_id)
        .map(|(id, _)| *id)
}

/// Resolve a preferred zone index on `ctrl`, preferring a matching `zone_name` when indices shift.
pub(super) fn resolve_zone_index(ctrl: &SdkController, preferred_zone_id: u32, zone_name: Option<&str>) -> u32 {
    let trimmed = zone_name.map(str::trim).filter(|s| !s.is_empty());
    if let Some(target_name) = trimmed {
        if let Some(z) = ctrl.zones.get(preferred_zone_id as usize)
            && z.name.trim().eq_ignore_ascii_case(target_name) {
                return preferred_zone_id;
            }
        if let Some((idx, _)) = ctrl
            .zones
            .iter()
            .enumerate()
            .find(|(_, z)| z.name.trim().eq_ignore_ascii_case(target_name))
        {
            return idx as u32;
        }
    }
    preferred_zone_id
}

pub(super) fn resolve_targets(
    client: &mut SdkClient,
    target: &DeviceTarget,
) -> Result<ResolvedTargets, SdkError> {
    let count = client.request_controller_count()?;
    match target {
        DeviceTarget::All => {
            let whole_devices: Vec<u32> = (0..count).collect();
            let has_whole_devices = !whole_devices.is_empty();
            Ok(ResolvedTargets {
                whole_devices,
                device_zones: BTreeMap::new(),
                has_whole_devices,
                zone_only_count: 0,
            })
        }
        DeviceTarget::Specific {
            ids,
            zones,
            device_names,
        } => {
            let needs_lookup = !device_names.is_empty()
                || zones
                    .iter()
                    .any(|z| z.device_name.is_some() || z.zone_name.is_some());
            let mut controllers: Vec<(u32, SdkController)> = Vec::new();
            let mut names: Vec<(u32, String)> = Vec::new();
            if needs_lookup {
                for id in 0..count {
                    let ctrl = client.request_controller_data(id)?;
                    names.push((id, ctrl.name.clone()));
                    controllers.push((id, ctrl));
                }
            }

            let mut whole_devices = Vec::new();
            if !device_names.is_empty() && device_names.len() == ids.len() {
                for (&id, name) in ids.iter().zip(device_names.iter()) {
                    if let Some(resolved) = resolve_device_index(&names, id, Some(name))
                        && !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
                }
            } else {
                for name in device_names {
                    if let Some(resolved) = resolve_device_index(&names, u32::MAX, Some(name))
                        && !whole_devices.contains(&resolved) {
                            whole_devices.push(resolved);
                        }
                }
                if device_names.is_empty() || whole_devices.is_empty() {
                    for &id in ids {
                        if id < count && !whole_devices.contains(&id) {
                            whole_devices.push(id);
                        }
                    }
                }
            }

            let mut device_zones: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            let mut zone_only_count = 0usize;
            for ZoneTarget {
                device_id,
                zone_id,
                device_name,
                zone_name,
            } in zones
            {
                let resolved_dev = if needs_lookup {
                    resolve_device_index(&names, *device_id, device_name.as_deref())
                } else if *device_id < count {
                    Some(*device_id)
                } else {
                    None
                };
                let Some(resolved_dev) = resolved_dev else {
                    continue;
                };
                // Whole device selection supersedes individual zone entries on that device.
                if whole_devices.contains(&resolved_dev) {
                    continue;
                }
                let resolved_zone = if zone_name.is_some() {
                    controllers
                        .iter()
                        .find(|(id, _)| *id == resolved_dev)
                        .map(|(_, c)| resolve_zone_index(c, *zone_id, zone_name.as_deref()))
                        .unwrap_or(*zone_id)
                } else {
                    *zone_id
                };
                let list = device_zones.entry(resolved_dev).or_default();
                if !list.contains(&resolved_zone) {
                    list.push(resolved_zone);
                    zone_only_count += 1;
                }
            }

            if whole_devices.is_empty()
                && device_zones.is_empty()
                && (!ids.is_empty() || !zones.is_empty() || !device_names.is_empty())
            {
                return Err(SdkError::Logical(format!(
                    "Target device(s)/zone(s) not found (OpenRGB reports {count} device(s))"
                )));
            }
            let has_whole_devices = !whole_devices.is_empty();
            Ok(ResolvedTargets {
                whole_devices,
                device_zones,
                has_whole_devices,
                zone_only_count,
            })
        }
    }
}

