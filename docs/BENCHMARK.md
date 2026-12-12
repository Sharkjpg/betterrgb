# Resource benchmark

`scripts/bench_daemon.py` starts the release daemon with the mock backend's 500-LED rig
(no tray, nothing written to disk), lets it warm up for 3 s, then samples it for 30 s per
scenario: resident memory (RSS, peak, PSS), CPU time, frames per second, and whether any
GPU or WebView library is mapped into the process.

```
python3 scripts/bench_daemon.py                    # 20 s per scenario
python3 scripts/bench_daemon.py --seconds 30 --json out.json
```

## Results (Linux, December 11, 2026)

Intel Xeon @ 2.30 GHz, 4 logical CPUs, cloud VM. Raw data: `benchmark-linux.json`.

| Scenario | Preset | LEDs | Frames/s | RSS | Peak | PSS | CPU (one core) | CPU (whole machine) | Render per frame |
|---|---|---|---|---|---|---|---|---|---|
| forced-60: every device at 60 FPS | Cyber Blue/Purple | 500 | 60.0 | 9.6 MiB | 9.6 MiB | 7.8 MiB | 1.23% | 0.31% | 154 µs |
| heavy-60: heaviest preset at 60 FPS | Nebula | 500 | 60.0 | 9.6 MiB | 9.6 MiB | 7.8 MiB | 2.40% | 0.60% | 295 µs |
| adaptive: normal per-bus caps | Cyber Blue/Purple | 500 | 60.0 | 9.7 MiB | 9.7 MiB | 7.9 MiB | 1.13% | 0.28% | 135 µs |
| static: unchanged frames skipped | Solid Color | 500 | 8.0 | 9.5 MiB | 9.5 MiB | 7.8 MiB | 0.17% | 0.04% | 32 µs |

- **RAM under 20 MB:** pass. Worst peak 9.7 MiB. With the tray icon on (Linux
  StatusNotifierItem, measured separately with the default 225-LED rig) the daemon used
  10.8 MiB at start and 13.2 MiB after a UI session had polled it.
- **CPU under 1%:** pass as a share of the whole machine (worst 0.60%). Measured as a
  share of one core, an animated 500-LED effect at a full 60 FPS uses 1.1-2.4%, so on a
  slower CPU or with heavier presets it can exceed 1% of a core. Static scenes use 0.17%.
  Lowering the cap to 30 FPS in the Devices view roughly halves the cost.
- **GPU 0%:** no GPU, OpenGL, Vulkan, WebKit or WebView library is mapped into the daemon;
  all rendering is on the CPU. The UI (Tauri WebView) is a separate process that exits
  when its window closes, so it uses nothing while closed.

## OpenRGB server CPU (Windows 11, Ryzen 9 5900X, 24 logical CPUs, OpenRGB 1.0rc2)

Measured with `scripts/openrgb_cpu.ps1` (20 s windows; % of one core, machine share in brackets).

| Setup | Effect | Packets/s into OpenRGB | OpenRGB CPU | OpenRGB RAM |
|---|---|---|---|---|
| Real rig, previous defaults (USB 60 / SMBus 15 FPS): Airgoo AG-DRGB16 (142 LEDs, USB), G Pro mouse (USB), RX 9070 XT (I2C/ADL) | Ambient Drift | 61.4 Airgoo + 8.8 GPU + 8.0 mouse | 32.0-38.3% (1.33-1.60%) | 22-25 MB |
| Same, busiest OpenRGB thread only (the SDK thread that writes frames to the devices) | Ambient Drift | | 32.7% | |
| Real OpenRGB, three virtual "Debug" devices with the same LED counts, new build (30/15 FPS, managed + pruned config) | Ambient Drift | 75 | 2.03% (0.08%) | 23.9 MB |
| Same | Solid Color (static) | 0 | 2.03% (0.08%) | 23.8 MB |

- The SDK protocol itself costs almost nothing: with virtual devices OpenRGB uses the same
  2% with 75 packets/s and with none. That 2% is OpenRGB's own sleep-polling threads
  (seven threads in `ExecutionDelay`, 0.16-0.31% each) and does not depend on BetterRGB.
- On the real rig almost all of OpenRGB's CPU is one thread writing frames to hardware,
  driven by the Airgoo hub at ~61 frames/s; the mouse sends rarely (89% of its frames are
  duplicates and skipped). The new 30 FPS USB default halves the frames that reach the hub.
  The real-rig number after the change has not been measured yet (the hardware was in use);
  run `scripts/openrgb_cpu.ps1` and `betterrgb-daemon --profile-openrgb` to get it.
- Static effects send zero packets after the first frame (verified end to end in
  `tests/managed_openrgb.rs`: 3 packets for 3 devices, then none for 6 s; an animated effect
  sends 150 packets in 2 s at the 30/15 FPS caps).
- Hardware fingerprint probe: 3.5-7 ms. Detector scan + pruned restart with real OpenRGB on
  the virtual rig: connected 2 s after the scan start, 2 s after the restart.

## Not measured

- Windows: the cross-built daemon was run under Wine (it works, tray included), but Wine
  numbers say nothing about real Windows memory or CPU. Run the script on Windows with
  `pip install psutil`; the GitHub Actions workflow runs it on `windows-latest`.
- Real hardware through OpenRGB after the 30 FPS default (see the OpenRGB section).
