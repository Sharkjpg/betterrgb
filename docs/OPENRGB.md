# Running OpenRGB headless

BetterRGB does not talk to USB/SMBus devices itself. It uses OpenRGB's SDK server, which
already supports hundreds of controllers, and sends it frames over a local TCP socket
(protocol version 3, port 6742 by default).

## Automatic (default)

When the OpenRGB backend is selected and nothing answers on `127.0.0.1:6742`, the daemon
starts

```
openrgb --server --server-port 6742 --noautoconnect --config <BetterRGB config>/openrgb
```

headless, waits for device detection, then connects. `--server` without `--gui` never creates
OpenRGB's Qt application, so there is no window and no tray icon. `--noautoconnect` stops it
from attaching as a client to another OpenRGB already running on the port. If BetterRGB
started the server it stops it on exit; with `stop_on_exit` on, the server is also placed in a
Windows job object (Linux: `PR_SET_PDEATHSIG`), so it dies with the daemon even after a crash
or `taskkill /F`. It looks for OpenRGB in:

- Windows: `C:\Program Files\OpenRGB\OpenRGB.exe`, then `OpenRGB.exe` on `PATH`
- Linux: `/usr/bin/openrgb`, `/usr/local/bin/openrgb`, `/app/bin/openrgb`, then `PATH`

Set another path or port in the Devices view, or in `config.json`:

```json
"openrgb": { "host": "127.0.0.1", "port": 6742, "autostart": true,
             "executable": "", "stop_on_exit": true,
             "managed_config": true, "prune_detectors": true, "network_devices": false,
             "usb_fps": 30, "smbus_fps": 15, "gpu_fps": 2 }
```

## Managed config, detector pruning and the hardware check

The server BetterRGB starts uses its own config folder, `<BetterRGB config>/openrgb`
(`%APPDATA%\BetterRGB\openrgb` on Windows), never the one of a standalone OpenRGB install:

- `OpenRGB.json` is copied once from the standalone config (so detector switches and SMBus
  settings carry over), then owned by BetterRGB. `sizes.ors` (ARGB zone sizes, set in
  OpenRGB's own UI) is re-copied whenever the standalone copy is newer. Plugins are not
  loaded.
- **First start, hardware change, or `betterrgb-daemon --rescan-hardware`:** OpenRGB runs a
  full scan with `--loglevel debug`. Its log names each detector right before it runs, so
  every found controller is mapped to the detector that found it. Then every detector that
  found nothing is switched off, and OpenRGB restarts with that list. Later starts skip the
  slow bus probing of the ~1700 detectors.
- **Hardware fingerprint** (`hardware_fingerprint.json`): HID VID:PIDs, WinUSB devices, GPU
  and SMBus PCI ids (with subsystem ids), installed RAM, the OpenRGB executable size and the
  network setting, read through SetupAPI in a few milliseconds (no WMI). If it differs from
  the saved one at startup, the scan runs again. USB sticks, hubs, audio and webcams are not
  part of it.
- **Safety:** detectors the user switched off are never re-enabled; only the ones BetterRGB
  pruned are listed and restored for the next scan. If a scan finds nothing, or a controller
  cannot be mapped to a detector, nothing is pruned (retried on up to 3 later starts). If a
  normal start finds fewer devices than the last good scan, one automatic full rescan runs.
- **Network detectors** (E1.31, DDP/WLED, Philips Hue/Wiz, Nanoleaf, Yeelight, LIFX, Govee,
  Kasa, Elgato, Espurna) are off unless `"network_devices": true`; when on they are never
  pruned, since new network lights cannot be seen by the fingerprint.
- Set `"managed_config": false` to run OpenRGB with its default config, `"prune_detectors":
  false` to keep every detector on (the next start restores the pruned ones).
- OpenRGB 1.0 writes its log to the standalone `logs/` folder even with `--config`;
  BetterRGB picks the log whose `Setting config directory to ...` line names its folder.

## Finding what costs CPU

```
betterrgb-daemon --profile-openrgb [--profile-secs 10]
```

Quit BetterRGB first (the profiler needs the hardware to itself). It starts OpenRGB with the
managed config and prints, as % of one core: the idle and animated baseline, the cost of
animating each device alone, and for every active detector the CPU saved when OpenRGB runs
without it. `OpenRGB.json` is restored afterwards. `scripts/openrgb_cpu.ps1` samples a
running OpenRGB (and its busiest threads) without stopping anything.

## Starting the server manually

Auto-start runs once, when the daemon first fails to connect. If OpenRGB was closed later,
auto-start is off, or detection failed, press **Start OpenRGB** in the Devices view (or run
`betterrgb-cli start-openrgb`, or `POST /api/openrgb/start`). It starts
`openrgb --server --server-port <port>` with the same path rules as auto-start and reconnects
right away. It does nothing if BetterRGB is already connected, and it only works when the
host is this machine (`127.0.0.1`, `localhost` or `::1`).

## Running the server yourself

- Start it at login with `openrgb --server --startminimized` (or in OpenRGB's GUI:
  SDK Server tab, Start Server; Settings, "Start at login" and "Start server").
- Linux service (user unit `~/.config/systemd/user/openrgb.service`):

  ```ini
  [Unit]
  Description=OpenRGB SDK server
  [Service]
  ExecStart=/usr/bin/openrgb --server
  Restart=on-failure
  [Install]
  WantedBy=default.target
  ```

  `systemctl --user enable --now openrgb`

## Device access

- Linux: install OpenRGB's udev rules (`60-openrgb.rules`, included in distro packages and
  the AppImage instructions) so USB controllers work without root. RAM and motherboard
  lighting on SMBus needs the `i2c-dev` module (`sudo modprobe i2c-dev`, and
  `i2c-piix4`/`i2c-i801` depending on chipset). See OpenRGB's own docs for your board.
