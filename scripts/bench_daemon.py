#!/usr/bin/env python3
"""Measure BetterRGB daemon resource use under a 500-LED load.

Starts `betterrgb-daemon` on the mock backend's `bench500` rig (500 LEDs over 7 devices),
headless, and samples its memory and CPU for each scenario:

  * forced-60      every device rendered and sent at exactly 60 FPS (worst case the spec asks for)
  * heavy-60       same, with the most expensive bundled preset (Nebula: 3+2 octave noise)
  * adaptive       the real default: 60 FPS USB/ARGB, 15 FPS SMBus/I2C devices
  * static         a static color: dirty-frame skipping + idle back-off

Memory: RSS (resident set), peak RSS (VmHWM), and PSS (proportional share, like Windows
"Memory" column) where available. CPU: process CPU time / wall time, as % of one core and as
% of the whole machine (what Windows Task Manager shows).

Linux uses /proc directly; other platforms need `pip install psutil`.

Usage: python3 scripts/bench_daemon.py [--daemon PATH] [--seconds 20] [--json out.json] [--build]
"""
import argparse
import json
import os
import platform
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUDGET_MB = 20.0
BUDGET_CPU_TOTAL = 1.0
GPU_LIBS = ("libGL", "libEGL", "libvulkan", "libnvidia", "libdrm", "libgbm", "libcuda", "d3d", "dxgi", "opengl32", "libwebkit", "WebView2")

SCENARIOS = [
    ("forced-60", ["--force-fps", "60", "--preset", "cyber-blue-purple"]),
    ("heavy-60", ["--force-fps", "60", "--preset", "nebula"]),
    ("adaptive", ["--preset", "cyber-blue-purple"]),
    ("static", ["--preset", "solid-color"]),
]


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def default_daemon():
    exe = "betterrgb-daemon.exe" if os.name == "nt" else "betterrgb-daemon"
    target = os.environ.get("CARGO_TARGET_DIR", os.path.join(ROOT, "target"))
    return os.path.join(target, "release", exe)


class Proc:
    """Process sampler: /proc on Linux, psutil elsewhere."""

    def __init__(self, pid):
        self.pid = pid
        self.linux = sys.platform.startswith("linux")
        if not self.linux:
            try:
                import psutil  # noqa
            except ImportError:
                sys.exit("psutil is required on this platform: pip install psutil")
            self.p = psutil.Process(pid)
        self.clk = os.sysconf("SC_CLK_TCK") if self.linux else 1

    def cpu_seconds(self):
        if self.linux:
            with open(f"/proc/{self.pid}/stat") as f:
                fields = f.read().rsplit(")", 1)[1].split()
            return (int(fields[11]) + int(fields[12])) / self.clk
        t = self.p.cpu_times()
        return t.user + t.system

    def memory(self):
        """Returns dict with rss, hwm, pss (MiB) and threads."""
        if self.linux:
            out = {}
            with open(f"/proc/{self.pid}/status") as f:
                for line in f:
                    k, _, v = line.partition(":")
                    if k in ("VmRSS", "VmHWM"):
                        out[k] = int(v.split()[0]) / 1024
                    elif k == "Threads":
                        out["threads"] = int(v)
            pss = None
            try:
                with open(f"/proc/{self.pid}/smaps_rollup") as f:
                    for line in f:
                        if line.startswith("Pss:"):
                            pss = int(line.split()[1]) / 1024
            except OSError:
                pass
            return {"rss": out.get("VmRSS"), "hwm": out.get("VmHWM"), "pss": pss, "threads": out.get("threads")}
        m = self.p.memory_info()
        peak = getattr(m, "peak_wset", None)
        uss = None
        try:
            uss = self.p.memory_full_info().uss / 2**20
        except Exception:
            pass
        return {"rss": m.rss / 2**20, "hwm": (peak or m.rss) / 2**20, "pss": uss, "threads": self.p.num_threads()}

    def gpu_libraries(self):
        if self.linux:
            libs = set()
            with open(f"/proc/{self.pid}/maps") as f:
                for line in f:
                    path = line.split()[-1] if len(line.split()) >= 6 else ""
                    if any(g in os.path.basename(path) for g in GPU_LIBS):
                        libs.add(os.path.basename(path))
            return sorted(libs)
        try:
            return sorted({os.path.basename(m.path) for m in self.p.memory_maps() if any(g.lower() in m.path.lower() for g in GPU_LIBS)})
        except Exception:
            return ["(could not inspect)"]


