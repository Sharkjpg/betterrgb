//! `betterrgb-daemon --profile-openrgb`: finds which OpenRGB controller/driver costs CPU.
//!
//! Runs a private headless OpenRGB with the managed config (the daemon must not be running:
//! both would fight over the same hardware) and measures the OpenRGB process:
//!
//! 1. baseline with every active detector: idle (no packets) and under a test animation;
//! 2. per device: only that device animated, the others idle (cost of its update path);
//! 3. per detector: that detector switched off, OpenRGB restarted, idle and animated again;
//!    the delta against the baseline is the detector's share (including background threads a
//!    driver runs even when nothing is sent).
//!
//! The managed `OpenRGB.json` is restored byte for byte afterwards, also on errors.

use super::process::{self as p, ProcSample};
use super::{detectors_mut, enabled_detectors, ManagedDir};
use crate::hardware::openrgb::{OpenRgbConfig, OpenRgbSdkBackend};
use crate::hardware::{BackendStatus, HardwareBackend};
use crate::model::Bus;
use std::time::{Duration, Instant};

pub struct ProfileOptions {
    pub cfg: OpenRgbConfig,
    pub managed_dir: std::path::PathBuf,
    /// Seconds per measurement.
    pub secs: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Measure {
    /// Percent of one core.
    pub cpu: f64,
    pub rss: u64,
    pub packets_per_s: f64,
}

/// Restores the managed `OpenRGB.json` when dropped.
struct Restore {
    path: std::path::PathBuf,
    bytes: Vec<u8>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        match std::fs::write(&self.path, &self.bytes) {
            Ok(()) => eprintln!("restored {}", self.path.display()),
            Err(e) => eprintln!("WARNING: could not restore {}: {e}", self.path.display()),
        }
    }
}

