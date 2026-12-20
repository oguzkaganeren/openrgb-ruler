use super::*;

// ── Process watcher (poll /proc every 1 s when process rules are active) ──────

pub(super) async fn process_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev: Option<HashSet<String>> = None;

    loop {
        let wait_ms = PROCESS_POLL_MS.load(Ordering::Relaxed).clamp(250, 10_000);
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;

        type WatchedPattern = (String, ProcessMatchMode);
        let (watched_start, watched_stop): (Vec<WatchedPattern>, Vec<WatchedPattern>) = {
            let Ok(guard) = rules.read() else { continue };
            let mut starts = Vec::new();
            let mut stops = Vec::new();
            for r in guard.iter().filter(|r| r.enabled) {
                for t in &r.triggers {
                    match t {
                        Trigger::ProcessStart {
                            process_name,
                            match_mode,
                        } => {
                            let pair = (process_name.clone(), *match_mode);
                            if !starts.contains(&pair) {
                                starts.push(pair);
                            }
                        }
                        Trigger::ProcessStop {
                            process_name,
                            match_mode,
                        } => {
                            let pair = (process_name.clone(), *match_mode);
                            if !stops.contains(&pair) {
                                stops.push(pair);
                            }
                        }
                        _ => {}
                    }
                }
            }
            (starts, stops)
        };

        if watched_start.is_empty() && watched_stop.is_empty() {
            prev = None;
            continue;
        }

        let current = tokio::task::spawn_blocking(get_running_processes)
            .await
            .unwrap_or_default();

        if let Some(ref previous) = prev {
            for (pattern, mode) in &watched_start {
                if !any_process_matches(previous, pattern, *mode)
                    && any_process_matches(&current, pattern, *mode)
                {
                    evaluate_trigger(
                        &Trigger::ProcessStart {
                            process_name: pattern.clone(),
                            match_mode: *mode,
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }

            for (pattern, mode) in &watched_stop {
                if any_process_matches(previous, pattern, *mode)
                    && !any_process_matches(&current, pattern, *mode)
                {
                    evaluate_trigger(
                        &Trigger::ProcessStop {
                            process_name: pattern.clone(),
                            match_mode: *mode,
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }
        }

        prev = Some(current);
    }
}

// ── Time-of-day watcher (sleeps until the next minute boundary) ──────────────

pub(super) fn millis_until_next_minute(second: u32, nanosecond: u32) -> u64 {
    let secs_left = 59u64.saturating_sub(second.min(59) as u64);
    let nanos_left = 1_000_000_000u64.saturating_sub(nanosecond.min(999_999_999) as u64);
    (secs_left * 1000 + nanos_left / 1_000_000 + 25).max(50)
}

pub(super) async fn time_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut last_fired = String::new();

    loop {
        let now = Local::now();
        let has_time_rule = {
            let Ok(guard) = rules.read() else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            guard.iter().any(|r| {
                r.enabled
                    && r.triggers
                        .iter()
                        .any(|t| matches!(t, Trigger::TimeOfDay { .. }))
            })
        };
        if has_time_rule {
            let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
            if time_str != last_fired {
                last_fired = time_str.clone();
                let weekday = now.weekday().num_days_from_sunday() as u8;
                evaluate_trigger(
                    &Trigger::TimeOfDay {
                        time: time_str,
                        days: vec![weekday],
                    },
                    &rules,
                    &event_tx,
                )
                .await;
            }
        }

        let after = Local::now();
        let wait_ms = millis_until_next_minute(after.second(), after.nanosecond());
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    }
}

// ── Wallpaper watcher (poll lightweight fingerprint when active) ─────────────

pub(super) async fn wallpaper_watcher(rules: Arc<RwLock<Vec<Rule>>>, event_tx: UnboundedSender<WatcherEvent>) {
    let mut prev_fingerprint: Option<String> = None;

    loop {
        let wait_ms = WALLPAPER_POLL_MS.load(Ordering::Relaxed).clamp(500, 30_000);
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;

        let has_wallpaper_rule = {
            let Ok(guard) = rules.read() else { continue };
            guard.iter().any(|r| {
                r.enabled
                    && r.triggers
                        .iter()
                        .any(|t| matches!(t, Trigger::WallpaperChanged))
            })
        };

        if !has_wallpaper_rule {
            prev_fingerprint = None;
            continue;
        }

        let current_fp = tokio::task::spawn_blocking(wallpaper::detect_wallpaper_fingerprint)
            .await
            .ok()
            .and_then(|res| res.ok());

        let Some(fp) = current_fp else {
            continue;
        };

        match prev_fingerprint.as_deref() {
            None => {
                // Record baseline wallpaper without firing spuriously on startup/enabling.
                prev_fingerprint = Some(fp);
            }
            Some(prev) if prev == fp => {}
            Some(prev) => {
                let palette = match tokio::task::spawn_blocking(
                    wallpaper::current_wallpaper_palette_fresh,
                )
                .await
                {
                    Ok(Ok(palette)) => palette,
                    Ok(Err(e)) => {
                        log::warn!(
                            "Wallpaper changed (fp={fp}), but palette refresh failed: {e}; will retry"
                        );
                        continue;
                    }
                    Err(e) => {
                        log::warn!("Wallpaper palette refresh task failed: {e}; will retry");
                        continue;
                    }
                };
                if palette.fingerprint == prev {
                    continue;
                }
                prev_fingerprint = Some(palette.fingerprint.clone());
                let _ = event_tx.send(WatcherEvent::WallpaperUpdated(palette));
                evaluate_trigger(&Trigger::WallpaperChanged, &rules, &event_tx).await;
            }
        }
    }
}

/// Extract a filename splitting on both POSIX `/` and Windows `\` separators (for Wine/Proton).
pub(super) fn cross_platform_basename(raw: &str) -> &str {
    raw.trim()
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

/// Extract searchable process names from `/proc/<pid>/cmdline` (and optional `/proc/<pid>/comm`).
pub(super) fn extract_process_names(cmdline: &[u8], comm: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let args: Vec<&str> = cmdline
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok())
        .collect();

    if let Some(first) = args.first() {
        let base = cross_platform_basename(first);
        if !base.is_empty() {
            out.push(base.to_string());
        }
        let lower = base.to_ascii_lowercase();
        let is_wine = matches!(
            lower.as_str(),
            "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "start.exe" | "explorer.exe"
        );
        let is_interpreter = matches!(
            lower.as_str(),
            "python" | "python3" | "bash" | "sh" | "zsh" | "node" | "nodejs" | "ruby" | "perl"
        ) || lower.starts_with("python3.");

        if is_wine {
            for arg in args.iter().skip(1) {
                let candidate = cross_platform_basename(arg);
                let cand_lower = candidate.to_ascii_lowercase();
                if cand_lower.ends_with(".exe")
                    && !matches!(cand_lower.as_str(), "start.exe" | "explorer.exe" | "conhost.exe")
                    && !out.iter().any(|s| s == candidate)
                {
                    out.push(candidate.to_string());
                }
            }
        } else if lower == "java" {
            let mut iter = args.iter().skip(1);
            while let Some(arg) = iter.next() {
                if *arg == "-jar" {
                    if let Some(jar) = iter.next() {
                        let candidate = cross_platform_basename(jar);
                        if !candidate.is_empty() && !out.iter().any(|s| s == candidate) {
                            out.push(candidate.to_string());
                        }
                    }
                    break;
                }
            }
        } else if is_interpreter {
            for arg in args.iter().skip(1) {
                if arg.starts_with('-') {
                    if matches!(*arg, "-c" | "-e" | "-m") {
                        break;
                    }
                    continue;
                }
                let candidate = cross_platform_basename(arg);
                if !candidate.is_empty() && !out.iter().any(|s| s == candidate) {
                    out.push(candidate.to_string());
                }
                break;
            }
        }
    } else if let Some(c) = comm {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }

    out
}

/// Inspect `/proc` and return the set of currently running process names (including Wine/Proton `.exe` and scripts).
pub fn get_running_processes() -> HashSet<String> {
    let mut names = HashSet::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return names;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !dir_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let cmdline = std::fs::read(path.join("cmdline")).unwrap_or_default();
        let comm = if cmdline.is_empty() {
            std::fs::read_to_string(path.join("comm")).ok()
        } else {
            None
        };
        for name in extract_process_names(&cmdline, comm.as_deref()) {
            names.insert(name);
        }
    }

    names
}

/// Read the highest plausible sensor temperature (°C) under `hwmon_root` (typically `/sys/class/hwmon`).
/// Ignores malformed values or implausible spikes outside `0..=150°C`.
pub(super) fn read_max_hwmon_temp_c(hwmon_root: &std::path::Path) -> Option<u8> {
    let entries = std::fs::read_dir(hwmon_root).ok()?;
    let mut max_c: Option<u8> = None;

    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name_str = name.to_string_lossy();
            if !(name_str.starts_with("temp") && name_str.ends_with("_input")) {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(file.path()) else {
                continue;
            };
            let Ok(milli_c) = raw.trim().parse::<i64>() else {
                continue;
            };
            let deg_c = milli_c / 1000;
            if (0..=150).contains(&deg_c) {
                let c = deg_c as u8;
                max_c = Some(max_c.map_or(c, |prev| prev.max(c)));
            }
        }
    }

    max_c
}

/// Collect unique `TemperatureAbove` thresholds configured on currently enabled rules.
#[allow(dead_code)]
pub(super) fn active_temp_thresholds(rules: &RwLock<Vec<Rule>>) -> Vec<u8> {
    let guard = rules.read().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for rule in guard.iter().filter(|r| r.enabled) {
        for trigger in &rule.triggers {
            if let Trigger::TemperatureAbove { threshold_c } = *trigger
                && !out.contains(&threshold_c)
            {
                out.push(threshold_c);
            }
        }
    }
    out
}

pub(super) async fn temperature_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    let mut triggered_above: HashSet<u8> = HashSet::new();
    let mut triggered_below: HashSet<u8> = HashSet::new();

    loop {
        interval.tick().await;
        let (above_thresholds, below_thresholds): (Vec<u8>, Vec<u8>) = {
            let Ok(guard) = rules.read() else { continue };
            let mut above = Vec::new();
            let mut below = Vec::new();
            for r in guard.iter().filter(|r| r.enabled) {
                for t in &r.triggers {
                    match t {
                        Trigger::TemperatureAbove { threshold_c } => {
                            if !above.contains(threshold_c) {
                                above.push(*threshold_c);
                            }
                        }
                        Trigger::TemperatureBelow { threshold_c } => {
                            if !below.contains(threshold_c) {
                                below.push(*threshold_c);
                            }
                        }
                        _ => {}
                    }
                }
            }
            (above, below)
        };
        if above_thresholds.is_empty() && below_thresholds.is_empty() {
            triggered_above.clear();
            triggered_below.clear();
            continue;
        }
        let max_temp = tokio::task::spawn_blocking(|| {
            read_max_hwmon_temp_c(std::path::Path::new("/sys/class/hwmon"))
        })
        .await
        .ok()
        .flatten();
        let Some(temp_c) = max_temp else {
            continue;
        };

        triggered_above.retain(|t| above_thresholds.contains(t));
        triggered_below.retain(|t| below_thresholds.contains(t));

        for threshold_c in above_thresholds {
            if temp_c >= threshold_c {
                if triggered_above.insert(threshold_c) {
                    evaluate_trigger(
                        &Trigger::TemperatureAbove { threshold_c },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            } else if temp_c <= threshold_c.saturating_sub(3) {
                triggered_above.remove(&threshold_c);
            }
        }
        for threshold_c in below_thresholds {
            if temp_c <= threshold_c {
                if triggered_below.insert(threshold_c) {
                    evaluate_trigger(
                        &Trigger::TemperatureBelow { threshold_c },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            } else if temp_c >= threshold_c.saturating_add(3) {
                triggered_below.remove(&threshold_c);
            }
        }
    }
}

// ── Microphone watcher (pactl list source-outputs short) ─────────────────────

fn is_mic_in_use() -> bool {
    if !crate::util::has_binary("pactl") {
        return false;
    }
    let Ok(out) = std::process::Command::new("pactl")
        .args(["list", "source-outputs", "short"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().any(|l| !l.trim().is_empty())
}

pub(super) async fn mic_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    let mut was_active: Option<bool> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::MicActive | Trigger::MicInactive)
        });
        if !needed {
            was_active = None;
            continue;
        }
        let active = tokio::task::spawn_blocking(is_mic_in_use)
            .await
            .unwrap_or(false);
        if let Some(prev) = was_active
            && prev != active
        {
            let ev = if active {
                Trigger::MicActive
            } else {
                Trigger::MicInactive
            };
            evaluate_trigger(&ev, &rules, &event_tx).await;
        }
        was_active = Some(active);
    }
}

// ── Solar watcher (computed sunrise / sunset) ────────────────────────────────

pub(super) async fn solar_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut last_fired_key = String::new();

    loop {
        let now = Local::now();
        let has_solar = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::Sunrise { .. } | Trigger::Sunset { .. })
        });
        if has_solar {
            let (lat, lon) = solar_coords();
            let offset_h = now.offset().local_minus_utc() as f64 / 3600.0;
            let (sunrise_min, sunset_min) =
                crate::model::compute_sunrise_sunset_minutes(now.ordinal(), lat, lon, offset_h);
            let now_min = (now.hour() * 60 + now.minute()) as i32;
            let date_key = now.format("%Y-%m-%d").to_string();

            let offsets: Vec<(bool, i16)> = {
                let Ok(guard) = rules.read() else { continue };
                let mut out = Vec::new();
                for r in guard.iter().filter(|r| r.enabled) {
                    for t in &r.triggers {
                        match t {
                            Trigger::Sunrise { offset_minutes } => {
                                let pair = (true, *offset_minutes);
                                if !out.contains(&pair) {
                                    out.push(pair);
                                }
                            }
                            Trigger::Sunset { offset_minutes } => {
                                let pair = (false, *offset_minutes);
                                if !out.contains(&pair) {
                                    out.push(pair);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                out
            };

            for (is_sunrise, offset_minutes) in offsets {
                let base = if is_sunrise { sunrise_min } else { sunset_min } as i32;
                let target_min = (base + offset_minutes as i32).rem_euclid(1440);
                if now_min == target_min {
                    let key = format!("{date_key}:{is_sunrise}:{offset_minutes}");
                    if key != last_fired_key {
                        last_fired_key = key;
                        let ev = if is_sunrise {
                            Trigger::Sunrise { offset_minutes }
                        } else {
                            Trigger::Sunset { offset_minutes }
                        };
                        evaluate_trigger(&ev, &rules, &event_tx).await;
                    }
                }
            }
        }

        let after = Local::now();
        let wait_ms = millis_until_next_minute(after.second(), after.nanosecond());
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    }
}

// ── Input / USB / Bluetooth device watcher (/proc/bus/input/devices) ─────────

fn list_input_device_names() -> HashSet<String> {
    let mut set = HashSet::new();
    let Ok(text) = std::fs::read_to_string("/proc/bus/input/devices") else {
        return set;
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("N: Name=") {
            let name = rest.trim().trim_matches('"');
            if !name.is_empty() {
                set.insert(name.to_string());
            }
        }
    }
    set
}

pub(super) async fn device_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(3));
    let mut prev: Option<HashSet<String>> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(
                t,
                Trigger::DeviceConnected { .. } | Trigger::DeviceDisconnected { .. }
            )
        });
        if !needed {
            prev = None;
            continue;
        }
        let current = tokio::task::spawn_blocking(list_input_device_names)
            .await
            .unwrap_or_default();
        if let Some(ref previous) = prev {
            for name in current.difference(previous) {
                evaluate_trigger(
                    &Trigger::DeviceConnected {
                        name_pattern: name.clone(),
                    },
                    &rules,
                    &event_tx,
                )
                .await;
            }
            for name in previous.difference(&current) {
                evaluate_trigger(
                    &Trigger::DeviceDisconnected {
                        name_pattern: name.clone(),
                    },
                    &rules,
                    &event_tx,
                )
                .await;
            }
        }
        prev = Some(current);
    }
}

