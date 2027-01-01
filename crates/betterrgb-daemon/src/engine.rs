//! The lighting engine: owns the hardware backend, the Lua runtime, the canvas mapping and
//! the frame scheduler. Runs on a single thread; other threads (HTTP API, tray) talk to it by
//! sending closures through an [`EngineHandle`].
//!
//! Frame scheduling
//! * Each device has its own frame-rate cap (OpenRGB: 30 FPS USB/ARGB, 15 FPS SMBus/I2C by default,
//!   user-adjustable 1-60) and its own "next due" time. The thread sleeps until the earliest
//!   due time, so there is no busy loop and no fixed global tick.
//! * Only devices that are due are evaluated, so a 15 FPS GPU costs half of a 30 FPS fan.
//! * Dirty-frame skipping: a frame identical to the last one sent to a device is not sent.
//! * Idle back-off: if a device's output has not changed for 2 s (static preset, paused
//!   animation), it is evaluated at 4 FPS until it changes again.
//! * A device that keeps failing to update is automatically disabled (and reported), so one
//!   flaky SMBus device cannot stall everything.
//! * Static sleep: once every device is idle, a preset without an `update` hook is probed at
//!   two far-away times; if the picture does not depend on time, rendering stops completely
//!   until something changes (preset, parameters, layout, brightness, trigger, devices).
//! * Identify: lights one device or channel (first LED green, last red, the rest pulsing
//!   white) and blacks out everything else for a few seconds, to find it physically.
//! * Quiet hours: during the configured local-time window every enabled device is sent black once
//!   and no preset is rendered. The clock is read every 30 s, so a boundary takes effect within that.

use crate::canvas::{self, CanvasSize, Placement};
use crate::config::{
    in_quiet_window, BackendKind, ColorOrder, Config, DeviceSettings, Playlist, ShuffleMode, PLAYLISTS_MAX, PLAYLIST_NAME_MAX,
    SHUFFLE_MAX_SECS, SHUFFLE_MIN_SECS,
};
use crate::hardware::composite::CompositeBackend;
use crate::hardware::mock::MockBackend;
use crate::hardware::native::NativeBackend;
use crate::hardware::openrgb::OpenRgbSdkBackend;
use crate::hardware::{HardwareBackend, PollResult};
use crate::model::{DeviceInfo, DeviceKind};
use crate::util::{apply_brightness, base64};
use betterrgb_presets::{
    LibraryChange, ParamMap, PresetError, PresetInstance, PresetLibrary, PresetModule, PresetRuntime,
};
use chrono::Timelike;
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
const IDENTIFY_FPS: f64 = 20.0;
/// Paused: black is sent again after these delays (seconds after the previous send), then
/// every [`BLACKOUT_KEEPALIVE`]. Some controllers (Airgoo/DRGB ARGB hubs behind OpenRGB) drop a
/// frame that arrives right after the previous one, which left fans frozen instead of dark.
const BLACKOUT_REPEATS: [f64; 5] = [0.1, 0.25, 0.5, 1.0, 2.0];
const BLACKOUT_KEEPALIVE: Duration = Duration::from_secs(5);
pub const IDENTIFY_DEFAULT_SECS: f64 = 6.0;
/// How often the local time is compared with the quiet-hours window.
const QUIET_CHECK: Duration = Duration::from_secs(30);
/// Times added to the current preset time when checking whether a preset is static.
/// Static GPU lighting: how far into a preset the held frame is taken (lets fade-ins finish).
const HOLD_AFTER: f64 = 1.0;
const STATIC_PROBES: [f64; 2] = [7.31, 1234.567];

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
    /// What the user places on the canvas: the whole device, or one item per zone (split hub).
    items: Vec<canvas::LayoutItem>,
    /// Device-local LED ranges whose bytes are reordered before sending (GRB strips...).
    orders: Vec<(Range<usize>, ColorOrder)>,
    next_due: Instant,
    last_sent: Vec<u8>,
    has_sent: bool,
    unchanged_since: Option<Instant>,
    stats: DeviceStats,
    /// Static GPU lighting: this device got its frame and is not rendered until [`Engine::wake`].
    held: bool,
}

impl DeviceSlot {
    /// Gets one frame per change instead of animating (`static_gpu` setting).
    fn holds(&self, static_gpu: bool) -> bool {
        static_gpu && self.info.kind == DeviceKind::Gpu
    }

    fn fps_cap(&self, force: Option<u32>) -> u32 {
        force.or(self.settings.fps_cap).unwrap_or(self.info.default_fps()).clamp(1, MAX_FPS)
    }

    /// Reorders bytes for channels with a non-RGB color order. `rgb` covers the whole device.
    fn apply_orders(&self, rgb: &mut [u8]) {
        for (r, o) in &self.orders {
            if let Some(s) = rgb.get_mut(r.start * 3..r.end * 3) {
                o.apply(s);
            }
        }
    }
}

impl DeviceSlot {
    /// The hardware already shows an all-black frame of this device's size.
    fn shows_black(&self) -> bool {
        self.has_sent && self.last_sent.len() == self.range.len() * 3 && self.last_sent.iter().all(|&b| b == 0)
    }
}

/// Local wall-clock time as minutes since midnight.
fn local_minutes() -> u16 {
    let t = chrono::Local::now().time();
    (t.hour() * 60 + t.minute()) as u16
}

