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

## Not measured

- Windows: the cross-built daemon was run under Wine (it works, tray included), but Wine
  numbers say nothing about real Windows memory or CPU. Run the script on Windows with
  `pip install psutil`; the GitHub Actions workflow runs it on `windows-latest`.
- Real hardware through OpenRGB: sending frames adds a small TCP write per device per
  frame; the OpenRGB server's own usage is separate and not counted here.