pub(super) fn has_enabled_trigger<F: Fn(&Trigger) -> bool>(rules: &RwLock<Vec<Rule>>, predicate: F) -> bool {
    let guard = rules.read().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .filter(|r| r.enabled)
        .flat_map(|r| r.triggers.iter())
        .any(predicate)
}

pub(super) fn is_video_device_path(target: &str) -> bool {
    target
        .strip_prefix("/dev/video")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

pub(super) fn scan_camera_in_use(proc_root: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name
            .to_string_lossy()
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let fd_dir = entry.path().join("fd");
        let Ok(fds) = std::fs::read_dir(fd_dir) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(target) = std::fs::read_link(fd.path())
                && is_video_device_path(&target.to_string_lossy())
            {
                return true;
            }
        }
    }
    false
}

pub(super) async fn camera_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    let mut was_active: Option<bool> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::CameraActive | Trigger::CameraInactive)
        });
        if !needed {
            was_active = None;
            continue;
        }
        let active = tokio::task::spawn_blocking(|| {
            scan_camera_in_use(std::path::Path::new("/proc"))
        })
        .await
        .unwrap_or(false);

        if let Some(prev) = was_active
            && prev != active
        {
            let ev = if active {
                Trigger::CameraActive
            } else {
                Trigger::CameraInactive
            };
            evaluate_trigger(&ev, &rules, &event_tx).await;
        }
        was_active = Some(active);
    }
}

