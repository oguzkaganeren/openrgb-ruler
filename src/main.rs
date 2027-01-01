mod app_state;
mod autostart;
mod config;
mod instance;
mod model;
mod notify;
mod openrgb;
mod templates;
mod tray;
mod ui;
mod util;
mod wallpaper;
mod watcher;

use std::env;
use std::fs;
use std::process::ExitCode;
use std::time::Duration;

use app_state::new_shared_rules;
use config::AppSettings;
use instance::InstanceAcquire;
use model::{DeviceTarget, RgbAction, normalize_hex};
use ksni::blocking::TrayMethods as _;
use tokio::sync::mpsc;
use tray::{AppTray, TrayCmd};

#[cfg(unix)]
fn spawn_signal_handler(
    tray_tx: mpsc::UnboundedSender<TrayCmd>,
    rules: app_state::SharedRules,
    watcher_tx: mpsc::UnboundedSender<watcher::WatcherEvent>,
) {
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};

        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();

        let wait_term = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        let wait_int = async {
            if let Some(ref mut s) = sigint {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        let sig_name = tokio::select! {
            _ = wait_term => "SIGTERM",
            _ = wait_int => "SIGINT",
        };
        log::info!("[signal] Received {sig_name}, shutting down...");

        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            watcher::fire_shutdown_trigger(rules, watcher_tx),
        )
        .await;
        let _ = tokio::task::spawn_blocking(openrgb::shutdown).await;
        let _ = tray_tx.send(TrayCmd::Quit);

        // Fallback exit if the UI event loop does not quit promptly (e.g. compositor gone).
        tokio::time::sleep(Duration::from_millis(1500)).await;
        std::process::exit(0);
    });
}

fn percent_decode_query(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(val) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(val);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn handle_webhook_request(
    req: &str,
    expected_token: Option<&str>,
    tray_tx: &mpsc::UnboundedSender<TrayCmd>,
    rules: &app_state::SharedRules,
) -> (&'static str, &'static str, String) {
    let mut lines = req.lines();
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut has_origin = false;
    let mut provided_token: Option<&str> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("origin") {
                has_origin = true;
            } else if name.eq_ignore_ascii_case("authorization") {
                if let Some((scheme, tok)) = value.split_once(char::is_whitespace)
                    && scheme.eq_ignore_ascii_case("bearer")
                {
                    provided_token = Some(tok.trim());
                }
            } else if name.eq_ignore_ascii_case("x-webhook-token") {
                provided_token = Some(value);
            }
        }
    }

    if has_origin {
        return (
            "403 Forbidden",
            "",
            "{\"error\":\"cross-origin requests are not allowed\"}".to_string(),
        );
    }

    if let Some(expected) = expected_token.filter(|t| !t.is_empty()) {
        let authorized = provided_token
            .is_some_and(|tok| constant_time_eq(tok.as_bytes(), expected.as_bytes()));
        if !authorized {
            return (
                "401 Unauthorized",
                "WWW-Authenticate: Bearer\r\n",
                "{\"error\":\"unauthorized\"}".to_string(),
            );
        }
    }

    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let get_param = |key: &str| -> Option<String> {
        query.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            if k == key {
                Some(percent_decode_query(v))
            } else {
                None
            }
        })
    };

    if route == "/status" {
        if method != "GET" {
            return (
                "405 Method Not Allowed",
                "Allow: GET\r\n",
                "{\"error\":\"use GET for /status\"}".to_string(),
            );
        }
        let all = app_state::get_rules(rules);
        let active = all.iter().filter(|r| r.enabled).count();
        let paused = watcher::paused_remaining_secs();
        return (
            "200 OK",
            "",
            format!(
                "{{\"active\":{active},\"total\":{},\"paused_secs\":{paused}}}",
                all.len()
            ),
        );
    }

    let is_known_mutating = matches!(
        route,
        "/off" | "/sync-wallpaper" | "/resume" | "/pause" | "/run" | "/group" | "/color"
    );
    if is_known_mutating && method != "POST" {
        return (
            "405 Method Not Allowed",
            "Allow: POST\r\n",
            "{\"error\":\"mutating endpoints require POST\"}".to_string(),
        );
    }

    let (status, body) = match route {
        "/off" => {
            let _ = tray_tx.send(TrayCmd::TurnOffAll);
            ("200 OK", "{\"ok\":true}".to_string())
        }
        "/sync-wallpaper" => {
            let _ = tray_tx.send(TrayCmd::SyncWallpaper);
            ("200 OK", "{\"ok\":true}".to_string())
        }
        "/resume" => {
            let _ = tray_tx.send(TrayCmd::Pause(0));
            ("200 OK", "{\"ok\":true}".to_string())
        }
        "/pause" => match get_param("mins") {
            None => {
                let _ = tray_tx.send(TrayCmd::Pause(15 * 60));
                ("200 OK", "{\"ok\":true}".to_string())
            }
            Some(raw) => match raw.trim().parse::<u64>() {
                Ok(mins) if mins >= 1 => {
                    let _ = tray_tx.send(TrayCmd::Pause(mins.saturating_mul(60)));
                    ("200 OK", "{\"ok\":true}".to_string())
                }
                _ => (
                    "400 Bad Request",
                    "{\"error\":\"invalid mins param (expected positive integer)\"}".to_string(),
                ),
            },
        },
        "/run" => {
            if let Some(name) = get_param("rule")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                let _ = tray_tx.send(TrayCmd::RunRule(name));
                ("200 OK", "{\"ok\":true}".to_string())
            } else {
                ("400 Bad Request", "{\"error\":\"missing rule param\"}".to_string())
            }
        }
        "/group" => {
            if let Some(name) = get_param("name")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                let _ = tray_tx.send(TrayCmd::ActivateGroup(name));
                ("200 OK", "{\"ok\":true}".to_string())
            } else {
                ("400 Bad Request", "{\"error\":\"missing name param\"}".to_string())
            }
        }
        "/color" => {
            if let Some(hex) = get_param("hex").and_then(|h| normalize_hex(&h)) {
                let percent = match get_param("brightness") {
                    None => Ok(100u8),
                    Some(raw) => match raw.trim().parse::<u8>() {
                        Ok(p) if (1..=100).contains(&p) => Ok(p),
                        _ => Err(()),
                    },
                };
                match percent {
                    Ok(percent) => {
                        let _ = tray_tx.send(TrayCmd::SetColor { hex, percent });
                        ("200 OK", "{\"ok\":true}".to_string())
                    }
                    Err(()) => (
                        "400 Bad Request",
                        "{\"error\":\"invalid brightness param (expected 1-100)\"}".to_string(),
                    ),
                }
            } else {
                ("400 Bad Request", "{\"error\":\"invalid hex param\"}".to_string())
            }
        }
        _ => ("404 Not Found", "{\"error\":\"unknown endpoint\"}".to_string()),
    };

    (status, "", body)
}

