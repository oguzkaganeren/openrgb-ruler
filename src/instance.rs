use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::{
    fs::{MetadataExt, PermissionsExt},
    net::{UnixListener, UnixStream},
};

use tokio::sync::mpsc::UnboundedSender;

use crate::tray::TrayCmd;

/// Return the effective UID of the current process on Linux/Unix without `unsafe`.
#[cfg(unix)]
pub fn current_uid() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|m| m.uid())
}

#[cfg(not(unix))]
pub fn current_uid() -> Option<u32> {
    None
}

pub enum InstanceAcquire {
    Primary(InstanceGuard),
    AlreadyRunning { notified: bool },
}

pub struct InstanceGuard {
    _lock_file: File,
    sock_path: PathBuf,
    #[cfg(unix)]
    listener: Option<UnixListener>,
}

impl InstanceGuard {
    /// Spawn a background thread that receives single-line IPC commands from subsequent
    /// launches (e.g. `SHOW` when the user opens the app while it is already in the tray).
    #[cfg(unix)]
    pub fn spawn_listener(&mut self, tray_tx: UnboundedSender<TrayCmd>) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("openrgb-ipc".to_string())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        continue;
                    }
                    let trimmed = line.trim();
                    match trimmed {
                        "SHOW" => {
                            let _ = tray_tx.send(TrayCmd::Show);
                        }
                        "HIDE" => {
                            let _ = tray_tx.send(TrayCmd::Hide);
                        }
                        "TURN_OFF" => {
                            let _ = tray_tx.send(TrayCmd::TurnOffAll);
                        }
                        "SYNC_WALLPAPER" => {
                            let _ = tray_tx.send(TrayCmd::SyncWallpaper);
                        }
                        "RESUME" => {
                            let _ = tray_tx.send(TrayCmd::Pause(0));
                        }
                        "QUIT" => {
                            let _ = tray_tx.send(TrayCmd::Quit);
                            break;
                        }
                        "PING" | "" => {}
                        other => {
                            if let Some(target) = other.strip_prefix("RUN_RULE ") {
                                let name = target.trim();
                                if !name.is_empty() {
                                    let _ = tray_tx.send(TrayCmd::RunRule(name.to_string()));
                                }
                            } else if let Some(target) = other.strip_prefix("TOGGLE_RULE ") {
                                let name = target.trim();
                                if !name.is_empty() {
                                    let _ = tray_tx.send(TrayCmd::ToggleRule(name.to_string()));
                                }
                            } else if let Some(secs) = other.strip_prefix("PAUSE ") {
                                if let Ok(s) = secs.trim().parse::<u64>() {
                                    let _ = tray_tx.send(TrayCmd::Pause(s));
                                }
                            } else if let Some(grp) = other.strip_prefix("GROUP ") {
                                let name = grp.trim();
                                if !name.is_empty() {
                                    let _ = tray_tx.send(TrayCmd::ActivateGroup(name.to_string()));
                                }
                            } else if let Some(prof) = other.strip_prefix("PROFILE ") {
                                let name = prof.trim();
                                if !name.is_empty() {
                                    let _ = tray_tx.send(TrayCmd::LoadProfile(name.to_string()));
                                }
                            } else if let Some(rest) = other.strip_prefix("COLOR ") {
                                let mut parts = rest.split_whitespace();
                                if let Some(hex) = parts.next() {
                                    let percent = parts
                                        .next()
                                        .and_then(|p| p.parse::<u8>().ok())
                                        .unwrap_or(100)
                                        .clamp(1, 100);
                                    let _ = tray_tx.send(TrayCmd::SetColor {
                                        hex: hex.to_string(),
                                        percent,
                                    });
                                }
                            } else {
                                log::warn!("Ignoring unknown IPC command: {other}");
                            }
                        }
                    }
                }
            });
    }

    #[cfg(not(unix))]
    pub fn spawn_listener(&mut self, _tray_tx: UnboundedSender<TrayCmd>) {}
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sock_path);
    }
}

fn default_runtime_dir() -> (PathBuf, bool) {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return (PathBuf::from(trimmed), true);
        }
    }
    (std::env::temp_dir(), false)
}

fn runtime_file_names(is_private_dir: bool) -> (String, String) {
    if is_private_dir {
        (
            "openrgb-ruler.lock".to_string(),
            "openrgb-ruler.sock".to_string(),
        )
    } else {
        let suffix = current_uid()
            .map(|u| u.to_string())
            .unwrap_or_else(|| "default".to_string());
        (
            format!("openrgb-ruler-{suffix}.lock"),
            format!("openrgb-ruler-{suffix}.sock"),
        )
    }
}

