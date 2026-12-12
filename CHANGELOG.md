# Changelog

## Unreleased

- Layout: Undo / Redo buttons and Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z for moves, rotation, scaling,
  the quick buttons and Auto-arrange.
- Layout: the selected device is drawn on top, so it can be moved, scaled and rotated even
  where other devices overlap it.
- Studio: a Name field sets the preset's display name (`meta.name` in the code) and updates
  the preset menu right away. Validate reads the name from the code, and gives a new, unsaved
  preset a matching file name.

## 0.1.0 (first public release)

### Lighting engine
- Rust daemon with tray icon; the Tauri control panel runs only while its window is open.
- One 2D canvas for every device (position, rotation, scale, split hubs into channels).
- 25 built-in presets as sandboxed, hot-reloaded Luau files with typed controls; Studio editor.
- Per-device frame-rate caps, unchanged frames are never re-sent, idle devices slow down and
  static presets stop rendering entirely.
- Calibration: identify a device or channel, reverse strips/rings, per-channel color order,
  resync after another RGB app takes over.
- Native Redragon K686 Pro (Eisa Pro) driver on Windows, next to OpenRGB.

### OpenRGB integration
- OpenRGB runs headless (`--server --noautoconnect`) with BetterRGB's own config folder, so a
  standalone OpenRGB install keeps its settings. ARGB zone sizes are copied over.
- Detector pruning: after a full scan, every detector that found nothing is switched off, so
  later starts skip the slow bus probing. A hardware fingerprint (USB/HID ids, GPU and SMBus
  PCI ids, RAM, OpenRGB version) triggers a rescan when hardware changes; a start that finds
  fewer devices than the last good scan rescans once automatically. `--rescan-hardware` forces it.
- Network detectors (E1.31, WLED, Hue, Nanoleaf, Yeelight...) are off unless enabled.
- OpenRGB is tied to the daemon (Windows job object / Linux parent-death signal) and never
  outlives it, even after a crash.
- Default caps: USB 30 FPS, SMBus/I2C 15 FPS, GPUs 2 FPS. Optional **Static GPU lighting**
  sends GPUs one frame per preset switch. On the test PC this took OpenRGB from ~30% of a CPU
  core to ~2% with an animated preset (details in docs/BENCHMARK.md).
- `betterrgb-daemon --profile-openrgb` ranks devices and detectors by the CPU they cost
  OpenRGB; `scripts/openrgb_cpu.ps1` samples a running OpenRGB.