- Windows: RAM and motherboard (SMBus) lighting needs the SMBus access driver that the
  OpenRGB installer sets up; run OpenRGB once as administrator if those devices are missing.

## How BetterRGB uses the server

- Puts every device in its "Direct"/custom mode once (`SET_CUSTOM_MODE`) and then streams
  colors with `UPDATE_LEDS`.
- Frame rate per device: USB/HID 30 FPS, SMBus/I2C 15 FPS, GPUs 2 FPS by default (`usb_fps`,
  `smbus_fps`, `gpu_fps`; OpenRGB reports the bus through each device's location string).
  Change it per device in the Devices view. GPUs are low because their lighting goes
  through the graphics driver: on an RX 9070 XT each frame costs OpenRGB ~55 ms of CPU, so
  15 FPS kept a core 30% busy.
- **Static GPU lighting** (Devices view switch, `"static_gpu": true` in `config.json`): GPUs
  get the preset's colors once when you switch presets (taken 1 s in, after fade-ins), and
  again when brightness, preset parameters or device settings change, then are left alone.
  Canvas clicks don't refresh them. OpenRGB then idles at its ~2% floor while the other
  devices keep animating. OpenRGB writes each frame to the device synchronously on its
  SDK thread, so its CPU use scales with frames per second, not with LEDs.
- Frames that did not change are not sent (checked in the engine and again per device in the
  SDK client). A device whose colors stay the same for two seconds is evaluated at 4 FPS;
  a static preset stops rendering entirely, so OpenRGB receives no packets at all.
- Re-enumerates devices when OpenRGB reports a device list change, reconnects with
  back-off if the server goes away, and disables a device after 30 consecutive errors.
- Never changes OpenRGB profiles, sizes zones or writes to device flash.
- **Resync hardware** (Devices view, `betterrgb-cli resync`, `POST /api/resync`) re-applies
  direct mode on every device and re-sends the current lighting, for when another RGB program
  took a device over.

## Channel calibration

Each channel (zone) has wiring settings, in the Devices view under *Channels & wiring* and in
the Layout view for the selected item:

- **Identify** lights only that channel for 6 s, first LED green, last LED red, the rest
  pulsing white, and blacks out everything else. Use it to find which fan or strip a channel
  is, and to compare its direction with the canvas (the selected item's first LED has a green
  ring there).
- **Reverse** flips the LED order of a strip or fan ring that is wired the other way round,
  without rotating its placement.
- **Order** picks the byte order the hardware expects. If red shows as green, the channel is
  most likely `GRB`. Only the bytes on the wire change; previews keep the intended colors.

Settings are stored per zone in `config.json` (`"reverse": true`, `"color_order": "GRB"`).
CLI: `betterrgb-cli identify <device-key> [zone]`,
`betterrgb-cli device <key> --zone "Channel A1" --reverse --color-order GRB`.

## Native keyboard driver: Redragon K686 Pro

Released OpenRGB builds (0.9 and older) do not detect the Redragon K686 Pro / Eisa Pro
(Sinowealth USB `258a:010c`). On Windows BetterRGB drives it directly next to OpenRGB, with no
extra install and no admin rights:

- Detection asks the keyboard for its model id (byte 13 of feature report 0x06); only id
  0x20/0x05 (K686 Pro) is driven. Other keyboards sharing that USB id are left alone.
- Frames are 520-byte feature reports (`06 08 00 00 01 00 7A 01`, then R,G,B per key) sent by a
  small writer thread, so a write (~11.5 ms on the wire) never stalls other devices. Default
  cap 30 FPS. The keyboard leaves direct mode after about a second without a frame, so the last
  frame is repeated every 500 ms; when BetterRGB exits, the keyboard returns to its own effect.
- Key positions and LED indices come from the manufacturer's `Dev/kb/KB.ini`, so effects
  follow the real key layout (the volume knob is placed top right).
- Close the Redragon software (`OemDrv.exe`) while BetterRGB runs, or both will fight over the
  lighting. If a newer OpenRGB also detects the keyboard, BetterRGB hides OpenRGB's copy.
- Turn it off with the *Native keyboard drivers* switch in Devices (`"native_hid": false`).
- Linux/macOS: not implemented natively; OpenRGB development builds support this keyboard.

Open-source QMK keyboards (Vial, VIA, QMK-OpenRGB firmware) are driven natively too; see
[KEYBOARDS.md](KEYBOARDS.md).
