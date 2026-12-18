# AGENTS.md

Guidelines for AI coding agents working in the **OpenRGB Ruler** repository.

## Project Overview

**OpenRGB Ruler** is a native Linux desktop application written in **Rust (Edition 2024)** using **GPUI Kit** (`gpui-kit`), **Tokio**, **zbus** (D-Bus), and **ksni** (System Tray) to automate RGB lighting via OpenRGB based on system events (lock/unlock, suspend/resume, idle, process start/stop, time of day).

### Key Modules

- `src/main.rs` — Application entrypoint, CLI flags (`--tray`, `--run-rule`, `--profile`, `--color`, `--off`, `--sync-wallpaper`, `--export`, `--import`), single-instance guard, POSIX signal shutdown handler, tray service, Tokio watcher runtime, and OpenRGB shutdown hook.
- `src/instance.rs` — Per-user single-instance file lock (`File::try_lock`) and Unix socket IPC listener/client (forwards `SHOW` and CLI control commands to the running instance).
- `src/util.rs` — Shared `has_binary` `PATH` lookup and lightweight `RUST_LOG`-aware stderr logger (`log` crate).
- `src/openrgb/` — Persistent OpenRGB SDK TCP client (`mod.rs`, `protocol.rs`, `modes.rs`, `effects.rs`, `cli.rs`, `tests.rs`) with typed `BackendError`, managed `openrgb --server` fallback, snapshot capture/restore, name-based target resolution, smooth fade/mode/flash effects, throttled Color Flow, and CLI fallback.
- `src/watcher.rs` — Background D-Bus (`ScreenSaver`, `systemd-logind` with sleep delay inhibitor, `UPower`, `org.freedesktop.portal.Settings` theme), `/proc` process (Wine/Proton & script aware), idle, minute-aligned time-of-day, and wallpaper watchers with exponential backoff reconnect, multi-rule evaluation, guard conditions, cooldown/delay, and startup reconciliation.
- `src/wallpaper/` — Desktop wallpaper detection and palette extraction (`mod.rs`, `detect.rs`, `extract.rs`, `tests.rs`) supporting Waywallen / Wallpaper Engine, KDE Plasma, GNOME, Hyprland, XFCE, Cinnamon, MATE, `feh`, `nitrogen`, and `OPENRGB_WALLPAPER`.
- `src/model.rs` — Rule, trigger, condition, RGB action, and name-resilient device target models (`rules.json` backward-compatible with v1.x single-`trigger` schema).
- `src/app_state.rs` & `src/config.rs` — Thread-safe `SharedRules` state (save-before-commit, duplicate, import/export) and atomic `~/.config/openrgb-ruler/{rules,settings,zone_sizes}.json` persistence with corrupt-file backup.
- `src/ui/` — GPUI Kit UI (`mod.rs`, `state.rs`, `app_view/{mod,rules_tab,devices_tab,activity_tab,settings_tab}.rs`, `rule_editor/{mod,triggers,actions,targets,options}.rs`).
- `src/tray.rs` & `src/autostart.rs` — Dynamic StatusNotifierItem system tray (embedded ARGB32 icon fallback, live rule counts, profile submenu) and `~/.config/autostart/openrgb-ruler.desktop` management.

## Build & Test Commands

```bash
# Run unit & mock-SDK tests (safe, does not touch physical RGB hardware)
cargo test

# Debug build
cargo build

# Release build
cargo build --release
```

- Keep default `cargo test` fast, deterministic, and hardware-independent. Mark any tests that connect to a real `openrgb` daemon as `#[ignore]`.

## Engineering Guidelines

- **Low-latency RGB execution**: Always prefer the persistent OpenRGB SDK TCP connection in `src/openrgb.rs` over spawning `openrgb --noautoconnect` subprocesses per action. Ensure any managed `openrgb --server` child process is cleanly stopped on exit via `openrgb::shutdown()`.
- **Non-blocking UI & Async Runtime**: Never run blocking I/O, OpenRGB calls, or `/proc` scans directly on the GPUI main thread or Tokio async worker threads (use GPUI's `background_executor()` or `tokio::task::spawn_blocking`).
- **Config compatibility**: Preserve backward compatibility when deserializing `~/.config/openrgb-ruler/rules.json`.
- **Keep README / packaging accurate**: If dependencies, CLI flags, or build requirements change, check whether `README.md` or `PKGBUILD` need corresponding updates.

## Git & Commit Workflow (Required)

- **Always ask for user approval before committing**: After completing fixes, features, or refactors and verifying that `cargo test` and `cargo build` pass:
  1. Present a concise summary of the changes and the modified/added files.
  2. Propose a clear commit message.
  3. **Wait for explicit user approval** before running `git add` / `git commit`.
- **Never commit or push unprompted**: Do not run `git commit` or `git push` without explicit confirmation from the user.
- **Keep commits focused**: Only stage files related to the approved task; never commit temporary artifacts, build outputs, or unrelated changes.
