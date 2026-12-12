# Running OpenRGB headless

BetterRGB does not talk to USB/SMBus devices itself. It uses OpenRGB's SDK server, which
already supports hundreds of controllers, and sends it frames over a local TCP socket
(protocol version 3, port 6742 by default).

## Automatic (default)

When the OpenRGB backend is selected and nothing answers on `127.0.0.1:6742`, the daemon
starts

```
openrgb --server --server-port 6742
```

without a window, waits for device detection, then connects. If BetterRGB started the
server, it stops it on exit. It looks for OpenRGB in:

- Windows: `C:\Program Files\OpenRGB\OpenRGB.exe`, then `OpenRGB.exe` on `PATH`
- Linux: `/usr/bin/openrgb`, `/usr/local/bin/openrgb`, `/app/bin/openrgb`, then `PATH`

Set another path or port in the Devices view, or in `config.json`:

```json
"openrgb": { "host": "127.0.0.1", "port": 6742, "autostart": true,
             "executable": "", "stop_on_exit": true }
```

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
- Frame rate per device: USB/HID 60 FPS, SMBus/I2C 15 FPS by default (OpenRGB reports the
  bus through each device's location string). Change it per device in the Devices view.
- Frames that did not change are not sent; a device whose colors stay the same for two
  seconds is refreshed at 4 FPS.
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