def api(port, token, path):
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", headers={"X-BetterRGB-Token": token})
    with urllib.request.urlopen(req, timeout=5) as r:
        return json.loads(r.read())


def run_scenario(daemon, name, extra, seconds, warmup):
    cfg = tempfile.mkdtemp(prefix="brgb-bench-")
    port = free_port()
    env = dict(os.environ, BETTERRGB_CONFIG_DIR=cfg)
    cmd = [daemon, "--backend", "mock", "--mock-profile", "bench500", "--no-tray", "--ephemeral",
           "--port", str(port), "--presets-dir", os.path.join(ROOT, "presets"), "--log-level", "warn"] + extra
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        info_path = os.path.join(cfg, "daemon.json")
        t0 = time.time()
        while not os.path.exists(info_path):
            if p.poll() is not None:
                raise RuntimeError(p.stderr.read().decode())
            if time.time() - t0 > 10:
                raise RuntimeError("daemon did not start")
            time.sleep(0.05)
        time.sleep(0.2)
        with open(info_path) as f:
            info = json.load(f)
        token, port = info["token"], info["port"]
        proc = Proc(p.pid)
        time.sleep(warmup)
        st0 = api(port, token, "/api/status")
        c0, w0 = proc.cpu_seconds(), time.time()
        samples = []
        end = w0 + seconds
        while time.time() < end:
            time.sleep(0.5)
            samples.append(proc.memory())
        c1, w1 = proc.cpu_seconds(), time.time()
        st1 = api(port, token, "/api/status")
        devs = api(port, token, "/api/devices")
        mem = proc.memory()
        wall = w1 - w0
        cpu_core = (c1 - c0) / wall * 100
        ncpu = os.cpu_count() or 1
        frames = st1["frames"] - st0["frames"]
        evals = st1["led_evals"] - st0["led_evals"]
        sent = sum(d["stats"]["sent"] for d in devs)
        skipped = sum(d["stats"]["skipped"] for d in devs)
        return {
            "scenario": name,
            "args": extra,
            "leds": st1["leds"],
            "devices": st1["devices"],
            "preset": st1["active"]["id"],
            "seconds": round(wall, 1),
            "rss_mib": round(max(s["rss"] for s in samples), 2),
            "peak_rss_mib": round(mem["hwm"], 2),
            "pss_mib": round(mem["pss"], 2) if mem["pss"] is not None else None,
            "threads": mem["threads"],
            "cpu_pct_one_core": round(cpu_core, 2),
            "cpu_pct_total": round(cpu_core / ncpu, 3),
            "render_frames_per_s": round(frames / wall, 1),
            "led_evals_per_s": round(evals / wall),
            "render_us_avg": st1["render_us"],
            "lua_heap_kib": round(st1["lua_memory"] / 1024, 1),
            "device_fps": {d["key"]: d["stats"]["fps"] for d in devs},
            "device_updates_sent_total": sent,
            "device_updates_skipped_total": skipped,
            "gpu_libraries_loaded": proc.gpu_libraries(),
        }
    finally:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
        shutil.rmtree(cfg, ignore_errors=True)