fn spawn_webhook_server(
    port: u16,
    token: Option<String>,
    tray_tx: mpsc::UnboundedSender<TrayCmd>,
    rules: app_state::SharedRules,
) {
    let _ = std::thread::Builder::new()
        .name("openrgb-webhook".to_string())
        .spawn(move || {
            use std::io::{Read, Write};
            use std::net::TcpListener;

            let addr = ("127.0.0.1", port);
            let listener = match TcpListener::bind(addr) {
                Ok(l) => l,
                Err(e) => {
                    log::warn!("Webhook HTTP server failed to bind 127.0.0.1:{port}: {e}");
                    return;
                }
            };
            log::info!("Webhook HTTP API listening on http://127.0.0.1:{port}");
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 2048];
                let Ok(n) = stream.read(&mut buf) else { continue };
                let req = String::from_utf8_lossy(&buf[..n]);
                let (status, extra_headers, body) =
                    handle_webhook_request(&req, token.as_deref(), &tray_tx, &rules);

                let resp = format!(
                    "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
}

fn print_usage() {
    println!(
        "OpenRGB Ruler {}\n\nUSAGE:\n  openrgb-ruler [OPTIONS]\n\nOPTIONS:\n  --tray                       Start minimized to the system tray\n  --run-rule <NAME_OR_ID>      Execute a saved rule (via running instance or directly)\n  --toggle-rule <NAME_OR_ID>   Enable/disable a saved rule\n  --delete-rule <NAME_OR_ID>   Delete a saved rule from rules.json\n  --group <NAME>               Activate a rule group\n  --profile <NAME>             Load an OpenRGB profile\n  --color <HEX>                Set solid RGB color (e.g. 06B6D4)\n  --brightness <1-100>         Brightness percentage for --color (default: 100)\n  --off                        Turn off all LEDs\n  --sync-wallpaper             Sync LEDs to the active desktop wallpaper\n  --pause <MINUTES>            Snooze automation on running instance\n  --resume                     Resume automation on running instance\n  --status [--json]            Show rule counts, groups, and OpenRGB endpoint\n  --list-rules [--json]        List all saved rules and their status\n  --list-groups [--json]       List all configured rule groups and counts\n  --list-templates [--json]    List built-in rule templates\n  --list-devices [--json]      List detected OpenRGB devices and zones\n  --add-template <ID>          Add a built-in rule template to rules.json\n  --backup                     Save a timestamped backup of rules.json\n  --export <PATH>              Export rules.json to a file\n  --import <PATH>              Import/merge rules from a JSON file\n  --install-service            Install systemd user service unit\n  -V, --version                Print version\n  -h, --help                   Print this help message",
        env!("CARGO_PKG_VERSION")
    );
}

const CLI_VALUE_FLAGS: &[&str] = &[
    "--run-rule",
    "--toggle-rule",
    "--delete-rule",
    "--group",
    "--profile",
    "--color",
    "--brightness",
    "--pause",
    "--add-template",
    "--export",
    "--import",
];

const CLI_BOOL_FLAGS: &[&str] = &[
    "-h",
    "--help",
    "-V",
    "--version",
    "--tray",
    "--off",
    "--sync-wallpaper",
    "--resume",
    "--status",
    "--list-rules",
    "--list-groups",
    "--list-templates",
    "--list-devices",
    "--json",
    "--backup",
    "--install-service",
];

fn validate_cli_args(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    let mut has_json = false;
    let mut supports_json = false;
    let mut has_color = false;
    let mut has_brightness = false;
    let mut action_count = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if CLI_BOOL_FLAGS.contains(&arg) {
            if arg == "--json" {
                has_json = true;
            } else {
                if matches!(
                    arg,
                    "--status"
                        | "--list-rules"
                        | "--list-groups"
                        | "--list-templates"
                        | "--list-devices"
                ) {
                    supports_json = true;
                }
                if !matches!(arg, "-h" | "--help" | "-V" | "--version") {
                    action_count += 1;
                }
            }
            i += 1;
            continue;
        }
        if CLI_VALUE_FLAGS.contains(&arg) {
            let Some(val) = args.get(i + 1) else {
                return Err(format!("missing value for {arg}"));
            };
            if val.trim().is_empty() || val.starts_with("--") {
                return Err(format!("missing value for {arg}"));
            }
            if arg == "--color" {
                has_color = true;
                action_count += 1;
            } else if arg == "--brightness" {
                has_brightness = true;
            } else {
                action_count += 1;
            }
            i += 2;
            continue;
        }
        if let Some((flag, val)) = arg.split_once('=')
            && CLI_VALUE_FLAGS.contains(&flag)
        {
            if val.trim().is_empty() {
                return Err(format!("missing value for {flag}"));
            }
            if flag == "--color" {
                has_color = true;
                action_count += 1;
            } else if flag == "--brightness" {
                has_brightness = true;
            } else {
                action_count += 1;
            }
            i += 1;
            continue;
        }
        return Err(format!("unknown argument \"{arg}\" (run with --help for usage)"));
    }
    if action_count > 1 {
        return Err("conflicting CLI commands specified (run with --help for usage)".to_string());
    }
    if has_json && !supports_json {
        return Err(
            "--json can only be used with --status, --list-rules, --list-groups, --list-templates, or --list-devices"
                .to_string(),
        );
    }
    if has_brightness && !has_color {
        return Err("--brightness can only be used with --color".to_string());
    }
    Ok(())
}

fn parse_pause_minutes(raw: &str) -> Result<u64, String> {
    match raw.trim().parse::<u64>() {
        Ok(mins) if mins >= 1 => Ok(mins),
        _ => Err(format!(
            "invalid minutes value \"{raw}\" (expected positive integer; use --resume to unpause)"
        )),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct GroupSummary {
    name: String,
    active: usize,
    total: usize,
}

fn summarize_groups(rules: &[model::Rule]) -> Vec<GroupSummary> {
    let mut counts: std::collections::BTreeMap<String, (String, usize, usize)> =
        std::collections::BTreeMap::new();
    for r in rules {
        let Some(name) = r.group.as_deref().map(str::trim).filter(|g| !g.is_empty()) else {
            continue;
        };
        let key = name.to_ascii_lowercase();
        let entry = counts
            .entry(key)
            .or_insert_with(|| (name.to_string(), 0, 0));
        if r.enabled {
            entry.1 += 1;
        }
        entry.2 += 1;
    }
    counts
        .into_values()
        .map(|(name, active, total)| GroupSummary {
            name,
            active,
            total,
        })
        .collect()
}

fn format_devices_output(devices: &[model::RgbDevice], as_json: bool) -> String {
    if as_json {
        let items: Vec<_> = devices
            .iter()
            .map(|d| {
                serde_json::json!({
                    "id": d.id,
                    "name": d.name,
                    "total_leds": d.total_leds(),
                    "zones": d.zones,
                })
            })
            .collect();
        return serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string());
    }
    if devices.is_empty() {
        return "No OpenRGB devices detected.".to_string();
    }
    let mut lines = Vec::new();
    for dev in devices {
        lines.push(format!(
            "[{}] {} ({} LEDs, {} zone(s))",
            dev.id,
            dev.name,
            dev.total_leds(),
            dev.zones.len()
        ));
        for z in &dev.zones {
            let resize = if z.is_resizable() {
                format!(" [resizable {}-{}]", z.leds_min, z.leds_max)
            } else {
                String::new()
            };
            let color = z
                .current_hex
                .as_deref()
                .map(|h| format!(" #{h}"))
                .unwrap_or_default();
            lines.push(format!(
                "    zone {}: {} ({} LEDs){resize}{color}",
                z.id, z.name, z.leds_count
            ));
        }
    }
    lines.join("\n")
}

fn resolve_unique_rule_by_query<'a>(
    rules: &'a [model::Rule],
    query: &str,
) -> Result<&'a model::Rule, String> {
    let q = query.trim();
    if let Some(by_id) = rules.iter().find(|r| r.id == q) {
        return Ok(by_id);
    }
    let matches: Vec<&model::Rule> = rules
        .iter()
        .filter(|r| r.name.eq_ignore_ascii_case(q))
        .collect();
    match matches.as_slice() {
        [] => Err(format!("rule \"{query}\" not found")),
        [single] => Ok(*single),
        _ => Err(format!(
            "multiple rules match \"{query}\"; pass the rule ID from --list-rules --json"
        )),
    }
}

