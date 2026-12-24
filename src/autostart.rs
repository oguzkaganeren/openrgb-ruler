#[cfg(target_os = "linux")]
fn autostart_path() -> std::path::PathBuf {
    crate::config::user_config_root()
        .join("autostart")
        .join("openrgb-ruler.desktop")
}

/// Escape an argument for the Freedesktop Desktop Entry `Exec` field and systemd `ExecStart`.
pub fn escape_desktop_exec_arg(arg: &str) -> String {
    let cleaned: String = arg.chars().filter(|&c| c != '\n' && c != '\r').collect();
    let needs_quotes = cleaned.is_empty()
        || cleaned.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '\\' | '>' | '<' | '~' | '|' | '&' | ';' | '$' | '*' | '?' | '#'
                        | '(' | ')' | '`'
                )
        });
    if !needs_quotes {
        return cleaned.replace('%', "%%");
    }
    let mut out = String::with_capacity(cleaned.len() + 2);
    out.push('"');
    for ch in cleaned.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub fn format_desktop_entry(exe_str: &str) -> String {
    let escaped = escape_desktop_exec_arg(exe_str);
    format!(
        "[Desktop Entry]\nType=Application\nName=OpenRGB Ruler\nComment=Automated RGB lighting control rules via OpenRGB\nExec={escaped} --tray\nIcon=openrgb-ruler\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
    )
}

pub fn format_systemd_user_service(exe_str: &str) -> String {
    let escaped = escape_desktop_exec_arg(exe_str);
    format!(
        "[Unit]\nDescription=OpenRGB Ruler automation daemon\nAfter=graphical-session.target\n\n[Service]\nType=simple\nExecStart={escaped} --tray\nRestart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n"
    )
}

pub fn install_systemd_user_service() -> Result<std::path::PathBuf, String> {
    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Cannot determine executable path: {e}"))?;
        let path = crate::config::user_config_root()
            .join("systemd")
            .join("user")
            .join("openrgb-ruler.service");
        let unit = format_systemd_user_service(&exe.to_string_lossy());
        crate::config::write_file_atomic(&path, unit.as_bytes())?;
        Ok(path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("systemd user services are only supported on Linux".into())
    }
}

pub fn get_autostart() -> bool {
    #[cfg(target_os = "linux")]
    {
        autostart_path().exists()
    }
    #[cfg(not(target_os = "linux"))]
    false
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let path = autostart_path();
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Cannot determine executable path: {e}"))?;
            let exe_str = exe.to_string_lossy();
            let desktop = format_desktop_entry(&exe_str);
            crate::config::write_file_atomic(&path, desktop.as_bytes())?;
        } else if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("Failed to remove .desktop file: {e}"))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enabled;
        Err("Autostart is only supported on Linux".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_exec_escaping_handles_plain_and_spaced_paths() {
        assert_eq!(
            escape_desktop_exec_arg("/usr/bin/openrgb-ruler"),
            "/usr/bin/openrgb-ruler"
        );
        assert_eq!(
            escape_desktop_exec_arg("/home/my user/openrgb \"ruler\"/bin"),
            "\"/home/my user/openrgb \\\"ruler\\\"/bin\""
        );
        let entry = format_desktop_entry("/opt/My Apps/openrgb-ruler");
        assert!(entry.contains("Exec=\"/opt/My Apps/openrgb-ruler\" --tray"));
        assert!(entry.contains("Icon=openrgb-ruler"));

        let unit = format_systemd_user_service("/usr/bin/openrgb-ruler");
        assert!(unit.contains("ExecStart=/usr/bin/openrgb-ruler --tray"));
        assert!(unit.contains("WantedBy=default.target"));

        assert_eq!(
            escape_desktop_exec_arg("/opt/100%rgb/bin\nExec=evil"),
            "/opt/100%%rgb/binExec=evil"
        );
        assert_eq!(
            escape_desktop_exec_arg("/opt/My 100% App/bin"),
            "\"/opt/My 100%% App/bin\""
        );
    }
}
