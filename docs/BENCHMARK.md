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
- On the real rig almost all of OpenRGB's CPU is the **AMD GPU over ADL I2C**, not the
  USB devices. `betterrgb-daemon --profile-openrgb --profile-secs 10`, each device animated
  alone: Gigabyte RX 9070 XT (4 LEDs, 15 FPS) 84.7% of a core, Airgoo AG-DRGB16 (142 LEDs,
  30 FPS) 4.7%, G Pro mouse 1.7%. Each GPU frame costs about 55 ms of OpenRGB CPU inside
  AMD's ADL I2C path.
- New build on the real rig, Ambient Drift, 30 s each (`scripts/openrgb_cpu.ps1`):

  | GPU frames/s reaching OpenRGB | OpenRGB CPU (one core) |
  |---|---|
  | 6.1 (old and new defaults: 15 FPS cap, ~60% of frames are duplicates and skipped) | 29.7% old build, 30.1% new build |
  | 5.3 (GPU cap 10) | 32.4% |
  | 3.7 (GPU cap 5) | 24.1% |
  | 1.9 (GPU cap 2) | 13.6% |
  | 0 (GPU disabled) | 2.7% (animated), 2.0% (static) |

  Defaults chosen from this: GPUs 2 FPS (`openrgb.gpu_fps`), plus the optional **Static GPU
  lighting** switch (one GPU frame per preset switch). Measured on the real rig, Ambient Drift,
  30 s each: GPU 2 FPS default 13.4%; Static GPU lighting on 2.3% (GPU: 0 frames/s, exactly
  one frame per preset switch; Airgoo, mouse and K686 keep animating at 30 FPS).
  Halving the Airgoo hub's frames (61 -> 31/s) did not change OpenRGB's CPU measurably;
  the GPU frame rate is the lever. Static effects: 1.3% (old build) / 1.6% (new build), noise
  level; the remainder is OpenRGB's own polling threads.
- Startup on the real rig: first run (full scan + prune + restart) connected 4 s after launch;
  1685 of 1701 detectors pruned, 3 kept. A later normal start that missed the wireless mouse
  (2 of 3 devices) triggered the automatic rescan and recovered all 3.
- Static effects send zero packets after the first frame (verified end to end in
  `tests/managed_openrgb.rs`: 3 packets for 3 devices, then none for 6 s; an animated effect
  sends 150 packets in 2 s at the 30/15 FPS caps).
- Hardware fingerprint probe: 3.5-7 ms. Detector scan + pruned restart with real OpenRGB on
  the virtual rig: connected 2 s after the scan start, 2 s after the restart.

## Not measured

- Windows: the cross-built daemon was run under Wine (it works, tray included), but Wine
  numbers say nothing about real Windows memory or CPU. Run the script on Windows with
  `pip install psutil`; the GitHub Actions workflow runs it on `windows-latest`.
