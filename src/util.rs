use std::env;
use std::path::Path;
use std::sync::OnceLock;

use chrono::Local;
use log::{Level, LevelFilter, Log, Metadata, Record};

/// Fast check for an executable binary in `PATH` without spawning a subprocess.
pub fn has_binary(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        if is_executable(&dir.join(name)) {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

struct SimpleLogger {
    default_level: LevelFilter,
    app_level: LevelFilter,
    directives: Vec<(String, LevelFilter)>,
}

fn parse_level(s: &str) -> Option<LevelFilter> {
    match s.trim().to_ascii_lowercase().as_str() {
        "off" => Some(LevelFilter::Off),
        "error" => Some(LevelFilter::Error),
        "warn" | "warning" => Some(LevelFilter::Warn),
        "info" => Some(LevelFilter::Info),
        "debug" => Some(LevelFilter::Debug),
        "trace" => Some(LevelFilter::Trace),
        _ => None,
    }
}

fn parse_rust_log(spec: &str) -> SimpleLogger {
    let mut default_level = LevelFilter::Warn;
    let mut app_level = LevelFilter::Info;
    let mut directives = Vec::new();

    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((target, lvl_str)) = part.split_once('=') {
            if let Some(lvl) = parse_level(lvl_str) {
                directives.push((target.trim().to_string(), lvl));
            }
        } else if let Some(lvl) = parse_level(part) {
            default_level = lvl;
            app_level = lvl;
        }
    }

    SimpleLogger {
        default_level,
        app_level,
        directives,
    }
}

impl SimpleLogger {
    fn level_for(&self, target: &str) -> LevelFilter {
        let mut best: Option<(usize, LevelFilter)> = None;
        for (prefix, lvl) in &self.directives {
            if (target == prefix
                || target
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|rest| rest.starts_with("::")))
                && best.is_none_or(|(len, _)| prefix.len() > len) {
                    best = Some((prefix.len(), *lvl));
                }
        }
        if let Some((_, lvl)) = best {
            return lvl;
        }
        if target == "openrgb_ruler" || target.starts_with("openrgb_ruler::") {
            self.app_level
        } else {
            self.default_level
        }
    }

    fn max_level(&self) -> LevelFilter {
        self.directives
            .iter()
            .map(|(_, l)| *l)
            .chain([self.default_level, self.app_level])
            .max()
            .unwrap_or(LevelFilter::Info)
    }
}

impl Log for SimpleLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level_for(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = Local::now().format("%H:%M:%S");
        let lvl = match record.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        };
        let target = record
            .target()
            .strip_prefix("openrgb_ruler::")
            .unwrap_or(record.target());
        eprintln!("{ts} [{lvl}] [{target}] {}", record.args());
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<SimpleLogger> = OnceLock::new();

/// Initialize the lightweight `RUST_LOG`-aware stderr logger once at startup.
pub fn init_logging() {
    let spec = env::var("RUST_LOG").unwrap_or_default();
    let logger = LOGGER.get_or_init(|| parse_rust_log(&spec));
    let _ = log::set_logger(logger);
    log::set_max_level(logger.max_level());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_log_filter_parses_defaults_and_module_overrides() {
        let def = parse_rust_log("");
        assert_eq!(def.level_for("openrgb_ruler::watcher"), LevelFilter::Info);
        assert_eq!(def.level_for("zbus::connection"), LevelFilter::Warn);

        let custom = parse_rust_log("error,openrgb_ruler::openrgb=debug,openrgb_ruler=warn");
        assert_eq!(custom.level_for("zbus"), LevelFilter::Error);
        assert_eq!(custom.level_for("openrgb_ruler::watcher"), LevelFilter::Warn);
        assert_eq!(
            custom.level_for("openrgb_ruler::openrgb::protocol"),
            LevelFilter::Debug
        );
    }

    #[test]
    fn has_binary_detects_missing_and_standard_shell() {
        #[cfg(unix)]
        assert!(has_binary("sh"));
        assert!(!has_binary("definitely_not_a_real_openrgb_binary_xyz123"));
    }
}
