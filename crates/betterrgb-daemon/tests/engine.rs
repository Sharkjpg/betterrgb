//! Engine tests on the mock backend with virtual time: per-device rate limiting, dirty-frame
//! skipping, idle back-off, enable/disable, brightness, hot reload and error recovery.

use betterrgb_daemon::config::{in_quiet_window, BackendKind, Config};
use betterrgb_daemon::engine::{Engine, EngineOptions};
use serde_json::json;
use std::path::PathBuf;
// The atomic and Arc let a test move the engine's injected clock while the engine holds it.
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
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
    // 2 s at 60 FPS until the idle timer kicks in; then the preset is found to be static and
    // rendering stops: ~121 evaluations instead of 600.
    let evals = s.frames_sent + s.frames_skipped;
    assert!((115..=130).contains(&evals), "{evals} evaluations in 10 s");
    assert!(e.is_asleep());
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
fn test_pattern_checks_channels_then_idles_on_layout() {
    let dir = temp_presets(&[("test-pattern", include_str!("../../../presets/test-pattern.lua"))]);
    let mut e = engine("test-pattern", &dir);
    let start = Instant::now();
    for (t, rgb) in [(0, [255, 0, 0]), (1000, [0, 255, 0]), (2000, [0, 0, 255])] {
        run_for(&mut e, start, t, t + 1000);
        for i in 0..e.backend().devices().len() {
            assert!(e.backend().last_frame(i).unwrap().chunks_exact(3).all(|c| c == rgb), "device {i} at {t} ms");
        }
    }
    run_for(&mut e, start, 3000, 8000);
    let mut positions = e.led_positions().iter();
    for (i, device) in e.backend().devices().iter().enumerate() {
        assert_eq!(stats(&e, &device.key).frames_sent, 4);
        for c in e.backend().last_frame(i).unwrap().chunks_exact(3) {
            let &(x, y) = positions.next().unwrap();
            assert!(c[0].abs_diff((255.0 * x) as u8) <= 1 && c[1].abs_diff((255.0 * y) as u8) <= 1);
            assert_eq!(c[2], 38);
        }
    }
}

#[test]
fn test_pattern_preview_uses_render_time_not_view_open_time() {
    let dir = temp_presets(&[("test-pattern", include_str!("../../../presets/test-pattern.lua"))]);
    let mut e = engine("test-pattern", &dir);
    e.tick(Instant::now() + Duration::from_millis(1500));
    let frame = e.frame_json();
    let t = frame["preset_time"].as_f64().expect("render timestamp");
    assert!((1.5..2.0).contains(&t));
    let preview = e.previews_json(Some(vec!["test-pattern".into()]), 2, 2, t);
    assert_eq!(preview["frames"]["test-pattern"], "AP8AAP8AAP8AAP8A");
}

#[test]
fn test_pattern_switching_back_to_check_restarts_red() {
    let dir = temp_presets(&[("test-pattern", include_str!("../../../presets/test-pattern.lua"))]);
    let mut e = engine("test-pattern", &dir);
    let start = Instant::now();
    let modes = |mode| serde_json::from_value(json!({ "mode": mode })).unwrap();
    e.set_params(&modes("White")).unwrap();
    e.tick(start + Duration::from_secs(5));
    assert_eq!(&e.backend().last_frame(0).unwrap()[..3], &[255, 255, 255]);
    e.set_params(&modes("RGB check + XY")).unwrap();
    e.tick(start + Duration::from_millis(5100));
    assert_eq!(&e.backend().last_frame(0).unwrap()[..3], &[255, 0, 0]);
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
    e.update_device("mock:front-fan-1", &json!({ "placement": { "x": 100, "y": 100, "rotation": 45, "scale_x": 1.5, "scale_y": 0.5 } })).unwrap();
    let after = &e.led_positions()[..16];
    assert_ne!(before, after);
}

fn hub_engine(dir: &PathBuf) -> Engine {
    let cfg = Config { backend: BackendKind::Mock, mock_profile: "hub".into(), active_preset: "moving".into(), ..Default::default() };
    Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir.clone(), force_fps: None }).unwrap()
}

