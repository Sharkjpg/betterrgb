//! End-to-end test of the BetterRGB-managed OpenRGB launch, against a fake OpenRGB.
//!
//! This test binary has its own `main` (`harness = false`): when started with `--server` it
//! *is* the fake OpenRGB (the backend spawns `current_exe()` as its OpenRGB executable), when
//! started with `BRGB_FAKE_DAEMON` it plays a daemon that gets killed hard, otherwise it runs the
//! tests below. The fake behaves like OpenRGB 1.0 where it matters:
//!
//! * `--config <dir>`: reads `OpenRGB.json`, adds missing detector keys as `true` and saves it;
//! * only enabled detectors find their device; `--loglevel debug` writes `[X] is enabled`
//!   lines, every found controller writes `[Name] Registering RGB controller`;
//! * the SDK port opens only after detection, then serves protocol 3.
//!
//! Every start is appended to `<config>/fake_runs.txt` as `scan 3` / `normal 2`.

use betterrgb_daemon::hardware::openrgb::{request_rescan, OpenRgbConfig, OpenRgbSdkBackend};
use betterrgb_daemon::hardware::openrgb_mgr::{self as mgr, profile, ManagedDir};
use betterrgb_daemon::hardware::{BackendStatus, HardwareBackend};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Controller a detector finds: (name, OpenRGB location string, LEDs).
type Found = Option<(&'static str, &'static str, u32)>;

/// (detector key, what it finds)
const HW: &[(&str, Found)] = &[
    ("Fake GPU", None),
    ("Fake GPU OC", Some(("Fake GPU OC", "I2C: AMD ADL, address 0x75", 4))),
    ("Fake ARGB Hub", Some(("ARGB Hub 16", "HID: \\\\?\\HID#VID_2486&PID_3216", 142))),
    ("Logitech Lightspeed Receiver", Some(("G Pro Wireless Gaming Mouse", "HID: \\\\?\\HID#VID_046D&PID_C539", 2))),
    ("Unused Corsair", None),
    ("Unused ASUS", None),
    ("E1.31", None),
];

// ---------------------------------------------------------------------------------------
// Fake OpenRGB
// ---------------------------------------------------------------------------------------

const STATS: u32 = 0xBEEF;

/// Asks a fake OpenRGB how many UPDATE_LEDS packets it has received.
fn fake_updates(port: u16) -> u64 {
    let mut st = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut p = b"ORGB".to_vec();
    for v in [0u32, STATS, 0] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    st.write_all(&p).unwrap();
    let mut r = [0u8; 24];
    st.read_exact(&mut r).unwrap();
    u64::from_le_bytes(r[16..24].try_into().unwrap())
}

// ---------------------------------------------------------------------------------------
// (fake implementation)
// ---------------------------------------------------------------------------------------

fn s(out: &mut Vec<u8>, v: &str) {
    out.extend_from_slice(&((v.len() + 1) as u16).to_le_bytes());
    out.extend_from_slice(v.as_bytes());
    out.push(0);
}

fn controller_blob(name: &str, location: &str, leds: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&4u32.to_le_bytes()); // device type: LED strip
    for v in [name, "Fake", "fake", "1.0", "", location] {
        s(&mut b, v);
    }
    b.extend_from_slice(&1u16.to_le_bytes()); // one mode
    b.extend_from_slice(&0u32.to_le_bytes()); // active
    s(&mut b, "Direct");
    for _ in 0..12 {
        b.extend_from_slice(&0u32.to_le_bytes());
    }
    b.extend_from_slice(&0u16.to_le_bytes()); // mode colors
    b.extend_from_slice(&1u16.to_le_bytes()); // one zone
    s(&mut b, "Zone");
    b.extend_from_slice(&1u32.to_le_bytes()); // linear
    for _ in 0..3 {
        b.extend_from_slice(&leds.to_le_bytes());
    }
    b.extend_from_slice(&0u16.to_le_bytes()); // no matrix
    b.extend_from_slice(&(leds as u16).to_le_bytes());
    for i in 0..leds {
        s(&mut b, &format!("LED {i}"));
        b.extend_from_slice(&i.to_le_bytes());
    }
    b.extend_from_slice(&(leds as u16).to_le_bytes());
    b.extend(std::iter::repeat_n(0u8, leds as usize * 4));
    let mut out = ((b.len() + 4) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&b);
    out
}