pub(super) fn parse_hyprland_active_window(json: &str) -> Option<(String, String)> {
    let val: serde_json::Value = serde_json::from_str(json).ok()?;
    let class = val
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if class.is_empty() && title.is_empty() {
        None
    } else {
        Some((class, title))
    }
}

pub(super) fn find_sway_focused(node: &serde_json::Value) -> Option<(String, String)> {
    if node.get("focused").and_then(|v| v.as_bool()) == Some(true) {
        let app_id = node
            .get("app_id")
            .and_then(|v| v.as_str())
            .or_else(|| {
                node.get("window_properties")
                    .and_then(|wp| wp.get("class"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or_default()
            .to_string();
        let name = node
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !app_id.is_empty() || !name.is_empty() {
            return Some((app_id, name));
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(|v| v.as_array()) {
            for child in children {
                if let Some(found) = find_sway_focused(child) {
                    return Some(found);
                }
            }
        }
    }
    None
}

pub(super) fn parse_sway_focused_window(json: &str) -> Option<(String, String)> {
    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    find_sway_focused(&root)
}

pub(super) fn parse_xprop_wm_class(output: &str) -> Option<String> {
    // Format: WM_CLASS(STRING) = "instance", "Class"
    let (_, rhs) = output.split_once('=')?;
    let mut parts = rhs.split('"').skip(1).step_by(2);
    let first = parts.next();
    let second = parts.next();
    second
        .or(first)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub(super) fn parse_xprop_wm_name(output: &str) -> Option<String> {
    // Format: _NET_WM_NAME(UTF8_STRING) = "Window Title"
    let (_, rhs) = output.split_once('=')?;
    let trimmed = rhs.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(super) fn query_x11_active_window() -> Option<(String, String)> {
    if !crate::util::has_binary("xprop") {
        return None;
    }
    let root_out = std::process::Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
        .ok()?;
    if !root_out.status.success() {
        return None;
    }
    let root_text = String::from_utf8(root_out.stdout).ok()?;
    let win_id = root_text.split_whitespace().last()?.trim();
    if win_id.is_empty() || win_id == "0x0" {
        return None;
    }
    let prop_out = std::process::Command::new("xprop")
        .args(["-id", win_id, "WM_CLASS", "_NET_WM_NAME"])
        .output()
        .ok()?;
    if !prop_out.status.success() {
        return None;
    }
    let prop_text = String::from_utf8(prop_out.stdout).ok()?;
    let mut class = String::new();
    let mut title = String::new();
    for line in prop_text.lines() {
        if line.starts_with("WM_CLASS")
            && let Some(c) = parse_xprop_wm_class(line)
        {
            class = c;
        } else if line.starts_with("_NET_WM_NAME")
            && let Some(t) = parse_xprop_wm_name(line)
        {
            title = t;
        }
    }
    if class.is_empty() && title.is_empty() {
        None
    } else {
        Some((class, title))
    }
}

pub(super) fn query_active_window() -> Option<(String, String)> {
    if crate::util::has_binary("hyprctl")
        && let Ok(out) = std::process::Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
        && let Some(win) = parse_hyprland_active_window(&text)
    {
        return Some(win);
    }
    if crate::util::has_binary("swaymsg")
        && let Ok(out) = std::process::Command::new("swaymsg")
            .args(["-t", "get_tree"])
            .output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
        && let Some(win) = parse_sway_focused_window(&text)
    {
        return Some(win);
    }
    query_x11_active_window()
}

pub(super) async fn active_window_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(1500));
    let mut last_matched: HashSet<(String, u8)> = HashSet::new();

    loop {
        interval.tick().await;
        let targets: Vec<(String, ProcessMatchMode)> = {
            let guard = rules.read().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for r in guard.iter().filter(|r| r.enabled) {
                for t in &r.triggers {
                    if let Trigger::ActiveWindowMatch {
                        pattern,
                        match_mode,
                    } = t
                    {
                        let pair = (pattern.clone(), *match_mode);
                        if !out.contains(&pair) {
                            out.push(pair);
                        }
                    }
                }
            }
            out
        };
        if targets.is_empty() {
            last_matched.clear();
            continue;
        }
        let Some((class, title)) = tokio::task::spawn_blocking(query_active_window)
            .await
            .ok()
            .flatten()
        else {
            continue;
        };

        let mut now_matched = HashSet::new();
        for (pattern, match_mode) in targets {
            let hit = matches_process_name(&class, &pattern, match_mode)
                || matches_process_name(&title, &pattern, match_mode);
            let key = (pattern.clone(), match_mode.index() as u8);
            if hit {
                now_matched.insert(key.clone());
                if !last_matched.contains(&key) {
                    evaluate_trigger(
                        &Trigger::ActiveWindowMatch {
                            pattern,
                            match_mode,
                        },
                        &rules,
                        &event_tx,
                    )
                    .await;
                }
            }
        }
        last_matched = now_matched;
    }
}