#[test]
fn hub_channels_are_separate_layout_items() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = hub_engine(&dir);
    e.tick(Instant::now());
    let l = e.layout_json();
    let items = l["items"].as_array().unwrap();
    let hub: Vec<_> = items.iter().filter(|i| i["device_key"] == "mock:argb-hub").collect();
    assert_eq!(hub.len(), 6, "one item per connected channel, empty channel skipped");
    assert_eq!(hub[0]["key"], "mock:argb-hub/channel-a1");
    assert_eq!(hub[4]["offset"], 62, "B1 starts after 3x8 + 38 LEDs");
    assert_eq!(items.iter().filter(|i| i["device_key"] == "mock:gpu-bar").count(), 1, "single-zone devices stay whole");

    // Moving one channel moves only its LEDs.
    let before = e.led_positions().to_vec();
    e.update_device("mock:argb-hub", &json!({ "zones": { "Channel B2": { "placement": { "x": 900, "y": 300, "rotation": 90, "scale_x": 2, "scale_y": 1 } } } })).unwrap();
    let after = e.led_positions().to_vec();
    assert_eq!(before[..102], after[..102], "other channels did not move");
    assert_ne!(before[102..142], after[102..142]);
    assert!(after[102..142].iter().all(|p| (p.0 - 0.9).abs() < 1e-3), "B2 is vertical at x = 900");

    // A channel can be drawn as a fan ring, and renamed.
    e.update_device("mock:argb-hub", &json!({ "zones": { "Channel A1": { "shape": "ring", "name": "Front top fan" } } })).unwrap();
    let l = e.layout_json();
    let a1 = l["items"].as_array().unwrap().iter().find(|i| i["key"] == "mock:argb-hub/channel-a1").unwrap().clone();
    assert_eq!(a1["shape"], "ring");
    assert_eq!(a1["name"], "Front top fan");
    assert_eq!(a1["kind"], "fan");

    // Unsplitting brings back a single item for the whole hub.
    e.update_device("mock:argb-hub", &json!({ "split": false })).unwrap();
    let l = e.layout_json();
    assert_eq!(l["items"].as_array().unwrap().iter().filter(|i| i["device_key"] == "mock:argb-hub").count(), 1);
    assert!(e.update_device("mock:argb-hub", &json!({ "zones": { "Nope": { "shape": "ring" } } })).is_err());
}


const STATIC_RED: &str = r#"return {
  meta = { name = "Red", category = "Solid", tags = {}, author = "test" },
  controls = {},
  render = function(x, y, t) return 1, 0, 0 end,
}"#;

/// Same picture every frame, but with simulation state: never put to sleep.
const STATIC_WITH_UPDATE: &str = r#"return {
  meta = { name = "Stateful", category = "Solid", tags = {}, author = "test" },
  controls = {},
  update = function(t, dt, p, s) end,
  render = function(x, y, t) return 0, 0, 1 end,
}"#;

#[test]
/// The shipped Gradient preset is classified as static, so the daemon stops rendering it.
fn builtin_gradient_puts_the_engine_to_sleep() {
    // Load the file that ships, not a stand-in, so a later time-dependent edit fails here.
    let src = betterrgb_presets::BUILTIN_PRESETS.iter().find(|(id, _)| *id == "gradient").unwrap().1;
    let dir = temp_presets(&[("gradient", src)]);
    let mut e = engine("gradient", &dir);
    // 3 s of virtual time is past the 2 s idle period that triggers the static check.
    run_for(&mut e, Instant::now(), 0, 3000);
    assert!(e.is_asleep());
}

#[test]
/// The shipped Stripes preset is classified as static too, so the daemon stops rendering it.
fn builtin_stripes_puts_the_engine_to_sleep() {
    let src = betterrgb_presets::BUILTIN_PRESETS.iter().find(|(id, _)| *id == "stripes").unwrap().1;
    let dir = temp_presets(&[("stripes", src)]);
    let mut e = engine("stripes", &dir);
    // As above: 3 s of virtual time is past the 2 s idle period.
    run_for(&mut e, Instant::now(), 0, 3000);
    assert!(e.is_asleep());
}

