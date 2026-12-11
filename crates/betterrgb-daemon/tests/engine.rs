//! Engine tests on the mock backend with virtual time: per-device rate limiting, dirty-frame
//! skipping, idle back-off, enable/disable, brightness, hot reload and error recovery.

use betterrgb_daemon::config::{BackendKind, Config};
use betterrgb_daemon::engine::{Engine, EngineOptions};
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MOVING: &str = r#"return {
  meta = { name = "Moving", category = "Abstract", tags = {}, author = "test" },
  controls = {},
  render = function(x, y, t) return brgb.fract(t), x, y end,
}"#;

const STATIC_WHITE: &str = r#"return {
  meta = { name = "White", category = "Solid", tags = {}, author = "test" },
  controls = {},
  render = function(x, y, t) return 1, 1, 1 end,
}"#;

const BROKEN_AFTER_1S: &str = r#"return {
  meta = { name = "Broken", category = "Abstract", tags = {}, author = "test" },
  controls = {},
  render = function(x, y, t) if t > 1 then error("boom") end return 0, 0, 1 end,
}"#;

fn temp_presets(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "brgb-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (id, src) in files {
        std::fs::write(dir.join(format!("{id}.lua")), src).unwrap();
    }
    dir
}

fn engine(active: &str, dir: &PathBuf) -> Engine {
    let cfg = Config { backend: BackendKind::Mock, mock_profile: "default".into(), active_preset: active.into(), ..Default::default() };
    Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir.clone(), force_fps: None }).unwrap()
}

/// Runs the engine with a fake clock in 1 ms steps.
fn run_for(e: &mut Engine, start: Instant, from_ms: u64, to_ms: u64) {
    for ms in from_ms..to_ms {
        e.tick(start + Duration::from_millis(ms));
    }
}

fn stats(e: &Engine, key: &str) -> betterrgb_daemon::engine::DeviceStats {
    e.device_stats().into_iter().find(|(k, _)| k == key).map(|(_, s)| s).unwrap()
}

#[test]
fn rate_limits_per_bus() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = engine("moving", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    let fan = stats(&e, "mock:front-fan-1");
    let gpu = stats(&e, "mock:gpu-bar");
    // USB/ARGB devices default to 60 FPS, SMBus/I2C to 15 FPS.
    assert!((170..=182).contains(&fan.frames_sent), "USB fan sent {} frames in 3 s", fan.frames_sent);
    assert!((42..=47).contains(&gpu.frames_sent), "SMBus GPU sent {} frames in 3 s", gpu.frames_sent);
    // Custom cap
    e.update_device("mock:gpu-bar", &json!({ "fps_cap": 5 })).unwrap();
    let before = stats(&e, "mock:gpu-bar").frames_sent;
    run_for(&mut e, t0, 3000, 5000);
    let sent = stats(&e, "mock:gpu-bar").frames_sent - before;
    assert!((9..=11).contains(&sent), "5 FPS cap sent {sent} frames in 2 s");
}

#[test]
fn skips_unchanged_frames_and_backs_off_when_idle() {
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    let mut e = engine("white", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 10_000);
    let s = stats(&e, "mock:keyboard");
    assert_eq!(s.frames_sent, 1, "a static preset is sent once");
    // 2 s at 60 FPS before the idle timer kicks in, then 4 FPS: ~152 evaluations instead of 600.
    let evals = s.frames_sent + s.frames_skipped;
    assert!((140..=165).contains(&evals), "{evals} evaluations in 10 s");
    // Frame content arrived at the (mock) hardware.
    let idx = e.backend().devices().iter().position(|d| d.key == "mock:keyboard").unwrap();
    let frame = e.backend().last_frame(idx).unwrap();
    assert!(frame.iter().all(|&b| b == 255));
}

