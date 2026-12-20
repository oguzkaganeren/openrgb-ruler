use super::*;

// ── DBus proxies ──────────────────────────────────────────────────────────────

#[zbus::proxy(
    interface = "org.freedesktop.ScreenSaver",
    default_service = "org.freedesktop.ScreenSaver",
    default_path = "/org/freedesktop/ScreenSaver"
)]
trait ScreenSaver {
    #[zbus(signal)]
    fn active_changed(&self, active: bool) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1"
)]
trait Login1Session {
    #[zbus(signal)]
    fn lock(&self) -> zbus::Result<()>;

    #[zbus(signal)]
    fn unlock(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn locked_hint(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn idle_hint(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1Manager {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;

    fn inhibit(
        &self,
        what: &str,
        who: &str,
        why: &str,
        mode: &str,
    ) -> zbus::Result<zbus::OwnedFd>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower"
)]
trait UPower {
    #[zbus(property)]
    fn on_battery(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower.Device",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/devices/DisplayDevice"
)]
trait UPowerDevice {
    #[zbus(property)]
    fn percentage(&self) -> zbus::Result<f64>;

    #[zbus(property)]
    fn is_present(&self) -> zbus::Result<bool>;

    /// 2 = Battery in UPower spec.
    #[zbus(property, name = "Type")]
    fn device_type(&self) -> zbus::Result<u32>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Settings",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait PortalSettings {
    #[zbus(signal)]
    fn setting_changed(
        &self,
        namespace: &str,
        key: &str,
        value: zbus::Variant<'_>,
    ) -> zbus::Result<()>;

    fn read(&self, namespace: &str, key: &str) -> zbus::Result<zbus::OwnedVariant>;
}


// ── DBus: ScreenSaver (primary lock/unlock source) ────────────────────────────

pub(super) async fn screensaver_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = ScreenSaverProxy::new(&connection).await?;
    let mut stream = proxy.receive_active_changed().await?;

    while let Some(signal) = stream.next().await {
        let args = signal.args()?;
        if *args.active() {
            evaluate_trigger(&Trigger::SystemLock, &rules, &event_tx).await;
        } else {
            // Emit both so SystemUnlock works even on compositors where login1 doesn't send Unlock;
            // duplicate triggers are suppressed by `is_duplicate_trigger`.
            evaluate_trigger(&Trigger::SystemUnlock, &rules, &event_tx).await;
            evaluate_trigger(&Trigger::SessionActive, &rules, &event_tx).await;
        }
    }

    Ok(())
}

// ── DBus: login1 Session (systemd-logind lock state, DE-agnostic) ─────────────

pub(super) async fn resolve_own_session_path(
    manager: &zbus::Proxy<'_>,
) -> zbus::Result<zbus::OwnedObjectPath> {
    let pid = std::process::id();
    if let Ok(path) = manager.call("GetSessionByPID", &(pid,)).await {
        return Ok(path);
    }

    if let Ok(session_id) = std::env::var("XDG_SESSION_ID")
        && let Ok(path) = manager
            .call::<_, _, zbus::OwnedObjectPath>("GetSession", &(session_id,))
            .await
        {
            return Ok(path);
        }

    #[allow(clippy::type_complexity)]
    let sessions: Vec<(String, u32, String, String, zbus::OwnedObjectPath)> =
        manager.call("ListSessions", &()).await?;

    let my_uid = instance::current_uid();
    let connection = manager.connection();
    for (_id, uid, _user, seat, path) in &sessions {
        if seat.is_empty() || my_uid.is_some_and(|u| *uid != u) {
            continue;
        }
        let props = zbus::Proxy::new(
            connection,
            "org.freedesktop.login1",
            path.clone(),
            "org.freedesktop.login1.Session",
        )
        .await?;
        if let Ok(active) = props.get_property::<bool>("Active").await
            && active {
                return Ok(path.clone());
            }
    }

    sessions
        .into_iter()
        .find(|(_, uid, _, seat, _)| !seat.is_empty() && my_uid.is_none_or(|u| *uid == u))
        .map(|(_, _, _, _, path)| path)
        .ok_or_else(|| zbus::Error::Failure("no seat-bound logind session found for current user".into()))
}

pub(super) async fn login1_session_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = login1_session_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

pub(super) async fn login1_session_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let manager: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
        .destination("org.freedesktop.login1")
        .path("/org/freedesktop/login1")
        .interface("org.freedesktop.login1.Manager")
        .build()
        .await?;

    let session_path = resolve_own_session_path(&manager).await?;

    let session: Login1SessionProxy<'_> = Login1SessionProxy::builder(connection)
        .path(session_path)
        .build()
        .await?;

    let mut lock_stream = session.receive_lock().await?;
    let mut unlock_stream = session.receive_unlock().await?;
    let mut locked_hint_stream = session.receive_locked_hint_changed().await;
    let mut idle_hint_stream = session.receive_idle_hint_changed().await;

    let mut prev_locked: Option<bool> = None;
    let mut prev_idle: Option<bool> = None;
    let mut pending_idle: Vec<tokio::task::JoinHandle<()>> = Vec::new();

    loop {
        tokio::select! {
            Some(_) = lock_stream.next() => {
                prev_locked = Some(true);
                evaluate_trigger(&Trigger::SystemLock, &rules, &event_tx).await;
            }
            Some(_) = unlock_stream.next() => {
                prev_locked = Some(false);
                evaluate_trigger(&Trigger::SystemUnlock, &rules, &event_tx).await;
            }
            Some(change) = locked_hint_stream.next() => {
                if let Ok(locked) = change.get().await {
                    IS_LOCKED.store(locked, Ordering::Relaxed);
                    let was = prev_locked.replace(locked);
                    if was.is_some() && was != Some(locked) {
                        let trigger = if locked { Trigger::SystemLock } else { Trigger::SystemUnlock };
                        evaluate_trigger(&trigger, &rules, &event_tx).await;
                    }
                }
            }
            Some(change) = idle_hint_stream.next() => {
                if let Ok(idle) = change.get().await {
                    let was = prev_idle.replace(idle);
                    if was == Some(idle) {
                        continue;
                    }
                    for handle in pending_idle.drain(..) {
                        handle.abort();
                    }
                    if was.is_none() {
                        // Skip initial cached property emission at subscription time.
                        continue;
                    }
                    if !idle {
                        evaluate_trigger(&Trigger::SessionActive, &rules, &event_tx).await;
                        continue;
                    }

                    let thresholds: HashSet<u64> = {
                        let Ok(guard) = rules.read() else { continue };
                        guard
                            .iter()
                            .filter(|r| r.enabled)
                            .flat_map(|r| {
                                r.triggers.iter().filter_map(|t| match t {
                                    Trigger::SessionIdle { seconds } => Some(*seconds),
                                    _ => None,
                                })
                            })
                            .collect()
                    };

                    for secs in thresholds {
                        let rules = rules.clone();
                        let event_tx = event_tx.clone();
                        pending_idle.push(tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_secs(secs)).await;
                            evaluate_trigger(&Trigger::SessionIdle { seconds: secs }, &rules, &event_tx).await;
                        }));
                    }
                }
            }
            else => break,
        }
    }

    for handle in pending_idle.drain(..) {
        handle.abort();
    }

    Ok(())
}