#[test]
/// The shipped Spotlight preset is classified as static, so the daemon stops rendering it.
fn builtin_spotlight_puts_the_engine_to_sleep() {
    let src = betterrgb_presets::BUILTIN_PRESETS.iter().find(|(id, _)| *id == "spotlight").unwrap().1;
    let dir = temp_presets(&[("spotlight", src)]);
    let mut e = engine("spotlight", &dir);
    // 3 s of virtual time is past the 2 s idle period that triggers the static check.
    run_for(&mut e, Instant::now(), 0, 3000);
    assert!(e.is_asleep());
}

#[test]
/// The bundled Border should let the daemon sleep once its static probes match.
fn builtin_border_puts_the_engine_to_sleep() {
    let src = betterrgb_presets::BUILTIN_PRESETS.iter().find(|(id, _)| *id == "border").unwrap().1;
    let dir = temp_presets(&[("border", src)]);
    let mut e = engine("border", &dir);
    // Advance virtual time past the two-second idle period to trigger classification.
    run_for(&mut e, Instant::now(), 0, 3000);
    assert!(e.is_asleep());
}

fn evals(e: &Engine, key: &str) -> u64 {
    let s = stats(e, key);
    s.frames_sent + s.frames_skipped
}

#[test]
fn static_presets_sleep_until_something_changes() {
    let dir = temp_presets(&[("white", STATIC_WHITE), ("moving", MOVING), ("stateful", STATIC_WITH_UPDATE)]);
    let mut e = engine("white", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    assert!(e.is_asleep(), "static preset sleeps after the idle period");
    assert_eq!(e.status_json()["sleeping"], true);
    let before = evals(&e, "mock:keyboard");
    run_for(&mut e, t0, 3000, 13_000);
    assert_eq!(evals(&e, "mock:keyboard"), before, "nothing is rendered while asleep");

    // A change wakes it, the new frame is sent, and it falls asleep again.
    e.settings(&json!({ "brightness": 50 })).unwrap();
    assert!(!e.is_asleep());
    run_for(&mut e, t0, 13_000, 13_100);
    let idx = e.backend().devices().iter().position(|d| d.key == "mock:keyboard").unwrap();
    assert!(e.backend().last_frame(idx).unwrap().iter().all(|&b| (126..=129).contains(&b)));
    run_for(&mut e, t0, 13_100, 16_000);
    assert!(e.is_asleep());

    // Animated and stateful presets never sleep.
    e.activate("moving", None).unwrap();
    run_for(&mut e, t0, 16_000, 20_000);
    assert!(!e.is_asleep());
    e.activate("stateful", None).unwrap();
    run_for(&mut e, t0, 20_000, 24_000);
    assert!(!e.is_asleep());
    let a = evals(&e, "mock:keyboard");
    run_for(&mut e, t0, 24_000, 25_000);
    let per_s = evals(&e, "mock:keyboard") - a;
    assert!((3..=5).contains(&per_s), "stateful static preset stays on the 4 FPS idle check ({per_s}/s)");
}

#[test]
fn identify_lights_one_channel_and_blacks_out_the_rest() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = hub_engine(&dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 200);
    assert!(e.identify("mock:argb-hub", Some("Channel A4"), None).is_err(), "empty channel");
    assert!(e.identify("nope", None, None).is_err());
    e.identify("mock:argb-hub", Some("Channel B1"), Some(2.0)).unwrap();
    run_for(&mut e, t0, 200, 400);
    let hub = e.backend().last_frame(0).unwrap().to_vec();
    // B1 = LEDs 62..102: first green, last red, the rest white; everything else dark.
    assert_eq!(&hub[62 * 3..63 * 3], &[0, 255, 0]);
    assert_eq!(&hub[101 * 3..102 * 3], &[255, 0, 0]);
    assert!(hub[63 * 3..101 * 3].chunks_exact(3).all(|c| c[0] > 80 && c[0] == c[1] && c[1] == c[2]));
    assert!(hub[..62 * 3].iter().chain(&hub[102 * 3..]).all(|&b| b == 0));
    assert!(e.backend().last_frame(1).unwrap().iter().all(|&b| b == 0), "GPU is dark");
    assert_eq!(e.status_json()["identify"]["zone"], "Channel B1");
    // After it ends, the preset is back.
    e.stop_identify();
    run_for(&mut e, t0, 400, 600);
    assert!(e.status_json()["identify"].is_null());
    assert!(e.backend().last_frame(1).unwrap().iter().any(|&b| b != 0));
}

