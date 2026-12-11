//! The lighting engine: owns the hardware backend, the Lua runtime, the canvas mapping and
//! the frame scheduler. Runs on a single thread; other threads (HTTP API, tray) talk to it by
//! sending closures through an [`EngineHandle`].
//!
//! Frame scheduling
//! * Each device has its own frame-rate cap (60 FPS USB/ARGB, 15 FPS SMBus/I2C by default,
//!   user-adjustable 1-60) and its own "next due" time. The thread sleeps until the earliest
//!   due time, so there is no busy loop and no fixed global tick.
//! * Only devices that are due are evaluated, so a 15 FPS GPU costs a quarter of a 60 FPS fan.
//! * Dirty-frame skipping: a frame identical to the last one sent to a device is not sent.
//! * Idle back-off: if a device's output has not changed for 2 s (static preset, paused
//!   animation), it is evaluated at 4 FPS until it changes again.
//! * A device that keeps failing to update is automatically disabled (and reported), so one
//!   flaky SMBus device cannot stall everything.

use crate::canvas::{self, CanvasSize, Placement};
use crate::config::{BackendKind, Config, DeviceSettings};
use crate::hardware::mock::MockBackend;
use crate::hardware::openrgb::OpenRgbSdkBackend;
use crate::hardware::{HardwareBackend, PollResult};
use crate::model::DeviceInfo;
use crate::util::{apply_brightness, base64};
use betterrgb_presets::{
    LibraryChange, ParamMap, PresetError, PresetInstance, PresetLibrary, PresetModule, PresetRuntime,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub const MAX_FPS: u32 = 60;
pub const IDLE_FPS: u32 = 4;
const IDLE_AFTER: Duration = Duration::from_secs(2);
const BACKEND_POLL: Duration = Duration::from_millis(200);
const LIBRARY_SCAN: Duration = Duration::from_millis(500);
const PREVIEW_TTL: Duration = Duration::from_secs(10);
const CONFIG_SAVE_DELAY: Duration = Duration::from_secs(1);
const MAX_CONSECUTIVE_HW_ERRORS: u32 = 30;

pub type Job = Box<dyn FnOnce(&mut Engine) + Send>;

/// Cloneable, `Send` handle used by other threads to run code on the engine thread.
#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Job>,
}

impl EngineHandle {
    /// Runs `f` on the engine thread and waits (up to 10 s) for its result.
    pub fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut Engine) -> R + Send + 'static) -> Option<R> {
        let (rtx, rrx) = mpsc::sync_channel(1);
        self.tx
            .send(Box::new(move |e| {
                let _ = rtx.send(f(e));
            }))
            .ok()?;
        rrx.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// Fire-and-forget.
    pub fn send(&self, f: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.tx.send(Box::new(f));
    }
}

pub fn channel() -> (EngineHandle, Receiver<Job>) {
    let (tx, rx) = mpsc::channel();
    (EngineHandle { tx }, rx)
}

#[derive(Default, Clone, Debug)]
pub struct DeviceStats {
    pub frames_sent: u64,
    pub frames_skipped: u64,
    pub errors: u64,
    pub consecutive_errors: u32,
    /// Device update rate (evaluations per second) over the last ~1 s window.
    pub fps: f64,
    window_start: Option<Instant>,
    window_count: u32,
    pub last_error: Option<String>,
}

struct DeviceSlot {
    info: DeviceInfo,
    settings: DeviceSettings,
    range: Range<usize>,
    local: Vec<(f32, f32)>,
    next_due: Instant,
    last_sent: Vec<u8>,
    has_sent: bool,
    unchanged_since: Option<Instant>,
    stats: DeviceStats,
}

impl DeviceSlot {
    fn fps_cap(&self, force: Option<u32>) -> u32 {
        force.or(self.settings.fps_cap).unwrap_or(self.info.bus.default_fps()).clamp(1, MAX_FPS)
    }
}

struct Active {
    id: String,
    revision: u64,
    instance: PresetInstance,
    started: Instant,
}

struct PreviewPool {
    w: u32,
    h: u32,
    positions: Vec<(f32, f32)>,
    items: HashMap<String, (u64, Option<PresetInstance>)>,
    last_used: Instant,
}

struct Studio {
    module: Rc<PresetModule>,
    instance: PresetInstance,
    w: u32,
    h: u32,
}

#[derive(Default, Clone, Debug)]
pub struct EngineStats {
    pub frames: u64,
    pub led_evals: u64,
    pub render_us_ema: f64,
}

pub struct EngineOptions {
    pub config_path: Option<PathBuf>,
    pub presets_dir: PathBuf,
    /// Overrides every device's FPS cap (benchmarks).
    pub force_fps: Option<u32>,
}

