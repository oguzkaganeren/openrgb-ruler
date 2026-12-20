use super::*;

// ── Persistent SDK Backend + Managed Server ──────────────────────────────────

#[derive(Clone, Debug)]
pub(super) struct ControllerSnapshot {
    device_id: u32,
    device_name: String,
    active_mode: i32,
    mode: Option<SdkMode>,
    led_colors: Vec<[u8; 4]>,
}

pub(super) fn capture_all_snapshots_sdk(client: &mut SdkClient) -> Result<Vec<ControllerSnapshot>, SdkError> {
    let count = client.request_controller_count()?;
    let mut snaps = Vec::with_capacity(count as usize);
    for id in 0..count {
        let ctrl = client.request_controller_data(id)?;
        let mode = ctrl
            .active_mode
            .try_into()
            .ok()
            .and_then(|idx: usize| ctrl.modes.get(idx).cloned());
        snaps.push(ControllerSnapshot {
            device_id: id,
            device_name: ctrl.name,
            active_mode: ctrl.active_mode,
            mode,
            led_colors: ctrl.led_colors,
        });
    }
    Ok(snaps)
}

pub(super) fn restore_snapshots_sdk(
    client: &mut SdkClient,
    snapshots: &[ControllerSnapshot],
) -> Result<(), SdkError> {
    let count = client.request_controller_count()?;
    let mut current_names = Vec::with_capacity(count as usize);
    for id in 0..count {
        let ctrl = client.request_controller_data(id)?;
        current_names.push((id, ctrl.name));
    }

    for snap in snapshots {
        let Some(target_id) =
            resolve_device_index(&current_names, snap.device_id, Some(&snap.device_name))
        else {
            continue;
        };
        if let Some(ref mode) = snap.mode {
            client.update_mode(target_id, snap.active_mode, mode)?;
        }
        if !snap.led_colors.is_empty() {
            let needs_per_led = snap
                .mode
                .as_ref()
                .is_none_or(|m| m.color_mode == MODE_COLORS_PER_LED || (m.flags & MODE_FLAG_HAS_PER_LED_COLOR != 0));
            if needs_per_led {
                client.update_leds_slice(target_id, &snap.led_colors)?;
            }
        }
    }
    client.flush()?;
    Ok(())
}

#[derive(Debug)]
pub(super) enum BackendError {
    /// SDK server could not be reached or started; callers may fall back to the `openrgb` CLI.
    Unavailable(String),
    /// Connected to SDK, but the request itself failed (invalid input, I/O error, missing device).
    Failed(String),
}

impl BackendError {
    pub(super) fn into_message(self) -> String {
        match self {
            BackendError::Unavailable(m) | BackendError::Failed(m) => m,
        }
    }
}

impl From<String> for BackendError {
    fn from(msg: String) -> Self {
        BackendError::Failed(msg)
    }
}

impl From<&str> for BackendError {
    fn from(msg: &str) -> Self {
        BackendError::Failed(msg.to_string())
    }
}

pub(super) struct OpenRgbBackend {
    pub(super) client: Option<SdkClient>,
    pub(super) managed_server: Option<Child>,
    pub(super) initial_discovery_done: bool,
    pub(super) last_snapshot: Option<Vec<ControllerSnapshot>>,
}