#[test]
fn identify_times_out() {
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    let mut e = engine("white", &dir);
    let t0 = Instant::now();
    e.tick(t0);
    e.identify("mock:gpu-bar", None, Some(1.0)).unwrap();
    run_for(&mut e, t0, 1, 500);
    let fan = e.backend().devices().iter().position(|d| d.key == "mock:front-fan-1").unwrap();
    assert!(e.backend().last_frame(fan).unwrap().iter().all(|&b| b == 0));
    run_for(&mut e, t0, 500, 1600);
    assert!(e.status_json()["identify"].is_null());
    assert!(e.backend().last_frame(fan).unwrap().iter().all(|&b| b == 255));
}

#[test]
fn color_order_is_applied_per_channel_on_the_wire_only() {
    let dir = temp_presets(&[("red", STATIC_RED)]);
    let cfg = Config { backend: BackendKind::Mock, mock_profile: "hub".into(), active_preset: "red".into(), ..Default::default() };
    let mut e = Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir.clone(), force_fps: None }).unwrap();
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    e.update_device("mock:argb-hub", &json!({ "zones": { "Channel A1": { "color_order": "GRB" } } })).unwrap();
    run_for(&mut e, t0, 3000, 3100);
    let hub = e.backend().last_frame(0).unwrap();
    assert!(hub[..8 * 3].chunks_exact(3).all(|c| c == [0, 255, 0]), "GRB channel receives green-first bytes");
    assert!(hub[8 * 3..].chunks_exact(3).all(|c| c == [255, 0, 0]), "other channels unchanged");
    // The UI preview still shows the intended color.
    let colors = e.frame_json()["colors"].as_str().unwrap().to_string();
    assert!(colors.starts_with("/wAA"), "preview frame starts with red: {}", &colors[..8]);
    let dev = &e.devices_json()[0];
    assert_eq!(dev["zones"][0]["color_order"], "GRB");
    assert!(e.update_device("mock:argb-hub", &json!({ "zones": { "Channel A1": { "color_order": "XYZ" } } })).is_err());
    // Back to RGB.
    e.update_device("mock:argb-hub", &json!({ "zones": { "Channel A1": { "color_order": null } } })).unwrap();
    run_for(&mut e, t0, 3100, 3200);
    assert!(e.backend().last_frame(0).unwrap()[..8 * 3].chunks_exact(3).all(|c| c == [255, 0, 0]));
}

#[test]
fn reversing_a_channel_flips_its_led_positions() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = hub_engine(&dir);
    e.tick(Instant::now());
    let rev = |e: &mut Engine, on: bool| {
        e.update_device("mock:argb-hub", &json!({ "zones": { "Channel A8": { "reverse": on } } })).unwrap();
        e.led_positions()[24..62].to_vec()
    };
    let fwd = rev(&mut e, false);
    let mut expect = fwd.clone();
    expect.reverse();
    assert_eq!(rev(&mut e, true), expect);
    let l = e.layout_json();
    let a8 = l["items"].as_array().unwrap().iter().find(|i| i["zone"] == "Channel A8").unwrap().clone();
    assert_eq!(a8["reverse"], true);
    // Also works when the hub is placed as one device.
    e.update_device("mock:argb-hub", &json!({ "split": false })).unwrap();
    let fwd = rev(&mut e, false);
    let mut expect = fwd.clone();
    expect.reverse();
    assert_eq!(rev(&mut e, true), expect);
}