pub struct Engine {
    cfg: Config,
    cfg_path: Option<PathBuf>,
    cfg_dirty: Option<Instant>,
    rt: PresetRuntime,
    lib: PresetLibrary,
    next_scan: Instant,
    backend: Box<dyn HardwareBackend>,
    next_poll: Instant,
    devices: Vec<DeviceSlot>,
    positions: Vec<(f32, f32)>,
    active: Option<Active>,
    active_error: Option<PresetError>,
    error_backoff_until: Option<Instant>,
    colors: Vec<u8>,
    frame_seq: u64,
    rgb: Vec<u8>,
    tmp: Vec<u8>,
    previews: Option<PreviewPool>,
    studio: Option<Studio>,
    force_fps: Option<u32>,
    paused_blackout_sent: bool,
    started: Instant,
    pub stats: EngineStats,
    shutdown: bool,
    events: Vec<String>,
}

pub fn make_backend(cfg: &Config) -> Box<dyn HardwareBackend> {
    match cfg.backend {
        BackendKind::Mock => match MockBackend::new(&cfg.mock_profile) {
            Ok(m) => Box::new(m),
            Err(e) => {
                crate::log::warn(&format!("{e}; using the default mock profile"));
                Box::new(MockBackend::new("default").unwrap())
            }
        },
        BackendKind::Openrgb => Box::new(OpenRgbSdkBackend::new(cfg.openrgb.clone())),
    }
}

impl Engine {
    pub fn new(cfg: Config, opts: EngineOptions) -> Result<Engine, String> {
        let rt = PresetRuntime::new().map_err(|e| e.to_string())?;
        let mut lib = PresetLibrary::new(&opts.presets_dir);
        for ch in lib.scan(&rt) {
            if let LibraryChange::Failed(id) = ch {
                if let Some(e) = lib.get(&id).and_then(|e| e.error.clone()) {
                    crate::log::warn(&format!("preset '{id}' failed to load: {e}"));
                }
            }
        }
        crate::log::info(&format!(
            "loaded {} presets from {}",
            lib.entries().filter(|e| e.module.is_some()).count(),
            opts.presets_dir.display()
        ));
        let backend = make_backend(&cfg);
        let now = Instant::now();
        let mut e = Engine {
            cfg,
            cfg_path: opts.config_path,
            cfg_dirty: None,
            rt,
            lib,
            next_scan: now + LIBRARY_SCAN,
            backend,
            next_poll: now,
            devices: Vec::new(),
            positions: Vec::new(),
            active: None,
            active_error: None,
            error_backoff_until: None,
            colors: Vec::new(),
            frame_seq: 0,
            rgb: Vec::new(),
            tmp: Vec::new(),
            previews: None,
            studio: None,
            force_fps: opts.force_fps.map(|f| f.clamp(1, MAX_FPS)),
            paused_blackout_sent: false,
            started: now,
            stats: EngineStats::default(),
            shutdown: false,
            events: Vec::new(),
        };
        let id = e.cfg.active_preset.clone();
        if e.activate(&id, None).is_err() {
            let first = e.lib.entries().find(|x| x.module.is_some()).map(|x| x.id.clone());
            if let Some(first) = first {
                let _ = e.activate(&first, None);
            }
        }
        Ok(e)
    }

    // ------------------------------------------------------------------------------------
    // Main loop
    // ------------------------------------------------------------------------------------