fn fake_openrgb(args: Vec<String>) -> ! {
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let port: u16 = arg("--server-port").unwrap().parse().unwrap();
    let dir = PathBuf::from(arg("--config").expect("BetterRGB must pass --config"));
    assert!(args.iter().any(|a| a == "--noautoconnect"));
    assert!(!args.iter().any(|a| a == "--gui"));
    let debug = arg("--loglevel").as_deref() == Some("debug");
    let json_path = dir.join("OpenRGB.json");
    let mut json: serde_json::Value =
        std::fs::read_to_string(&json_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::json!({}));
    let det = mgr::detectors_mut(&mut json);
    for (k, _) in HW {
        det.entry(k.to_string()).or_insert(serde_json::Value::Bool(true));
    }
    let enabled: Vec<bool> = HW.iter().map(|(k, _)| det[*k].as_bool().unwrap()).collect();
    std::fs::write(&json_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    // One-shot partial detection: the mouse "sleeps" through a normal start.
    let flaky = dir.join("fake_flaky");
    let drop_mouse = !debug && flaky.exists();
    if drop_mouse {
        let _ = std::fs::remove_file(&flaky);
    }
    let mut found = Vec::new();
    let mut log = format!("    OpenRGB fake\n30    |Info:    [CLI] Setting config directory to {}\n", dir.display());
    for (i, (k, hw)) in HW.iter().enumerate() {
        if debug {
            log += &format!("{:<6}|Debug:   [{k}] is {}\n", 100 + i, if enabled[i] { "enabled" } else { "disabled" });
        }
        if let (true, Some((name, loc, leds))) = (enabled[i], hw) {
            if drop_mouse && name.contains("Mouse") {
                continue;
            }
            log += &format!("{:<6}|Info:    [{name}] Registering RGB controller\n", 200 + i);
            found.push((*name, *loc, *leds));
        }
    }
    log += "6605  |Info:    [ResourceManager] Calling Post-detection callbacks\n";
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::fs::write(dir.join("logs").join(format!("OpenRGB_{stamp}.log")), log).unwrap();
    let mut runs = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("fake_runs.txt")).unwrap();
    writeln!(runs, "{} {}", if debug { "scan" } else { "normal" }, found.len()).unwrap();
    drop(runs);

    // "Detection"; `fake_slow` makes it outlast the backend's first reconnect attempts.
    let slow = dir.join("fake_slow").exists();
    std::thread::sleep(Duration::from_millis(if slow { 3000 } else { 300 }));
    let l = TcpListener::bind(("127.0.0.1", port)).expect("fake OpenRGB port");
    static UPDATES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for st in l.incoming() {
        let Ok(mut st) = st else { continue };
        let found = found.clone();
        std::thread::spawn(move || loop {
            let mut h = [0u8; 16];
            if st.read_exact(&mut h).is_err() {
                return;
            }
            let dev = u32::from_le_bytes(h[4..8].try_into().unwrap());
            let id = u32::from_le_bytes(h[8..12].try_into().unwrap());
            let mut data = vec![0u8; u32::from_le_bytes(h[12..16].try_into().unwrap()) as usize];
            if st.read_exact(&mut data).is_err() {
                return;
            }
            let reply = match id {
                40 => Some(3u32.to_le_bytes().to_vec()),
                0 => Some((found.len() as u32).to_le_bytes().to_vec()),
                1 => {
                    let (n, l, c) = found[dev as usize];
                    Some(controller_blob(n, l, c))
                }
                1050 => {
                    UPDATES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    None
                }
                // Test-only query: UPDATE_LEDS packets received so far.
                STATS => Some(UPDATES.load(std::sync::atomic::Ordering::SeqCst).to_le_bytes().to_vec()),
                _ => None,
            };
            if let Some(r) = reply {
                let mut p = b"ORGB".to_vec();
                p.extend_from_slice(&dev.to_le_bytes());
                p.extend_from_slice(&id.to_le_bytes());
                p.extend_from_slice(&(r.len() as u32).to_le_bytes());
                p.extend_from_slice(&r);
                let _ = st.write_all(&p);
            }
        });
    }
    std::process::exit(0)
}

// ---------------------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------------------

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("brgb-managed-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(port: u16) -> OpenRgbConfig {
    OpenRgbConfig {
        port,
        executable: std::env::current_exe().unwrap().display().to_string(),
        autostart: true,
        ..Default::default()
    }
}

fn backend(port: u16, managed: &Path) -> OpenRgbSdkBackend {
    OpenRgbSdkBackend::new(cfg(port)).with_managed_dir(Some(managed.to_path_buf())).with_standalone_dir(None)
}

