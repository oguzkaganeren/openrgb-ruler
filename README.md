# OpenRGB Ruler

A native **Rust + GPUI Kit** GPU-accelerated desktop application that lets you define **trigger → RGB action** rules for automated RGB lighting control via [OpenRGB](https://openrgb.org/).

Replace manual shell scripts with a modern GUI-configurable rules engine — lock your screen, launch a game, go idle, suspend/resume, or schedule by time of day, and your RGB lighting responds automatically.

## Screenshots

### Rules
![Rules](screens/automation-rules.png)

### Devices & Wallpaper Sync
![Devices & Wallpaper Sync](screens/devices-profiles.png)

### Settings
![Settings](screens/settings.png)

## Features

- **Modern GPU-accelerated GPUI Kit UI** — custom title bar, Dark/Light theme switcher, shadcn-style sidebar navigation across **Automation Rules**, **Devices & Profiles**, and **Live Activity Log**, Lucide vector icons, and spring-animated controls
- **Slide-over Rules Editor (`Sheet`)**:
  - Create, edit, reorder priority (`▲` / `▼`), search, filter (`All` / `Active` / `Paused`), toggle, run immediately, and delete rules (with `AlertDialog` confirmation)
  - Built-in **ColorPicker** (palette grid, HSLA sliders, synced `#RRGGBB` hex input), curated LED presets, brightness scaling slider (`1–100%`), and live base → scaled LED output preview
  - Inline **Test Action** execution with spinner & real OpenRGB feedback
- **Multi-trigger rules** (20+ trigger types):
  - Screen lock / unlock (`org.freedesktop.ScreenSaver` + `systemd-logind`)
  - Process start / stop (polls `/proc`, with live running process scan in editor)
  - Session idle timeout / session active
  - System suspend / resume (`PrepareForSleep`)
  - Power source (`AC` / `Battery`) and battery low threshold (`UPower`)
  - System theme dark / light (`org.freedesktop.portal.Settings`)
  - Time of day (`HH:MM` with weekday selection)
  - Computed **Sunrise / Sunset** (with configurable latitude/longitude & minute offset)
  - Desktop wallpaper changed (Waywallen / Wallpaper Engine, KDE Plasma, GNOME, Hyprland `swww`/`hyprpaper`, XFCE, Cinnamon, MATE, `feh`, `nitrogen`, or `OPENRGB_WALLPAPER`)
  - Hardware temperature above/below threshold (`/sys/class/hwmon`, with 3°C hysteresis)
  - Media playback state (`MPRIS` Playing / Paused)
  - Camera active / inactive ("On Air" via `/dev/video*`)
  - Microphone active / inactive (PipeWire / PulseAudio via `pactl`)
  - Input / USB / Bluetooth device connected / disconnected (`/proc/bus/input/devices`)
  - Desktop notification received (`org.freedesktop.Notifications` monitor, when allowed by D-Bus)
  - Active window class/title match (Hyprland / Sway / X11)
  - App startup / shutdown triggers
- **Guard conditions & options** — `TimeRange`, `SessionLocked`, `ProcessRunning`, `PowerSource`, `BatteryLevel`, `DayOfWeek`, `ActiveGroup`, plus `stop_on_match`, `run_on_startup`, `delay_secs`, `cooldown_secs`, and automatic `restore_on_exit`
- **Rule Templates, Groups, Undo/Redo, Snooze & Dry-Run Simulator** — one-click preset templates, optional rule groups (`Gaming`, `Work`, etc.) switchable from UI or `--group`, 30-step Undo/Redo, tray/CLI snooze (`--pause`/`--resume`), dry-run trigger simulator, optional D-Bus desktop notifications, live 16-LED effect preview, and `All` / `OK` / `Errors` filtering in the Activity tab
- **Multiple RGB actions**:
  - Turn off LEDs or `Dim` currently displayed LEDs without changing hue
  - Set solid color + brightness scaling & smooth fade transitions
  - Per-zone independent RGB color assignments
  - Match desktop wallpaper colors (**Vibrant**, **Dominant**, multi-zone **Palette**, or smooth animated **Color Flow**) + brightness scaling
  - **Match System Accent** (follows `org.freedesktop.portal.Settings` accent color)
  - **Breathe**, **Gradient Wave**, **Flash**, **Battery Gradient**, **Thermal Gradient**, **Circadian Temp**, **Ambient Sync**, **Audio Reactive** (`parec`), **Sequence** (multi-step chained actions), **Restore Previous**, and hardware **Set Mode**
  - Load an OpenRGB profile
- **Per-device targeting, Wallpaper Sync & direct hardware control** — target all devices or specific devices/zones, preview and one-click sync LEDs to your active desktop wallpaper, inspect detected hardware, test device/zone colors directly, and apply saved profiles in one click
- **Live Activity Log & Toast Notifications** — chronological feed of automated rule fires, manual runs, and OpenRGB execution errors
- **System tray** (`--tray`) — `QuitMode::Explicit` keeps the rules engine running in the background when the window is closed, with quick tray actions (`Show Window`, `Hide Window`, `Enable All Rules`, `Disable All Rules`, `Sync LEDs to Wallpaper`, `Turn Off All LEDs`, `Quit`)
- **Start on login** — manages `~/.config/autostart/openrgb-ruler.desktop`

## Requirements

- Linux (Wayland or X11, Vulkan/OpenGL GPU driver, DBus session & system bus)
- [`openrgb`](https://openrgb.org/) binary in `PATH` (or a reachable OpenRGB SDK server)
- OpenRGB udev permissions (or OpenRGB server running)
- Optional: `ffmpeg` (and `ffprobe`) for sampling colors from video wallpapers (e.g. Waywallen / Wallpaper Engine)

## Build from Source

```bash
git clone https://github.com/oguzkaganeren/openrgb-ruler
cd openrgb-ruler

# Debug build
cargo build

# Release build
cargo build --release

# Run
./target/release/openrgb-ruler

# Start minimized to system tray
./target/release/openrgb-ruler --tray

# Trigger actions via CLI (forwards to the running instance, or executes directly)
./target/release/openrgb-ruler --run-rule "Gaming"
./target/release/openrgb-ruler --toggle-rule "Gaming"
./target/release/openrgb-ruler --delete-rule "Gaming"
./target/release/openrgb-ruler --group "Work"
./target/release/openrgb-ruler --install-service
./target/release/openrgb-ruler --profile "Night"
./target/release/openrgb-ruler --color 06B6D4 --brightness 80
./target/release/openrgb-ruler --sync-wallpaper
./target/release/openrgb-ruler --off
./target/release/openrgb-ruler --pause 60
./target/release/openrgb-ruler --resume
./target/release/openrgb-ruler --status [--json]
./target/release/openrgb-ruler --list-rules [--json]
./target/release/openrgb-ruler --list-groups [--json]
./target/release/openrgb-ruler --list-templates [--json]
./target/release/openrgb-ruler --list-devices [--json]
./target/release/openrgb-ruler --add-template night-mode
./target/release/openrgb-ruler --backup
./target/release/openrgb-ruler --export rules-backup.json
./target/release/openrgb-ruler --import rules-backup.json
```

## Rules Config & Environment Variables

Rules are stored at `~/.config/openrgb-ruler/rules.json` (written atomically, fully compatible with v1.x rule files; corrupt files are automatically backed up to `rules.json.corrupt.<timestamp>`).

Optional environment variables:

| Variable | Default | Description |
|----------|---------|-------------|
| `OPENRGB_HOST` | `127.0.0.1` | OpenRGB SDK server hostname/IP |
| `OPENRGB_PORT` | `6742` | OpenRGB SDK server port |
| `OPENRGB_WALLPAPER` | *(auto)* | Override wallpaper source (image path, package dir, or `#RRGGBB` hex) |
| `RUST_LOG` | `info` (app) / `warn` (deps) | Adjust stderr log verbosity (e.g. `RUST_LOG=debug` or `openrgb_ruler::watcher=debug`) |

Application preferences (theme, OpenRGB endpoint, wallpaper sync defaults, and polling intervals) are saved to `~/.config/openrgb-ruler/settings.json` and editable in the **Settings** tab.

## Stack

| Layer | Technology |
|-------|-----------|
| UI | GPUI Kit (`gpui-kit` + `gpui-component` + `gpui-kit-assets`) |
| Language | Rust (Edition 2024) |
| RGB control | Persistent OpenRGB SDK TCP client (managed `openrgb --server` + CLI fallback) |
| System events | zbus (DBus), `/proc` polling |
| System tray | ksni (StatusNotifierItem) |
| Async runtime | Tokio + GPUI executor |

## License

GNU General Public License v3.0 — see [LICENSE](LICENSE).
