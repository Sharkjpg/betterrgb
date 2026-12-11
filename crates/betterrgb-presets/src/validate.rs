//! `betterrgb-cli validate-preset`: schema checks, runtime fuzzing and a frame-time benchmark.

use crate::runtime::{PresetModule, PresetRuntime};
use crate::schema::{Control, ParamMap, ParamValue, PresetMeta, Rgb};
use serde::Serialize;
use std::rc::Rc;
use std::time::Instant;

/// Benchmark load and budget from the spec: 500 LEDs must render in < 0.5 ms.
pub const BENCH_LEDS: usize = 500;
pub const FRAME_BUDGET_US: f64 = 500.0;

#[derive(Clone, Debug)]
pub struct ValidateOptions {
    pub leds: usize,
    pub bench_frames: usize,
    pub budget_us: f64,
}

impl Default for ValidateOptions {
    fn default() -> Self {
        ValidateOptions { leds: BENCH_LEDS, bench_frames: 400, budget_us: FRAME_BUDGET_US }
    }
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct BenchResult {
    pub leds: usize,
    pub frames: usize,
    pub mean_us: f64,
    pub p50_us: f64,
    pub p99_us: f64,
    pub max_us: f64,
    pub per_led_ns: f64,
    pub budget_us: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ValidationReport {
    pub id: String,
    pub ok: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub meta: Option<PresetMeta>,
    pub controls: Vec<Control>,
    pub bench: Option<BenchResult>,
    pub logs: Vec<String>,
}

/// Deterministic LED positions resembling a real rig: rings, strips, a keyboard grid and
/// scattered points, all normalized to 0..1.
pub fn bench_positions(n: usize) -> Vec<(f32, f32)> {
    let mut v = Vec::with_capacity(n);
    let mut seed: u32 = 0x9e37_79b9;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32) / (u32::MAX as f32)
    };
    for i in 0..n {
        let p = match i % 4 {
            0 => {
                let a = i as f32 * 0.39;
                (0.2 + 0.12 * a.cos(), 0.5 + 0.2 * a.sin())
            }
            1 => ((i as f32 / n as f32), 0.08),
            2 => (0.3 + 0.6 * ((i / 4) % 21) as f32 / 20.0, 0.75 + 0.2 * ((i / 84) % 6) as f32 / 5.0),
            _ => (rnd(), rnd()),
        };
        v.push((p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0)));
    }
    v
}