// ── DBus: login1 Manager (suspend / resume with delay inhibitor) ─────────────

async fn acquire_sleep_inhibitor(
    proxy: &Login1ManagerProxy<'_>,
) -> Option<zbus::OwnedFd> {
    match proxy
        .inhibit(
            "sleep",
            "OpenRGB Ruler",
            "Apply RGB lighting rules before system suspend",
            "delay",
        )
        .await
    {
        Ok(fd) => Some(fd),
        Err(e) => {
            log::warn!("Could not acquire sleep delay inhibitor: {e}");
            None
        }
    }
}

pub(super) async fn sleep_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = sleep_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

pub(super) async fn sleep_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let proxy = Login1ManagerProxy::new(connection).await?;
    let mut stream = proxy.receive_prepare_for_sleep().await?;
    let mut inhibitor = acquire_sleep_inhibitor(&proxy).await;

    while let Some(signal) = stream.next().await {
        let args = signal.args()?;
        if *args.start() {
            // Run suspend rule while holding the delay inhibitor so hardware updates finish
            // before systemd freezes the machine.
            if tokio::time::timeout(
                SUSPEND_ACTION_TIMEOUT,
                evaluate_trigger(&Trigger::Suspend, &rules, &event_tx),
            )
            .await
            .is_err()
            {
                log::warn!(
                    "Suspend action timed out after {}s",
                    SUSPEND_ACTION_TIMEOUT.as_secs()
                );
            }
            drop(inhibitor.take());
        } else {
            inhibitor = acquire_sleep_inhibitor(&proxy).await;
            evaluate_trigger(&Trigger::Resume, &rules, &event_tx).await;
        }
    }

    Ok(())
}

// ── DBus: UPower (AC / Battery / Low Battery) ────────────────────────────────

pub(super) async fn upower_watcher(
    system_bus: SharedSystemBus,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = get_system_connection(&system_bus).await?;
    let res = upower_watcher_inner(&connection, rules, event_tx).await;
    if res.is_err() {
        invalidate_system_connection(&system_bus, &connection).await;
    }
    res
}