#[test]
fn resync_resends_every_device() {
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    let mut e = engine("white", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    assert!(e.is_asleep());
    let sent = stats(&e, "mock:keyboard").frames_sent;
    let r = e.resync().unwrap();
    assert!(r["message"].as_str().unwrap().contains("nothing to re-apply"));
    run_for(&mut e, t0, 3000, 3100);
    assert_eq!(stats(&e, "mock:keyboard").frames_sent, sent + 1, "the unchanged frame is sent again");
}

#[test]
fn static_gpu_lighting_sends_one_frame_per_change() {
    let dir = temp_presets(&[("moving", MOVING), ("moving2", MOVING)]);
    let mut e = engine("moving", &dir);
    e.settings(&json!({ "static_gpu": true })).unwrap();
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    let gpu = stats(&e, "mock:gpu-bar").frames_sent;
    // One frame, taken 1 s into the preset (after fade-ins), then nothing.
    assert_eq!(gpu, 1, "GPU sent {gpu} frames before holding");
    let fan = stats(&e, "mock:front-fan-1").frames_sent;
    run_for(&mut e, t0, 3000, 6000);
    assert_eq!(stats(&e, "mock:gpu-bar").frames_sent, gpu, "a held GPU gets nothing");
    let fan_more = stats(&e, "mock:front-fan-1").frames_sent - fan;
    assert!(fan_more >= 170, "other devices keep animating ({fan_more} frames in 3 s)");
    assert!(e.devices_json().as_array().unwrap().iter().any(|d| d["key"] == "mock:gpu-bar" && d["stats"]["held"] == true));

    // Switching presets: exactly one new frame.
    e.activate("moving2", None).unwrap();
    run_for(&mut e, t0, 6000, 9000);
    assert_eq!(stats(&e, "mock:gpu-bar").frames_sent, gpu + 1, "one frame per preset switch");
    // Brightness change: one frame.
    e.settings(&json!({ "brightness": 50 })).unwrap();
    run_for(&mut e, t0, 9000, 10_000);
    assert_eq!(stats(&e, "mock:gpu-bar").frames_sent, gpu + 2);
    // A canvas click is passing animation: the GPU keeps its color.
    e.trigger(0.5, 0.5).unwrap();
    run_for(&mut e, t0, 10_000, 11_000);
    assert_eq!(stats(&e, "mock:gpu-bar").frames_sent, gpu + 2, "trigger does not release a held GPU");
    // Turning the setting off resumes animation at the GPU's normal cap.
    e.settings(&json!({ "static_gpu": false })).unwrap();
    let before = stats(&e, "mock:gpu-bar").frames_sent;
    run_for(&mut e, t0, 11_000, 13_000);
    let resumed = stats(&e, "mock:gpu-bar").frames_sent - before;
    assert!((28..=32).contains(&resumed), "GPU animates again: {resumed} frames in 2 s");
}

/// Config with the given raw `quiet_hours` entry, parsed like `config.json`.
fn quiet_config(entry: serde_json::Value) -> Config {
    serde_json::from_value(json!({ "backend": "mock", "active_preset": "white", "brightness": 80, "quiet_hours": entry })).unwrap()
}

/// A window inside one day parses to minutes and includes only its start bound.
#[test]
// Checks parsing of a daytime window and the minutes on both sides of each bound.
fn quiet_hours_same_day_window_and_boundaries() {
    let cfg = quiet_config(json!({ "start": "09:30", "end": "17:00" }));
    let (start, end) = cfg.quiet_window().unwrap().unwrap();
    assert_eq!((start, end), (570, 1020));
    // Start is inclusive, end is exclusive.
    for (now, quiet) in [(569, false), (570, true), (800, true), (1019, true), (1020, false), (0, false)] {
        assert_eq!(in_quiet_window(now, start, end), quiet, "minute {now}");
    }
}

/// 23:00 to 07:00 covers late evening and early morning, not midday.
#[test]
// Checks the wrapped case, where the start minute is later than the end minute.
fn quiet_hours_window_across_midnight() {
    let (start, end) = (23 * 60, 7 * 60);
    for (now, quiet) in [(1379, false), (1380, true), (1439, true), (0, true), (419, true), (420, false), (720, false)] {
        assert_eq!(in_quiet_window(now, start, end), quiet, "minute {now}");
    }
}

/// Every unusable entry is rejected while the other settings load and lights stay on.
#[test]
// Checks that a bad entry only turns quiet hours off and is not lost on save.
fn quiet_hours_invalid_time_disables_only_quiet_hours() {
    assert_eq!(Config::default().quiet_window(), Ok(None));
    assert!(serde_json::to_value(Config::default()).unwrap().get("quiet_hours").is_none());
    let bad = [
        json!({ "start": "24:00", "end": "07:00" }),
        json!({ "start": "23:00", "end": "07:60" }),
        json!({ "start": "7:00", "end": "08:00" }),
        json!({ "start": "+7:00", "end": "08:00" }),
        json!({ "start": "07:00", "end": "07:00" }),
        json!({ "start": 2300, "end": "07:00" }),
        json!({ "start": "23:00" }),
        json!("23:00-07:00"),
    ];
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    // Run each bad entry through parsing, saving and a live engine set to 07:00.
    for entry in bad {
        let cfg = quiet_config(entry.clone());
        assert!(cfg.quiet_window().is_err(), "{entry}");
        // The rest of the file survives and the bad entry is saved back untouched.
        assert_eq!(cfg.brightness, 80);
        assert_eq!(serde_json::to_value(&cfg).unwrap()["quiet_hours"], entry);
        let mut e = Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir.clone(), force_fps: None }).unwrap();
        e.set_clock(|| 7 * 60);
        run_for(&mut e, Instant::now(), 0, 100);
        assert!(e.backend().last_frame(0).unwrap().iter().all(|&b| b != 0), "{entry}");
    }
}