def cpu_model():
    try:
        with open("/proc/cpuinfo") as f:
            for line in f:
                if line.startswith("model name"):
                    return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.processor() or platform.machine()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--daemon", default=default_daemon())
    ap.add_argument("--seconds", type=float, default=20)
    ap.add_argument("--warmup", type=float, default=3)
    ap.add_argument("--json", help="write results to this file")
    ap.add_argument("--build", action="store_true", help="cargo build --release first")
    ap.add_argument("--only", help="comma-separated scenario names")
    a = ap.parse_args()
    if a.build:
        subprocess.check_call(["cargo", "build", "--release", "-p", "betterrgb-daemon"], cwd=ROOT)
    if not os.path.exists(a.daemon):
        sys.exit(f"daemon binary not found: {a.daemon} (build with `cargo build --release` or pass --build)")

    ncpu = os.cpu_count() or 1
    print(f"BetterRGB daemon benchmark: {a.daemon}")
    print(f"host: {platform.system()} {platform.release()}, {cpu_model()}, {ncpu} logical CPUs")
    print(f"binary size: {os.path.getsize(a.daemon) / 2**20:.1f} MiB; sampling {a.seconds:.0f} s per scenario after {a.warmup:.0f} s warm-up\n")
    results = []
    only = set(a.only.split(",")) if a.only else None
    for name, extra in SCENARIOS:
        if only and name not in only:
            continue
        r = run_scenario(a.daemon, name, extra, a.seconds, a.warmup)
        results.append(r)
        print(f"  {name:<10} done: {r['leds']} LEDs, {r['render_frames_per_s']} frames/s, "
              f"RSS {r['rss_mib']} MiB, CPU {r['cpu_pct_one_core']}% of one core")

    hdr = f"\n{'scenario':<10} {'preset':<18} {'LEDs':>5} {'frames/s':>9} {'RSS MiB':>8} {'peak':>6} {'PSS':>6} {'CPU 1-core':>11} {'CPU total':>10} {'render µs':>10}"
    print(hdr)
    print("-" * (len(hdr) - 1))
    for r in results:
        pss = f"{r['pss_mib']:.1f}" if r["pss_mib"] is not None else "-"
        print(f"{r['scenario']:<10} {r['preset']:<18} {r['leds']:>5} {r['render_frames_per_s']:>9} {r['rss_mib']:>8.1f} "
              f"{r['peak_rss_mib']:>6.1f} {pss:>6} {r['cpu_pct_one_core']:>10.2f}% {r['cpu_pct_total']:>9.3f}% {r['render_us_avg']:>10}")
    print()
    worst_mem = max(r["peak_rss_mib"] for r in results)
    worst_cpu = max(r["cpu_pct_total"] for r in results)
    gpu = sorted({l for r in results for l in r["gpu_libraries_loaded"]})
    print(f"Budget  RAM < {BUDGET_MB:.0f} MB : worst peak RSS {worst_mem:.1f} MiB -> {'PASS' if worst_mem < BUDGET_MB else 'FAIL'}")
    print(f"Budget  CPU < {BUDGET_CPU_TOTAL:.0f}% (whole machine, {ncpu} CPUs) : worst {worst_cpu:.3f}% -> {'PASS' if worst_cpu < BUDGET_CPU_TOTAL else 'FAIL'}")
    one_core = max(r["cpu_pct_one_core"] for r in results)
    print(f"        CPU as % of a single core (stricter reading): worst {one_core:.2f}% -> {'PASS' if one_core < BUDGET_CPU_TOTAL else 'over 1%'}")
    print(f"Budget  GPU 0% : GPU/WebView libraries mapped into the daemon: {', '.join(gpu) if gpu else 'none'} -> {'PASS' if not gpu else 'CHECK'}")
    if a.json:
        with open(a.json, "w") as f:
            json.dump({"host": {"os": platform.platform(), "cpu": cpu_model(), "cpus": ncpu}, "results": results}, f, indent=2)
        print(f"\nwrote {a.json}")


if __name__ == "__main__":
    main()
