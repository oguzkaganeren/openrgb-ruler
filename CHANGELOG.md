# Changelog

All notable changes to **OpenRGB Ruler** are documented in this file.

## [3.2.0] - 2026-12-18

### Added
- **Rule Templates** (`src/templates.rs`): One-click presets in the Rules tab (`Lock Screen Off`, `Idle Dim (5m)`, `Night Warmth (22:00)`, `Battery Low Alert`, `Wallpaper Flow`, `Dark Theme Calm`).
- **Rule Groups & Switcher**: Optional `group` field on rules (backward compatible with existing `rules.json`), `Groups` quick-switcher dropdown in the Rules tab, and `--group <name>` CLI / IPC command for desktop shortcut switching.
- **System Temperature Trigger**: `TemperatureAbove` trigger reading `/sys/class/hwmon` via `spawn_blocking` with 3°C hysteresis to prevent rapid re-firing.
- **Media & Camera Triggers**: `MediaPlaying` / `MediaPaused` via MPRIS D-Bus and `CameraActive` / `CameraInactive` ("On Air") via `/proc/<pid>/fd` scanning — polled only when enabled rules use them.
- **Desktop Notifications** (`src/notify.rs`): Optional `org.freedesktop.Notifications` alerts on rule fires and OpenRGB errors, controlled in Settings (`desktop_notifications`).
- **Activity Log Filtering**: Segmented `All` / `OK` / `Errors` status filter tabs alongside live search in the Activity tab.
- **Dry-Run Rule Simulator**: `Simulate` dropdown in the Rules tab evaluates any system trigger against current local time, lock state, cooldowns, and running processes (non-blocking via `background_executor()`) without touching LED hardware.
- **Software Breathing Effect**: `RgbAction::Breathe { hex, percent, period_ms }` reuses the persistent SDK Color Flow worker to deliver smooth breathing pulses even on devices without hardware Breathing mode.
- **Undo / Redo**: 30-step rule history stack in `src/app_state.rs` with `Undo` / `Redo` actions in the Rules tab menu.
- **Active Window Trigger**: `Trigger::ActiveWindowMatch` supporting Hyprland (`hyprctl activewindow -j`) and Sway (`swaymsg -t get_tree`), polled only when enabled rules use it.
- **Gradient Wave, Battery Gradient & Ambient Sync**: `RgbAction::GradientWave`, `RgbAction::BatteryGradient` (`/sys/class/power_supply/BAT*`), and low-FPS `RgbAction::AmbientSync` (`grim` / ImageMagick `import`).
- **UX & Desktop Polish**: Group badges on rule cards, `Switch Group` tray submenu, dynamic `Simulate` menu entries (including custom temperature/window triggers), X11 `xprop` fallback for `ActiveWindowMatch`, and `--install-service` systemd user unit installer.
- **Live LED Strip Effect Preview**: Animated 16-LED preview bar in the rule editor for `Flash`, `Breathe`, `Gradient Wave`, and wallpaper `Color Flow`.

## [3.1.0] - Previous Release
- Desktop wallpaper and Waywallen RGB color sync with smooth Color Flow transitions.
- Per-zone RGB color control, zone targeting, and inline zone resizing.
- Persistent OpenRGB SDK TCP client with managed `openrgb --server` fallback.
- Single-instance lock, POSIX signal shutdown, resilient D-Bus watchers, and modularized UI/SDK architecture.
