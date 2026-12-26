# Setup

## Requirements

- Rust stable (1.80+), Node.js 20+ and npm.
- Linux: WebKitGTK 4.1 and friends (for the UI window), plus OpenRGB for real hardware.
  - Ubuntu/Debian: `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`
  - Fedora: `sudo dnf install webkit2gtk4.1-devel openssl-devel libxdo-devel libappindicator-gtk3-devel librsvg2-devel`
  - Arch: `sudo pacman -S webkit2gtk-4.1 base-devel openssl xdotool libappindicator-gtk3 librsvg`
- Windows 10/11: Rust with the MSVC toolchain (Visual Studio Build Tools, "Desktop
  development with C++"), Node.js. WebView2 ships with Windows.

## Build

| | Linux | Windows |
|---|---|---|
| Portable folder + archive | `scripts/build.sh` | `scripts\build.ps1` |
| Also an installer | `scripts/build.sh --bundle` (.deb) | `scripts\build.ps1 -Bundle` (NSIS .exe) |
| Run tests and preset validation first | `--test` | `-Test` |

Cross-building Windows from Linux: `scripts/build-windows-cross.sh --bundle` (MinGW-w64 +
NSIS; outputs a portable `.zip` and `BetterRGB_<version>_x64-setup.exe` in `dist/windows/`).
The Windows installer checks for the WebView2 runtime (built into Windows 11) and installs
it if missing.

The portable folder holds `betterrgb-daemon`, `betterrgb-ui`, `betterrgb-cli` and
`presets/`. Keep the three programs together: the daemon's tray opens the UI from the
same folder, and the UI starts the daemon if it is not running.

## Run

Start `betterrgb-daemon`. It shows a tray icon (left click opens the control panel; the
menu has Open, Pause lighting and Quit). The panel can also be started directly; it starts
the daemon if needed. Starting the daemon a second time opens the panel instead.

- `--backend mock` uses simulated hardware (3 front fans, a top LED strip, a GPU bar and
  a keyboard) and is saved as the default until you switch back in the Devices view.
- Settings, layout and favorites are saved in `config.json` in the config folder:
  `%APPDATA%\BetterRGB` on Windows, `~/.config/betterrgb` on Linux.
- Linux tray icons use the StatusNotifierItem protocol: KDE, Cinnamon, XFCE, and GNOME
  with the AppIndicator extension show them. Without a tray host, the daemon keeps
  running headless and logs a warning; open the panel with `betterrgb-ui`.

### Quiet hours

To turn all lighting off every night, add `quiet_hours` to `config.json` (quit the daemon
first, because it rewrites the file when settings change):

```json
{
  "quiet_hours": { "start": "23:00", "end": "07:00" }
}
```

- Times are 24-hour `HH:MM` local time, so daylight saving changes are followed.
- Lights are off from `start` (included) to `end` (excluded); the window may cross midnight.
- The time is checked every 30 seconds, so lights switch up to 30 seconds after a boundary.
- The preset, brightness and device settings are not changed. Disabled devices are left
  alone, and "identify" still lights a device while you are using it.
- An invalid time, or `start` equal to `end`, turns quiet hours off and logs a warning.
- Remove the entry to turn the feature off.

### Start at login

- Windows: put a shortcut to `betterrgb-daemon.exe` in `shell:startup`.
- Linux: create `~/.config/autostart/betterrgb.desktop`:

  ```ini
  [Desktop Entry]
  Type=Application
  Name=BetterRGB
  Exec=/path/to/betterrgb-daemon
  X-GNOME-Autostart-enabled=true
  ```