impl OpenRgbBackend {
    pub(super) fn new() -> Self {
        Self {
            client: None,
            managed_server: None,
            initial_discovery_done: false,
            last_snapshot: None,
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.client = None;
        if let Some(mut child) = self.managed_server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.initial_discovery_done = false;
    }

    pub(super) fn ensure_connected(&mut self) -> Result<&mut SdkClient, BackendError> {
        #[allow(clippy::unnecessary_unwrap)]
        if self.client.is_some() {
            return Ok(self.client.as_mut().unwrap());
        }

        let (host, port) = server_host_port();

        // 1. Try connecting to an already-running OpenRGB SDK server first (fast path, ~1ms).
        if let Ok(client) = SdkClient::connect(&host, port, CONNECT_TIMEOUT) {
            self.client = Some(client);
            self.initial_discovery_done = true;
            return Ok(self.client.as_mut().unwrap());
        }

        // 2. If targeting localhost and `openrgb` exists, spawn a managed headless SDK server.
        if is_local_host(&host) && has_openrgb_binary() {
            self.ensure_managed_server(&host, port)?;

            let deadline = Instant::now() + Duration::from_secs(4);
            let mut last_err = String::from("timed out waiting for OpenRGB server");
            while Instant::now() < deadline {
                match SdkClient::connect(&host, port, CONNECT_TIMEOUT) {
                    Ok(mut client) => {
                        if !self.initial_discovery_done {
                            wait_for_initial_devices(&mut client);
                            self.initial_discovery_done = true;
                        }
                        self.client = Some(client);
                        return Ok(self.client.as_mut().unwrap());
                    }
                    Err(e) => {
                        last_err = e;
                        if let Some(child) = self.managed_server.as_mut()
                            && let Ok(Some(status)) = child.try_wait() {
                                self.managed_server = None;
                                return Err(BackendError::Unavailable(format!(
                                    "OpenRGB SDK unavailable: managed server exited with {status}"
                                )));
                            }
                        thread::sleep(Duration::from_millis(60));
                    }
                }
            }
            return Err(BackendError::Unavailable(format!(
                "OpenRGB SDK unavailable: {last_err}"
            )));
        }

        Err(BackendError::Unavailable(format!(
            "OpenRGB SDK unavailable: could not connect to {host}:{port}"
        )))
    }

    pub(super) fn ensure_managed_server(&mut self, host: &str, port: u16) -> Result<(), BackendError> {
        if let Some(child) = self.managed_server.as_mut() {
            match child.try_wait() {
                Ok(None) => return Ok(()), // Still running
                _ => {
                    self.managed_server = None;
                }
            }
        }

        let child = Command::new("openrgb")
            .args([
                "--server",
                "--server-host",
                host,
                "--server-port",
                &port.to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                BackendError::Unavailable(format!(
                    "OpenRGB SDK unavailable: failed to start openrgb --server: {e}"
                ))
            })?;

        self.managed_server = Some(child);
        self.initial_discovery_done = false;
        Ok(())
    }

    pub(super) fn with_reconnect<T, F>(&mut self, mut op: F) -> Result<T, BackendError>
    where
        F: FnMut(&mut SdkClient) -> Result<T, SdkError>,
    {
        for attempt in 0..2 {
            let client = self.ensure_connected()?;
            match op(client) {
                Ok(val) => return Ok(val),
                Err(SdkError::Io(err)) if attempt == 0 => {
                    // Drop dead socket (e.g. external OpenRGB closed) and reconnect once.
                    self.client = None;
                    let _ = err;
                }
                Err(SdkError::Io(err)) => {
                    self.client = None;
                    return Err(BackendError::Failed(format!(
                        "OpenRGB SDK connection error: {err}"
                    )));
                }
                Err(SdkError::Logical(msg)) => return Err(BackendError::Failed(msg)),
            }
        }
        Err(BackendError::Failed(
            "OpenRGB SDK request failed after reconnect".to_string(),
        ))
    }

    pub(super) fn refresh_hardware_sdk(&mut self) -> Result<(Vec<RgbDevice>, Vec<String>), BackendError> {
        let saved_sizes = config::load_zone_sizes();
        self.with_reconnect(|client| {
            let count = client.request_controller_count()?;
            let mut devices = Vec::with_capacity(count as usize);
            for id in 0..count {
                let ctrl = client.request_controller_data(id)?;
                let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                devices.push(ctrl.into_rgb_device(id));
            }
            let profiles = client.request_profile_list().unwrap_or_default();
            Ok((devices, profiles))
        })
    }

    pub(super) fn resize_zone_sdk(
        &mut self,
        device_id: u32,
        zone_id: u32,
        new_size: u32,
    ) -> Result<RgbDevice, BackendError> {
        self.with_reconnect(|client| {
            let count = client.request_controller_count()?;
            if device_id >= count {
                return Err(SdkError::Logical(format!(
                    "Device #{device_id} not found (OpenRGB reports {count} device(s))"
                )));
            }
            let ctrl = client.request_controller_data(device_id)?;
            let Some(zone) = ctrl.zones.get(zone_id as usize) else {
                return Err(SdkError::Logical(format!(
                    "Zone #{zone_id} not found on device #{device_id} \"{}\"",
                    ctrl.name
                )));
            };
            if zone.leds_max <= zone.leds_min {
                return Err(SdkError::Logical(format!(
                    "Zone \"{}\" on {} has a fixed LED count ({}) and cannot be resized",
                    zone.name, ctrl.name, zone.leds_count
                )));
            }
            if new_size < zone.leds_min || new_size > zone.leds_max {
                return Err(SdkError::Logical(format!(
                    "LED count for \"{}\" must be between {} and {}",
                    zone.name, zone.leds_min, zone.leds_max
                )));
            }

            let dev_name = ctrl.name.clone();
            let zone_name = zone.name.clone();
            client.resize_zone(device_id, zone_id, new_size)?;
            client.flush()?;

            if let Err(e) = config::save_zone_size(&dev_name, &zone_name, new_size) {
                log::warn!("Failed to persist zone size: {e}");
            }

            let updated = client.request_controller_data(device_id)?;
            Ok(updated.into_rgb_device(device_id))
        })
    }

    pub(super) fn execute_action_sdk(
        &mut self,
        action: &RgbAction,
        target: &DeviceTarget,
        force_mode_update: bool,
    ) -> Result<(), BackendError> {
        if matches!(action, RgbAction::RestorePrevious) {
            let Some(snapshots) = self.last_snapshot.clone() else {
                return Err(BackendError::Failed(
                    "No previous RGB state captured yet".into(),
                ));
            };
            return self.with_reconnect(|client| restore_snapshots_sdk(client, &snapshots));
        }

        // Validate hex colors before touching the wire
        let parsed_color = match action {
            RgbAction::SetColor { hex, percent, .. } => {
                let (r, g, b) = parse_hex_rgb(hex)
                    .ok_or_else(|| format!("Invalid hex color: {hex}"))?;
                let rgb = if *percent >= 100 {
                    (r, g, b)
                } else {
                    scale_rgb_brightness(r, g, b, *percent)
                };
                Some(rgb)
            }
            _ => None,
        };

        let parsed_zone_assignments = match action {
            RgbAction::SetZoneColors { assignments } => {
                if assignments.is_empty() {
                    return Err("Add at least one device or zone color assignment".into());
                }
                let mut resolved = Vec::with_capacity(assignments.len());
                for a in assignments {
                    let rgb = if a.turn_off {
                        (0, 0, 0)
                    } else {
                        let (r, g, b) = parse_hex_rgb(&a.hex)
                            .ok_or_else(|| format!("Invalid hex color: {}", a.hex))?;
                        if a.percent >= 100 {
                            (r, g, b)
                        } else {
                            scale_rgb_brightness(r, g, b, a.percent)
                        }
                    };
                    resolved.push((
                        a.device_id,
                        a.zone_id,
                        a.device_name.clone(),
                        a.zone_name.clone(),
                        rgb,
                        a.turn_off,
                    ));
                }
                Some(resolved)
            }
            _ => None,
        };

        let wallpaper_palette = match action {
            RgbAction::MatchWallpaper { .. } => Some(wallpaper::current_wallpaper_palette()?),
            _ => None,
        };

        let saved_sizes = config::load_zone_sizes();
        let capture_snap = !matches!(action, RgbAction::Flash { .. });
        let my_gen = FLOW_GENERATION.load(Ordering::SeqCst);
        let mut captured_snapshot: Option<Vec<ControllerSnapshot>> = None;
        let result = self.with_reconnect(|client| {
            if capture_snap && captured_snapshot.is_none()
                && let Ok(snaps) = capture_all_snapshots_sdk(client) {
                    captured_snapshot = Some(snaps);
                }
            match action {
            RgbAction::LoadProfile { name } => {
                let requested = name.trim();
                if requested.is_empty() {
                    return Err(SdkError::Logical("Profile name cannot be empty".into()));
                }
                let stripped = requested.strip_suffix(".orp").unwrap_or(requested);
                if client.protocol_version >= 2 {
                    let profiles = client.request_profile_list()?;
                    let resolved = profiles
                        .iter()
                        .find(|p| p.as_str() == requested || p.as_str() == stripped)
                        .cloned();
                    match resolved {
                        Some(prof) => client.load_profile(&prof),
                        None => Err(SdkError::Logical(format!(
                            "OpenRGB profile \"{requested}\" not found"
                        ))),
                    }
                } else {
                    Err(SdkError::Logical(
                        "OpenRGB server protocol < 2 does not support profiles".into(),
                    ))
                }
            }
            RgbAction::TurnOff => {
                let resolved = resolve_targets(client, target)?;
                for id in resolved.whole_devices {
                    let ctrl = client.request_controller_data(id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                    apply_turn_off(client, id, &ctrl, force_mode_update)?;
                }
                let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
                for (dev_id, zone_ids) in resolved.device_zones {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    let mut mode_synced = false;
                    for zone_id in zone_ids {
                        apply_zone_color(
                            client,
                            dev_id,
                            &ctrl,
                            zone_id,
                            0,
                            0,
                            0,
                            false,
                            force_mode_update,
                            single_zone_only,
                            &mut mode_synced,
                        )?;
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::SetColor { transition_ms, .. } => {
                let (r, g, b) = parsed_color.expect("validated above");
                let resolved = resolve_targets(client, target)?;
                if *transition_ms > 0 && !resolved.whole_devices.is_empty() && resolved.device_zones.is_empty() {
                    apply_fade_color_sdk(
                        client,
                        &resolved.whole_devices,
                        (r, g, b),
                        *transition_ms,
                        force_mode_update,
                        my_gen,
                        &saved_sizes,
                    )?;
                    return Ok(());
                }
                for id in resolved.whole_devices {
                    let ctrl = client.request_controller_data(id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, id, ctrl, &saved_sizes)?;
                    apply_set_color(client, id, &ctrl, r, g, b, force_mode_update)?;
                }
                let single_zone_only = resolved.zone_only_count == 1 && !resolved.has_whole_devices;
                for (dev_id, zone_ids) in resolved.device_zones {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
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
                client.flush()?;
                Ok(())
            }
            RgbAction::RestorePrevious => unreachable!("handled above"),
            RgbAction::SetZoneColors { .. } => {
                let items = parsed_zone_assignments.as_ref().expect("validated above");
                let count = client.request_controller_count()?;
                let needs_name_lookup = items
                    .iter()
                    .any(|(_, _, dev_name, zone_name, _, _)| {
                        dev_name.is_some() || zone_name.is_some()
                    });
                let controller_names: Vec<(u32, String)> = if needs_name_lookup {
                    let mut list = Vec::with_capacity(count as usize);
                    for id in 0..count {
                        let ctrl = client.request_controller_data(id)?;
                        list.push((id, ctrl.name));
                    }
                    list
                } else {
                    Vec::new()
                };

                // Group assignments by resolved device_id so we query controller data and sync mode once per device.
                type ZoneEntry<'a> = (Option<u32>, Option<&'a str>, (u8, u8, u8), bool);
                let mut grouped: BTreeMap<u32, Vec<ZoneEntry<'_>>> = BTreeMap::new();
                for (dev_id, zone_id, dev_name, zone_name, rgb, turn_off) in items {
                    let resolved_dev = if needs_name_lookup {
                        resolve_device_index(&controller_names, *dev_id, dev_name.as_deref())
                    } else if *dev_id < count {
                        Some(*dev_id)
                    } else {
                        None
                    };
                    let Some(resolved_dev) = resolved_dev else {
                        return Err(SdkError::Logical(format!(
                            "Target device #{dev_id} not found (OpenRGB reports {count} device(s))"
                        )));
                    };
                    grouped.entry(resolved_dev).or_default().push((
                        *zone_id,
                        zone_name.as_deref(),
                        *rgb,
                        *turn_off,
                    ));
                }

                let single_item = items.len() == 1;
                for (dev_id, entries) in grouped {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    let mut mode_synced = false;
                    for (zone_opt, zone_name, (r, g, b), turn_off) in entries {
                        match zone_opt {
                            None => {
                                if turn_off {
                                    apply_turn_off(client, dev_id, &ctrl, force_mode_update)?;
                                } else {
                                    apply_set_color(
                                        client,
                                        dev_id,
                                        &ctrl,
                                        r,
                                        g,
                                        b,
                                        force_mode_update,
                                    )?;
                                }
                                mode_synced = true;
                            }
                            Some(zone_id) => {
                                let resolved_zone =
                                    resolve_zone_index(&ctrl, zone_id, zone_name);
                                apply_zone_color(
                                    client,
                                    dev_id,
                                    &ctrl,
                                    resolved_zone,
                                    r,
                                    g,
                                    b,
                                    !turn_off,
                                    force_mode_update,
                                    single_item,
                                    &mut mode_synced,
                                )?;
                            }
                        }
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::MatchWallpaper { mode, percent, .. } => {
                let palette = wallpaper_palette.as_ref().expect("resolved above");
                apply_wallpaper_palette_sdk(
                    client,
                    palette,
                    *mode,
                    *percent,
                    target,
                    force_mode_update,
                    &saved_sizes,
                )
            }
            RgbAction::SetMode {
                mode_name,
                hex,
                percent,
                speed,
            } => {
                let resolved = resolve_targets(client, target)?;
                apply_hardware_mode_sdk(
                    client,
                    &resolved.whole_devices,
                    mode_name,
                    hex.as_deref(),
                    *percent,
                    *speed,
                    &saved_sizes,
                )
            }
            RgbAction::Flash {
                hex,
                percent,
                count,
                duration_ms,
            } => {
                let (r, g, b) = parse_hex_rgb(hex)
                    .ok_or_else(|| SdkError::Logical(format!("Invalid hex color: {hex}")))?;
                let rgb = if *percent >= 100 {
                    (r, g, b)
                } else {
                    scale_rgb_brightness(r, g, b, *percent)
                };
                let resolved = resolve_targets(client, target)?;
                apply_flash_sdk(
                    client,
                    &resolved,
                    rgb,
                    *count,
                    *duration_ms,
                    my_gen,
                    &saved_sizes,
                )
            }
            RgbAction::Dim { percent } => {
                let p = (*percent).clamp(1, 100);
                let resolved = resolve_targets(client, target)?;
                for &dev_id in &resolved.whole_devices {
                    let ctrl = client.request_controller_data(dev_id)?;
                    let ctrl = maybe_restore_saved_zone_sizes(client, dev_id, ctrl, &saved_sizes)?;
                    if !ctrl.led_colors.is_empty() {
                        let scaled: Vec<[u8; 4]> = ctrl
                            .led_colors
                            .iter()
                            .map(|c| {
                                let (r, g, b) = scale_rgb_brightness(c[0], c[1], c[2], p);
                                [r, g, b, c[3]]
                            })
                            .collect();
                        client.update_leds_slice(dev_id, &scaled)?;
                    }
                }
                client.flush()?;
                Ok(())
            }
            RgbAction::Breathe { .. }
            | RgbAction::GradientWave { .. }
            | RgbAction::BatteryGradient { .. }
            | RgbAction::AmbientSync { .. }
            | RgbAction::ThermalGradient { .. }
            | RgbAction::CircadianTemp { .. }
            | RgbAction::MatchAccentColor { .. }
            | RgbAction::Sequence { .. }
            | RgbAction::AudioReactive { .. } => Ok(()),
            }
        });
        if result.is_ok()
            && let Some(snaps) = captured_snapshot {
                self.last_snapshot = Some(snaps);
            }
        result
    }
}

impl Drop for OpenRgbBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

