//! BetterRGB control panel.
//!
//! This process exists only while its window is open. Closing the window exits the process,
//! which tears down the WebView (WebView2 / WebKitGTK helper processes) completely; the
//! always-on `betterrgb-daemon` keeps driving the lights and relaunches this UI from its tray.
//!
//! The frontend talks to the daemon's local HTTP API directly (127.0.0.1, per-run token);
//! the only Rust commands here are "find or start the daemon" and "open the presets folder".

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::{Manager, WindowEvent};

#[derive(Serialize, Clone)]
struct DaemonInfo {
    port: u16,
    token: String,
    started: bool,
    presets_dir: Option<String>,
}

fn read_runtime() -> Option<(u16, String, Option<String>)> {
    let dir = betterrgb_daemon::paths::config_dir();
    let s = std::fs::read_to_string(betterrgb_daemon::paths::runtime_file(&dir)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    Some((
        v["port"].as_u64()? as u16,
        v["token"].as_str()?.to_string(),
        v["presets_dir"].as_str().map(String::from),
    ))
}

fn ping(port: u16) -> bool {
    let Ok(mut c) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else {
        return false;
    };
    let _ = c.set_read_timeout(Some(Duration::from_millis(800)));
    if c.write_all(format!("GET /api/ping HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).is_err() {
        return false;
    }
    let mut s = String::new();
    let _ = c.read_to_string(&mut s);
    s.contains("betterrgb")
}

fn daemon_executable() -> Option<PathBuf> {
    let name = if cfg!(windows) { "betterrgb-daemon.exe" } else { "betterrgb-daemon" };
    let here = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let mut cands = vec![here.join(name)];
    if let Some(path) = std::env::var_os("PATH") {
        cands.extend(std::env::split_paths(&path).map(|p| p.join(name)));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Returns the daemon's port and token, starting the daemon if it is not running.
#[tauri::command]
fn connect() -> Result<DaemonInfo, String> {
    if let Some((port, token, presets_dir)) = read_runtime() {
        if ping(port) {
            return Ok(DaemonInfo { port, token, started: false, presets_dir });
        }
    }
    let exe = daemon_executable().ok_or("BetterRGB daemon not found next to the UI or on PATH")?;
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own session: the daemon must outlive this UI process.
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start {}: {e}", exe.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Some((port, token, presets_dir)) = read_runtime() {
            if ping(port) {
                return Ok(DaemonInfo { port, token, started: true, presets_dir });
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the BetterRGB daemon did not start within 8 seconds".into())
}

/// Opens the presets folder in the system file manager.
#[tauri::command]
fn open_presets_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.is_dir() {
        return Err(format!("{path} is not a folder"));
    }
    let opener = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(opener).arg(&p).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![connect, open_presets_folder])
        .on_window_event(|window, event| {
            // No hidden windows, no tray in the UI: closing means the whole process goes away.
            if let WindowEvent::Destroyed = event {
                window.app_handle().exit(0);
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running BetterRGB UI");
}