/// Send a single-line IPC command to an already-running OpenRGB Ruler instance.
/// Returns `Ok(())` if delivered, or `Err` if no instance is reachable.
pub fn send_command(cmd: &str) -> Result<(), String> {
    let (dir, is_private) = default_runtime_dir();
    let (_lock_name, sock_name) = runtime_file_names(is_private);
    let sock_path = dir.join(sock_name);
    let payload = if cmd.ends_with('\n') {
        cmd.to_string()
    } else {
        format!("{cmd}\n")
    };
    if notify_existing(&sock_path, &payload) {
        Ok(())
    } else {
        Err("No running OpenRGB Ruler instance found".into())
    }
}

/// Acquire the per-user single-instance lock, or notify the already-running instance.
pub fn acquire_or_notify(start_in_tray: bool) -> Result<InstanceAcquire, String> {
    let (dir, is_private) = default_runtime_dir();
    let (lock_name, sock_name) = runtime_file_names(is_private);
    acquire_or_notify_in_dir(&dir, &lock_name, &sock_name, start_in_tray)
}

fn acquire_or_notify_in_dir(
    dir: &Path,
    lock_name: &str,
    sock_name: &str,
    start_in_tray: bool,
) -> Result<InstanceAcquire, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create runtime dir: {e}"))?;
    let lock_path = dir.join(lock_name);
    let sock_path = dir.join(sock_name);

    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("Failed to open instance lock {}: {e}", lock_path.display()))?;

    match lock_file.try_lock() {
        Ok(()) => {
            let _ = fs::remove_file(&sock_path);
            #[cfg(unix)]
            let listener = match UnixListener::bind(&sock_path) {
                Ok(l) => {
                    let _ = fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600));
                    Some(l)
                }
                Err(e) => {
                    log::warn!(
                        "Failed to bind instance socket {}: {e}",
                        sock_path.display()
                    );
                    None
                }
            };

            Ok(InstanceAcquire::Primary(InstanceGuard {
                _lock_file: lock_file,
                sock_path,
                #[cfg(unix)]
                listener,
            }))
        }
        Err(TryLockError::WouldBlock) => {
            let cmd = if start_in_tray { "PING\n" } else { "SHOW\n" };
            let notified = notify_existing(&sock_path, cmd);
            Ok(InstanceAcquire::AlreadyRunning { notified })
        }
        Err(TryLockError::Error(e)) => Err(format!("Failed to acquire instance lock: {e}")),
    }
}

#[cfg(unix)]
fn notify_existing(sock_path: &Path, cmd: &str) -> bool {
    for _ in 0..5 {
        if let Ok(mut stream) = UnixStream::connect(sock_path) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            if stream.write_all(cmd.as_bytes()).is_ok() {
                let _ = stream.flush();
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[cfg(not(unix))]
fn notify_existing(_sock_path: &Path, _cmd: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openrgb_ruler_inst_{tag}_{}_{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn current_uid_resolves_on_unix() {
        #[cfg(unix)]
        assert!(current_uid().is_some());
    }

    #[test]
    fn single_instance_blocks_second_and_forwards_show() {
        let dir = temp_dir("lock");
        let mut guard = match acquire_or_notify_in_dir(&dir, "app.lock", "app.sock", false)
            .expect("primary acquire")
        {
            InstanceAcquire::Primary(g) => g,
            InstanceAcquire::AlreadyRunning { .. } => panic!("expected primary instance"),
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        guard.spawn_listener(tx);

        match acquire_or_notify_in_dir(&dir, "app.lock", "app.sock", false)
            .expect("secondary acquire")
        {
            InstanceAcquire::Primary(_) => panic!("expected second instance to be rejected"),
            InstanceAcquire::AlreadyRunning { notified } => {
                assert!(notified, "expected primary socket to be notified");
            }
        }

        // Wait briefly for the listener thread to forward TrayCmd::Show
        let mut received_show = false;
        for _ in 0..40 {
            if let Ok(cmd) = rx.try_recv()
                && matches!(cmd, TrayCmd::Show) {
                    received_show = true;
                    break;
                }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(received_show, "expected TrayCmd::Show from IPC listener");

        drop(guard);
        assert!(!dir.join("app.sock").exists());

        // Dropping releases the lock so a new instance can become primary.
        let third = acquire_or_notify_in_dir(&dir, "app.lock", "app.sock", true)
            .expect("third acquire");
        assert!(matches!(third, InstanceAcquire::Primary(_)));
        drop(third);
        let _ = fs::remove_dir_all(&dir);
    }
}