pub(super) async fn upower_watcher_inner(
    connection: &zbus::Connection,
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let upower = UPowerProxy::new(connection).await?;
    let display = UPowerDeviceProxy::new(connection).await?;

    let mut on_battery_stream = upower.receive_on_battery_changed().await;
    let mut pct_stream = display.receive_percentage_changed().await;

    let mut prev_on_battery: Option<bool> = None;
    let mut low_fired: HashSet<u8> = HashSet::new();
    let has_battery = display.is_present().await.unwrap_or(false)
        && display.device_type().await.unwrap_or(0) == 2;

    loop {
        tokio::select! {
            Some(change) = on_battery_stream.next() => {
                if let Ok(on_bat) = change.get().await {
                    let was = prev_on_battery.replace(on_bat);
                    if !on_bat {
                        low_fired.clear();
                    }
                    if was.is_some() && was != Some(on_bat) {
                        let trigger = if on_bat {
                            Trigger::PowerBattery
                        } else {
                            Trigger::PowerAc
                        };
                        evaluate_trigger(&trigger, &rules, &event_tx).await;
                    }
                }
            }
            Some(change) = pct_stream.next() => {
                if !has_battery || prev_on_battery != Some(true) {
                    continue;
                }
                let Ok(pct) = change.get().await else { continue };
                let pct_u8 = pct.round().clamp(0.0, 100.0) as u8;
                let thresholds: Vec<u8> = {
                    let Ok(guard) = rules.read() else { continue };
                    let mut set = HashSet::new();
                    for r in guard.iter().filter(|r| r.enabled) {
                        for t in &r.triggers {
                            if let Trigger::BatteryLow { threshold } = t {
                                set.insert(*threshold);
                            }
                        }
                    }
                    set.into_iter().collect()
                };
                for threshold in thresholds {
                    if pct_u8 <= threshold {
                        if low_fired.insert(threshold) {
                            evaluate_trigger(
                                &Trigger::BatteryLow { threshold },
                                &rules,
                                &event_tx,
                            )
                            .await;
                        }
                    } else if pct_u8 > threshold.saturating_add(2) {
                        low_fired.remove(&threshold);
                    }
                }
            }
            else => break,
        }
    }

    Ok(())
}

// ── DBus: XDG Desktop Portal Settings (Dark / Light theme & accent color) ────

pub(super) fn parse_color_scheme_value(val: &zbus::Variant<'_>) -> Option<u32> {
    match val {
        zbus::Variant::U32(v) => Some(*v),
        zbus::Variant::Variant(inner) => parse_color_scheme_value(inner),
        _ => None,
    }
}

pub(super) fn color_scheme_to_dark(scheme: Option<u32>) -> Option<bool> {
    match scheme {
        Some(1) => Some(true),
        Some(2) => Some(false),
        _ => None,
    }
}

/// Parse `org.freedesktop.appearance` → `accent-color` (`(ddd)` RGB in `0.0..=1.0`).
pub(super) fn parse_accent_color_value(val: &zbus::Variant<'_>) -> Option<(f64, f64, f64)> {
    match val {
        zbus::Variant::Variant(inner) => parse_accent_color_value(inner),
        zbus::Variant::Structure(s) => {
            let fields = s.fields();
            if fields.len() != 3 {
                return None;
            }
            let r = match &fields[0] {
                zbus::Variant::F64(v) => *v,
                _ => return None,
            };
            let g = match &fields[1] {
                zbus::Variant::F64(v) => *v,
                _ => return None,
            };
            let b = match &fields[2] {
                zbus::Variant::F64(v) => *v,
                _ => return None,
            };
            if !(r.is_finite() && g.is_finite() && b.is_finite()) {
                return None;
            }
            Some((r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)))
        }
        _ => None,
    }
}