/// A sleeping static preset is blanked once on entering and resent once on leaving.
#[test]
// Checks both transitions on a preset that has stopped rendering because it never changes.
fn quiet_hours_static_preset_goes_black_and_returns() {
    let dir = temp_presets(&[("white", STATIC_WHITE)]);
    let cfg = quiet_config(json!({ "start": "23:00", "end": "07:00" }));
    let mut e = Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir.clone(), force_fps: None }).unwrap();
    // Shared with the injected clock so the test can move local time.
    let minute = Arc::new(AtomicU16::new(22 * 60));
    let source = minute.clone();
    e.set_clock(move || source.load(Ordering::Relaxed));
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 3000);
    assert!(e.is_asleep());
    let lit = e.backend().last_frame(0).unwrap().to_vec();
    let sent = stats(&e, "mock:keyboard").frames_sent;
    let count = e.backend().devices().len();
    let devices = e.config().devices.clone();

    // Entering: noticed at the next 30 s check, one black frame per device.
    minute.store(23 * 60, Ordering::Relaxed);
    run_for(&mut e, t0, 3000, 29_000);
    assert_eq!(stats(&e, "mock:keyboard").frames_sent, sent, "no clock read before the check is due");
    run_for(&mut e, t0, 29_000, 95_000);
    // Every device, not only the keyboard, must have received black as its latest frame.
    for i in 0..count {
        assert!(e.backend().last_frame(i).unwrap().iter().all(|&b| b == 0), "device {i} is dark");
    }
    assert_eq!(stats(&e, "mock:keyboard").frames_sent, sent + 1, "black is sent once");
    let cfg = e.config();
    assert_eq!((cfg.brightness, cfg.active_preset.as_str()), (80, "white"));
    assert_eq!(cfg.devices, devices, "per-device settings are untouched");

    // A change made at night must not light anything up.
    e.settings(&json!({ "brightness": 80 })).unwrap();
    run_for(&mut e, t0, 95_000, 96_000);
    assert!(e.backend().last_frame(0).unwrap().iter().all(|&b| b == 0));

    // Leaving: the static preset is resent once.
    minute.store(7 * 60, Ordering::Relaxed);
    run_for(&mut e, t0, 96_000, 130_000);
    assert_eq!(e.backend().last_frame(0).unwrap(), &lit[..]);
    assert_eq!(stats(&e, "mock:keyboard").frames_sent, sent + 2);
}

