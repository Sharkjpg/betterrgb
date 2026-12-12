//! `betterrgb-daemon`: the always-on BetterRGB process.
//!
//! Runs the lighting engine on the main thread, a tiny HTTP API thread for the UI/CLI and
//! (optionally) a native tray icon. No WebView, no GPU context, no async runtime.

use betterrgb_daemon::api::ApiServer;
use betterrgb_daemon::config::{BackendKind, Config};
use betterrgb_daemon::engine::{self, Engine, EngineOptions};
use betterrgb_daemon::hardware::{openrgb, openrgb_mgr::profile};
use betterrgb_daemon::{log, paths, tray, VERSION};
use std::path::PathBuf;

const HELP: &str = "betterrgb-daemon - lightweight RGB lighting engine

USAGE: betterrgb-daemon [OPTIONS]

OPTIONS:
  --backend <openrgb|mock>   Hardware backend (saved to config)
  --mock-profile <name>      Mock rig: default (225 LEDs) or bench500 (500 LEDs)
  --presets-dir <dir>        Preset folder (default: next to the binary, else <config>/presets)
  --config-dir <dir>         Config folder (default: per-user config dir)
  --port <port>              API port on 127.0.0.1 (default 47215)
  --preset <id>              Activate this preset at startup
  --no-tray, --headless      Do not show a tray icon
  --force-fps <n>            Render every device at exactly n FPS (benchmarks)
  --ephemeral                Do not write config.json (benchmarks/tests)
  --log-level <level>        error|warn|info|debug (default info)
  --log-file <file>          Append logs to a file
  --rescan-hardware          Run a full OpenRGB detector scan now and re-prune detectors
  --profile-openrgb          Measure OpenRGB CPU per device and per detector, print a
                             ranked table and exit (quit the running daemon first)
  --profile-secs <n>         Seconds per profiler measurement (default 5)
  --list-keyboards           List keyboards the native drivers can drive (K686 Pro, VialRGB,
                             QMK OpenRGB, VIA) and exit; their lighting is not changed
  -V, --version              Print version
  -h, --help                 Print this help
";

struct Args {
    backend: Option<BackendKind>,
    mock_profile: Option<String>,
    presets_dir: Option<PathBuf>,
    config_dir: Option<PathBuf>,
    port: Option<u16>,
    preset: Option<String>,
    tray: bool,
    force_fps: Option<u32>,
    ephemeral: bool,
    log_level: String,
    log_file: Option<PathBuf>,
    rescan_hardware: bool,
    profile_openrgb: bool,
    list_keyboards: bool,
    profile_secs: f64,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        backend: None,
        mock_profile: None,
        presets_dir: None,
        config_dir: None,
        port: None,
        preset: None,
        tray: true,
        force_fps: None,
        ephemeral: false,
        log_level: "info".into(),
        log_file: None,
        rescan_hardware: false,
        profile_openrgb: false,
        list_keyboards: false,
        profile_secs: 5.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--backend" => {
                a.backend = Some(match val("--backend")?.as_str() {
                    "openrgb" => BackendKind::Openrgb,
                    "mock" => BackendKind::Mock,
                    o => return Err(format!("unknown backend '{o}'")),
                })
            }
            "--mock-profile" => a.mock_profile = Some(val("--mock-profile")?),
            "--presets-dir" => a.presets_dir = Some(val("--presets-dir")?.into()),
            "--config-dir" => a.config_dir = Some(val("--config-dir")?.into()),
            "--port" => a.port = Some(val("--port")?.parse().map_err(|_| "bad --port")?),
            "--preset" => a.preset = Some(val("--preset")?),
            "--no-tray" | "--headless" => a.tray = false,
            "--force-fps" => a.force_fps = Some(val("--force-fps")?.parse().map_err(|_| "bad --force-fps")?),
            "--ephemeral" => a.ephemeral = true,
            "--log-level" => a.log_level = val("--log-level")?,
            "--log-file" => a.log_file = Some(val("--log-file")?.into()),
            "--rescan-hardware" => a.rescan_hardware = true,
            "--profile-openrgb" => a.profile_openrgb = true,
            "--list-keyboards" => a.list_keyboards = true,
            "--profile-secs" => a.profile_secs = val("--profile-secs")?.parse().map_err(|_| "bad --profile-secs")?,
            "-V" | "--version" => {
                println!("betterrgb-daemon {VERSION}");
                std::process::exit(0)
            }
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0)
            }
            o => return Err(format!("unknown argument '{o}' (see --help)")),
        }
    }
    Ok(a)
}

