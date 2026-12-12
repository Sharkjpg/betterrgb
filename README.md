# BetterRGB

A lightweight, open-source RGB lighting controller. A small Rust daemon drives your
fans, strips, GPU, RAM and keyboard through [OpenRGB](https://openrgb.org) and sits in
the tray. The control panel is a separate Tauri window that exists only while it is
open: closing it ends the UI process and its WebView, so nothing heavy runs in the
background.

![Preset gallery with live previews](docs/images/presets.png)

- **Budget in the tray:** under 20 MB RAM, under 1% CPU, no GPU. Measured numbers are in
  [docs/BENCHMARK.md](docs/BENCHMARK.md).
- **Spatial canvas:** devices are placed on one 2D canvas (position, rotation, scale), so
  effects flow across the whole PC instead of playing per device.
- **Presets are single Lua files** with typed controls, hot-reloaded from a folder and
  sandboxed. 25 ship with the app. See [PRESET_AUTHORING.md](PRESET_AUTHORING.md).
- **Calibration:** identify any device or channel (it lights alone, first LED green, last
  red), reverse backwards strips and fan rings, fix GRB/BRG color order per channel, and resync
  after another RGB app interferes.
- **Native keyboard drivers** (Windows), next to OpenRGB, found automatically on any USB id:
  open-source QMK keyboards running **Vial (VialRGB)** or **QMK-OpenRGB** firmware per key,
  every **VIA-enabled QMK** keyboard (Keychron and the many other VIA boards) in one color, and
  the Redragon K686 Pro. See [docs/KEYBOARDS.md](docs/KEYBOARDS.md).
- **Kind to hardware:** per-device frame-rate caps (USB/ARGB 30 FPS, SMBus/I2C 15 FPS, GPUs
  2 FPS by default), unchanged frames are not re-sent, idle devices drop to a slow refresh, and
  static presets stop rendering completely until something changes. Optional **Static GPU
  lighting** sets GPUs once per preset: GPU lighting is by far the most expensive thing
  OpenRGB does (about 55 ms of CPU per frame on a Radeon RX 9070 XT).
- **Low-overhead OpenRGB:** BetterRGB runs OpenRGB headless with its own config (your
  standalone OpenRGB settings are untouched), switches off the detectors that found nothing
  so later starts skip the slow bus scan, rescans when your hardware changes, and never
  leaves OpenRGB running after it exits. `betterrgb-daemon --profile-openrgb` shows which
  device or detector costs CPU.
- No accounts, ads or telemetry. The daemon listens only on 127.0.0.1 with a per-run token.

![Spatial canvas: devices placed where they sit in the case](docs/images/layout.png)

## Install

Download the latest Windows installer (`BetterRGB_*_x64-setup.exe`) or portable `.zip`, or the
Linux `.deb` / `.tar.gz`, from the [Releases](https://github.com/Sharkjpg/betterrgb/releases)
page. For real hardware also install [OpenRGB](https://openrgb.org) 0.9 or newer; BetterRGB
finds it in the usual install folders or on `PATH` (or set its path in the Devices view).

Status: Windows 11 is the main, hardware-tested platform (AMD GPU, ARGB hub, Logitech mouse,
Redragon K686 Pro). Linux builds and passes the test suite but has seen little real hardware;
reports are welcome. BetterRGB is not affiliated with the OpenRGB project.

## Build from source

```bash
# Linux: build deps (Ubuntu/Debian; see docs/SETUP.md for Fedora/Arch)
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev \
  libssl-dev libayatana-appindicator3-dev librsvg2-dev

scripts/build.sh                 # dist/betterrgb-<version>-<target>.tar.gz
./dist/betterrgb-*/betterrgb-daemon            # tray icon; click it to open the UI
./dist/betterrgb-*/betterrgb-daemon --backend mock   # try it without RGB hardware
```

Windows: `powershell scripts\build.ps1` (add `-Bundle` for an installer). See
[docs/SETUP.md](docs/SETUP.md).

For real hardware, install OpenRGB. BetterRGB starts `openrgb --server` in the background
when it finds it; see [docs/OPENRGB.md](docs/OPENRGB.md).

## What's in the box

| Path | What it is |
|---|---|
| `crates/betterrgb-daemon` | Engine, 2D canvas mapper, hardware backends (OpenRGB SDK client, mock), rate limiter, local HTTP API, tray |
| `crates/betterrgb-presets` | Sandboxed Luau preset runtime, schema, hot-reloading library, validator/benchmark |
| `crates/betterrgb-cli` | `validate-preset`, `new-preset`, terminal `preview`, and a client for the running daemon |
| `apps/betterrgb-ui` | Tauri v2 + Vite + React + Tailwind control panel (Presets, Layout, Devices, Studio) |
| `presets/` | The 25 built-in presets |
| `scripts/bench_daemon.py` | Measures daemon RSS/CPU under a 500-LED load at 60 FPS |
| `scripts/build.sh`, `scripts/build.ps1` | Builds for Linux and Windows |

## Command line

```bash
betterrgb-cli validate-preset presets/fire.lua    # schema + runtime checks + 500-LED benchmark
betterrgb-cli validate-preset --all presets
betterrgb-cli preview presets/aurora.lua           # animated preview in the terminal
betterrgb-cli status | devices | presets
betterrgb-cli set-preset plasma speed=1.5
betterrgb-cli device mock:gpu-bar --fps 10 --brightness 60

betterrgb-daemon --help
betterrgb-daemon --rescan-hardware                 # force a new OpenRGB detector scan
betterrgb-daemon --profile-openrgb                 # rank devices/detectors by OpenRGB CPU (quit BetterRGB first)
```

### Slow fans or strips on Windows

If a native keyboard stays smooth while fans or strips stutter, check
`betterrgb-cli devices`. The reported FPS measures software updates and
can stay high even when the controller is slow. Try `betterrgb-cli resync`
first. If that fails, run `.\restart-lighting.ps1` in PowerShell from the
portable folder (or `.\scripts\restart-lighting.ps1` from the source tree).

The script briefly interrupts lighting, restarts the running daemon and
lists devices after OpenRGB reconnects. It requires a standard launch
without arguments and local OpenRGB with autostart and stop-on-exit enabled.
Only OpenRGB instances started by BetterRGB are cycled. Check the lights
visually after reconnecting.

## Development

```bash
cargo test                                         # daemon, runtime, OpenRGB protocol, API
python3 scripts/bench_daemon.py                    # resource benchmark (Linux /proc, or psutil)
cd apps/betterrgb-ui && npm install && npm run dev # UI in a browser against a running daemon:
# open http://localhost:5174/?port=47215&token=<token from daemon.json>
cd apps/betterrgb-ui && npx tauri dev              # UI in its real window
```

Architecture notes: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

MIT OR Apache-2.0.