#[test]
fn play_random_cycles_selected_presets_on_a_timer() {
    let dir = temp_presets(&[("moving", MOVING), ("white", STATIC_WHITE), ("third", MOVING), ("fourth", STATIC_WHITE)]);
    let mut e = engine("moving", &dir);
    let active = |e: &Engine| e.status_json()["active"]["id"].as_str().unwrap().to_string();

    // Selected mode with nothing selected is refused.
    assert!(e.set_shuffle(&json!({ "enabled": true, "mode": "selected", "selected": [] })).is_err());
    assert!(!e.config().shuffle.enabled);

    // Starting switches immediately, to a selected preset other than the current one.
    let s = e.set_shuffle(&json!({ "enabled": true, "mode": "selected", "selected": ["white", "third", "missing"], "interval_secs": 1 })).unwrap();
    assert_eq!(s["interval_secs"], 5, "interval is clamped to the 5 s minimum");
    assert_eq!(s["pool"], 2, "unknown ids are not playable");
    let first = active(&e);
    assert!(first == "white" || first == "third", "started on {first}");

    // Each tick past the interval moves on; with two presets it alternates (no repeats).
    let mut seen = vec![first.clone()];
    let mut t = Instant::now();
    for _ in 0..4 {
        t += Duration::from_millis(5100);
        e.tick(t);
        let now = active(&e);
        assert_ne!(&now, seen.last().unwrap(), "played the same preset twice in a row");
        assert!(now == "white" || now == "third");
        seen.push(now);
    }

    // Skip works; picking a preset by hand (API) is what stops it, not activate().
    e.shuffle_skip().unwrap();
    assert!(e.config().shuffle.enabled);
    e.stop_shuffle();
    assert!(!e.config().shuffle.enabled);
    assert!(e.status_json()["shuffle"]["next_in"].is_null());
    let held = active(&e);
    e.tick(t + Duration::from_secs(60));
    assert_eq!(active(&e), held);
}

#[test]
fn play_random_all_mode_plays_every_preset_before_repeating() {
    let dir = temp_presets(&[("moving", MOVING), ("white", STATIC_WHITE), ("third", MOVING), ("fourth", STATIC_WHITE)]);
    let mut e = engine("moving", &dir);
    e.set_shuffle(&json!({ "enabled": true, "mode": "all", "interval_secs": 5 })).unwrap();
    let mut played = vec![e.status_json()["active"]["id"].as_str().unwrap().to_string()];
    for _ in 0..3 {
        e.shuffle_skip().unwrap();
        played.push(e.status_json()["active"]["id"].as_str().unwrap().to_string());
    }
    let mut uniq = played.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), 4, "one round covers every preset: {played:?}");

    // Pausing freezes the countdown.
    e.settings(&json!({ "paused": true })).unwrap();
    let left = e.shuffle_json()["next_in"].as_f64().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(e.shuffle_json()["next_in"].as_f64().unwrap(), left);
}

#[test]
fn pausing_turns_devices_off_every_time_and_keeps_them_off() {
    let dir = temp_presets(&[("moving", MOVING)]);
    let mut e = engine("moving", &dir);
    let t0 = Instant::now();
    run_for(&mut e, t0, 0, 300);
    let n = e.backend().devices().len();
    assert!(n > 0);
    let all_black = |e: &Engine| (0..n).all(|i| e.backend().last_frame(i).map(|f| f.iter().all(|&b| b == 0)).unwrap_or(true));
    let mut ms = 300;
    for round in 0..3 {
        e.settings(&json!({ "paused": false })).unwrap();
        run_for(&mut e, t0, ms, ms + 1000);
        ms += 1000;
        assert!(!all_black(&e), "round {round}: animating after resume");
        e.settings(&json!({ "paused": true })).unwrap();
        e.tick(t0 + Duration::from_millis(ms));
        assert!(all_black(&e), "round {round}: black right after pausing");
        // A controller that dropped the first black frame gets it again (duplicate check bypassed).
        let sent: u64 = e.device_stats().iter().map(|(_, s)| s.frames_sent).sum();
        run_for(&mut e, t0, ms, ms + 4000);
        ms += 4000;
        let resent: u64 = e.device_stats().iter().map(|(_, s)| s.frames_sent).sum::<u64>() - sent;
        assert!(resent >= 5 * n as u64, "round {round}: black re-sent {resent} times to {n} devices");
        assert!(all_black(&e), "round {round}: still black while paused");
    }
}