#[test]
fn disabled_devices_get_no_updates_and_brightness_scales() {
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    let mut e = engine("white", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 300);
    e.update_device("mock:top-strip", &json!({ "enabled": false })).unwrap();
    e.update_device("mock:front-fan-2", &json!({ "brightness": 50 })).unwrap();
    let strip_before = stats(&e, "mock:top-strip");
    run_for(&mut e, t0, 300, 1300);
    let strip = stats(&e, "mock:top-strip");
    assert_eq!(strip.frames_sent + strip.frames_skipped, strip_before.frames_sent + strip_before.frames_skipped);
    let idx = e.backend().devices().iter().position(|d| d.key == "mock:front-fan-2").unwrap();
    let f = e.backend().last_frame(idx).unwrap();
    assert!(f.iter().all(|&b| (126..=129).contains(&b)), "50% brightness: {:?}", &f[..3]);
    // Global brightness multiplies on top.
    e.settings(&json!({ "brightness": 50 })).unwrap();
    run_for(&mut e, t0, 1300, 1500);
    let f = e.backend().last_frame(idx).unwrap();
    assert!(f.iter().all(|&b| (62..=65).contains(&b)), "25% total: {:?}", &f[..3]);
}

#[test]
fn hot_reloads_the_active_preset_and_keeps_last_good_version() {
    let dir = temp_presets(&[("live", STATIC_WHITE)]);
    let mut e = engine("live", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 200);
    let idx = 0;
    assert_eq!(&e.backend().last_frame(idx).unwrap()[..3], &[255, 255, 255]);

    // Edit the file: now pure red.
    std::fs::write(dir.join("live.lua"), STATIC_WHITE.replace("return 1, 1, 1", "return 1, 0, 0")).unwrap();
    run_for(&mut e, t0, 200, 1500);
    assert_eq!(&e.backend().last_frame(idx).unwrap()[..3], &[255, 0, 0], "hot reload applied");
    let rev = e.status_json()["active"]["revision"].as_u64().unwrap();

    // Break it: syntax error. The last good version keeps running and the error is reported.
    std::fs::write(dir.join("live.lua"), "return { this is not lua").unwrap();
    run_for(&mut e, t0, 1500, 2800);
    let st = e.status_json();
    assert_eq!(st["active"]["revision"].as_u64().unwrap(), rev);
    assert_eq!(st["active_error"]["kind"], "syntax");
    assert_eq!(&e.backend().last_frame(idx).unwrap()[..3], &[255, 0, 0]);

    // Fix it again.
    std::fs::write(dir.join("live.lua"), STATIC_WHITE.replace("return 1, 1, 1", "return 0, 0, 1")).unwrap();
    run_for(&mut e, t0, 2800, 4200);
    assert_eq!(&e.backend().last_frame(idx).unwrap()[..3], &[0, 0, 255]);
    assert!(e.status_json()["active_error"].is_null());
}

#[test]
fn runtime_errors_back_off_and_recover() {
    let dir = temp_presets(&[("broken", BROKEN_AFTER_1S), ("white", STATIC_WHITE)]);
    let mut e = engine("broken", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 5000);
    let st = e.status_json();
    assert_eq!(st["active_error"]["kind"], "runtime");
    assert!(st["active_error"]["message"].as_str().unwrap().contains("boom"));
    // ~60 good frames, then at most one attempt per second instead of 60.
    assert!(e.stats.frames < 75, "{} frames rendered", e.stats.frames);
    e.activate("white", None).unwrap();
    run_for(&mut e, t0, 5000, 5100);
    assert!(e.status_json()["active_error"].is_null());
}

#[test]
fn layout_positions_are_normalized() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = engine("moving", &dir);
    e.tick(Instant::now());
    let pos = e.led_positions();
    assert_eq!(pos.len(), 225);
    assert!(pos.iter().all(|&(x, y)| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)));
    // Moving a device on the canvas moves its LEDs.
    let before: Vec<_> = pos[..16].to_vec();
    e.update_device("mock:front-fan-1", &json!({ "placement": { "x": 100, "y": 100, "rotation": 45, "scale": 1.5 } })).unwrap();
    let after = &e.led_positions()[..16];
    assert_ne!(before, after);
}
