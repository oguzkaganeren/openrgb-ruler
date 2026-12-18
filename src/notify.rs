use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

static NOTIFICATIONS_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(enabled: bool) {
    NOTIFICATIONS_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn is_enabled() -> bool {
    NOTIFICATIONS_ENABLED.load(Ordering::Relaxed)
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<&str>,
        hints: HashMap<&str, zbus::Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;
}

/// Send a best-effort desktop notification via `org.freedesktop.Notifications` if enabled.
pub async fn send_if_enabled(summary: String, body: String, is_error: bool) {
    if !is_enabled() {
        return;
    }
    if let Err(err) = send_raw(&summary, &body, is_error).await {
        log::debug!("Desktop notification failed: {err}");
    }
}

async fn send_raw(summary: &str, body: &str, is_error: bool) -> zbus::Result<()> {
    let conn = zbus::Connection::session().await?;
    let proxy = NotificationsProxy::new(&conn).await?;
    let mut hints = HashMap::new();
    let urgency: u8 = if is_error { 2 } else { 1 };
    hints.insert("urgency", zbus::Variant::from(urgency));
    let _ = proxy
        .notify(
            "OpenRGB Ruler",
            0,
            "openrgb-ruler",
            summary,
            body,
            Vec::new(),
            hints,
            4000,
        )
        .await?;
    Ok(())
}