    pub fn run(mut self, rx: Receiver<Job>) {
        loop {
            let now = Instant::now();
            let wake = self.next_wake(now);
            match rx.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(job) => {
                    job(&mut self);
                    while let Ok(job) = rx.try_recv() {
                        job(&mut self);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if self.shutdown {
                break;
            }
            self.tick(Instant::now());
        }
        self.save_config();
        self.backend.shutdown();
        crate::log::info("engine stopped");
    }

    pub fn request_shutdown(&mut self) {
        self.shutdown = true;
    }

    fn next_wake(&self, now: Instant) -> Instant {
        let mut w = now + Duration::from_secs(1);
        w = w.min(self.next_poll).min(self.next_scan);
        if let Some(d) = self.cfg_dirty {
            w = w.min(d + CONFIG_SAVE_DELAY);
        }
        if let Some(p) = &self.previews {
            w = w.min(p.last_used + PREVIEW_TTL);
        }
        if self.cfg.paused {
            if !self.paused_blackout_sent {
                return now;
            }
            return w;
        }
        if self.active.is_some() {
            if let Some(b) = self.error_backoff_until {
                return w.min(b);
            }
            for d in &self.devices {
                if d.settings.enabled {
                    w = w.min(d.next_due);
                }
            }
        }
        w
    }

    /// One scheduler step. Public for tests and benchmarks (`tick` + virtual time).
    pub fn tick(&mut self, now: Instant) {
        if now >= self.next_poll {
            self.next_poll = now + BACKEND_POLL;
            if self.backend.poll(now) == PollResult::DevicesChanged {
                self.rebuild_devices();
            }
        }
        if now >= self.next_scan {
            self.next_scan = now + LIBRARY_SCAN;
            self.scan_library();
        }
        if let Some(d) = self.cfg_dirty {
            if now >= d + CONFIG_SAVE_DELAY {
                self.save_config();
            }
        }
        if self.previews.as_ref().map(|p| now >= p.last_used + PREVIEW_TTL).unwrap_or(false) {
            self.previews = None;
            self.studio = None;
            self.rt.collect_garbage();
        }
        self.render(now);
    }

    fn render(&mut self, now: Instant) {
        if self.cfg.paused {
            if !self.paused_blackout_sent {
                self.paused_blackout_sent = true;
                for i in 0..self.devices.len() {
                    if self.devices[i].settings.enabled {
                        let n = self.devices[i].range.len() * 3;
                        let black = vec![0u8; n];
                        let _ = self.backend.update_leds(i, &black);
                        self.devices[i].last_sent = black;
                        self.devices[i].has_sent = true;
                    }
                }
                self.colors.iter_mut().for_each(|c| *c = 0);
            }
            return;
        }
        if let Some(until) = self.error_backoff_until {
            if now < until {
                return;
            }
            self.error_backoff_until = None;
        }
        let Some(active) = self.active.as_mut() else { return };
        let force = self.force_fps;
        let due: Vec<usize> = self
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.settings.enabled && now >= d.next_due && !d.range.is_empty())
            .map(|(i, _)| i)
            .collect();
        if due.is_empty() {
            return;
        }
        let t = now.duration_since(active.started).as_secs_f64();
        let start = Instant::now();
        let mut result: Result<(), PresetError> = active.instance.update(&self.rt, t);
        let mut evals = 0u64;
        if result.is_ok() {
            for &i in &due {
                let r = self.devices[i].range.clone();
                evals += r.len() as u64;
                if let Err(e) = active.instance.render_range(&self.rt, t, r.start, r.end) {
                    result = Err(e);
                    break;
                }
            }
        }
        if let Err(e) = result {
            if self.active_error.as_ref().map(|x| x.message != e.message).unwrap_or(true) {
                crate::log::warn(&format!("preset '{}' runtime error: {e}", active.id));
                self.events.push(format!("preset '{}': {}", active.id, e.message));
            }
            self.active_error = Some(e);
            // Back off instead of re-running a broken preset 60 times per second.
            self.error_backoff_until = Some(now + Duration::from_secs(1));
            return;
        }
        if self.active_error.as_ref().map(|e| e.kind != betterrgb_presets::ErrorKind::Syntax && e.kind != betterrgb_presets::ErrorKind::Schema).unwrap_or(false) {
            self.active_error = None;
        }
        active.instance.read_rgb(&mut self.rgb);
        let us = start.elapsed().as_secs_f64() * 1e6;
        self.stats.render_us_ema = if self.stats.frames == 0 { us } else { self.stats.render_us_ema * 0.95 + us * 0.05 };
        self.stats.frames += 1;
        self.stats.led_evals += evals;
        self.frame_seq += 1;

        let global = self.cfg.brightness.min(100) as u32;
        for &i in &due {
            let d = &mut self.devices[i];
            let r = d.range.clone();
            let bytes = r.start * 3..r.end * 3;
            if self.rgb.len() < bytes.end {
                continue;
            }
            let k = global * d.settings.brightness.min(100) as u32;
            self.tmp.resize(bytes.len(), 0);
            apply_brightness(&self.rgb[bytes.clone()], &mut self.tmp, k);
            if let Some(c) = self.colors.get_mut(bytes.clone()) {
                c.copy_from_slice(&self.tmp);
            }
            let cap = d.fps_cap(force);
            let changed = !d.has_sent || d.last_sent != self.tmp;
            if changed {
                d.unchanged_since = None;
                match self.backend.update_leds(i, &self.tmp) {
                    Ok(()) => {
                        d.last_sent.clear();
                        d.last_sent.extend_from_slice(&self.tmp);
                        d.has_sent = true;
                        d.stats.frames_sent += 1;
                        d.stats.consecutive_errors = 0;
                    }
                    Err(e) => {
                        d.stats.errors += 1;
                        d.stats.consecutive_errors += 1;
                        d.stats.last_error = Some(e.0.clone());
                        if d.stats.consecutive_errors >= MAX_CONSECUTIVE_HW_ERRORS {
                            d.settings.enabled = false;
                            let msg = format!("'{}' disabled after {} failed updates: {}", d.info.name, MAX_CONSECUTIVE_HW_ERRORS, e.0);
                            crate::log::warn(&msg);
                            self.events.push(msg);
                        }
                    }
                }
            } else {
                d.stats.frames_skipped += 1;
                d.unchanged_since.get_or_insert(now);
            }
            match d.stats.window_start {
                Some(ws) => {
                    d.stats.window_count += 1;
                    let el = now.duration_since(ws).as_secs_f64();
                    if el >= 1.0 {
                        d.stats.fps = d.stats.window_count as f64 / el;
                        d.stats.window_start = Some(now);
                        d.stats.window_count = 0;
                    }
                }
                None => {
                    d.stats.window_start = Some(now);
                    d.stats.window_count = 0;
                }
            }
            let idle = d.unchanged_since.map(|s| now.duration_since(s) >= IDLE_AFTER).unwrap_or(false);
            let fps = if idle { cap.min(IDLE_FPS) } else { cap };
            let interval = Duration::from_secs_f64(1.0 / fps as f64);
            d.next_due += interval;
            if d.next_due <= now {
                d.next_due = now + interval;
            }
        }
        // Persist devices that were auto-disabled.
        let disabled: Vec<(String, DeviceSettings)> = self
            .devices
            .iter()
            .filter(|d| !d.settings.enabled && self.cfg.devices.get(&d.info.key).map(|s| s.enabled).unwrap_or(true))
            .map(|d| (d.info.key.clone(), d.settings.clone()))
            .collect();
        for (k, s) in disabled {
            self.cfg.devices.insert(k, s);
            self.mark_dirty();
        }
    }

    // ------------------------------------------------------------------------------------
    // Devices & layout
    // ------------------------------------------------------------------------------------

    fn rebuild_devices(&mut self) {
        let infos: Vec<DeviceInfo> = self.backend.devices().to_vec();
        let existing: std::collections::BTreeMap<String, Placement> = self
            .cfg
            .devices
            .iter()
            .filter_map(|(k, s)| s.placement.map(|p| (k.clone(), p)))
            .collect();
        let placements = canvas::auto_layout(&infos, &self.cfg.canvas, &existing);
        let now = Instant::now();
        self.devices.clear();
        let mut offset = 0;
        for info in infos {
            let mut settings = self.cfg.devices.get(&info.key).cloned().unwrap_or_default();
            if settings.placement.is_none() {
                settings.placement = placements.get(&info.key).copied();
                self.cfg.devices.insert(info.key.clone(), settings.clone());
                self.mark_dirty();
            }
            let local = canvas::local_led_positions(&info);
            let n = info.led_count;
            self.devices.push(DeviceSlot {
                info,
                settings,
                range: offset..offset + n,
                local,
                next_due: now,
                last_sent: Vec::new(),
                has_sent: false,
                unchanged_since: None,
                stats: DeviceStats::default(),
            });
            offset += n;
        }
        crate::log::info(&format!("{} devices, {} LEDs", self.devices.len(), offset));
        self.relayout();
    }

    /// Recomputes normalized LED positions after a placement/canvas change.
    fn relayout(&mut self) {
        let size = self.cfg.canvas;
        self.positions.clear();
        for d in &self.devices {
            let pl = d.settings.placement.unwrap_or_default();
            self.positions.extend(canvas::place(&d.local, &pl).into_iter().map(|p| canvas::normalize(p, &size)));
        }
        self.colors.resize(self.positions.len() * 3, 0);
        if let Some(a) = self.active.as_mut() {
            if let Err(e) = a.instance.set_positions(&self.rt, &self.positions) {
                crate::log::error(&format!("set_positions: {e}"));
            }
        }
        let now = Instant::now();
        for d in &mut self.devices {
            d.next_due = now;
            d.unchanged_since = None;
        }
    }

    fn mark_dirty(&mut self) {
        if self.cfg_dirty.is_none() {
            self.cfg_dirty = Some(Instant::now());
        }
    }

    fn save_config(&mut self) {
        self.cfg_dirty = None;
        if let Some(p) = &self.cfg_path {
            if let Err(e) = self.cfg.save(p) {
                crate::log::error(&format!("saving config {}: {e}", p.display()));
            }
        }
    }

    // ------------------------------------------------------------------------------------
    // Presets
    // ------------------------------------------------------------------------------------

    fn scan_library(&mut self) {
        let changes = self.lib.scan(&self.rt);
        if changes.is_empty() {
            return;
        }
        for ch in changes {
            match &ch {
                LibraryChange::Reloaded(id) | LibraryChange::Added(id) => {
                    crate::log::info(&format!("preset '{id}' loaded"));
                    if self.active.as_ref().map(|a| &a.id == id).unwrap_or(false) {
                        let id = id.clone();
                        if let Err(e) = self.activate_keep_time(&id) {
                            crate::log::warn(&format!("hot reload of '{id}' failed: {e}"));
                        }
                    } else if self.active.is_none() && self.cfg.active_preset == *id {
                        let id = id.clone();
                        let _ = self.activate(&id, None);
                    }
                }
                LibraryChange::Failed(id) => {
                    let err = self.lib.get(id).and_then(|e| e.error.clone());
                    if let Some(e) = &err {
                        crate::log::warn(&format!("preset '{id}' failed to reload (keeping last good version): {e}"));
                        self.events.push(format!("preset '{id}': {}", e.message));
                    }
                    if self.active.as_ref().map(|a| &a.id == id).unwrap_or(false) {
                        self.active_error = err;
                    }
                }
                LibraryChange::Removed(id) => crate::log::info(&format!("preset '{id}' removed")),
            }
        }
    }

    /// Hot reload: new module, same parameters and animation clock.
    fn activate_keep_time(&mut self, id: &str) -> Result<(), String> {
        let started = self.active.as_ref().map(|a| a.started);
        self.activate(id, None)?;
        if let (Some(a), Some(s)) = (self.active.as_mut(), started) {
            a.started = s;
        }
        Ok(())
    }

    pub fn activate(&mut self, id: &str, params: Option<ParamMap>) -> Result<(), String> {
        let entry = self.lib.get(id).ok_or_else(|| format!("no preset '{id}'"))?;
        let module = entry.module.clone().ok_or_else(|| {
            format!("preset '{id}' failed to load: {}", entry.error.as_ref().map(|e| e.message.as_str()).unwrap_or("?"))
        })?;
        let revision = entry.revision;
        let load_error = entry.error.clone();
        if let Some(p) = params {
            self.cfg.preset_params.insert(id.to_string(), p);
        }
        let saved = self.cfg.preset_params.get(id).cloned().unwrap_or_default();
        let mut instance = self.rt.instantiate(&module, &saved).map_err(|e| e.to_string())?;
        instance.set_positions(&self.rt, &self.positions).map_err(|e| e.to_string())?;
        self.active = Some(Active { id: id.to_string(), revision, instance, started: Instant::now() });
        self.active_error = load_error;
        self.error_backoff_until = None;
        if self.cfg.active_preset != id {
            self.cfg.active_preset = id.to_string();
            self.mark_dirty();
        }
        let now = Instant::now();
        for d in &mut self.devices {
            d.next_due = now;
            d.unchanged_since = None;
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------------
    // API surface (called on the engine thread via EngineHandle)
    // ------------------------------------------------------------------------------------

    pub fn presets_dir(&self) -> &Path {
        self.lib.dir()
    }

    pub fn status_json(&self) -> Value {
        let leds: usize = self.devices.iter().map(|d| d.range.len()).sum();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "backend": { "id": self.backend.id(), "status": self.backend.status() },
            "paused": self.cfg.paused,
            "brightness": self.cfg.brightness,
            "active": self.active.as_ref().map(|a| json!({
                "id": a.id,
                "name": a.instance.module().meta.name,
                "revision": a.revision,
                "params": a.instance.params(),
                "controls": a.instance.module().controls,
            })),
            "active_error": self.active_error,
            "devices": self.devices.len(),
            "leds": leds,
            "frames": self.stats.frames,
            "led_evals": self.stats.led_evals,
            "render_us": (self.stats.render_us_ema * 10.0).round() / 10.0,
            "lua_memory": self.rt.used_memory(),
            "uptime": self.started.elapsed().as_secs(),
            "presets_dir": self.lib.dir().display().to_string(),
            "force_fps": self.force_fps,
            "config": {
                "backend": self.cfg.backend,
                "mock_profile": self.cfg.mock_profile,
                "openrgb": self.cfg.openrgb,
            },
            "events": self.events.iter().rev().take(20).collect::<Vec<_>>(),
        })
    }

    pub fn devices_json(&self) -> Value {
        Value::Array(
            self.devices
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    json!({
                        "index": i,
                        "key": d.info.key,
                        "name": d.info.name,
                        "vendor": d.info.vendor,
                        "kind": d.info.kind,
                        "bus": d.info.bus,
                        "bus_label": d.info.bus.label(),
                        "location": d.info.location,
                        "led_count": d.info.led_count,
                        "zones": d.info.zones.iter().map(|z| json!({"name": z.name, "count": z.count, "shape": z.shape})).collect::<Vec<_>>(),
                        "enabled": d.settings.enabled,
                        "brightness": d.settings.brightness,
                        "fps_cap": d.fps_cap(self.force_fps),
                        "fps_auto": d.settings.fps_cap.is_none(),
                        "fps_default": d.info.bus.default_fps(),
                        "placement": d.settings.placement,
                        "offset": d.range.start,
                        "stats": {
                            "fps": (d.stats.fps * 10.0).round() / 10.0,
                            "sent": d.stats.frames_sent,
                            "skipped": d.stats.frames_skipped,
                            "errors": d.stats.errors,
                            "last_error": d.stats.last_error,
                            "idle": d.unchanged_since.map(|s| s.elapsed() >= IDLE_AFTER).unwrap_or(false),
                        }
                    })
                })
                .collect(),
        )
    }

    pub fn update_device(&mut self, key: &str, patch: &Value) -> Result<Value, String> {
        let idx = self.devices.iter().position(|d| d.info.key == key).ok_or_else(|| format!("no device '{key}'"))?;
        let mut relayout = false;
        {
            let d = &mut self.devices[idx];
            if let Some(v) = patch.get("enabled").and_then(|v| v.as_bool()) {
                d.settings.enabled = v;
                d.stats.consecutive_errors = 0;
                d.has_sent = false;
                if !v {
                    // Leave a disabled device dark rather than frozen on the last frame.
                    let black = vec![0u8; d.range.len() * 3];
                    let _ = self.backend.update_leds(idx, &black);
                    if let Some(c) = self.colors.get_mut(d.range.start * 3..d.range.end * 3) {
                        c.iter_mut().for_each(|x| *x = 0);
                    }
                }
            }
            if let Some(v) = patch.get("fps_cap") {
                d.settings.fps_cap = if v.is_null() { None } else { v.as_u64().map(|f| (f as u32).clamp(1, MAX_FPS)) };
            }
            if let Some(v) = patch.get("brightness").and_then(|v| v.as_u64()) {
                d.settings.brightness = v.min(100) as u8;
                d.unchanged_since = None;
            }
            if let Some(v) = patch.get("placement") {
                let pl: Placement = serde_json::from_value(v.clone()).map_err(|e| format!("placement: {e}"))?;
                d.settings.placement = Some(pl.sanitized(&self.cfg.canvas));
                relayout = true;
            }
            d.next_due = Instant::now();
            self.cfg.devices.insert(key.to_string(), d.settings.clone());
        }
        if relayout {
            self.relayout();
        }
        self.mark_dirty();
        Ok(self.devices_json()[idx].clone())
    }

    pub fn layout_json(&self) -> Value {
        json!({
            "canvas": self.cfg.canvas,
            "devices": self.devices.iter().map(|d| {
                let (w, h) = canvas::local_bounds(&d.local);
                json!({
                    "key": d.info.key,
                    "name": d.info.name,
                    "kind": d.info.kind,
                    "enabled": d.settings.enabled,
                    "placement": d.settings.placement.unwrap_or_default(),
                    "bounds": [w, h],
                    "offset": d.range.start,
                    "leds": d.local.iter().map(|p| [((p.0 * 10.0).round() / 10.0), ((p.1 * 10.0).round() / 10.0)]).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        })
    }

    pub fn set_canvas(&mut self, size: CanvasSize) -> Value {
        self.cfg.canvas = CanvasSize { width: size.width.clamp(100.0, 10_000.0), height: size.height.clamp(100.0, 10_000.0) };
        self.relayout();
        self.mark_dirty();
        self.layout_json()
    }

    pub fn auto_layout(&mut self) -> Value {
        for d in &mut self.devices {
            d.settings.placement = None;
        }
        let infos: Vec<DeviceInfo> = self.devices.iter().map(|d| d.info.clone()).collect();
        let pl = canvas::auto_layout(&infos, &self.cfg.canvas, &Default::default());
        for d in &mut self.devices {
            d.settings.placement = pl.get(&d.info.key).copied();
            self.cfg.devices.insert(d.info.key.clone(), d.settings.clone());
        }
        self.relayout();
        self.mark_dirty();
        self.layout_json()
    }

    pub fn frame_json(&self) -> Value {
        json!({ "seq": self.frame_seq, "colors": base64(&self.colors) })
    }

    pub fn presets_json(&self) -> Value {
        let active = self.active.as_ref().map(|a| a.id.as_str());
        Value::Array(
            self.lib
                .entries()
                .map(|e| {
                    let m = e.module.as_ref();
                    json!({
                        "id": e.id,
                        "name": m.map(|m| m.meta.name.clone()).unwrap_or_else(|| e.id.clone()),
                        "category": m.map(|m| m.meta.category.clone()),
                        "tags": m.map(|m| m.meta.tags.clone()).unwrap_or_default(),
                        "author": m.map(|m| m.meta.author.clone()),
                        "description": m.map(|m| m.meta.description.clone()),
                        "controls": m.map(|m| m.controls.clone()).unwrap_or_default(),
                        "params": m.map(|m| betterrgb_presets::schema::resolve_params(&m.controls, self.cfg.preset_params.get(&e.id).unwrap_or(&ParamMap::new()))),
                        "favorite": self.cfg.favorites.contains(&e.id),
                        "error": e.error,
                        "loaded": m.is_some(),
                        "revision": e.revision,
                        "active": active == Some(e.id.as_str()),
                    })
                })
                .collect(),
        )
    }

    pub fn set_params(&mut self, params: &ParamMap) -> Result<Value, String> {
        let a = self.active.as_mut().ok_or("no active preset")?;
        a.instance.set_params(&self.rt, params)?;
        let p = a.instance.params().clone();
        let id = a.id.clone();
        self.cfg.preset_params.insert(id, p.clone());
        for d in &mut self.devices {
            d.unchanged_since = None;
            d.next_due = d.next_due.min(Instant::now());
        }
        self.mark_dirty();
        Ok(serde_json::to_value(p).unwrap_or(Value::Null))
    }

    pub fn reset_params(&mut self) -> Result<Value, String> {
        let id = self.active.as_ref().ok_or("no active preset")?.id.clone();
        self.cfg.preset_params.remove(&id);
        self.activate(&id, None)?;
        self.mark_dirty();
        Ok(self.status_json())
    }

    pub fn set_favorite(&mut self, id: &str, fav: bool) {
        if fav {
            self.cfg.favorites.insert(id.to_string());
        } else {
            self.cfg.favorites.remove(id);
        }
        self.mark_dirty();
    }

    pub fn trigger(&mut self, x: f64, y: f64) -> Result<(), String> {
        let a = self.active.as_mut().ok_or("no active preset")?;
        let t = a.started.elapsed().as_secs_f64();
        a.instance.trigger(&self.rt, x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), t).map_err(|e| e.to_string())
    }

    pub fn preset_source(&self, id: &str) -> Result<Value, String> {
        let path = self.lib.path_for(id).ok_or("invalid preset id")?;
        let source = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(json!({ "id": id, "path": path.display().to_string(), "source": source }))
    }

    /// Saves a preset file (Preset Studio) and reloads it immediately.
    pub fn save_preset(&mut self, id: &str, source: &str) -> Result<Value, String> {
        let path = self.lib.path_for(id).ok_or("invalid preset id: use lowercase letters, digits, '-' or '_'")?;
        if source.len() > 256 * 1024 {
            return Err("preset is larger than 256 KiB".into());
        }
        std::fs::create_dir_all(self.lib.dir()).map_err(|e| e.to_string())?;
        crate::paths::write_private(&path, source.as_bytes()).map_err(|e| e.to_string())?;
        self.scan_library();
        let e = self.lib.get(id).ok_or("saved file was not picked up")?;
        Ok(json!({ "id": id, "path": path.display().to_string(), "loaded": e.module.is_some(), "error": e.error, "revision": e.revision }))
    }

    pub fn settings(&mut self, v: &Value) -> Result<Value, String> {
        if let Some(b) = v.get("brightness").and_then(|b| b.as_u64()) {
            self.cfg.brightness = b.min(100) as u8;
            for d in &mut self.devices {
                d.unchanged_since = None;
            }
        }
        if let Some(p) = v.get("paused").and_then(|b| b.as_bool()) {
            self.cfg.paused = p;
            self.paused_blackout_sent = false;
            for d in &mut self.devices {
                d.has_sent = false;
                d.next_due = Instant::now();
            }
        }
        let mut new_backend = false;
        if let Some(b) = v.get("backend") {
            let k: BackendKind = serde_json::from_value(b.clone()).map_err(|e| format!("backend: {e}"))?;
            new_backend |= k != self.cfg.backend;
            self.cfg.backend = k;
        }
        if let Some(p) = v.get("mock_profile").and_then(|p| p.as_str()) {
            new_backend |= p != self.cfg.mock_profile;
            self.cfg.mock_profile = p.to_string();
        }
        if let Some(o) = v.get("openrgb") {
            let mut cur = serde_json::to_value(&self.cfg.openrgb).unwrap_or(Value::Null);
            if let (Some(c), Some(o)) = (cur.as_object_mut(), o.as_object()) {
                for (k, val) in o {
                    c.insert(k.clone(), val.clone());
                }
            }
            let cfg: crate::hardware::openrgb::OpenRgbConfig = serde_json::from_value(cur).map_err(|e| format!("openrgb: {e}"))?;
            new_backend |= cfg != self.cfg.openrgb;
            self.cfg.openrgb = cfg;
        }
        if new_backend {
            self.backend.shutdown();
            self.backend = make_backend(&self.cfg);
            self.next_poll = Instant::now();
            self.devices.clear();
            self.relayout();
        }
        self.mark_dirty();
        Ok(self.status_json())
    }

    // ---- gallery previews ----------------------------------------------------------------

    pub fn previews_json(&mut self, ids: Option<Vec<String>>, w: u32, h: u32, t: f64) -> Value {
        let (w, h) = (w.clamp(2, 64), h.clamp(2, 64));
        let pool = match self.previews.take() {
            Some(p) if p.w == w && p.h == h => p,
            _ => {
                let mut positions = Vec::with_capacity((w * h) as usize);
                for y in 0..h {
                    for x in 0..w {
                        positions.push(((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32));
                    }
                }
                PreviewPool { w, h, positions, items: HashMap::new(), last_used: Instant::now() }
            }
        };
        let mut pool = pool;
        pool.last_used = Instant::now();
        let wanted: Vec<String> = match ids {
            Some(ids) => ids,
            None => self.lib.entries().map(|e| e.id.clone()).collect(),
        };
        let mut out = serde_json::Map::new();
        let mut buf = Vec::new();
        for id in wanted {
            let Some(entry) = self.lib.get(&id) else { continue };
            let Some(module) = entry.module.clone() else {
                out.insert(id, Value::Null);
                continue;
            };
            let params = self.cfg.preset_params.get(&id).cloned().unwrap_or_default();
            let slot = pool.items.entry(id.clone()).or_insert((u64::MAX, None));
            let stale_params = slot.1.as_ref().map(|i| *i.params() != betterrgb_presets::schema::resolve_params(&module.controls, &params)).unwrap_or(false);
            if slot.0 != entry.revision || stale_params {
                slot.0 = entry.revision;
                slot.1 = self.rt.instantiate(&module, &params).ok().and_then(|mut i| {
                    i.set_positions(&self.rt, &pool.positions).ok()?;
                    Some(i)
                });
            }
            let ok = match slot.1.as_mut() {
                Some(inst) => inst.update(&self.rt, t).and_then(|_| inst.render_range(&self.rt, t, 0, pool.positions.len())).is_ok(),
                None => false,
            };
            if ok {
                slot.1.as_ref().unwrap().read_rgb(&mut buf);
                out.insert(id, Value::String(base64(&buf)));
            } else {
                slot.1 = None;
                out.insert(id, Value::Null);
            }
        }
        self.previews = Some(pool);
        json!({ "w": w, "h": h, "t": t, "frames": out })
    }

    // ---- preset studio --------------------------------------------------------------------

    pub fn studio_compile(&mut self, source: &str, params: Option<ParamMap>) -> Value {
        match self.rt.load_module("studio", source) {
            Ok(module) => {
                let params = params.unwrap_or_default();
                match self.rt.instantiate(&module, &params) {
                    Ok(instance) => {
                        let meta = module.meta.clone();
                        let controls = module.controls.clone();
                        let p = instance.params().clone();
                        self.studio = Some(Studio { module, instance, w: 0, h: 0 });
                        self.touch_previews();
                        json!({ "ok": true, "meta": meta, "controls": controls, "params": p, "logs": self.rt.take_logs() })
                    }
                    Err(e) => json!({ "ok": false, "error": e, "logs": self.rt.take_logs() }),
                }
            }
            Err(e) => json!({ "ok": false, "error": e, "logs": self.rt.take_logs() }),
        }
    }

    pub fn studio_frame(&mut self, w: u32, h: u32, t: f64, params: Option<ParamMap>) -> Value {
        self.touch_previews();
        let (w, h) = (w.clamp(2, 96), h.clamp(2, 64));
        let Some(st) = self.studio.as_mut() else {
            return json!({ "ok": false, "error": { "kind": "runtime", "message": "nothing compiled yet" } });
        };
        if let Some(p) = params {
            if let Err(e) = st.instance.set_params(&self.rt, &p) {
                return json!({ "ok": false, "error": { "kind": "schema", "message": e } });
            }
        }
        if st.w != w || st.h != h {
            let mut positions = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    positions.push(((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32));
                }
            }
            if let Err(e) = st.instance.set_positions(&self.rt, &positions) {
                return json!({ "ok": false, "error": e });
            }
            st.w = w;
            st.h = h;
        }
        let start = Instant::now();
        let n = (w * h) as usize;
        let r = st.instance.update(&self.rt, t).and_then(|_| st.instance.render_range(&self.rt, t, 0, n));
        let us = start.elapsed().as_secs_f64() * 1e6;
        let logs = self.rt.take_logs();
        match r {
            Ok(()) => {
                let mut buf = Vec::new();
                st.instance.read_rgb(&mut buf);
                json!({ "ok": true, "w": w, "h": h, "frame": base64(&buf), "render_us": us, "per_led_ns": us * 1000.0 / n as f64, "logs": logs, "name": st.module.meta.name })
            }
            Err(e) => json!({ "ok": false, "error": e, "logs": logs }),
        }
    }

    fn touch_previews(&mut self) {
        if let Some(p) = self.previews.as_mut() {
            p.last_used = Instant::now();
        } else {
            self.previews = Some(PreviewPool { w: 0, h: 0, positions: Vec::new(), items: HashMap::new(), last_used: Instant::now() });
        }
    }

    // ---- test helpers -----------------------------------------------------------------------

    pub fn backend(&self) -> &dyn HardwareBackend {
        self.backend.as_ref()
    }

    pub fn device_stats(&self) -> Vec<(String, DeviceStats)> {
        self.devices.iter().map(|d| (d.info.key.clone(), d.stats.clone())).collect()
    }

    pub fn led_positions(&self) -> &[(f32, f32)] {
        &self.positions
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }
}