#[test]
fn playlists_are_edited_and_played() {
    let dir = temp_presets(&[("moving", MOVING), ("white", STATIC_WHITE), ("third", MOVING), ("fourth", STATIC_WHITE)]);
    let mut e = engine("moving", &dir);
    let active = |e: &Engine| e.status_json()["active"]["id"].as_str().unwrap().to_string();

    let a = e.create_playlist(&json!({ "name": "  Evening ", "presets": ["white", "white"] })).unwrap();
    assert_eq!(a, json!({ "id": "p1", "name": "Evening", "presets": ["white"] }));
    let b = e.create_playlist(&json!({ "name": "Party" })).unwrap();
    assert_eq!(b["id"], "p2");

    // Bad names and presets are refused and change nothing.
    for bad in [json!({}), json!({ "name": " " }), json!({ "name": "EVENING" }), json!({ "name": "x".repeat(41) }), json!({ "name": "New", "presets": ["nope"] })] {
        assert!(e.create_playlist(&bad).is_err(), "{bad}");
    }
    assert!(e.update_playlist("p2", &json!({ "name": "evening" })).is_err());
    assert!(e.update_playlist("p9", &json!({ "name": "x" })).is_err());
    assert_eq!(e.status_json()["playlists"].as_array().unwrap().len(), 2);

    // Renaming to the same name in another case, adding and removing.
    let a = e.update_playlist("p1", &json!({ "name": "evening", "add": ["third", "white"] })).unwrap();
    assert_eq!(a, json!({ "id": "p1", "name": "evening", "presets": ["white", "third"] }));

    // An empty or unknown playlist cannot be played.
    assert!(e.set_shuffle(&json!({ "enabled": true, "mode": "playlist", "playlist": "p2" })).is_err());
    assert!(e.set_shuffle(&json!({ "enabled": true, "mode": "playlist", "playlist": "p9" })).is_err());
    assert!(!e.config().shuffle.enabled);

    let s = e.set_shuffle(&json!({ "enabled": true, "mode": "playlist", "playlist": "p1" })).unwrap();
    assert_eq!(s["pool"], 2);
    for _ in 0..4 {
        assert!(["white", "third"].contains(&active(&e).as_str()));
        e.shuffle_skip().unwrap();
    }

    // Edits apply while it plays, without jumping away from the current preset.
    let now = active(&e);
    e.update_playlist("p1", &json!({ "add": ["fourth"], "remove": [now.clone()] })).unwrap();
    assert_eq!(active(&e), now);
    for _ in 0..4 {
        e.shuffle_skip().unwrap();
        assert_ne!(active(&e), now, "removed presets no longer play");
    }

    // Choosing another playlist while playing switches to it at once.
    e.update_playlist("p2", &json!({ "add": ["moving"] })).unwrap();
    e.set_shuffle(&json!({ "enabled": true, "mode": "playlist", "playlist": "p2" })).unwrap();
    assert_eq!(active(&e), "moving");

    // Deleting the one that plays stops random play; ids are not reused while others exist.
    e.delete_playlist("p1").unwrap();
    assert!(e.config().shuffle.enabled);
    assert_eq!(e.create_playlist(&json!({ "name": "Third" })).unwrap()["id"], "p3");
    e.delete_playlist("p2").unwrap();
    assert!(!e.config().shuffle.enabled);
    assert_eq!(e.shuffle_json()["mode"], "all");
}
