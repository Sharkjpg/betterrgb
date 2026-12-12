# Keyboards

Most RGB keyboards are driven through [OpenRGB](OPENRGB.md). Next to it, BetterRGB drives
some keyboards itself over USB HID (Windows, no driver install, no admin rights). These are
found automatically by what the firmware answers, not by a list of USB ids, so any keyboard
running one of these firmwares works, including hand-built ones.

| Firmware | What you get | How to tell |
|---|---|---|
| **Vial** with VialRGB (most Vial boards with per-key RGB) | Every key separately, at the positions the firmware reports | Works in the Vial app with its "Lighting" tab showing VialRGB effects |
| **QMK-OpenRGB** (QMK fork with the OpenRGB protocol, revisions D/E) | Every key separately | Was flashed from the QMK-OpenRGB project |
| **QMK with VIA** (Keychron and other VIA boards, stock QMK `VIA_ENABLE`), and Vial without VialRGB | The whole keyboard in one color | Works in the VIA (or Vial) app with a Lighting tab |
| **Redragon K686 Pro** (Eisa Pro) | Every key separately | Sinowealth `258a:010c`, model id checked |

Run `betterrgb-daemon --list-keyboards` (with BetterRGB closed) to see what is found; it does
not change any lighting.

## Getting per-key control on a QMK keyboard

VIA cannot set single keys, so a VIA keyboard shows one color at a time. For per-key effects,
flash the keyboard with [Vial](https://get.vial.today) built with VialRGB
(`VIALRGB_ENABLE = yes` in `rules.mk`) and its direct effect (`RGB_MATRIX_EFFECT_VIALRGB_DIRECT`).
Without the direct effect, BetterRGB drives a VialRGB keyboard in one color.

## How it works

All three QMK protocols use QMK's raw HID interface (usage page `0xFF60`, usage `0x61`). A
background thread lists HID interfaces every 3 s and probes only ones it has not seen; a scan
with nothing new costs one SetupAPI enumeration.

- **Probe:** command `01`. VIA and Vial answer with their protocol version (`01 00 xx`), the
  QMK OpenRGB protocol with its revision (`01 0D`/`01 0E`). A VIA keyboard is then asked for
  VialRGB info (`08 40`), and if that is unsupported, for its current lighting effect, first on
  the RGB Matrix channel, then RGBLight, then the pre-channel VIA dialect. Each request puts a
  sentinel byte where the answer goes, so a firmware that echoes an unknown request unchanged
  is never mistaken for one that supports it. Keyboards without lighting are left alone.
- **VialRGB:** direct mode (effect 1), then `07 42 <first LED> <count> HSV...`, 9 LEDs per
  32-byte report. Colors are converted to QMK's HSV and scaled into the firmware's maximum
  brightness, so gradients are not clipped.
- **QMK OpenRGB:** direct mode (mode 1), then `09 <count> (index R G B)...`, 15 LEDs per
  64-byte report. LED positions come from the firmware's LED info; empty matrix slots are
  skipped.
- **VIA:** the solid-color effect (1), then the color (hue, saturation) and brightness per
  frame, two 32-byte reports.
- **Positions:** QMK reports LED positions on a 224 x 64 grid. BetterRGB estimates the key
  pitch on each axis and scales them to about 14 units per key, like OpenRGB keyboards, so
  effects follow the real layout.
- **Safety:** only RAM setters are used (`*_noeeprom` in the firmware); the VIA/Vial save
  command is never sent, so nothing wears the keyboard's EEPROM and unplugging always brings
  back the keyboard's saved effect. When BetterRGB lets go (exit, switch off, unplug), the
  effect, speed and color it found are put back.
- **With OpenRGB:** if OpenRGB lists a keyboard with the same USB VID/PID, a per-key native
  driver hides OpenRGB's entry; the one-color VIA fallback hides itself instead and never
  touches the keyboard. Two programs streaming to one keyboard would flicker.
- **Default rate:** 30 FPS (20 for keyboards with more than 150 LEDs); a per-key frame is 4 to
  12 reports. Unchanged frames are not sent.
- Close VIA, Vial or the vendor's lighting app while BetterRGB runs, or both will fight over
  the lighting. Turn native drivers off with the *Native keyboard drivers* switch in Devices
  (`"native_hid": false`).

Not supported yet: Linux and macOS (use OpenRGB there; its QMK OpenRGB support works once the
VID/PID is added to its settings), and boards with more than 255 LEDs on the QMK OpenRGB
protocol (LED indices are one byte).
