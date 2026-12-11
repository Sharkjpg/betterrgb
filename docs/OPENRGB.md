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