/// A running "identify" highlight.
struct Identify {
    device_key: String,
    zone: Option<String>,
    started: Instant,
    until: Instant,
    next: Instant,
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
    last_render: Instant,
    rgb: Vec<u8>,
    tmp: Vec<u8>,
    previews: Option<PreviewPool>,
    studio: Option<Studio>,
    force_fps: Option<u32>,
    /// Paused: how many black frames were sent since pausing, and when the next one is due.
    blackout_sends: usize,
    blackout_next: Instant,
    identify: Option<Identify>,
    /// Static preset detected: nothing is rendered until [`Engine::wake`].
    asleep: bool,
    /// The static probe ran since the last change (do not repeat it every idle frame).
    static_checked: bool,
    started: Instant,
    pub stats: EngineStats,
    shutdown: bool,
    events: Vec<String>,
    /// Validated quiet-hours window in minutes since midnight; `None` = feature off.
    quiet_window: Option<(u16, u16)>,
    /// Currently inside the window.
    quiet: bool,
    next_quiet_check: Instant,
    /// Source of the local time, replaceable so tests need not wait for the real clock.
    clock: Box<dyn Fn() -> u16 + Send>,
    /// "Play random": when the next random preset is due (running and not paused).
    shuffle_next: Option<Instant>,
    /// "Play random" while lighting is paused: time left on the countdown.
    shuffle_left: Option<Duration>,
    /// Presets still to play in this round, so every preset plays once before any repeats.
    shuffle_bag: Vec<String>,
    rng: u64,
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
        BackendKind::Openrgb => {
            let orgb = Box::new(OpenRgbSdkBackend::new(cfg.openrgb.clone()));
            if cfg.native_hid {
                Box::new(CompositeBackend::new(orgb, NativeBackend::new()))
            } else {
                orgb
            }
        }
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
        // Validated once here, so a bad entry warns once and only turns this feature off.
        let quiet_window = cfg.quiet_window().unwrap_or_else(|why| {
            crate::log::warn(&format!("quiet_hours ignored: {why}"));
            None
        });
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
            last_render: now,
            rgb: Vec::new(),
            tmp: Vec::new(),
            previews: None,
            studio: None,
            force_fps: opts.force_fps.map(|f| f.clamp(1, MAX_FPS)),
            blackout_sends: 0,
            blackout_next: now,
            identify: None,
            asleep: false,
            static_checked: false,
            started: now,
            stats: EngineStats::default(),
            shutdown: false,
            events: Vec::new(),
            // Start outside quiet hours with a check already due, so the first tick reads the local clock.
            quiet_window,
            quiet: false,
            next_quiet_check: now,
            clock: Box::new(local_minutes),
            shuffle_next: None,
            shuffle_left: None,
            shuffle_bag: Vec::new(),
            rng: seed(),
        };
        let id = e.cfg.active_preset.clone();
        if e.activate(&id, None).is_err() {
            let first = e.lib.entries().find(|x| x.module.is_some()).map(|x| x.id.clone());
            if let Some(first) = first {
                let _ = e.activate(&first, None);
            }
        }
        if e.cfg.shuffle.enabled {
            // Resume random play where it left off: the restored preset plays a full interval.
            e.schedule_shuffle();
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

    /// Replaces the local-time source (minutes since midnight) used for quiet hours.
    pub fn set_clock(&mut self, clock: impl Fn() -> u16 + Send + 'static) {
        self.clock = Box::new(clock);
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
        // Wake for the next boundary check even when nothing is rendered.
        if self.quiet_window.is_some() {
            w = w.min(self.next_quiet_check);
        }
        if let Some(s) = self.shuffle_next {
            w = w.min(s);
        }
        if let Some(id) = &self.identify {
            return w.min(id.next).min(id.until);
        }
        // In quiet hours only devices still waiting for their black frame need a wake-up; the
        // stale due times of the others would otherwise spin the loop. Pause has its own path.
        if self.quiet && !self.cfg.paused {
            for d in &self.devices {
                if d.settings.enabled && !d.range.is_empty() && !d.shows_black() {
                    w = w.min(d.next_due);
                }
            }
            return w;
        }
        if self.cfg.paused {
            return w.min(self.blackout_next);
        }
        if self.asleep {
            return w;
        }
        if self.active.is_some() {
            if let Some(b) = self.error_backoff_until {
                return w.min(b);
            }
            for d in &self.devices {
                if d.settings.enabled && !d.held {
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
        self.check_quiet_hours(now);
        if let Some(due) = self.shuffle_next {
            if now >= due {
                match &self.identify {
                    // Do not switch under an identify highlight; switch right after it.
                    Some(id) => self.shuffle_next = Some(id.until),
                    None => self.shuffle_advance(),
                }
            }
        }
        self.render(now);
    }

    /// Reads the clock at most every [`QUIET_CHECK`] and applies window transitions.
    fn check_quiet_hours(&mut self, now: Instant) {
        let Some((start, end)) = self.quiet_window else { return };
        if now < self.next_quiet_check {
            return;
        }
        self.next_quiet_check = now + QUIET_CHECK;
        let quiet = in_quiet_window((self.clock)(), start, end);
        // Only a change between inside and outside the window needs any action.
        if quiet == self.quiet {
            return;
        }
        self.quiet = quiet;
        // The two directions differ: entering blanks the preview, leaving forces a resend.
        if quiet {
            // Entering: blank the UI preview now; `render_quiet` blanks the hardware.
            self.colors.iter_mut().for_each(|c| *c = 0);
            self.frame_seq += 1;
            for d in &mut self.devices {
                d.stats.fps = 0.0;
                d.stats.window_start = None;
            }
            // Otherwise quiet hours just ended.
        } else {
            // Leaving: forget what was sent so every device (including static presets, held
            // GPUs and a paused blackout) gets one fresh frame.
            for d in &mut self.devices {
                d.has_sent = false;
            }
            self.restart_blackout();
            self.wake();
        }
    }

    /// Sends black to every enabled device that does not show it yet, within its rate limit.
    fn render_quiet(&mut self, now: Instant) {
        for i in 0..self.devices.len() {
            let force = self.force_fps;
            let d = &mut self.devices[i];
            // Nothing to do for disabled or LED-less devices, ones already dark, or ones whose
            // rate limit has not elapsed yet (they are picked up on a later tick).
            if !d.settings.enabled || d.range.is_empty() || d.shows_black() || now < d.next_due {
                continue;
            }
            d.next_due = now + Duration::from_secs_f64(1.0 / d.fps_cap(force) as f64);
            let bytes = d.range.start * 3..d.range.end * 3;
            self.tmp.clear();
            self.tmp.resize(bytes.len(), 0);
            // An identify highlight may have left the preview lit.
            if let Some(c) = self.colors.get_mut(bytes) {
                c.fill(0);
            }
            self.send_frame(i);
            self.frame_seq += 1;
        }
        self.persist_disabled();
    }

    /// Writes `self.tmp` to device `i`, keeping statistics and disabling a device that keeps failing.
    fn send_frame(&mut self, i: usize) {
        let d = &mut self.devices[i];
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
                // Stop writing to a device once it has failed too many updates in a row, and report why.
                if d.stats.consecutive_errors >= MAX_CONSECUTIVE_HW_ERRORS {
                    d.settings.enabled = false;
                    let msg = format!("'{}' disabled after {} failed updates: {}", d.info.name, MAX_CONSECUTIVE_HW_ERRORS, e.0);
                    crate::log::warn(&msg);
                    self.events.push(msg);
                }
            }
        }
    }

    /// Persists devices that were auto-disabled.
    fn persist_disabled(&mut self) {
        let disabled: Vec<(String, DeviceSettings)> = self
            .devices
            .iter()
            .filter(|d| !d.settings.enabled && self.cfg.devices.get(&d.info.key).map(|s| s.enabled).unwrap_or(true))
            .map(|d| (d.info.key.clone(), d.settings.clone()))
            .collect();
        // Store each newly disabled device in the config and mark it for saving.
        for (k, s) in disabled {
            self.cfg.devices.insert(k, s);
            self.mark_dirty();
        }
    }

    fn render(&mut self, now: Instant) {
        if let Some(id) = &self.identify {
            if now >= id.until {
                self.end_identify();
            } else {
                if now >= id.next {
                    self.render_identify(now);
                }
                return;
            }
        }
        if self.cfg.paused {
            if now >= self.blackout_next {
                self.send_blackout();
                let delay = BLACKOUT_REPEATS.get(self.blackout_sends).map(|s| Duration::from_secs_f64(*s)).unwrap_or(BLACKOUT_KEEPALIVE);
                self.blackout_sends += 1;
                self.blackout_next = now + delay;
            }
            return;
        }
        // Quiet hours: no preset rendering, so this comes before back-off and static sleep.
        if self.quiet {
            self.render_quiet(now);
            return;
        }
        if let Some(until) = self.error_backoff_until {
            if now < until {
                return;
            }
            self.error_backoff_until = None;
        }
        if self.asleep {
            return;
        }
        let Some(active) = self.active.as_mut() else { return };
        let force = self.force_fps;
        let due: Vec<usize> = self
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.settings.enabled && !d.held && now >= d.next_due && !d.range.is_empty())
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
        self.last_render = now;

        let global = self.cfg.brightness.min(100) as u32;
        let static_gpu = self.cfg.static_gpu;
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
            d.apply_orders(&mut self.tmp);
            if d.holds(static_gpu) && t < HOLD_AFTER {
                // Static GPU lighting: skip the fade-in, send only the settled frame.
                d.next_due = now + Duration::from_secs_f64(HOLD_AFTER - t);
                continue;
            }
            let cap = d.fps_cap(force);
            let changed = !d.has_sent || d.last_sent != self.tmp;
            if changed {
                d.unchanged_since = None;
                self.static_checked = false;
                self.send_frame(i);
            } else {
                d.stats.frames_skipped += 1;
                d.unchanged_since.get_or_insert(now);
            }
            // Re-borrowed: `send_frame` needs the whole engine.
            let d = &mut self.devices[i];
            if d.holds(static_gpu) && t >= HOLD_AFTER && d.has_sent && d.last_sent == self.tmp {
                d.held = true;
                d.stats.fps = 0.0;
                d.stats.window_start = None;
                continue;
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
        self.persist_disabled();
        if !self.static_checked && self.all_idle(now) {
            self.static_checked = true;
            if self.preset_is_static(t) {
                self.asleep = true;
                crate::log::debug("static preset: rendering stopped until something changes");
            }
        }
    }

    /// Paused: turns every enabled device off. Always reaches the hardware (no duplicate-frame
    /// skipping), because the repeats exist for controllers that dropped the previous one.
    fn send_blackout(&mut self) {
        for i in 0..self.devices.len() {
            if self.devices[i].settings.enabled && !self.devices[i].range.is_empty() {
                let black = vec![0u8; self.devices[i].range.len() * 3];
                self.backend.forget_frame(i);
                if self.backend.update_leds(i, &black).is_ok() {
                    self.devices[i].stats.frames_sent += 1;
                }
                self.devices[i].last_sent = black;
                self.devices[i].has_sent = true;
            }
        }
        self.colors.iter_mut().for_each(|c| *c = 0);
        self.frame_seq += 1;
    }

    /// Starts the paused black-out sequence over (just paused, or something re-took the devices).
    fn restart_blackout(&mut self) {
        self.blackout_sends = 0;
        self.blackout_next = Instant::now();
    }

    /// Every enabled device with LEDs has shown the same frame for at least [`IDLE_AFTER`].
    fn all_idle(&self, now: Instant) -> bool {
        let mut any = false;
        for d in self.devices.iter().filter(|d| d.settings.enabled && !d.held && !d.range.is_empty()) {
            any = true;
            if !d.unchanged_since.map(|s| now.duration_since(s) >= IDLE_AFTER).unwrap_or(false) {
                return false;
            }
        }
        any
    }

    /// True if the active preset's picture does not depend on time: no `update` hook (no
    /// simulation state) and the same output at `t` and at two far-away times.
    fn preset_is_static(&mut self, t: f64) -> bool {
        let n = self.positions.len();
        let Some(a) = self.active.as_mut() else { return false };
        if n == 0 || a.instance.module().has_update() {
            return false;
        }
        let mut base = Vec::new();
        let mut probe = Vec::new();
        if a.instance.render_range(&self.rt, t, 0, n).is_err() {
            return false;
        }
        a.instance.read_rgb(&mut base);
        for dt in STATIC_PROBES {
            if a.instance.render_range(&self.rt, t + dt, 0, n).is_err() {
                return false;
            }
            a.instance.read_rgb(&mut probe);
            if probe != base {
                return false;
            }
        }
        true
    }

    /// Leaves static sleep and re-evaluates every device now. Call after anything that can
    /// change the picture.
    pub fn wake(&mut self) {
        self.wake_devices(true);
    }

    /// `release_held`: held GPUs (static GPU lighting) get a fresh frame too.
    fn wake_devices(&mut self, release_held: bool) {
        self.asleep = false;
        self.static_checked = false;
        let now = Instant::now();
        for d in &mut self.devices {
            d.unchanged_since = None;
            d.next_due = d.next_due.min(now);
            if release_held {
                d.held = false;
            }
        }
    }

    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    // ------------------------------------------------------------------------------------
    // Identify
    // ------------------------------------------------------------------------------------

    /// Lights one device (or one of its zones) and blacks out the others for `secs` seconds.
    pub fn identify(&mut self, key: &str, zone: Option<&str>, secs: Option<f64>) -> Result<Value, String> {
        let d = self.devices.iter().find(|d| d.info.key == key).ok_or_else(|| format!("no device '{key}'"))?;
        if let Some(z) = zone {
            if !d.info.zones.iter().any(|x| x.name == z && x.count > 0) {
                return Err(format!("device '{key}' has no zone '{z}' with LEDs"));
            }
        }
        let secs = secs.filter(|s| s.is_finite()).unwrap_or(IDENTIFY_DEFAULT_SECS).clamp(1.0, 60.0);
        let now = Instant::now();
        self.identify = Some(Identify {
            device_key: key.to_string(),
            zone: zone.map(str::to_string),
            started: now,
            until: now + Duration::from_secs_f64(secs),
            next: now,
        });
        Ok(json!({ "ok": true, "device": key, "zone": zone, "seconds": secs }))
    }

    pub fn stop_identify(&mut self) -> Value {
        if self.identify.is_some() {
            self.end_identify();
        }
        json!({ "ok": true })
    }

    fn end_identify(&mut self) {
        let Some(id) = self.identify.take() else { return };
        // A disabled device that was lit for identification goes dark again.
        if let Some(i) = self.devices.iter().position(|d| d.info.key == id.device_key && !d.settings.enabled) {
            let black = vec![0u8; self.devices[i].range.len() * 3];
            let _ = self.backend.update_leds(i, &black);
        }
        for d in &mut self.devices {
            d.has_sent = false;
        }
        self.restart_blackout();
        self.wake();
    }

    fn render_identify(&mut self, now: Instant) {
        let Some(id) = self.identify.as_mut() else { return };
        id.next = now + Duration::from_secs_f64(1.0 / IDENTIFY_FPS);
        let phase = now.duration_since(id.started).as_secs_f64();
        let pulse = 0.35 + 0.65 * (0.5 + 0.5 * (phase * std::f64::consts::TAU * 1.5).cos());
        let white = (255.0 * pulse).round() as u8;
        let (key, zone) = (id.device_key.clone(), id.zone.clone());
        for i in 0..self.devices.len() {
            let d = &self.devices[i];
            let target = d.info.key == key;
            if !target && !d.settings.enabled {
                continue;
            }
            let n = d.range.len();
            let mut frame = vec![0u8; n * 3];
            if target {
                let lit = match &zone {
                    Some(z) => d.info.zones.iter().find(|x| &x.name == z).map(|x| x.start..(x.start + x.count).min(n)).unwrap_or(0..0),
                    None => 0..n,
                };
                for led in lit.clone() {
                    frame[led * 3..led * 3 + 3].fill(white);
                }
                if lit.len() >= 2 {
                    frame[lit.start * 3..lit.start * 3 + 3].copy_from_slice(&[0, 255, 0]);
                    frame[(lit.end - 1) * 3..lit.end * 3].copy_from_slice(&[255, 0, 0]);
                }
            }
            if let Some(c) = self.colors.get_mut(d.range.start * 3..d.range.end * 3) {
                c.copy_from_slice(&frame);
            }
            d.apply_orders(&mut frame);
            match self.backend.update_leds(i, &frame) {
                Ok(()) => {
                    let d = &mut self.devices[i];
                    d.stats.frames_sent += 1;
                    d.last_sent = frame;
                }
                Err(e) => {
                    self.devices[i].stats.errors += 1;
                    self.devices[i].stats.last_error = Some(e.0);
                }
            }
        }
        self.frame_seq += 1;
    }

    /// Re-applies direct mode (another RGB app took over) and re-sends every device's frame.
    pub fn resync(&mut self) -> Result<Value, String> {
        let msg = self.backend.resync()?;
        for d in &mut self.devices {
            d.has_sent = false;
        }
        self.restart_blackout();
        self.wake();
        self.events.push(msg.clone());
        crate::log::info(&msg);
        Ok(json!({ "ok": true, "message": msg }))
    }

    // ------------------------------------------------------------------------------------
    // Devices & layout
    // ------------------------------------------------------------------------------------

    fn rebuild_devices(&mut self) {
        let infos: Vec<DeviceInfo> = self.backend.devices().to_vec();
        let now = Instant::now();
        self.devices.clear();
        let mut offset = 0;
        for info in infos {
            let settings = self.cfg.devices.get(&info.key).cloned().unwrap_or_default();
            let n = info.led_count;
            self.devices.push(DeviceSlot {
                info,
                settings,
                range: offset..offset + n,
                items: Vec::new(),
                orders: Vec::new(),
                next_due: now,
                last_sent: Vec::new(),
                has_sent: false,
                unchanged_since: None,
                stats: DeviceStats::default(),
                held: false,
            });
            offset += n;
        }
        crate::log::info(&format!("{} devices, {} LEDs", self.devices.len(), offset));
        self.restart_blackout();
        self.refresh_items();
    }

    /// Rebuilds every device's layout items from its settings (split, zone shapes), gives
    /// new items an automatic placement and re-maps LED positions.
    fn refresh_items(&mut self) {
        for d in &mut self.devices {
            let eff = d.settings.effective_info(&d.info);
            let settings = &d.settings;
            d.items = canvas::layout_items_with(&eff, settings.is_split(&d.info), &|z| settings.is_reversed(z));
            d.orders = d
                .info
                .zones
                .iter()
                .filter_map(|z| {
                    let o = d.settings.zones.get(&z.name)?.color_order?;
                    (o != ColorOrder::Rgb).then(|| (z.start..(z.start + z.count).min(d.info.led_count), o))
                })
                .collect();
            for it in &mut d.items {
                if let Some(name) = it.zone.as_ref().and_then(|z| d.settings.zones.get(z)).and_then(|z| z.name.clone()) {
                    it.name = name;
                }
            }
        }
        let mut existing = std::collections::BTreeMap::new();
        for d in &self.devices {
            for it in &d.items {
                if let Some(p) = d.settings.item_placement(it.zone.as_deref()) {
                    existing.insert(it.key.clone(), p);
                }
            }
        }
        let all: Vec<&canvas::LayoutItem> = self.devices.iter().flat_map(|d| d.items.iter()).collect();
        let placements = canvas::auto_layout(&all, &self.cfg.canvas, &existing);
        let mut dirty = false;
        for d in &mut self.devices {
            let mut changed = false;
            for it in &d.items {
                if d.settings.item_placement(it.zone.as_deref()).is_none() {
                    d.settings.set_item_placement(it.zone.as_deref(), placements.get(&it.key).copied());
                    changed = true;
                }
            }
            if changed || !self.cfg.devices.contains_key(&d.info.key) {
                self.cfg.devices.insert(d.info.key.clone(), d.settings.clone());
                dirty = true;
            }
        }
        if dirty {
            self.mark_dirty();
        }
        self.relayout();
    }

    /// Recomputes normalized LED positions after a placement/canvas change.
    fn relayout(&mut self) {
        let size = self.cfg.canvas;
        let total = self.devices.last().map(|d| d.range.end).unwrap_or(0);
        self.positions.clear();
        self.positions.resize(total, (0.0, 0.0));
        for d in &self.devices {
            for it in &d.items {
                let pl = d.settings.item_placement(it.zone.as_deref()).unwrap_or_default();
                for (i, p) in canvas::place(&it.local, &pl).into_iter().enumerate() {
                    if let Some(slot) = self.positions.get_mut(d.range.start + it.leds.start + i) {
                        *slot = canvas::normalize(p, &size);
                    }
                }
            }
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
            // Byte order or LED order may have changed: send even if the colors did not.
            d.has_sent = false;
        }
        self.wake();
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
        self.wake();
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
            "sleeping": self.asleep,
            "identify": self.identify.as_ref().map(|i| json!({ "device": i.device_key, "zone": i.zone })),
            "native_hid": self.cfg.native_hid,
            "static_gpu": self.cfg.static_gpu,
            "brightness": self.cfg.brightness,
            "active": self.active.as_ref().map(|a| json!({
                "id": a.id,
                "name": a.instance.module().meta.name,
                "revision": a.revision,
                "params": a.instance.params(),
                "controls": a.instance.module().controls,
            })),
            "active_error": self.active_error,
            "shuffle": self.shuffle_json(),
            "playlists": self.playlists_json(),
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
                        "zones": d.info.zones.iter().map(|z| {
                            let s = d.settings.zones.get(&z.name);
                            json!({
                                "name": z.name,
                                "display_name": s.and_then(|s| s.name.clone()),
                                "count": z.count,
                                "shape": z.shape,
                                "reverse": s.map(|s| s.reverse).unwrap_or(false),
                                "color_order": s.and_then(|s| s.color_order).unwrap_or_default(),
                                "reversible": !matches!(z.shape, crate::model::ZoneShape::Matrix { .. } | crate::model::ZoneShape::Positions { .. }),
                            })
                        }).collect::<Vec<_>>(),
                        "native": d.info.key.starts_with("native:"),
                        "enabled": d.settings.enabled,
                        "brightness": d.settings.brightness,
                        "fps_cap": d.fps_cap(self.force_fps),
                        "fps_auto": d.settings.fps_cap.is_none(),
                        "fps_default": d.info.default_fps(),
                        "placement": d.settings.placement,
                        "split": d.settings.is_split(&d.info),
                        "offset": d.range.start,
                        "stats": {
                            "fps": (d.stats.fps * 10.0).round() / 10.0,
                            "sent": d.stats.frames_sent,
                            "skipped": d.stats.frames_skipped,
                            "errors": d.stats.errors,
                            "last_error": d.stats.last_error,
                            "idle": d.unchanged_since.map(|s| s.elapsed() >= IDLE_AFTER).unwrap_or(false),
                            "held": d.held,
                        }
                    })
                })
                .collect(),
        )
    }

    pub fn update_device(&mut self, key: &str, patch: &Value) -> Result<Value, String> {
        let idx = self.devices.iter().position(|d| d.info.key == key).ok_or_else(|| format!("no device '{key}'"))?;
        let mut relayout = false;
        let mut items_changed = false;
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
            if let Some(v) = patch.get("split") {
                d.settings.split = if v.is_null() { None } else { Some(v.as_bool().ok_or("split must be true, false or null")?) };
                items_changed = true;
            }
            if let Some(zs) = patch.get("zones") {
                let zs = zs.as_object().ok_or("zones must be an object keyed by zone name")?;
                for (name, zp) in zs {
                    if !d.info.zones.iter().any(|z| &z.name == name) {
                        return Err(format!("device '{key}' has no zone '{name}'"));
                    }
                    let entry = d.settings.zones.entry(name.clone()).or_default();
                    if let Some(v) = zp.get("placement") {
                        entry.placement = if v.is_null() {
                            None
                        } else {
                            let pl: Placement = serde_json::from_value(v.clone()).map_err(|e| format!("zone placement: {e}"))?;
                            Some(pl.sanitized(&self.cfg.canvas))
                        };
                        relayout = true;
                    }
                    if let Some(v) = zp.get("shape") {
                        entry.shape = if v.is_null() { None } else { Some(serde_json::from_value(v.clone()).map_err(|e| format!("zone shape: {e}"))?) };
                        items_changed = true;
                    }
                    if let Some(v) = zp.get("name") {
                        entry.name = v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(64).collect());
                        items_changed = true;
                    }
                    if let Some(v) = zp.get("reverse") {
                        entry.reverse = v.as_bool().ok_or("reverse must be true or false")?;
                        items_changed = true;
                    }
                    if let Some(v) = zp.get("color_order") {
                        entry.color_order = if v.is_null() {
                            None
                        } else {
                            let o: ColorOrder = serde_json::from_value(v.clone()).map_err(|_| "color_order must be one of RGB, RBG, GRB, GBR, BRG, BGR")?;
                            (o != ColorOrder::Rgb).then_some(o)
                        };
                        items_changed = true;
                    }
                }
                d.settings.prune_zones();
            }
            d.next_due = Instant::now();
            self.cfg.devices.insert(key.to_string(), d.settings.clone());
        }
        if items_changed {
            self.refresh_items();
        } else if relayout {
            self.relayout();
        }
        self.wake();
        self.mark_dirty();
        Ok(self.devices_json()[idx].clone())
    }

    pub fn layout_json(&self) -> Value {
        let mut items = Vec::new();
        for d in &self.devices {
            let eff_zone = |name: &str| d.info.zones.iter().find(|z| z.name == name);
            for it in &d.items {
                let (w, h) = canvas::local_bounds(&it.local);
                let zone_cfg = it.zone.as_ref().and_then(|z| d.settings.zones.get(z));
                let shape = match &it.zone {
                    Some(z) => zone_cfg
                        .and_then(|c| c.shape)
                        .map(|c| c.shape())
                        .or_else(|| eff_zone(z).map(|z| z.shape.clone())),
                    None => None,
                };
                items.push(json!({
                    "key": it.key,
                    "device_key": d.info.key,
                    "device_name": d.info.name,
                    "zone": it.zone,
                    "zone_name": zone_cfg.and_then(|c| c.name.clone()),
                    "name": it.name,
                    "kind": it.kind,
                    "shape": shape.map(|s| match s {
                        crate::model::ZoneShape::Single => "single",
                        crate::model::ZoneShape::Linear => "linear",
                        crate::model::ZoneShape::Ring => "ring",
                        crate::model::ZoneShape::Matrix { .. } => "matrix",
                        crate::model::ZoneShape::Positions { .. } => "positions",
                    }),
                    "shape_override": zone_cfg.and_then(|c| c.shape),
                    "reverse": zone_cfg.map(|c| c.reverse).unwrap_or(false),
                    "color_order": zone_cfg.and_then(|c| c.color_order).unwrap_or_default(),
                    // Zones this item covers (one for a split channel), with their wiring settings.
                    "zones": d.info.zones.iter()
                        .filter(|z| z.count > 0 && it.zone.as_ref().map(|n| n == &z.name).unwrap_or(true))
                        .map(|z| {
                            let s = d.settings.zones.get(&z.name);
                            json!({
                                "name": z.name,
                                "display_name": s.and_then(|s| s.name.clone()),
                                "count": z.count,
                                "reversible": !matches!(z.shape, crate::model::ZoneShape::Matrix { .. } | crate::model::ZoneShape::Positions { .. }),
                                "reverse": s.map(|s| s.reverse).unwrap_or(false),
                                "color_order": s.and_then(|s| s.color_order).unwrap_or_default(),
                            })
                        })
                        .collect::<Vec<_>>(),
                    "enabled": d.settings.enabled,
                    "placement": d.settings.item_placement(it.zone.as_deref()).unwrap_or_default(),
                    "bounds": [w, h],
                    "offset": d.range.start + it.leds.start,
                    "leds": it.local.iter().map(|p| [((p.0 * 10.0).round() / 10.0), ((p.1 * 10.0).round() / 10.0)]).collect::<Vec<_>>(),
                }));
            }
        }
        json!({
            "canvas": self.cfg.canvas,
            "devices": self.devices.iter().map(|d| json!({
                "key": d.info.key,
                "name": d.info.name,
                "kind": d.info.kind,
                "enabled": d.settings.enabled,
                "split": d.settings.is_split(&d.info),
                "split_auto": d.settings.split.is_none(),
                "zones": d.info.zones.iter().filter(|z| z.count > 0).count(),
            })).collect::<Vec<_>>(),
            "items": items,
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
            for z in d.settings.zones.values_mut() {
                z.placement = None;
            }
            d.settings.prune_zones();
        }
        self.refresh_items();
        self.mark_dirty();
        self.layout_json()
    }

    pub fn frame_json(&self) -> Value {
        let t = self.active.as_ref().map(|a| self.last_render.saturating_duration_since(a.started).as_secs_f64());
        json!({ "seq": self.frame_seq, "preset_time": t, "colors": base64(&self.colors) })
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
        // Switching back to the one-shot channel check must replay it, even
        // when the previous pattern has been running for several minutes.
        let restart = a.id == "test-pattern" && params.get("mode").is_some_and(|mode| {
            Some(mode) != a.instance.params().get("mode")
        });
        a.instance.set_params(&self.rt, params)?;
        if restart {
            a.started = Instant::now().max(self.last_render);
        }
        let p = a.instance.params().clone();
        let id = a.id.clone();
        self.cfg.preset_params.insert(id, p.clone());
        self.wake();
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
        a.instance.trigger(&self.rt, x.clamp(0.0, 1.0), y.clamp(0.0, 1.0), t).map_err(|e| e.to_string())?;
        // A click ripple is a moment of animation: held GPUs keep their color.
        self.wake_devices(false);
        Ok(())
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

    /// Manually starts the backend's server (OpenRGB `--server`), e.g. when auto-start is off
    /// or OpenRGB was closed after the daemon started.
    pub fn start_server(&mut self) -> Result<Value, String> {
        let msg = self.backend.start_server()?;
        self.events.push(msg.clone());
        self.next_poll = Instant::now();
        Ok(json!({ "ok": true, "message": msg, "status": self.status_json() }))
    }

    pub fn settings(&mut self, v: &Value) -> Result<Value, String> {
        if let Some(b) = v.get("brightness").and_then(|b| b.as_u64()) {
            self.cfg.brightness = b.min(100) as u8;
            self.wake();
        }
        if let Some(p) = v.get("paused").and_then(|b| b.as_bool()) {
            self.cfg.paused = p;
            self.sync_shuffle_pause();
            self.restart_blackout();
            for d in &mut self.devices {
                d.has_sent = false;
                d.next_due = Instant::now();
            }
            self.wake();
        }
        if let Some(s) = v.get("static_gpu").and_then(|b| b.as_bool()) {
            self.cfg.static_gpu = s;
            self.wake();
        }
        let mut new_backend = false;
        if let Some(n) = v.get("native_hid").and_then(|b| b.as_bool()) {
            new_backend |= n != self.cfg.native_hid;
            self.cfg.native_hid = n;
        }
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
            self.identify = None;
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

    // ---- play random (shuffle) --------------------------------------------------------------

    fn shuffle_interval(&self) -> Duration {
        Duration::from_secs(self.cfg.shuffle.interval_secs.clamp(SHUFFLE_MIN_SECS, SHUFFLE_MAX_SECS) as u64)
    }

    /// Starts a full countdown (or parks it while lighting is paused).
    fn schedule_shuffle(&mut self) {
        if !self.cfg.shuffle.enabled {
            self.shuffle_next = None;
            self.shuffle_left = None;
            return;
        }
        let iv = self.shuffle_interval();
        if self.cfg.paused {
            self.shuffle_next = None;
            self.shuffle_left = Some(iv);
        } else {
            self.shuffle_next = Some(Instant::now() + iv);
            self.shuffle_left = None;
        }
    }

    /// Freezes the countdown while lighting is paused, resumes it afterwards.
    fn sync_shuffle_pause(&mut self) {
        if !self.cfg.shuffle.enabled {
            return;
        }
        let now = Instant::now();
        if self.cfg.paused {
            if let Some(n) = self.shuffle_next.take() {
                self.shuffle_left = Some(n.saturating_duration_since(now));
            }
        } else if let Some(left) = self.shuffle_left.take() {
            self.shuffle_next = Some(now + left);
        } else if self.shuffle_next.is_none() {
            self.shuffle_next = Some(now + self.shuffle_interval());
        }
    }

    /// Presets random play can pick: loaded, and in the selection or playlist if the mode asks for one.
    fn shuffle_pool(&self) -> Vec<String> {
        let loaded = self.lib.entries().filter(|e| e.module.is_some()).map(|e| e.id.clone());
        match self.cfg.shuffle.mode {
            ShuffleMode::All => loaded.collect(),
            ShuffleMode::Selected => loaded.filter(|id| self.cfg.shuffle.selected.contains(id)).collect(),
            ShuffleMode::Playlist => match self.playlist(&self.cfg.shuffle.playlist) {
                Some(p) => loaded.filter(|id| p.presets.contains(id)).collect(),
                None => Vec::new(),
            },
        }
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*: plenty for picking light shows.
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Switches to the next random preset now and restarts the countdown.
    fn shuffle_advance(&mut self) {
        let pool = self.shuffle_pool();
        if pool.is_empty() {
            self.cfg.shuffle.enabled = false;
            self.shuffle_next = None;
            self.shuffle_left = None;
            self.shuffle_bag.clear();
            self.mark_dirty();
            let msg = "Play random stopped: none of the chosen presets are available".to_string();
            crate::log::warn(&msg);
            self.events.push(msg);
            return;
        }
        let current = self.active.as_ref().map(|a| a.id.clone());
        for _ in 0..pool.len() * 2 + 1 {
            if self.shuffle_bag.is_empty() {
                let mut bag = pool.clone();
                for i in (1..bag.len()).rev() {
                    let j = (self.next_rand() % (i as u64 + 1)) as usize;
                    bag.swap(i, j);
                }
                // The bag is drawn from the end: never start a round with what is playing now.
                let last = bag.len().saturating_sub(1);
                if last > 0 && bag.last() == current.as_ref() {
                    bag.swap(0, last);
                }
                self.shuffle_bag = bag;
            }
            let Some(id) = self.shuffle_bag.pop() else { break };
            if !pool.contains(&id) || (pool.len() > 1 && Some(&id) == current.as_ref()) {
                continue;
            }
            match self.activate(&id, None) {
                Ok(()) => {
                    crate::log::debug(&format!("play random: '{id}'"));
                    break;
                }
                Err(e) => crate::log::warn(&format!("play random: skipping '{id}': {e}")),
            }
        }
        self.schedule_shuffle();
    }

    pub fn shuffle_json(&self) -> Value {
        let s = &self.cfg.shuffle;
        let left = match (self.shuffle_next, self.shuffle_left) {
            (Some(n), _) => Some(n.saturating_duration_since(Instant::now())),
            (None, Some(l)) => Some(l),
            _ => None,
        };
        json!({
            "enabled": s.enabled,
            "interval_secs": s.interval_secs,
            "mode": s.mode,
            "selected": s.selected,
            "playlist": s.playlist,
            "pool": self.shuffle_pool().len(),
            "next_in": left.map(|d| (d.as_secs_f64() * 10.0).round() / 10.0),
        })
    }

    /// Updates random play. Body fields (all optional): `enabled`, `interval_secs`, `mode`
    /// (`"all"` | `"selected"` | `"playlist"`), `selected` (preset ids), `playlist` (playlist id).
    /// Turning it on switches right away, and so does a new choice without the current preset.
    pub fn set_shuffle(&mut self, v: &Value) -> Result<Value, String> {
        let mut s = self.cfg.shuffle.clone();
        if let Some(i) = v.get("interval_secs") {
            let i = i.as_f64().filter(|i| i.is_finite()).ok_or("interval_secs must be a number")?;
            s.interval_secs = (i.round().max(0.0) as u64).clamp(SHUFFLE_MIN_SECS as u64, SHUFFLE_MAX_SECS as u64) as u32;
        }
        if let Some(m) = v.get("mode") {
            s.mode = serde_json::from_value(m.clone()).map_err(|_| "mode must be \"all\", \"selected\" or \"playlist\"")?;
        }
        if let Some(sel) = v.get("selected") {
            let arr = sel.as_array().ok_or("selected must be an array of preset ids")?;
            let mut ids: Vec<String> = Vec::new();
            for x in arr {
                let id = x.as_str().ok_or("selected must be an array of preset ids")?.to_string();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            s.selected = ids;
        }
        if let Some(p) = v.get("playlist") {
            s.playlist = p.as_str().ok_or("playlist must be a playlist id")?.to_string();
        }
        if s.mode == ShuffleMode::Playlist && self.playlist(&s.playlist).is_none() {
            return Err("that playlist does not exist".into());
        }
        let turn_on = v.get("enabled").and_then(|b| b.as_bool());
        let was = s.enabled;
        if let Some(on) = turn_on {
            s.enabled = on;
        }
        let old = &self.cfg.shuffle;
        let pool_changed = s.mode != old.mode || s.selected != old.selected || s.playlist != old.playlist;
        let interval_changed = s.interval_secs != self.cfg.shuffle.interval_secs;
        self.cfg.shuffle = s;
        if pool_changed {
            self.shuffle_bag.clear();
        }
        if self.cfg.shuffle.enabled && self.shuffle_pool().is_empty() {
            self.cfg.shuffle.enabled = false;
            self.schedule_shuffle();
            self.mark_dirty();
            return Err(match self.cfg.shuffle.mode {
                ShuffleMode::All => "no presets are loaded".into(),
                ShuffleMode::Selected => "select at least one preset that loads".into(),
                ShuffleMode::Playlist => "this playlist has no presets to play yet".into(),
            });
        }
        let current = self.active.as_ref().map(|a| a.id.clone()).unwrap_or_default();
        let left_pool = pool_changed && !self.shuffle_pool().contains(&current);
        if self.cfg.shuffle.enabled && (!was || left_pool) {
            self.shuffle_bag.clear();
            self.shuffle_advance();
        } else if self.cfg.shuffle.enabled && interval_changed {
            self.schedule_shuffle();
        } else if !self.cfg.shuffle.enabled {
            self.schedule_shuffle();
        }
        self.mark_dirty();
        Ok(self.shuffle_json())
    }

    /// Jumps to the next random preset now (random play must be on).
    pub fn shuffle_skip(&mut self) -> Result<Value, String> {
        if !self.cfg.shuffle.enabled {
            return Err("play random is not running".into());
        }
        self.shuffle_advance();
        Ok(self.status_json())
    }

    /// The user picked a preset by hand: random play stops.
    pub fn stop_shuffle(&mut self) {
        if self.cfg.shuffle.enabled {
            self.cfg.shuffle.enabled = false;
            self.schedule_shuffle();
            self.mark_dirty();
        }
    }

    // ---- playlists --------------------------------------------------------------------------

    fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.cfg.playlists.iter().find(|p| p.id == id)
    }

    pub fn playlists_json(&self) -> Value {
        json!(self.cfg.playlists)
    }

    /// Trims a playlist name and rejects empty, overlong and duplicate ones (`except`: the playlist being renamed).
    fn check_playlist_name(&self, v: Option<&Value>, except: &str) -> Result<String, String> {
        let name = v.and_then(|n| n.as_str()).ok_or("name must be a string")?.trim().to_string();
        if name.is_empty() || name.chars().count() > PLAYLIST_NAME_MAX {
            return Err(format!("a playlist name needs 1 to {PLAYLIST_NAME_MAX} characters"));
        }
        if self.cfg.playlists.iter().any(|p| p.id != except && p.name.to_lowercase() == name.to_lowercase()) {
            return Err(format!("there is already a playlist called \"{name}\""));
        }
        Ok(name)
    }

    /// Reads a list of existing preset ids from a request field (missing: empty).
    fn preset_ids(&self, v: Option<&Value>) -> Result<Vec<String>, String> {
        let Some(v) = v else { return Ok(Vec::new()) };
        let mut ids: Vec<String> = Vec::new();
        for x in v.as_array().ok_or("presets must be an array of preset ids")? {
            let id = x.as_str().ok_or("presets must be an array of preset ids")?;
            if self.lib.get(id).is_none() {
                return Err(format!("unknown preset '{id}'"));
            }
            if !ids.iter().any(|i| i == id) {
                ids.push(id.to_string());
            }
        }
        Ok(ids)
    }

    /// Creates a playlist from `name` and optional `presets`. Returns it.
    pub fn create_playlist(&mut self, v: &Value) -> Result<Value, String> {
        if self.cfg.playlists.len() >= PLAYLISTS_MAX {
            return Err(format!("there can be at most {PLAYLISTS_MAX} playlists"));
        }
        let name = self.check_playlist_name(v.get("name"), "")?;
        let presets = self.preset_ids(v.get("presets"))?;
        let n = self.cfg.playlists.iter().filter_map(|p| p.id.strip_prefix('p')?.parse::<u32>().ok()).max().unwrap_or(0);
        let p = Playlist { id: format!("p{}", n.saturating_add(1)), name, presets };
        let out = json!(p);
        self.cfg.playlists.push(p);
        self.mark_dirty();
        Ok(out)
    }

    /// Changes a playlist: `name`, `add` and `remove` (preset ids), all optional. Returns it.
    pub fn update_playlist(&mut self, id: &str, v: &Value) -> Result<Value, String> {
        let i = self.cfg.playlists.iter().position(|p| p.id == id).ok_or("that playlist does not exist")?;
        let name = v.get("name").map(|n| self.check_playlist_name(Some(n), id)).transpose()?;
        let mut add = self.preset_ids(v.get("add"))?;
        // Ids of deleted presets can be removed too, so these are not checked against the library.
        let remove: Vec<&str> = match v.get("remove") {
            Some(r) => r.as_array().ok_or("remove must be an array of preset ids")?.iter().filter_map(|x| x.as_str()).collect(),
            None => Vec::new(),
        };
        let p = &mut self.cfg.playlists[i];
        if let Some(n) = name {
            p.name = n;
        }
        p.presets.retain(|x| !remove.contains(&x.as_str()));
        add.retain(|x| !p.presets.contains(x));
        p.presets.extend(add.iter().cloned());
        let out = json!(p);
        // Playing now: new presets join the current round. Removed ones are skipped when drawn.
        if self.cfg.shuffle.enabled && self.cfg.shuffle.mode == ShuffleMode::Playlist && self.cfg.shuffle.playlist == id {
            for x in add {
                if !self.shuffle_bag.contains(&x) {
                    let at = (self.next_rand() % (self.shuffle_bag.len() as u64 + 1)) as usize;
                    self.shuffle_bag.insert(at, x);
                }
            }
        }
        self.mark_dirty();
        Ok(out)
    }

    /// Deletes a playlist (never its presets). Random play stops if it was playing this one.
    pub fn delete_playlist(&mut self, id: &str) -> Result<Value, String> {
        let i = self.cfg.playlists.iter().position(|p| p.id == id).ok_or("that playlist does not exist")?;
        self.cfg.playlists.remove(i);
        if self.cfg.shuffle.playlist == id {
            if self.cfg.shuffle.mode == ShuffleMode::Playlist {
                self.stop_shuffle();
                self.cfg.shuffle.mode = ShuffleMode::All;
            }
            self.cfg.shuffle.playlist.clear();
        }
        self.mark_dirty();
        Ok(self.playlists_json())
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

fn seed() -> u64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    (nanos ^ (std::process::id() as u64).rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15) | 1
}
