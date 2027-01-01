# Changelog

## Unreleased

- Select several presets in the Gallery with Ctrl+click, Shift+click, their checkboxes or Select all
  (Ctrl+A), then add them to a playlist or remove them from it in one click.
- Playlists: tick the playlists a preset belongs to, or make a new one, in the Gallery sidebar. Click
  a playlist above the presets to see only its presets, and to play, rename or delete it.
- Play random switches to a random preset on a timer, from all presets, a selection or a playlist.
- Pausing now keeps every device dark. Some ARGB hubs dropped the single black frame and stayed lit.
- 25 new presets, tagged by theme, color, mood and motion for the Gallery filters. Ambient: Silk
  Ribbons, Ember Bed, Candy Clouds. Nature: Moonlit Lake, Fireflies, Cherry Blossom, Snowfall, Forest
  Canopy, Magma Cracks, Pool Caustics. Abstract: Kaleidoscope, Stained Glass, Honeycomb, Double
  Helix, Liquid Chrome. Retro: Scanner, VU Meter, Disco Floor. Space: Black Hole, Spiral Galaxy,
  Meteor Shower. Reactive: Fireworks, Paint Splash. Solid: Mood Light. Utility: Focus Timer.
- New static Color Wheel preset arranges the hues around an adjustable center, in either direction.
- `betterrgb-cli reset-params` restores the active preset's default parameters.
- Fish and bash Tab completion now offers the active preset's control names after `set-param`.
- `betterrgb-cli step-param <id> <delta>` steps a slider of the active preset, for hotkeys.
- `betterrgb-cli params` lists the active preset's controls, values and ranges (`--json` for scripts).
- New Static Rainbow preset spreads the full color wheel across the setup without animating.
- New static White preset with a color temperature slider from warm (2000 K) to cool (9000 K).
- `betterrgb-cli presets --json` prints the preset list as JSON for launcher menus and scripts.
  `presets` now rejects any argument other than `--json`.
- New static Corners preset blends four corner colors across the whole setup.
- `betterrgb-cli devices --json` prints the device list as JSON for scripts. `status` and
  `devices` now reject any argument other than `--json`.
- New static Gradient preset blends two colors at an adjustable angle and softness.
- New Candle preset with a calm, warm flicker for evening lighting.
- `betterrgb-cli brightness` can now show the current level (no value) or step it (`+10` / `-10`),
  for hotkeys. Setting 0-100 works as before, but values above 100 are now rejected, not capped.
- Optional daily quiet hours turn lighting off between two local times. Quit the daemon, then add
  `"quiet_hours": {"start": "23:00", "end": "07:00"}` to the config file. Disabled devices are
  left alone, and "identify" still lights a device.
- `betterrgb-cli devices` columns line up under their headers, and `preview` rejects unknown
  options instead of ignoring them.
- New static Border preset frames the canvas with adjustable thickness and separate border and interior colors.
- `betterrgb-cli random-preset` switches to a random preset, for use on a hotkey. It never picks
  the active preset or the diagnostic Test Pattern.
- New static Stripes preset: hard-edged bands of two to four colors for flags and team colors, with
  repeat and angle controls.
- New static Spotlight preset: a soft-edged circle of one color on a background color, with
  center and radius controls.
- New static Split preset with two colors and an adjustable horizontal or vertical divider.
- `betterrgb-cli completions fish|bash` prints a tab completion script, including preset ids.
- Fixed the window slowly filling memory on Linux while the Gallery or Layout page was open
  (about 2 GB over two days).

## 0.2.2

- Restored the title bar and minimize, maximize, restore, and close controls on Windows.
- BetterRGB now restarts a local OpenRGB server after it exits when autostart is enabled.
  Automatic launches are spaced at least 30 seconds apart to avoid rapid restarts.

## 0.2.1

- Reduced render time for Nebula and Fire while preserving their noise layers and controls.

## 0.2.0

- Native drivers for open-source keyboards (Windows), found automatically on any USB VID/PID
  through QMK's raw HID interface, no setup:
  - **Vial firmware with VialRGB**: per-key direct mode with the keyboard's own LED positions
    (one color if the firmware was built without the direct effect).
  - **QMK-OpenRGB firmware** (protocol revisions D and E): per-key direct mode. OpenRGB only
    drives these after their VID/PID is added to its settings by hand.
  - **Any VIA-enabled QMK keyboard** (Keychron and other VIA boards, Vial without VialRGB): the
    whole keyboard in one color. If OpenRGB has its own driver for the keyboard, OpenRGB's wins.
  - Nothing is saved to the keyboard's EEPROM; its own effect is restored when BetterRGB lets go.
- Native keyboards are hot-plugged: a background scan picks up keyboards plugged in later and
  probes only new HID interfaces.
- `betterrgb-daemon --list-keyboards` lists the keyboards the native drivers can drive, without
  changing their lighting.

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
