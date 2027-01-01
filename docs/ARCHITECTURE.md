# Architecture

```
 ┌──────────────── betterrgb-daemon (always on, ~10 MB) ────────────────┐
 │  engine thread ─ preset runtime (Luau, sandboxed) ─ hot reloader      │
 │       │  2D canvas mapper: device placement → normalized LED x,y      │
 │       │  per-device scheduler: FPS cap, dirty-frame skip, idle back-off│
 │       ▼                                                               │
 │  HardwareBackend ── OpenRgbSdkBackend (TCP :6742) ── openrgb --server  │
 │                 └─ MockBackend (fans, strip, GPU bar, keyboard)        │
 │  API thread: HTTP on 127.0.0.1 + per-run token ◄────────────┐         │
 │  tray thread (StatusNotifierItem on Linux, Shell_NotifyIcon on Windows)│
 └──────────────────────────────────────────────────────────────┼────────┘
                      tray click: spawn ▼                        │ fetch()
 ┌──────── betterrgb-ui (only while the window is open) ────────┴────────┐
 │  Tauri v2 shell (Rust) + WebView (WebView2 / WebKitGTK)                │
 │  React views: Presets · Layout · Devices · Studio                     │
 │  window closed → process exits → WebView processes end                │
 └────────────────────────────────────────────────────────────────────────┘
```

## Why two processes

A WebView costs 100+ MB and wakes up regularly. Keeping it in a separate process that
exits when its window closes is the only way to guarantee the tray budget: the daemon
links no WebView, GTK or GPU libraries (the benchmark checks its memory maps), and the
UI's memory is returned to the OS when the window closes. The tray relaunches the UI; the
UI starts the daemon if it is not running.

## Daemon

- **Engine thread** owns all state (no locks). Other threads send it closures over a
  channel (`EngineHandle::call`). It sleeps until the next device is due, so CPU use
  scales with the frame rates actually needed.
- **Canvas mapper** turns each device's LED layout (ring, strip, matrix, from the
  backend) into canvas coordinates with its placement (translate, rotate, scale), then
  normalizes to 0..1. Effects only see `(x, y)`.
- **Static sleep**: when every device is idle and the preset has no `update` hook, the
  engine renders it at two far-away times; if the picture is unchanged, it stops rendering
  entirely (no 4 FPS checks) until a preset, parameter, layout, brightness, trigger or device
  change wakes it.
- **Native HID**: `CompositeBackend` merges OpenRGB's devices with devices BetterRGB drives
  itself (`hardware/native`, Windows): QMK raw HID keyboards (`native/qmk`: VialRGB, QMK
  OpenRGB protocol, VIA lighting) and the Redragon K686 Pro. A background thread lists HID
  interfaces every 3 s and probes only new ones. Each native device has a writer thread that
  takes the newest frame (and repeats it as a keepalive for devices that need one). If OpenRGB
  lists the same USB VID/PID, a per-key native driver hides OpenRGB's entry and a one-color
  fallback hides itself.
- **Scheduler**: every device has its own next-due time. The cap comes from its bus
  (USB 60, SMBus/I2C 15, network 30) unless set by the user. A frame identical to the last
  one sent is skipped; after 2 s of identical frames the device is checked at 4 FPS.
  Disabled devices are neither rendered nor sent.
- **Preset runtime**: one Luau VM (mlua, JIT where available) with a frozen, whitelisted
  environment per preset; 24 MB memory cap; a watchdog interrupts calls over 250 ms.
  LEDs are rendered in batches by a trusted Lua loop that writes into a byte buffer, so
  there is one Rust→Lua call per device per frame.
- **Hot reload**: the presets folder is rescanned every 500 ms (file size and mtime). A
  changed file is compiled; on success the active instance is replaced and its state
  re-initialized, on failure the previous version keeps running and the error is shown.
- **API**: tiny_http on `127.0.0.1:47215` (next free port if taken). The port and a
  random token are written to `daemon.json` (owner-only permissions); every request
  except `/api/ping` must send the token, and requests with a foreign `Host` header are
  refused (DNS-rebinding protection).

## UI

The UI never renders lighting itself. Gallery thumbnails come from `/api/previews`
(tiny frames rendered by the daemon at ~8 FPS while visible; always the same URL, because
WebKit keeps a CORS preflight in memory for every new one), the Layout view polls
`/api/frame` for live LED colors, and Preset Studio compiles and renders through
`/api/studio/*` in a separate scratch instance so editing never disturbs the lights.

## Repository

| Crate | Depends on |
|---|---|
| `betterrgb-presets` | mlua (Luau) |
| `betterrgb-daemon` | presets, tiny_http, serde, ksni (Linux tray), tray-icon + windows-sys (Windows tray) |
| `betterrgb-cli` | presets, daemon (paths) |
| `apps/betterrgb-ui/src-tauri` | tauri, daemon (paths only, no default features) |
