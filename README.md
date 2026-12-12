# BetterRGB

A lightweight, open-source RGB lighting controller. A small Rust daemon drives your
fans, strips, GPU, RAM and keyboard through [OpenRGB](https://openrgb.org) and sits in
the tray. The control panel is a separate Tauri window that exists only while it is
open: closing it ends the UI process and its WebView, so nothing heavy runs in the
background.

- **Budget in the tray:** under 20 MB RAM, under 1% CPU, no GPU. Measured numbers are in
  [docs/BENCHMARK.md](docs/BENCHMARK.md).
- **Spatial canvas:** devices are placed on one 2D canvas (position, rotation, scale), so
  effects flow across the whole PC instead of playing per device.
- **Presets are single Lua files** with typed controls, hot-reloaded from a folder and
  sandboxed. 25 ship with the app. See [PRESET_AUTHORING.md](PRESET_AUTHORING.md).
- **Calibration:** identify any device or channel (it lights alone, first LED green, last
  red), reverse backwards strips and fan rings, fix GRB/BRG color order per channel, and resync
  after another RGB app interferes.
- **Native Redragon K686 Pro driver** (Windows), next to OpenRGB, for the keyboard released
  OpenRGB builds do not detect. See [docs/OPENRGB.md](docs/OPENRGB.md).
- **Kind to hardware:** per-device frame-rate caps (USB/ARGB 30 FPS, SMBus/I2C 15 FPS by
  default), unchanged frames are not re-sent, idle devices drop to a slow refresh, and static
  presets stop rendering completely until something changes.
- No accounts, ads or telemetry. The daemon listens only on 127.0.0.1 with a per-run token.

## Quick start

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
```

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
