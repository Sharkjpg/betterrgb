//! Native tray icon and UI launcher.
//!
//! * Linux: StatusNotifierItem over D-Bus via `ksni` (pure Rust, no GTK loaded into the daemon).
//!   Works on KDE, XFCE, Cinnamon, and GNOME with the AppIndicator extension.
//! * Windows: `Shell_NotifyIcon` via `tray-icon` with a tiny Win32 message loop.
//!
//! Left click opens the UI (a separate process that is fully destroyed when its window
//! closes). Menu: Open, Pause/Resume, Quit.

use crate::engine::EngineHandle;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Spawns the BetterRGB UI process (detached). The UI itself is single-instance: launching it
/// again just focuses the existing window.
pub fn launch_ui(configured: &str) -> Result<(), String> {
    let exe = find_ui(configured).ok_or("BetterRGB UI executable not found (set ui_executable in config.json)")?;
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(DETACHED_PROCESS);
    }
    let child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    // Reap the child in the background so it never lingers as a zombie on Unix.
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(move || {
            let mut c = child;
            let _ = c.wait();
        })
        .ok();
    Ok(())
}

pub fn find_ui(configured: &str) -> Option<PathBuf> {
    if !configured.is_empty() {
        return Some(PathBuf::from(configured));
    }
    let name = if cfg!(windows) { "betterrgb-ui.exe" } else { "betterrgb-ui" };
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let mut cands = vec![exe_dir.join(name)];
    if cfg!(windows) {
        cands.push(exe_dir.join("BetterRGB.exe"));
    } else {
        cands.push(PathBuf::from("/usr/bin").join(name));
        cands.push(PathBuf::from("/usr/local/bin").join(name));
    }
    cands.into_iter().find(|p| p.exists())
}

/// 32x32 RGBA icon: a cyan-to-violet ring (drawn in code; no image files or decoders needed).
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((size * size * 4) as usize);
    let c = size as f32 / 2.0 - 0.5;
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let r = (dx * dx + dy * dy).sqrt() / (size as f32 / 2.0);
            let a = (dy.atan2(dx) / std::f32::consts::TAU + 0.5).fract();
            let ring = (1.0 - ((r - 0.7).abs() / 0.22)).clamp(0.0, 1.0);
            let dot = (1.0 - (r / 0.28)).clamp(0.0, 1.0);
            let alpha = (ring.max(dot) * 3.0).min(1.0);
            let (cr, cg, cb) = (0.13 + 0.55 * a, 0.85 - 0.6 * a, 1.0);
            v.extend_from_slice(&[(cr * 255.0) as u8, (cg * 255.0) as u8, (cb * 255.0) as u8, (alpha * 255.0) as u8]);
        }
    }
    v
}

#[cfg(all(feature = "tray", target_os = "linux"))]
mod imp {
    use super::*;
    use ksni::blocking::TrayMethods;
    use ksni::menu::StandardItem;

    struct BrgbTray {
        engine: EngineHandle,
        ui: String,
        paused: bool,
    }

    impl ksni::Tray for BrgbTray {
        fn id(&self) -> String {
            "betterrgb".into()
        }
        fn title(&self) -> String {
            "BetterRGB".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let rgba = icon_rgba(32);
            let mut argb = Vec::with_capacity(rgba.len());
            for p in rgba.chunks_exact(4) {
                argb.extend_from_slice(&[p[3], p[0], p[1], p[2]]);
            }
            vec![ksni::Icon { width: 32, height: 32, data: argb }]
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: "BetterRGB".into(), description: if self.paused { "Paused".into() } else { "Lighting running".into() }, ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            if let Err(e) = launch_ui(&self.ui) {
                crate::log::warn(&e);
            }
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Open BetterRGB".into(),
                    activate: Box::new(|t: &mut Self| {
                        if let Err(e) = launch_ui(&t.ui) {
                            crate::log::warn(&e);
                        }
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if self.paused { "Resume lighting".into() } else { "Pause lighting".into() },
                    activate: Box::new(|t: &mut Self| {
                        t.paused = !t.paused;
                        let p = t.paused;
                        t.engine.send(move |e| {
                            let _ = e.settings(&serde_json::json!({ "paused": p }));
                        });
                    }),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Quit BetterRGB".into(),
                    activate: Box::new(|t: &mut Self| t.engine.send(|e| e.request_shutdown())),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub fn start(engine: EngineHandle, ui: String, paused: bool) {
        let tray = BrgbTray { engine, ui, paused };
        match tray.spawn() {
            Ok(handle) => std::mem::forget(handle),
            Err(e) => crate::log::warn(&format!("tray icon unavailable ({e}); the daemon keeps running headless")),
        }
    }
}

#[cfg(all(feature = "tray", windows))]
mod imp {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, TranslateMessage, MSG};

    pub fn start(engine: EngineHandle, ui: String, paused: bool) {
        std::thread::Builder::new()
            .name("tray".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let menu = Menu::new();
                let open = MenuItem::new("Open BetterRGB", true, None);
                let pause = MenuItem::new(if paused { "Resume lighting" } else { "Pause lighting" }, true, None);
                let quit = MenuItem::new("Quit BetterRGB", true, None);
                let _ = menu.append_items(&[&open, &pause, &PredefinedMenuItem::separator(), &quit]);
                let icon = match Icon::from_rgba(icon_rgba(32), 32, 32) {
                    Ok(i) => i,
                    Err(e) => return crate::log::warn(&format!("tray icon: {e}")),
                };
                let _tray = match TrayIconBuilder::new()
                    .with_tooltip("BetterRGB")
                    .with_icon(icon)
                    .with_menu(Box::new(menu))
                    .with_menu_on_left_click(false)
                    .build()
                {
                    Ok(t) => t,
                    Err(e) => return crate::log::warn(&format!("tray icon unavailable: {e}")),
                };
                let (open_id, pause_id, quit_id) = (open.id().clone(), pause.id().clone(), quit.id().clone());
                let mut paused = paused;
                // Standard Win32 message pump: sleeps in GetMessageW, 0% CPU while idle. Tray and
                // menu events are produced while dispatching on this thread, so they are drained
                // right after each message (no cross-thread handlers; menu items are not Send).
                let tray_rx = TrayIconEvent::receiver();
                let menu_rx = MenuEvent::receiver();
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                        while let Ok(ev) = tray_rx.try_recv() {
                            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                                if let Err(e) = launch_ui(&ui) {
                                    crate::log::warn(&e);
                                }
                            }
                        }
                        while let Ok(ev) = menu_rx.try_recv() {
                            if ev.id == open_id {
                                if let Err(e) = launch_ui(&ui) {
                                    crate::log::warn(&e);
                                }
                            } else if ev.id == pause_id {
                                paused = !paused;
                                let now = paused;
                                pause.set_text(if now { "Resume lighting" } else { "Pause lighting" });
                                engine.send(move |e| {
                                    let _ = e.settings(&serde_json::json!({ "paused": now }));
                                });
                            } else if ev.id == quit_id {
                                engine.send(|e| e.request_shutdown());
                            }
                        }
                    }
                }
            })
            .ok();
    }
}

#[cfg(not(all(feature = "tray", any(target_os = "linux", windows))))]
mod imp {
    use super::*;
    pub fn start(_engine: EngineHandle, _ui: String, _paused: bool) {
        crate::log::info("built without tray support; running headless");
    }
}

pub use imp::start;