/// Parameter sets used to fuzz a preset: defaults, all-min, all-max and random values.
fn fuzz_param_sets(controls: &[Control]) -> Vec<ParamMap> {
    let mut sets = vec![ParamMap::new()];
    let mut seed: u32 = 12345;
    let mut rnd = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((seed >> 8) & 0xffff) as f64 / 65535.0
    };
    for mode in 0..4 {
        let mut m = ParamMap::new();
        for c in controls {
            let v = match c {
                Control::Slider { min, max, .. } => ParamValue::Number(match mode {
                    0 => *min,
                    1 => *max,
                    _ => min + (max - min) * rnd(),
                }),
                Control::Color { .. } => ParamValue::Color(match mode {
                    0 => Rgb::BLACK,
                    1 => Rgb::new(255, 255, 255),
                    _ => Rgb::new((rnd() * 255.0) as u8, (rnd() * 255.0) as u8, (rnd() * 255.0) as u8),
                }),
                Control::Toggle { default, .. } => ParamValue::Bool(if mode == 0 { !default } else { rnd() > 0.5 }),
                Control::Dropdown { options, .. } => {
                    ParamValue::Choice(options[((rnd() * options.len() as f64) as usize).min(options.len() - 1)].clone())
                }
            };
            m.insert(c.id().to_string(), v);
        }
        sets.push(m);
    }
    sets
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Benchmarks a module's full frame (update + render of `leds` LEDs) with default params.
pub fn bench_module(rt: &PresetRuntime, module: &Rc<PresetModule>, leds: usize, frames: usize) -> Result<BenchResult, String> {
    let mut inst = rt.instantiate(module, &ParamMap::new()).map_err(|e| e.to_string())?;
    inst.set_positions(rt, &bench_positions(leds)).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(leds * 3);
    // Warm-up.
    for f in 0..30 {
        let t = f as f64 / 60.0;
        inst.update(rt, t).map_err(|e| e.to_string())?;
        inst.render_range(rt, t, 0, leds).map_err(|e| e.to_string())?;
    }
    let mut samples = Vec::with_capacity(frames);
    for f in 0..frames {
        let t = 0.5 + f as f64 / 60.0;
        let start = Instant::now();
        inst.update(rt, t).map_err(|e| e.to_string())?;
        inst.render_range(rt, t, 0, leds).map_err(|e| e.to_string())?;
        inst.read_rgb(&mut buf);
        samples.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let mean = samples.iter().sum::<f64>() / samples.len().max(1) as f64;
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Ok(BenchResult {
        leds,
        frames,
        mean_us: mean,
        p50_us: percentile(&samples, 0.5),
        p99_us: percentile(&samples, 0.99),
        max_us: samples.last().copied().unwrap_or(0.0),
        per_led_ns: mean * 1000.0 / leds.max(1) as f64,
        budget_us: FRAME_BUDGET_US,
    })
}

/// Full validation of a preset source file.
pub fn validate_source(id: &str, source: &str, opts: &ValidateOptions) -> ValidationReport {
    let mut rep = ValidationReport { id: id.to_string(), ..Default::default() };
    if !crate::library::is_valid_id(id) {
        rep.errors.push(format!(
            "file name '{id}.lua' is not a valid preset id (use lowercase letters, digits, '-' and '_')"
        ));
    }
    let rt = match PresetRuntime::new() {
        Ok(rt) => rt,
        Err(e) => {
            rep.errors.push(format!("runtime init failed: {e}"));
            return rep;
        }
    };
    let module = match rt.load_module(id, source) {
        Ok(m) => m,
        Err(e) => {
            rep.errors.push(e.to_string());
            rep.logs = rt.take_logs();
            return rep;
        }
    };
    rep.meta = Some(module.meta.clone());
    rep.controls = module.controls.clone();
    if module.meta.description.trim().is_empty() {
        rep.warnings.push("meta.description is empty (shown in the gallery)".into());
    }
    if module.meta.tags.is_empty() {
        rep.warnings.push("meta.tags is empty (used by gallery filters)".into());
    }

    // Runtime fuzzing across parameter sets and times (including a very large t).
    let positions = bench_positions(opts.leds);
    let times = [0.0, 0.016, 0.5, 1.0, 2.5, 7.3, 33.3, 120.0, 3600.0, 86_400.0];
    let mut total_oob = 0u64;
    let mut total_checked = 0u64;
    'sets: for (si, params) in fuzz_param_sets(&module.controls).iter().enumerate() {
        let label = if si == 0 { "default params".to_string() } else { format!("fuzz param set #{si}") };
        let mut inst = match rt.instantiate(&module, params) {
            Ok(i) => i,
            Err(e) => {
                rep.errors.push(format!("init failed with {label}: {e}"));
                break;
            }
        };
        if let Err(e) = inst.set_positions(&rt, &positions) {
            rep.errors.push(format!("set_positions: {e}"));
            break;
        }
        for (k, &t) in times.iter().enumerate() {
            // Several consecutive frames per time point so update()'s dt > 0 is exercised.
            for f in 0..3 {
                let tt = t + f as f64 / 60.0;
                if let Err(e) = inst.update(&rt, tt) {
                    rep.errors.push(format!("update() failed at t={tt:.3} with {label}: {}", e.message));
                    break 'sets;
                }
                match inst.render_checked(&rt, tt) {
                    Ok(stats) => {
                        if stats.non_finite > 0 {
                            rep.errors.push(format!(
                                "render() returned NaN/inf for {} LEDs (first LED #{}) at t={tt:.3} with {label}",
                                stats.non_finite,
                                stats.first_non_finite.unwrap_or(0)
                            ));
                            break 'sets;
                        }
                        total_oob += stats.out_of_range;
                        total_checked += positions.len() as u64;
                    }
                    Err(e) => {
                        rep.errors.push(format!("render() failed at t={tt:.3} with {label}: {}", e.message));
                        break 'sets;
                    }
                }
            }
            if k == 3 {
                if let Err(e) = inst.trigger(&rt, 0.5, 0.5, t) {
                    rep.errors.push(format!("trigger() failed with {label}: {}", e.message));
                    break 'sets;
                }
            }
        }
    }
    // Brief overshoot (e.g. additive highlights) is harmless; only flag presets that live
    // outside 0..1 most of the time, which usually means a scaling bug.
    if total_checked > 0 && total_oob * 5 > total_checked {
        rep.warnings.push(format!(
            "{:.0}% of rendered LEDs returned values outside 0..1 and were clamped (return r, g, b in 0..1)",
            total_oob as f64 * 100.0 / total_checked as f64
        ));
    }

    if rep.errors.is_empty() {
        match bench_module(&rt, &module, opts.leds, opts.bench_frames) {
            Ok(b) => {
                if b.mean_us >= opts.budget_us {
                    rep.errors.push(format!(
                        "too slow: {:.1} us mean per {}-LED frame (budget {:.0} us)",
                        b.mean_us, b.leds, opts.budget_us
                    ));
                } else if b.p99_us >= opts.budget_us * 2.0 {
                    rep.warnings.push(format!("p99 frame time {:.1} us is high (GC spikes? avoid allocating tables in render)", b.p99_us));
                }
                rep.bench = Some(b);
            }
            Err(e) => rep.errors.push(format!("benchmark failed: {e}")),
        }
    }
    rep.logs = rt.take_logs();
    rep.ok = rep.errors.is_empty();
    rep
}