fn flag_val_from(args: &[String], flag: &str) -> Option<String> {
    for (i, a) in args.iter().enumerate() {
        if a == flag {
            return args.get(i + 1).cloned();
        }
        if let Some((k, v)) = a.split_once('=')
            && k == flag
        {
            return Some(v.to_string());
        }
    }
    None
}

fn try_handle_cli(settings: &AppSettings) -> Option<ExitCode> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Some(ExitCode::SUCCESS);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("openrgb-ruler {}", env!("CARGO_PKG_VERSION"));
        return Some(ExitCode::SUCCESS);
    }

    if let Err(err) = validate_cli_args(&args) {
        eprintln!("Error: {err}");
        return Some(ExitCode::FAILURE);
    }

    let flag_val = |flag: &str| -> Option<String> { flag_val_from(&args, flag) };

    if let Some(path) = flag_val("--export") {
        let (rules, _) = new_shared_rules();
        return Some(match app_state::export_rules_json(&rules).and_then(|json| {
            config::write_file_atomic(std::path::Path::new(&path), json.as_bytes())
        }) {
            Ok(()) => {
                println!("Exported rules to {path}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(path) = flag_val("--import") {
        let (rules, _) = new_shared_rules();
        return Some(match fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {path}: {e}"))
            .and_then(|json| app_state::import_rules_json(&rules, &json, false))
        {
            Ok(count) => {
                println!("Imported {count} rule(s) from {path}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(rule_query) = flag_val("--run-rule") {
        if instance::send_command(&format!("RUN_RULE {rule_query}")).is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        let rule = match resolve_unique_rule_by_query(&all, &rule_query) {
            Ok(r) => r.clone(),
            Err(err) => {
                eprintln!("Error: {err}");
                return Some(ExitCode::FAILURE);
            }
        };
        let res = openrgb::execute_action(&rule.action, &rule.device_target);
        openrgb::shutdown();
        return Some(match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(profile) = flag_val("--profile") {
        if instance::send_command(&format!("PROFILE {profile}")).is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let res = openrgb::execute_action(&RgbAction::LoadProfile { name: profile }, &DeviceTarget::All);
        openrgb::shutdown();
        return Some(match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if args.iter().any(|a| a == "--install-service") {
        return Some(match autostart::install_systemd_user_service() {
            Ok(path) => {
                println!("Installed systemd user unit: {}", path.display());
                println!("Enable with: systemctl --user enable --now openrgb-ruler.service");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(group_name) = flag_val("--group") {
        if instance::send_command(&format!("GROUP {group_name}")).is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let (rules, warn) = new_shared_rules();
        if let Some(w) = warn {
            eprintln!("Warning: {w}");
        }
        return Some(match app_state::activate_group(&rules, &group_name) {
            Ok(n) => {
                println!("Activated group \"{group_name}\" ({n} rule(s)).");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(hex_raw) = flag_val("--color") {
        let Some(hex) = normalize_hex(&hex_raw) else {
            eprintln!("Error: invalid hex color \"{hex_raw}\"");
            return Some(ExitCode::FAILURE);
        };
        let percent = match flag_val("--brightness") {
            None => 100u8,
            Some(v) => match v.trim().parse::<u8>() {
                Ok(p) if (1..=100).contains(&p) => p,
                _ => {
                    eprintln!("Error: invalid brightness \"{v}\" (expected 1-100)");
                    return Some(ExitCode::FAILURE);
                }
            },
        };
        if instance::send_command(&format!("COLOR {hex} {percent}")).is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let res = openrgb::execute_action(
            &RgbAction::SetColor {
                hex,
                percent,
                transition_ms: 0,
            },
            &DeviceTarget::All,
        );
        openrgb::shutdown();
        return Some(match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if args.iter().any(|a| a == "--off") {
        if instance::send_command("TURN_OFF").is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let res = openrgb::execute_action(&RgbAction::TurnOff, &DeviceTarget::All);
        openrgb::shutdown();
        return Some(match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    let as_json = args.iter().any(|a| a == "--json");

    if args.iter().any(|a| a == "--status") {
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        let active = all.iter().filter(|r| r.enabled).count();
        let groups = app_state::list_groups(&rules);
        if as_json {
            let payload = serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "active_rules": active,
                "total_rules": all.len(),
                "groups": groups,
                "openrgb_host": settings.openrgb_host,
                "openrgb_port": settings.openrgb_port,
                "webhook_port": settings.webhook_port.filter(|&p| p > 0),
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
            );
            return Some(ExitCode::SUCCESS);
        }
        println!("OpenRGB Ruler {}", env!("CARGO_PKG_VERSION"));
        println!("Rules: {active} / {} active", all.len());
        if !groups.is_empty() {
            println!("Groups: {}", groups.join(", "));
        }
        println!("OpenRGB endpoint: {}:{}", settings.openrgb_host, settings.openrgb_port);
        if let Some(port) = settings.webhook_port.filter(|&p| p > 0) {
            println!("Webhook API: http://127.0.0.1:{port}");
        }
        return Some(ExitCode::SUCCESS);
    }

    if args.iter().any(|a| a == "--list-rules") {
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        if as_json {
            let items: Vec<_> = all
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "id": r.id,
                        "name": r.name,
                        "enabled": r.enabled,
                        "group": r.group,
                        "action": r.action.summary(),
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
            );
            return Some(ExitCode::SUCCESS);
        }
        for r in all {
            let state = if r.enabled { "ON " } else { "OFF" };
            let grp = r
                .group
                .as_deref()
                .map(|g| format!(" [{g}]"))
                .unwrap_or_default();
            println!("[{state}] {}{grp} -> {}", r.name, r.action.summary());
        }
        return Some(ExitCode::SUCCESS);
    }

    if args.iter().any(|a| a == "--list-groups") {
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        let summaries = summarize_groups(&all);
        if as_json {
            let items: Vec<_> = summaries
                .iter()
                .map(|g| {
                    serde_json::json!({
                        "name": g.name,
                        "active": g.active,
                        "total": g.total,
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
            );
            return Some(ExitCode::SUCCESS);
        }
        if summaries.is_empty() {
            println!("No rule groups configured.");
        } else {
            for g in summaries {
                println!("{:<20} ({} / {} active)", g.name, g.active, g.total);
            }
        }
        return Some(ExitCode::SUCCESS);
    }

    if args.iter().any(|a| a == "--list-templates") {
        if as_json {
            let items: Vec<_> = templates::RULE_TEMPLATES
                .iter()
                .map(|tpl| {
                    serde_json::json!({
                        "id": tpl.id,
                        "name": tpl.name,
                        "description": tpl.description,
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
            );
            return Some(ExitCode::SUCCESS);
        }
        for tpl in templates::RULE_TEMPLATES {
            println!("{:<18} {} — {}", tpl.id, tpl.name, tpl.description);
        }
        return Some(ExitCode::SUCCESS);
    }

    if args.iter().any(|a| a == "--list-devices") {
        let (available, devices, _profiles, err) = openrgb::refresh_hardware();
        openrgb::shutdown();
        if !available || (devices.is_empty() && err.is_some()) {
            eprintln!(
                "Error: {}",
                err.unwrap_or_else(|| "OpenRGB server/binary unavailable".to_string())
            );
            return Some(ExitCode::FAILURE);
        }
        println!("{}", format_devices_output(&devices, as_json));
        return Some(ExitCode::SUCCESS);
    }

    if let Some(tpl_id) = flag_val("--add-template") {
        let Some(rule) = templates::build_template_rule(&tpl_id) else {
            let valid: Vec<&str> = templates::RULE_TEMPLATES.iter().map(|t| t.id).collect();
            eprintln!(
                "Error: unknown template \"{tpl_id}\". Available: {}",
                valid.join(", ")
            );
            return Some(ExitCode::FAILURE);
        };
        let name = rule.name.clone();
        let (rules, _) = new_shared_rules();
        return Some(match app_state::add_rule(&rules, rule) {
            Ok(()) => {
                println!("Added template rule \"{name}\" ({tpl_id}).");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(rule_query) = flag_val("--toggle-rule") {
        if instance::send_command(&format!("TOGGLE_RULE {rule_query}")).is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        let found = match resolve_unique_rule_by_query(&all, &rule_query) {
            Ok(r) => (r.id.clone(), r.name.clone()),
            Err(err) => {
                eprintln!("Error: {err}");
                return Some(ExitCode::FAILURE);
            }
        };
        let next_res = app_state::toggle_rule(&rules, &found.0);
        return Some(match next_res {
            Ok(Some(next)) => {
                println!(
                    "Rule \"{}\" is now {}.",
                    found.1,
                    if next { "enabled" } else { "paused" }
                );
                ExitCode::SUCCESS
            }
            Ok(None) => {
                eprintln!("Error: rule \"{rule_query}\" not found");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(rule_query) = flag_val("--delete-rule") {
        let (rules, _) = new_shared_rules();
        let all = app_state::get_rules(&rules);
        let found = match resolve_unique_rule_by_query(&all, &rule_query) {
            Ok(rule) => (rule.id.clone(), rule.name.clone()),
            Err(err) => {
                eprintln!("Error: {err}");
                return Some(ExitCode::FAILURE);
            }
        };
        return Some(match app_state::delete_rule(&rules, &found.0) {
            Ok(()) => {
                println!("Deleted rule \"{}\" ({}).", found.1, found.0);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if let Some(mins_str) = flag_val("--pause") {
        let mins = match parse_pause_minutes(&mins_str) {
            Ok(m) => m,
            Err(err) => {
                eprintln!("Error: {err}");
                return Some(ExitCode::FAILURE);
            }
        };
        let secs = mins.saturating_mul(60);
        if instance::send_command(&format!("PAUSE {secs}")).is_ok() {
            println!("Paused automation for {mins} minute(s).");
            return Some(ExitCode::SUCCESS);
        }
        eprintln!("Error: no running OpenRGB Ruler instance found.");
        return Some(ExitCode::FAILURE);
    }

    if args.iter().any(|a| a == "--resume") {
        if instance::send_command("RESUME").is_ok() {
            println!("Resumed automation.");
            return Some(ExitCode::SUCCESS);
        }
        eprintln!("Error: no running OpenRGB Ruler instance found.");
        return Some(ExitCode::FAILURE);
    }

    if args.iter().any(|a| a == "--backup") {
        return Some(match config::backup_rules_timestamped() {
            Ok(path) => {
                println!("Backed up rules to {}", path.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    if args.iter().any(|a| a == "--sync-wallpaper") {
        if instance::send_command("SYNC_WALLPAPER").is_ok() {
            return Some(ExitCode::SUCCESS);
        }
        let res = openrgb::execute_action(
            &RgbAction::MatchWallpaper {
                mode: settings.wallpaper_mode,
                percent: settings.wallpaper_brightness.clamp(1, 100),
                flow_speed_ms: settings.flow_speed_ms,
                flow_fps: settings.flow_fps,
            },
            &DeviceTarget::All,
        );
        openrgb::shutdown();
        return Some(match res {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        });
    }

    None
}

fn main() -> ExitCode {
    util::init_logging();
    let settings = config::load_settings();
    openrgb::configure_endpoint(settings.openrgb_host.clone(), settings.openrgb_port);
    watcher::configure_poll_intervals(settings.process_poll_ms, settings.wallpaper_poll_ms);
    if let (Some(lat), Some(lon)) = (settings.latitude, settings.longitude) {
        watcher::configure_location(lat, lon);
    }
    notify::set_enabled(settings.desktop_notifications);

    if let Some(code) = try_handle_cli(&settings) {
        return code;
    }

    let start_in_tray = env::args().any(|a| a == "--tray");

    let mut _instance_guard = match instance::acquire_or_notify(start_in_tray) {
        Ok(InstanceAcquire::Primary(guard)) => Some(guard),
        Ok(InstanceAcquire::AlreadyRunning { notified }) => {
            if start_in_tray {
                eprintln!("OpenRGB Ruler is already running.");
            } else if notified {
                eprintln!("OpenRGB Ruler is already running; focusing existing window.");
            } else {
                eprintln!("OpenRGB Ruler is already running (could not reach IPC socket).");
            }
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            log::warn!("Instance lock warning: {err}");
            None
        }
    };

    let (rules, startup_warning) = new_shared_rules();
    let (tray_tx, tray_rx) = mpsc::unbounded_channel();
    let (watcher_tx, watcher_rx) = mpsc::unbounded_channel::<watcher::WatcherEvent>();

    if let Some(ref mut guard) = _instance_guard {
        guard.spawn_listener(tray_tx.clone());
    }

    // ksni runs the system tray on its own background D-Bus thread
    let tray_handle = match AppTray::new(tray_tx.clone(), !start_in_tray)
        .assume_sni_available(true)
        .spawn()
    {
        Ok(handle) => Some(handle),
        Err(err) => {
            log::warn!("System tray unavailable: {err}");
            None
        }
    };

    if let Some(port) = settings.webhook_port.filter(|&p| p > 0) {
        spawn_webhook_server(
            port,
            settings.webhook_token.clone(),
            tray_tx.clone(),
            rules.clone(),
        );
    }

    // Background Tokio runtime runs all DBus, process, idle, schedule, and signal handlers
    let rules_for_watchers = rules.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        rt.block_on(async move {
            #[cfg(unix)]
            spawn_signal_handler(tray_tx, rules_for_watchers.clone(), watcher_tx.clone());
            watcher::start_watchers(rules_for_watchers, watcher_tx);
            std::future::pending::<()>().await
        });
    });

    ui::run_app(
        start_in_tray,
        rules,
        settings,
        startup_warning,
        tray_handle,
        tray_rx,
        watcher_rx,
    );
    openrgb::shutdown();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_arg_validation_rejects_unknown_flags_and_missing_values() {
        let s = |items: &[&str]| -> Vec<String> { items.iter().map(|v| (*v).to_string()).collect() };

        assert!(validate_cli_args(&s(&[])).is_ok());
        assert!(validate_cli_args(&s(&["--tray"])).is_ok());
        assert!(validate_cli_args(&s(&["--color", "06B6D4", "--brightness", "80"])).is_ok());
        assert!(validate_cli_args(&s(&["--color=06B6D4", "--brightness=80"])).is_ok());
        assert!(validate_cli_args(&s(&["--status", "--json"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-rules", "--json"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-groups", "--json"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-templates", "--json"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-devices"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-devices", "--json"])).is_ok());
        assert!(validate_cli_args(&s(&["--list-devices", "--status"])).is_err());
        assert!(validate_cli_args(&s(&["--delete-rule", "Gaming"])).is_ok());
        assert!(validate_cli_args(&s(&["--delete-rule=rule-1"])).is_ok());
        assert!(validate_cli_args(&s(&["--delete-rule"])).is_err());
        assert!(validate_cli_args(&s(&["--delete-rule", "Gaming", "--off"])).is_err());
        assert_eq!(
            flag_val_from(&s(&["--color=06B6D4"]), "--color").as_deref(),
            Some("06B6D4")
        );

        assert!(validate_cli_args(&s(&["--json"])).is_err());
        assert!(validate_cli_args(&s(&["--off", "--json"])).is_err());
        assert!(validate_cli_args(&s(&["--brightness", "50"])).is_err());
        assert!(validate_cli_args(&s(&["--brightness=50", "--off"])).is_err());
        assert_eq!(parse_pause_minutes("15"), Ok(15));
        assert!(parse_pause_minutes("0").is_err());
        assert!(parse_pause_minutes("abc").is_err());

        assert!(validate_cli_args(&s(&["--color"])).is_err());
        assert!(validate_cli_args(&s(&["--color="])).is_err());
        assert!(validate_cli_args(&s(&["--color", "--off"])).is_err());
        assert!(validate_cli_args(&s(&["--add-template"])).is_err());
        assert!(validate_cli_args(&s(&["--bogus"])).is_err());
        assert!(validate_cli_args(&s(&["unexpected-positional"])).is_err());
        assert!(validate_cli_args(&s(&["--off", "--color", "06B6D4"])).is_err());
        assert!(validate_cli_args(&s(&["--status", "--list-rules"])).is_err());
        assert!(validate_cli_args(&s(&["--tray", "--off"])).is_err());
        assert!(validate_cli_args(&s(&["--export", "a.json", "--import", "b.json"])).is_err());
    }

    #[test]
    fn percent_decode_query_handles_utf8_hex_and_malformed_sequences() {
        assert_eq!(percent_decode_query("Night+Warmth%20Mode"), "Night Warmth Mode");
        assert_eq!(percent_decode_query("%2306B6D4"), "#06B6D4");
        assert_eq!(percent_decode_query("Gece%20I%C5%9F%C4%B1%C4%9F%C4%B1"), "Gece Işığı");
        assert_eq!(percent_decode_query("100%ZZ%2"), "100%ZZ%2");
    }

    #[test]
    fn webhook_blocks_get_mutations_and_cross_origin_and_enforces_token() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let rules = std::sync::Arc::new(std::sync::RwLock::new(Vec::new()));

        let (status, _, _) = handle_webhook_request("GET /status HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", None, &tx, &rules);
        assert_eq!(status, "200 OK");

        let (status, headers, _) = handle_webhook_request("GET /off HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", None, &tx, &rules);
        assert_eq!(status, "405 Method Not Allowed");
        assert!(headers.contains("Allow: POST"));
        assert!(rx.try_recv().is_err());

        let (status, _, _) = handle_webhook_request(
            "POST /off HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "403 Forbidden");
        assert!(rx.try_recv().is_err());

        let (status, _, _) = handle_webhook_request(
            "POST /off HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            Some("secret-token"),
            &tx,
            &rules,
        );
        assert_eq!(status, "401 Unauthorized");
        assert!(rx.try_recv().is_err());

        let (status, _, _) = handle_webhook_request(
            "POST /color?hex=FF00AA&brightness=50 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: BEARER secret-token\r\n\r\n",
            Some("secret-token"),
            &tx,
            &rules,
        );
        assert_eq!(status, "200 OK");
        assert!(matches!(
            rx.try_recv(),
            Ok(TrayCmd::SetColor { ref hex, percent: 50 }) if hex == "FF00AA"
        ));

        let (status, _, _) = handle_webhook_request(
            "POST /pause?mins=0 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "400 Bad Request");

        let (status, _, _) = handle_webhook_request(
            "POST /pause?mins=abc HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "400 Bad Request");

        let (status, _, _) = handle_webhook_request(
            "POST /color?hex=FF00AA&brightness=0 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "400 Bad Request");

        let (status, _, _) = handle_webhook_request(
            "POST /run?rule=%20%20 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "400 Bad Request");

        let (status, _, _) = handle_webhook_request(
            "POST /group?name=+ HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            None,
            &tx,
            &rules,
        );
        assert_eq!(status, "400 Bad Request");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn summarize_groups_counts_active_and_total_sorted() {
        let make = |id: &str, group: Option<&str>, enabled: bool| model::Rule {
            id: id.into(),
            name: id.into(),
            enabled,
            triggers: vec![model::Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: vec![],
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: group.map(ToString::to_string),
            restore_on_exit: false,
        };
        let rules = vec![
            make("g", None, true),
            make("w1", Some("Work"), true),
            make("w2", Some(" work "), false),
            make("gm", Some("Gaming"), true),
            make("blank", Some("   "), true),
        ];
        assert_eq!(
            summarize_groups(&rules),
            vec![
                GroupSummary {
                    name: "Gaming".into(),
                    active: 1,
                    total: 1,
                },
                GroupSummary {
                    name: "Work".into(),
                    active: 1,
                    total: 2,
                },
            ]
        );
    }

    #[test]
    fn resolve_unique_rule_handles_id_name_missing_and_ambiguous() {
        let make = |id: &str, name: &str| model::Rule {
            id: id.into(),
            name: name.into(),
            enabled: true,
            triggers: vec![model::Trigger::SystemLock],
            action: RgbAction::TurnOff,
            device_target: DeviceTarget::All,
            conditions: vec![],
            stop_on_match: false,
            run_on_startup: false,
            delay_secs: 0,
            cooldown_secs: 0,
            group: None,
            restore_on_exit: false,
        };
        let rules = vec![
            make("id-1", "Night Mode"),
            make("id-2", "Gaming"),
            make("id-3", "gaming"),
        ];
        assert_eq!(
            resolve_unique_rule_by_query(&rules, "night mode").unwrap().id,
            "id-1"
        );
        assert_eq!(
            resolve_unique_rule_by_query(&rules, "id-3").unwrap().id,
            "id-3"
        );
        assert!(resolve_unique_rule_by_query(&rules, "Gaming").is_err());
        assert!(resolve_unique_rule_by_query(&rules, "Missing").is_err());
    }

    #[test]
    fn format_devices_output_renders_text_and_json() {
        assert_eq!(
            format_devices_output(&[], false),
            "No OpenRGB devices detected."
        );
        assert_eq!(format_devices_output(&[], true), "[]");

        let devices = vec![model::RgbDevice {
            id: 0,
            name: "MSI Mystic Light".to_string(),
            zones: vec![
                model::RgbZone {
                    id: 0,
                    name: "JRAINBOW1".to_string(),
                    leds_count: 16,
                    leds_min: 0,
                    leds_max: 120,
                    current_hex: Some("06B6D4".to_string()),
                },
                model::RgbZone {
                    id: 1,
                    name: "Onboard LED".to_string(),
                    leds_count: 4,
                    leds_min: 4,
                    leds_max: 4,
                    current_hex: None,
                },
            ],
        }];

        let text = format_devices_output(&devices, false);
        assert!(text.contains("[0] MSI Mystic Light (20 LEDs, 2 zone(s))"));
        assert!(text.contains("zone 0: JRAINBOW1 (16 LEDs) [resizable 0-120] #06B6D4"));
        assert!(text.contains("zone 1: Onboard LED (4 LEDs)"));

        let json = format_devices_output(&devices, true);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "MSI Mystic Light");
        assert_eq!(arr[0]["total_leds"], 20);
        assert_eq!(arr[0]["zones"][0]["name"], "JRAINBOW1");
    }
}