pub(super) async fn theme_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = PortalSettingsProxy::new(&connection).await?;
    let mut stream = proxy.receive_setting_changed().await?;

    let mut prev_scheme: Option<u32> = proxy
        .read("org.freedesktop.appearance", "color-scheme")
        .await
        .ok()
        .and_then(|v| {
            let val: zbus::Variant<'_> = v.into();
            parse_color_scheme_value(&val)
        });

    let mut prev_accent: Option<(f64, f64, f64)> = proxy
        .read("org.freedesktop.appearance", "accent-color")
        .await
        .ok()
        .and_then(|v| {
            let val: zbus::Variant<'_> = v.into();
            parse_accent_color_value(&val)
        });

    openrgb::set_system_accent_rgb(prev_accent);
    let _ = event_tx.send(WatcherEvent::SystemAppearanceUpdated {
        dark: color_scheme_to_dark(prev_scheme),
        accent: prev_accent,
    });

    while let Some(signal) = stream.next().await {
        let Ok(args) = signal.args() else { continue };
        if *args.namespace() != "org.freedesktop.appearance" {
            continue;
        }
        match *args.key() {
            "color-scheme" => {
                let Some(scheme) = parse_color_scheme_value(args.value()) else {
                    continue;
                };
                let was = prev_scheme.replace(scheme);
                if was == Some(scheme) {
                    continue;
                }
                let _ = event_tx.send(WatcherEvent::SystemAppearanceUpdated {
                    dark: color_scheme_to_dark(Some(scheme)),
                    accent: prev_accent,
                });
                match scheme {
                    1 => evaluate_trigger(&Trigger::ThemeDark, &rules, &event_tx).await,
                    2 => evaluate_trigger(&Trigger::ThemeLight, &rules, &event_tx).await,
                    0 if was == Some(1) => {
                        evaluate_trigger(&Trigger::ThemeLight, &rules, &event_tx).await
                    }
                    _ => {}
                }
            }
            "accent-color" => {
                let accent = parse_accent_color_value(args.value());
                if accent == prev_accent {
                    continue;
                }
                prev_accent = accent;
                openrgb::set_system_accent_rgb(prev_accent);
                let _ = event_tx.send(WatcherEvent::SystemAppearanceUpdated {
                    dark: color_scheme_to_dark(prev_scheme),
                    accent: prev_accent,
                });
            }
            _ => {}
        }
    }

    Ok(())
}


pub(super) async fn is_any_mpris_playing(conn: &zbus::Connection) -> zbus::Result<bool> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let names = dbus.list_names().await?;
    for name in names {
        let s = name.as_str();
        if !s.starts_with("org.mpris.MediaPlayer2.") {
            continue;
        }
        let Ok(proxy) = zbus::Proxy::new(
            conn,
            name.clone(),
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
        )
        .await
        else {
            continue;
        };
        if let Ok(status) = proxy.get_property::<String>("PlaybackStatus").await
            && status == "Playing"
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) async fn media_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    let mut conn: Option<zbus::Connection> = None;
    let mut was_playing: Option<bool> = None;

    loop {
        interval.tick().await;
        let needed = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::MediaPlaying | Trigger::MediaPaused)
        });
        if !needed {
            was_playing = None;
            continue;
        }
        if conn.is_none() {
            match zbus::Connection::session().await {
                Ok(c) => conn = Some(c),
                Err(e) => {
                    log::debug!("MPRIS session bus unavailable: {e}");
                    continue;
                }
            }
        }
        let Some(ref c) = conn else { continue };
        let playing = match is_any_mpris_playing(c).await {
            Ok(p) => p,
            Err(e) => {
                log::debug!("MPRIS query failed: {e}");
                conn = None;
                continue;
            }
        };

        if let Some(prev) = was_playing
            && prev != playing
        {
            let ev = if playing {
                Trigger::MediaPlaying
            } else {
                Trigger::MediaPaused
            };
            evaluate_trigger(&ev, &rules, &event_tx).await;
        }
        was_playing = Some(playing);
    }
}

// ── DBus: Desktop Notifications monitor (org.freedesktop.Notifications) ──────

pub(super) async fn notification_watcher(
    rules: Arc<RwLock<Vec<Rule>>>,
    event_tx: UnboundedSender<WatcherEvent>,
) -> zbus::Result<()> {
    let conn = zbus::Connection::session().await?;
    let monitoring = zbus::Proxy::new(
        &conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.Monitoring",
    )
    .await?;
    let rules_match = vec!["type='method_call',interface='org.freedesktop.Notifications',member='Notify'"];
    if monitoring.call_noreply("BecomeMonitor", &(rules_match, 0u32)).await.is_err() {
        // Bus policy may disallow BecomeMonitor; stay dormant without noisy retries.
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    }

    let mut stream = zbus::MessageStream::from(&conn);
    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else { continue };
        let has_rule = has_enabled_trigger(&rules, |t| {
            matches!(t, Trigger::NotificationReceived { .. })
        });
        if !has_rule {
            continue;
        }
        // Notify signature starts with (app_name: String, replaces_id: u32, ...)
        let body = msg.body();
        if let Ok((app_name,)) = body.deserialize::<(String,)>() {
            evaluate_trigger(
                &Trigger::NotificationReceived {
                    app_pattern: app_name,
                },
                &rules,
                &event_tx,
            )
            .await;
        }
    }
    Ok(())
}