fn wait_connected(b: &mut OpenRgbSdkBackend, timeout: Duration) -> Result<u32, String> {
    let t = Instant::now();
    loop {
        b.poll(Instant::now());
        if matches!(b.status(), BackendStatus::Connected { .. }) {
            break;
        }
        if t.elapsed() > timeout {
            return Err(format!("OpenRGB did not come up within {timeout:?}: {:?}", b.status()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    b.server_pid().ok_or_else(|| "connected, but not to the OpenRGB we started".to_string())
}

fn hsv(h: f32) -> [u8; 3] {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let x = (1.0 - ((h % 2.0) - 1.0).abs()) * 255.0;
    let (r, g, b) = match h as u32 {
        0 => (255.0, x, 0.0),
        1 => (x, 255.0, 0.0),
        2 => (0.0, 255.0, x),
        3 => (0.0, x, 255.0),
        4 => (x, 0.0, 255.0),
        _ => (255.0, 0.0, x),
    };
    [r as u8, g as u8, b as u8]
}

/// Animates the selected devices (all if `only` is None) at their default frame-rate caps for
/// `secs` and measures the server process meanwhile. Unselected devices get one black frame.
fn animate(b: &mut OpenRgbSdkBackend, pid: u32, only: Option<usize>, secs: f64) -> Result<Measure, String> {
    let devs: Vec<(usize, usize, Duration)> = b
        .devices()
        .iter()
        .enumerate()
        .map(|(i, d)| (i, d.led_count, Duration::from_secs_f64(1.0 / d.default_fps().max(1) as f64)))
        .collect();
    for &(i, n, _) in &devs {
        if only.is_some() && only != Some(i) {
            let _ = b.update_leds(i, &vec![0u8; n * 3]);
        }
    }
    let sent0 = b.packets_sent();
    let a: ProcSample = p::sample(pid).ok_or("cannot read OpenRGB process times")?;
    let t0 = Instant::now();
    let mut due: Vec<Instant> = devs.iter().map(|_| t0).collect();
    let mut buf = Vec::new();
    while t0.elapsed().as_secs_f64() < secs {
        let now = Instant::now();
        for (k, &(i, n, iv)) in devs.iter().enumerate() {
            if only.is_some() && only != Some(i) || now < due[k] {
                continue;
            }
            let t = t0.elapsed().as_secs_f32();
            buf.clear();
            for l in 0..n {
                buf.extend_from_slice(&hsv(t * 0.5 + l as f32 / n.max(1) as f32));
            }
            b.update_leds(i, &buf).map_err(|e| e.to_string())?;
            due[k] += iv;
            if due[k] < now {
                due[k] = now + iv;
            }
        }
        b.poll(Instant::now());
        let next = due.iter().enumerate().filter(|(k, _)| only.is_none() || only == Some(devs[*k].0)).map(|(_, d)| *d).min();
        let wait = next.map(|n| n.saturating_duration_since(Instant::now())).unwrap_or(Duration::from_millis(20));
        std::thread::sleep(wait.clamp(Duration::from_millis(1), Duration::from_millis(50)));
    }
    let el = t0.elapsed().as_secs_f64();
    let z = p::sample(pid).ok_or("OpenRGB exited during the measurement")?;
    Ok(Measure {
        cpu: z.cpu.saturating_sub(a.cpu).as_secs_f64() / el * 100.0,
        rss: z.rss_bytes,
        packets_per_s: (b.packets_sent() - sent0) as f64 / el,
    })
}

fn idle(pid: u32, secs: f64) -> Result<Measure, String> {
    let (cpu, rss) = p::measure(pid, Duration::from_secs_f64(secs)).ok_or("cannot measure OpenRGB")?;
    Ok(Measure { cpu, rss, packets_per_s: 0.0 })
}

fn mb(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

pub fn run(opts: ProfileOptions) -> Result<String, String> {
    let secs = opts.secs.clamp(1.0, 120.0);
    let port = opts.cfg.port;
    if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok() {
        return Err(format!(
            "something already listens on 127.0.0.1:{port} (the BetterRGB daemon's OpenRGB or a standalone OpenRGB). \
             Quit BetterRGB from the tray and close OpenRGB first: the profiler needs the hardware to itself."
        ));
    }
    let m = ManagedDir::new(&opts.managed_dir);
    let original = std::fs::read(m.json_path())
        .map_err(|e| format!("{}: {e}. Start the daemon once so it creates the managed OpenRGB config.", m.json_path().display()))?;
    let _restore = Restore { path: m.json_path(), bytes: original.clone() };
    let json: serde_json::Value = serde_json::from_slice(&original).map_err(|e| format!("OpenRGB.json: {e}"))?;
    let state = m.load_state().unwrap_or_default();
    let mut detectors = state.active_detectors.clone();
    if detectors.is_empty() {
        detectors = enabled_detectors(&json);
        if detectors.len() > 24 {
            return Err(format!(
                "{} detectors are enabled (the config is not pruned yet); start the daemon once so it prunes them, \
                 or run with --rescan-hardware",
                detectors.len()
            ));
        }
    }

    let mut cfg = opts.cfg.clone();
    cfg.autostart = true;
    cfg.stop_on_exit = true;
    cfg.managed_config = true;
    let mut b = OpenRgbSdkBackend::new(cfg).with_managed_dir(Some(opts.managed_dir.clone())).with_fixed_config();
    eprintln!("starting OpenRGB headless with {} ...", m.json_path().display());
    b.start_server()?;
    let pid = wait_connected(&mut b, Duration::from_secs(90))?;
    let settle = Duration::from_secs(2);
    std::thread::sleep(settle);

    let devices: Vec<(String, Bus, usize, u32)> = b.devices().iter().map(|d| (d.name.clone(), d.bus, d.led_count, d.default_fps())).collect();
    eprintln!("baseline: {} devices, measuring idle and animated ({secs} s each) ...", devices.len());
    let base_idle = idle(pid, secs)?;
    let base_anim = animate(&mut b, pid, None, secs)?;

    let mut per_dev = Vec::new();
    for (i, d) in devices.iter().enumerate() {
        eprintln!("device {}/{}: {} ...", i + 1, devices.len(), d.0);
        // Let the previous animation's queued work drain.
        std::thread::sleep(Duration::from_millis(500));
        per_dev.push((d.clone(), animate(&mut b, pid, Some(i), secs)?));
    }

    let mut per_det = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for (k, det) in detectors.iter().enumerate() {
        eprintln!("detector {}/{}: disabling '{det}', restarting OpenRGB ...", k + 1, detectors.len());
        let mut j = json.clone();
        detectors_mut(&mut j).insert(det.clone(), serde_json::Value::Bool(false));
        m.save_json(&j).map_err(|e| e.to_string())?;
        let run = |b: &mut OpenRgbSdkBackend| -> Result<(usize, Measure, Measure), String> {
            b.restart_server()?;
            let pid = wait_connected(b, Duration::from_secs(90))?;
            std::thread::sleep(settle);
            let n = b.devices().len();
            let i = idle(pid, secs)?;
            let a = animate(b, pid, None, secs)?;
            Ok((n, i, a))
        };
        match run(&mut b) {
            Ok((n, i, a)) => per_det.push((det.clone(), n, i, a)),
            Err(e) => {
                eprintln!("  '{det}' skipped: {e}");
                failed.push(format!("{det}: {e}"));
            }
        }
    }
    b.shutdown();

    // ---- report ------------------------------------------------------------------------
    let cores = p::logical_cpus() as f64;
    let mut out = String::new();
    out += &format!(
        "OpenRGB CPU profile ({} s per measurement; CPU = % of one core, machine = / {} logical CPUs)\n",
        secs, cores as usize
    );
    // Windows accounts thread CPU time in 15.625 ms scheduler ticks.
    let tick = if cfg!(windows) { 0.015625 } else { 0.01 };
    out += &format!(
        "Resolution: about ±{:.2}% per reading; differences smaller than twice that are noise (raise --profile-secs).\n\n",
        tick / secs * 100.0 * 2.0
    );
    out += &format!(
        "Baseline, {} active detector(s), {} device(s):\n  idle      {:6.2}%  (machine {:5.2}%)  RAM {:.1} MB\n  animated  {:6.2}%  (machine {:5.2}%)  RAM {:.1} MB  {:.1} packets/s\n\n",
        detectors.len(),
        devices.len(),
        base_idle.cpu,
        base_idle.cpu / cores,
        mb(base_idle.rss),
        base_anim.cpu,
        base_anim.cpu / cores,
        mb(base_anim.rss),
        base_anim.packets_per_s
    );
    per_dev.sort_by(|a, b| b.1.cpu.total_cmp(&a.1.cpu));
    out += "Per device: only this device animated (its update path inside OpenRGB)\n";
    out += &format!("  {:<4} {:<40} {:<10} {:>5} {:>4} {:>8} {:>10}\n", "rank", "device", "bus", "LEDs", "fps", "CPU", "packets/s");
    for (r, ((name, bus, leds, fps), mm)) in per_dev.iter().enumerate() {
        out += &format!(
            "  {:<4} {:<40} {:<10} {:>5} {:>4} {:>7.2}% {:>10.1}\n",
            r + 1,
            trunc(name, 40),
            bus.label(),
            leds,
            fps,
            mm.cpu,
            mm.packets_per_s
        );
    }
    per_det.sort_by(|a, b| (base_anim.cpu - b.3.cpu).total_cmp(&(base_anim.cpu - a.3.cpu)));
    out += "\nPer detector: OpenRGB restarted with this detector disabled (delta = CPU saved)\n";
    out += &format!(
        "  {:<4} {:<40} {:>7} {:>8} {:>8} {:>9} {:>9}\n",
        "rank", "detector", "devices", "idle", "Δidle", "animated", "Δanimated"
    );
    for (r, (name, n, i, a)) in per_det.iter().enumerate() {
        out += &format!(
            "  {:<4} {:<40} {:>7} {:>7.2}% {:>+7.2}% {:>8.2}% {:>+8.2}%\n",
            r + 1,
            trunc(name, 40),
            n,
            i.cpu,
            base_idle.cpu - i.cpu,
            a.cpu,
            base_anim.cpu - a.cpu
        );
    }
    for f in &failed {
        out += &format!("  not measured: {f}
");
    }
    if let Some((name, cpu)) = per_dev.first().map(|(d, mm)| (d.0.clone(), mm.cpu)).filter(|(_, c)| *c >= 0.1) {
        out += &format!(
            "\nHeaviest update path: {name} ({cpu:.2}% of a core when animated alone). Lower its frame-rate cap in Devices \
             (or `betterrgb-cli device <key> --fps N`) to cut that cost proportionally.\n"
        );
    }
    Ok(out)
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).collect::<String>() + "…"
    }
}