/// Polls until connected with `n` devices and the status is stable (no pending restart).
fn connect(b: &mut OpenRgbSdkBackend, n: usize) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) {
        b.poll(Instant::now());
        if matches!(b.status(), BackendStatus::Connected { .. }) && b.devices().len() == n {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("not connected with {n} devices: {:?}, {} devices", b.status(), b.devices().len());
}

fn runs(managed: &Path) -> Vec<String> {
    std::fs::read_to_string(managed.join("fake_runs.txt")).unwrap_or_default().lines().map(str::to_string).collect()
}

fn port_closed(port: u16) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) {
        if TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

fn first_run_scans_prunes_and_restarts() {
    let root = temp_dir("first");
    let managed = root.join("openrgb");
    let port = free_port();
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    assert_eq!(runs(&managed), ["scan 3", "normal 3"], "first run: one full scan, then a normal start");

    let m = ManagedDir::new(&managed);
    let json = m.load_json().unwrap();
    let d = &json["Detectors"]["detectors"];
    for on in ["Fake GPU OC", "Fake ARGB Hub", "Logitech Lightspeed Receiver"] {
        assert_eq!(d[on], true, "{on}");
    }
    for off in ["Fake GPU", "Unused Corsair", "Unused ASUS", "E1.31", "Philips Hue", "Nanoleaf", "Yeelight"] {
        assert_eq!(d[off], false, "{off}");
    }
    let st = m.load_state().unwrap();
    assert!(st.prune_ok);
    assert_eq!(st.controllers, ["ARGB Hub 16", "Fake GPU OC", "G Pro Wireless Gaming Mouse"]);
    assert!(st.pruned.contains(&"Unused ASUS".to_string()));
    assert!(!st.pruned.contains(&"E1.31".to_string()), "network detectors are off by setting, not pruned");
    let gpu = b.devices().iter().find(|d| d.name == "Fake GPU OC").unwrap();
    assert_eq!(gpu.default_fps(), 15, "SMBus default cap");
    let hub = b.devices().iter().find(|d| d.name == "ARGB Hub 16").unwrap();
    assert_eq!(hub.default_fps(), 30, "USB default cap");

    // Same hardware: a normal start, no scan.
    drop(b);
    assert!(port_closed(port), "OpenRGB stops with the backend");
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    assert_eq!(runs(&managed), ["scan 3", "normal 3", "normal 3"], "identical fingerprint skips the scan");

    // Partial detection on a normal start: exactly one automatic rescan.
    drop(b);
    std::fs::write(managed.join("fake_flaky"), b"").unwrap();
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    assert_eq!(runs(&managed)[3..], ["normal 2", "scan 3", "normal 3"], "fewer devices than last known good -> one rescan");

    // A hardware change (fingerprint differs) rescans.
    drop(b);
    let mut st = m.load_state().unwrap();
    st.fingerprint = mgr::Fingerprint::from_items(["hid:dead:beef"]);
    m.save_state(&st).unwrap();
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    assert_eq!(runs(&managed)[6..], ["scan 3", "normal 3"], "changed fingerprint -> scan");

    // --rescan-hardware.
    drop(b);
    request_rescan();
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    assert_eq!(runs(&managed)[8..], ["scan 3", "normal 3"]);
    drop(b);
    let _ = std::fs::remove_dir_all(&root);
}

fn user_disabled_detectors_survive_rescans() {
    let root = temp_dir("user");
    let standalone = root.join("standalone");
    std::fs::create_dir_all(&standalone).unwrap();
    // The user switched the mouse receiver off in their own OpenRGB.
    std::fs::write(
        standalone.join("OpenRGB.json"),
        serde_json::to_vec(&serde_json::json!({"Detectors": {"detectors": {"Logitech Lightspeed Receiver": false}}})).unwrap(),
    )
    .unwrap();
    std::fs::write(standalone.join("sizes.ors"), b"zone sizes").unwrap();
    let managed = root.join("openrgb");
    let port = free_port();
    let mut b = backend(port, &managed).with_standalone_dir(Some(standalone.clone()));
    connect(&mut b, 2);
    assert_eq!(std::fs::read(managed.join("sizes.ors")).unwrap(), b"zone sizes", "ARGB zone sizes are carried over");
    drop(b);
    request_rescan();
    let mut b = backend(port, &managed).with_standalone_dir(Some(standalone.clone()));
    connect(&mut b, 2);
    let json = ManagedDir::new(&managed).load_json().unwrap();
    assert_eq!(json["Detectors"]["detectors"]["Logitech Lightspeed Receiver"], false, "the user's choice is kept");
    assert_eq!(
        std::fs::read_to_string(standalone.join("OpenRGB.json")).unwrap(),
        r#"{"Detectors":{"detectors":{"Logitech Lightspeed Receiver":false}}}"#,
        "the standalone config is never written"
    );
    drop(b);
    let _ = std::fs::remove_dir_all(&root);
}

fn dirty_frames_are_dropped() {
    let root = temp_dir("dirty");
    let port = free_port();
    let mut b = backend(port, &root.join("openrgb"));
    connect(&mut b, 3);
    let n = b.devices()[0].led_count * 3;
    let a = vec![10u8; n];
    let c = vec![20u8; n];
    b.update_leds(0, &a).unwrap();
    b.update_leds(0, &a).unwrap();
    b.update_leds(0, &a).unwrap();
    assert_eq!((b.packets_sent(), b.packets_skipped()), (1, 2), "identical frames never reach OpenRGB");
    b.update_leds(0, &c).unwrap();
    b.update_leds(1, &vec![10u8; b.devices()[1].led_count * 3]).unwrap();
    assert_eq!(b.packets_sent(), 3, "changed frame / other device are sent");
    b.resync().unwrap();
    b.update_leds(0, &c).unwrap();
    assert_eq!(b.packets_sent(), 4, "after a resync the same frame must go out again");
    drop(b);
    let _ = std::fs::remove_dir_all(&root);
}

fn explicit_start_never_spawns_a_second_openrgb() {
    let root = temp_dir("double");
    let managed = root.join("openrgb");
    std::fs::create_dir_all(&managed).unwrap();
    std::fs::write(managed.join("fake_slow"), b"").unwrap();
    let port = free_port();
    let mut b = backend(port, &managed);
    b.start_server().unwrap(); // the Start OpenRGB button / the profiler
    connect(&mut b, 3);
    std::thread::sleep(Duration::from_millis(500));
    // A duplicate auto-start while the first server was still detecting would add a line.
    assert_eq!(runs(&managed), ["scan 3", "normal 3"], "exactly one OpenRGB per launch");
    drop(b);
    assert!(port_closed(port));
    let _ = std::fs::remove_dir_all(&root);
}

fn fake_daemon() -> ! {
    let port: u16 = std::env::var("BRGB_FAKE_PORT").unwrap().parse().unwrap();
    let dir = PathBuf::from(std::env::var("BRGB_FAKE_DAEMON").unwrap());
    let mut b = backend(port, &dir.join("openrgb"));
    connect(&mut b, 3);
    std::fs::write(dir.join("ready"), b"").unwrap();
    std::mem::forget(b); // never runs Drop: only the OS can clean up
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn openrgb_dies_with_a_killed_daemon() {
    let root = temp_dir("orphan");
    let port = free_port();
    let mut d = std::process::Command::new(std::env::current_exe().unwrap())
        .env("BRGB_FAKE_DAEMON", &root)
        .env("BRGB_FAKE_PORT", port.to_string())
        .spawn()
        .unwrap();
    let t = Instant::now();
    while !root.join("ready").exists() {
        assert!(t.elapsed() < Duration::from_secs(30), "fake daemon did not start OpenRGB");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok(), "OpenRGB is up");
    d.kill().unwrap(); // TerminateProcess / SIGKILL: no cleanup code runs in the daemon
    let _ = d.wait();
    assert!(port_closed(port), "OpenRGB must not outlive a killed daemon (job object / PDEATHSIG)");
    let _ = std::fs::remove_dir_all(&root);
}

fn profiler_runs_and_restores_config() {
    let root = temp_dir("profile");
    let managed = root.join("openrgb");
    let port = free_port();
    let mut b = backend(port, &managed);
    connect(&mut b, 3);
    drop(b);
    assert!(port_closed(port));
    let before = std::fs::read(managed.join("OpenRGB.json")).unwrap();
    let table = profile::run(profile::ProfileOptions { cfg: cfg(port), managed_dir: managed.clone(), secs: 1.0 }).unwrap();
    println!("{table}");
    assert!(table.contains("Per device"), "{table}");
    for name in ["ARGB Hub 16", "Fake GPU OC", "G Pro Wireless Gaming Mouse", "Logitech Lightspeed Receiver", "Fake ARGB Hub"] {
        assert!(table.contains(name), "{name} missing from\n{table}");
    }
    assert_eq!(std::fs::read(managed.join("OpenRGB.json")).unwrap(), before, "OpenRGB.json restored byte for byte");
    let r = runs(&managed);
    assert_eq!(&r[r.len() - 4..], ["normal 3", "normal 2", "normal 2", "normal 2"], "baseline + one restart per active detector");
    assert!(port_closed(port), "profiler stops its OpenRGB");
    let _ = std::fs::remove_dir_all(&root);
}

fn static_effect_sends_nothing_after_the_first_frame() {
    use betterrgb_daemon::config::{BackendKind, Config};
    use betterrgb_daemon::engine::{Engine, EngineOptions};
    let root = temp_dir("engine");
    let presets = root.join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("white.lua"),
        r#"return { meta = { name = "White", category = "Solid", tags = {}, author = "t" }, controls = {},
  render = function(x, y, t) return 1, 1, 1 end }"#,
    )
    .unwrap();
    std::fs::write(
        presets.join("moving.lua"),
        r#"return { meta = { name = "Moving", category = "Abstract", tags = {}, author = "t" }, controls = {},
  render = function(x, y, t) return brgb.fract(t), x, y end }"#,
    )
    .unwrap();
    let port = free_port();
    let cfgdir = root.join("cfg");
    std::fs::create_dir_all(&cfgdir).unwrap();
    let mut srv = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--server", "--server-port", &port.to_string(), "--noautoconnect", "--config", &cfgdir.display().to_string()])
        .spawn()
        .unwrap();
    let cfg = Config {
        backend: BackendKind::Openrgb,
        openrgb: OpenRgbConfig { port, autostart: false, ..Default::default() },
        native_hid: false,
        active_preset: "white".into(),
        ..Default::default()
    };
    let mut e = Engine::new(cfg, EngineOptions { config_path: None, presets_dir: presets.clone(), force_fps: None }).unwrap();
    let run = |e: &mut Engine, secs: f64| {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            e.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let t = Instant::now();
    while e.device_stats().len() < 3 {
        assert!(t.elapsed() < Duration::from_secs(15), "engine did not connect");
        run(&mut e, 0.05);
    }
    run(&mut e, 4.0);
    let after_static = fake_updates(port);
    assert_eq!(after_static, 3, "static color: one frame per device, then nothing");
    assert!(e.is_asleep(), "static preset puts the render loop to sleep");
    run(&mut e, 2.0);
    assert_eq!(fake_updates(port), 3, "still nothing while idle");

    e.activate("moving", None).unwrap();
    run(&mut e, 2.0);
    let anim = fake_updates(port) - after_static;
    // 2 USB devices at 30 FPS + 1 SMBus at 15 FPS for 2 s = 150 (the old 60 FPS default: 270).
    println!("animated: {anim} packets in 2 s");
    assert!((110..=165).contains(&anim), "animated packets {anim} outside the 30/15 FPS caps");
    drop(e);
    let _ = srv.kill();
    let _ = srv.wait();
    let _ = std::fs::remove_dir_all(&root);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--server") {
        fake_openrgb(args);
    }
    if std::env::var_os("BRGB_FAKE_DAEMON").is_some() {
        fake_daemon();
    }
    let filter = args.iter().skip(1).find(|a| !a.starts_with('-')).cloned();
    let tests: &[(&str, fn())] = &[
        ("first_run_scans_prunes_and_restarts", first_run_scans_prunes_and_restarts),
        ("user_disabled_detectors_survive_rescans", user_disabled_detectors_survive_rescans),
        ("dirty_frames_are_dropped", dirty_frames_are_dropped),
        ("static_effect_sends_nothing_after_the_first_frame", static_effect_sends_nothing_after_the_first_frame),
        ("openrgb_dies_with_a_killed_daemon", openrgb_dies_with_a_killed_daemon),
        ("explicit_start_never_spawns_a_second_openrgb", explicit_start_never_spawns_a_second_openrgb),
        ("profiler_runs_and_restores_config", profiler_runs_and_restores_config),
    ];
    let mut failed = 0;
    for (name, f) in tests {
        if filter.as_deref().map(|x| !name.contains(x)).unwrap_or(false) {
            continue;
        }
        let t = Instant::now();
        match std::panic::catch_unwind(f) {
            Ok(()) => println!("test {name} ... ok ({:.1} s)", t.elapsed().as_secs_f64()),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed += 1;
            }
        }
    }
    if failed > 0 {
        println!("{failed} managed OpenRGB test(s) failed");
        std::process::exit(1);
    }
    println!("managed OpenRGB tests: all passed");
}