/// Returns true if another daemon answers on the port recorded in daemon.json.
fn already_running(runtime: &std::path::Path) -> Option<u16> {
    let s = std::fs::read_to_string(runtime).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let port = v.get("port")?.as_u64()? as u16;
    use std::io::{Read, Write};
    let mut c = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)).ok()?;
    c.set_read_timeout(Some(std::time::Duration::from_millis(500))).ok()?;
    c.write_all(b"GET /api/ping HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
    let mut buf = String::new();
    let _ = c.read_to_string(&mut buf);
    buf.contains("betterrgb").then_some(port)
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2)
        }
    };
    log::set_level(log::parse_level(&args.log_level));
    if let Some(f) = &args.log_file {
        if let Err(e) = log::to_file(f) {
            eprintln!("cannot open log file {}: {e}", f.display());
        }
    }

    let config_dir = args.config_dir.clone().unwrap_or_else(paths::config_dir);
    if let Err(e) = std::fs::create_dir_all(&config_dir) {
        log::error(&format!("cannot create {}: {e}", config_dir.display()));
        std::process::exit(1)
    }
    let runtime = paths::runtime_file(&config_dir);
    let managed_openrgb = config_dir.join("openrgb");
    if args.list_keyboards {
        let found = betterrgb_daemon::hardware::native::scan_once();
        if found.is_empty() {
            println!("No natively supported keyboard found (OpenRGB may still drive yours).");
        }
        for d in found {
            println!("{}  [{}]  {} LED{}
    {}", d.name, d.key, d.led_count, if d.led_count == 1 { "" } else { "s" }, d.location);
        }
        return;
    }
    if args.profile_openrgb {
        if let Some(port) = already_running(&runtime) {
            eprintln!("error: the BetterRGB daemon is running (port {port}); quit it from the tray first, the profiler needs OpenRGB to itself");
            std::process::exit(1)
        }
        let cfg = Config::load(&config_dir.join("config.json"));
        let opts = profile::ProfileOptions { cfg: cfg.openrgb, managed_dir: managed_openrgb, secs: args.profile_secs };
        match profile::run(opts) {
            Ok(table) => {
                print!("{table}");
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1)
            }
        }
    }
    if let Some(port) = already_running(&runtime) {
        log::info(&format!("BetterRGB daemon already running on port {port}"));
        // Behave like a tray click: open the UI of the running instance.
        if args.tray {
            let _ = tray::launch_ui(&Config::load(&config_dir.join("config.json")).ui_executable);
        }
        return;
    }

    let cfg_path = config_dir.join("config.json");
    let mut cfg = Config::load(&cfg_path);
    if let Some(b) = args.backend {
        cfg.backend = b;
    }
    if let Some(p) = &args.mock_profile {
        cfg.mock_profile = p.clone();
    }
    if let Some(p) = args.port {
        cfg.api_port = p;
    }
    if let Some(p) = &args.preset {
        cfg.active_preset = p.clone();
    }

    // OpenRGB runs with BetterRGB's own config dir (see hardware::openrgb_mgr).
    openrgb::set_managed_dir(managed_openrgb);
    if args.rescan_hardware {
        openrgb::request_rescan();
    }

    let presets_dir = paths::resolve_presets_dir(args.presets_dir.clone(), &config_dir);
    match paths::seed_presets(&presets_dir) {
        Ok(n) if n > 0 => log::info(&format!("installed {n} built-in presets into {}", presets_dir.display())),
        Ok(_) => {}
        Err(e) => log::warn(&format!("could not seed presets into {}: {e}", presets_dir.display())),
    }

    let api = match ApiServer::bind(cfg.api_port) {
        Ok(s) => s,
        Err(e) => {
            log::error(&e);
            std::process::exit(1)
        }
    };
    let token = paths::random_token();
    let info = serde_json::json!({
        "port": api.port,
        "token": token,
        "pid": std::process::id(),
        "version": VERSION,
        "presets_dir": presets_dir,
    });
    if let Err(e) = paths::write_private(&runtime, serde_json::to_string_pretty(&info).unwrap().as_bytes()) {
        log::error(&format!("cannot write {}: {e}", runtime.display()));
        std::process::exit(1)
    }

    let ui_exe = cfg.ui_executable.clone();
    let paused = cfg.paused;
    let engine = match Engine::new(
        cfg,
        EngineOptions {
            config_path: if args.ephemeral { None } else { Some(cfg_path) },
            presets_dir,
            force_fps: args.force_fps,
        },
    ) {
        Ok(e) => e,
        Err(e) => {
            log::error(&e);
            std::process::exit(1)
        }
    };
    let (handle, rx) = engine::channel();
    let api_thread = api.spawn(handle.clone(), token);
    log::info(&format!("BetterRGB daemon {VERSION} listening on http://127.0.0.1:{}", api.port));
    if args.tray {
        tray::start(handle.clone(), ui_exe, paused);
    }
    install_signal_handler(handle.clone());

    engine.run(rx);

    api.unblock();
    let _ = api_thread.join();
    let _ = std::fs::remove_file(&runtime);
    log::info("bye");
    // The tray thread (if any) is dropped with the process.
    std::process::exit(0);
}

#[cfg(unix)]
fn install_signal_handler(handle: engine::EngineHandle) {
    // Minimal SIGINT/SIGTERM handling without extra crates: a self-pipe watched by a thread.
    use std::sync::atomic::{AtomicI32, Ordering};
    static PIPE_W: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn on_signal(_: i32) {
        let fd = PIPE_W.load(Ordering::Relaxed);
        if fd >= 0 {
            unsafe { write(fd, b"x".as_ptr(), 1) };
        }
    }
    extern "C" {
        fn pipe(fds: *mut i32) -> i32;
        fn write(fd: i32, buf: *const u8, n: usize) -> isize;
        fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
        fn signal(sig: i32, h: extern "C" fn(i32)) -> usize;
    }
    let mut fds = [0i32; 2];
    if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    PIPE_W.store(fds[1], Ordering::Relaxed);
    unsafe {
        signal(2, on_signal); // SIGINT
        signal(15, on_signal); // SIGTERM
    }
    let rfd = fds[0];
    let _ = std::thread::Builder::new().name("signals".into()).stack_size(32 * 1024).spawn(move || {
        let mut b = [0u8; 1];
        if unsafe { read(rfd, b.as_mut_ptr(), 1) } > 0 {
            handle.send(|e| e.request_shutdown());
        }
    });
}

#[cfg(windows)]
fn install_signal_handler(handle: engine::EngineHandle) {
    use std::sync::OnceLock;
    static H: OnceLock<engine::EngineHandle> = OnceLock::new();
    let _ = H.set(handle);
    unsafe extern "system" fn ctrl(_: u32) -> i32 {
        if let Some(h) = H.get() {
            h.send(|e| e.request_shutdown());
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        1
    }
    // SAFETY: registers a plain extern "system" fn; called once at startup.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(ctrl), 1);
    }
}
