# AGENTS.md

Guidelines for AI coding agents working in the **OpenRGB Ruler** repository.

## Project Overview

**OpenRGB Ruler** is a native Linux desktop application written in **Rust (Edition 2024)** using **GPUI Kit** (`gpui-kit`), **Tokio**, **zbus** (D-Bus), and **ksni** (System Tray) to automate RGB lighting via OpenRGB based on system events (lock/unlock, suspend/resume, idle, process start/stop, time of day).

### Key Modules

- `src/main.rs` — Application entrypoint, single-instance guard, POSIX signal shutdown handler, tray service, Tokio watcher runtime, and OpenRGB shutdown hook.
- `src/instance.rs` — Per-user single-instance file lock (`File::try_lock`) and Unix socket IPC listener (forwards `SHOW` from subsequent launches to focus the existing window).
- `src/openrgb.rs` — Persistent OpenRGB SDK TCP client (`127.0.0.1:6742`, configurable via `OPENRGB_HOST` / `OPENRGB_PORT`) with automatic managed `openrgb --server` fallback and CLI fallback.
- `src/watcher.rs` — Background D-Bus (`ScreenSaver`, `systemd-logind`), `/proc` process, idle, and time-of-day watchers with trigger deduplication and `spawn_blocking` execution.
- `src/wallpaper.rs` — Desktop wallpaper detection (Waywallen / Wallpaper Engine, KDE Plasma, GNOME, Hyprland, XFCE, Cinnamon, MATE, `feh`, `nitrogen`, `OPENRGB_WALLPAPER`) and deterministic K-means RGB palette extraction.
- `src/model.rs` — Rule, trigger, RGB action, and device target models (`rules.json` backward-compatible with v1.x single-`trigger` schema).
- `src/app_state.rs` & `src/config.rs` — Thread-safe `SharedRules` state and `~/.config/openrgb-ruler/rules.json` persistence.
- `src/ui/` — GPUI Kit UI (`mod.rs`, `state.rs`, `app_view.rs`, `rule_editor.rs`).
- `src/tray.rs` & `src/autostart.rs` — StatusNotifierItem system tray and `~/.config/autostart/openrgb-ruler.desktop` management.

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
