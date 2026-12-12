//! Native USB HID drivers, used next to OpenRGB for keyboards that released OpenRGB builds do
//! not drive, or only drive after manual setup:
//!
//! * Redragon K686 Pro ([`k686`]), a Sinowealth keyboard OpenRGB 0.9 does not detect.
//! * Open-source QMK-family keyboards ([`qmk`]), found by probing QMK's raw HID interface on
//!   any VID/PID: VialRGB and QMK OpenRGB firmware per key, any VIA-enabled QMK keyboard in
//!   one color.
//!
//! Windows only for now; on other systems the backend finds nothing and costs nothing.
//!
//! Each device gets a small writer thread: a HID write blocks for 1 to 11 ms, which must not
//! stall the engine thread that feeds every other device. The engine hands the newest frame
//! over (older pending frames are dropped). Devices that fall back to their own effect when
//! frames stop (the K686) get the last frame repeated every 500 ms.
//!
//! Hot-plug: a background thread lists HID interfaces every few seconds and probes only the
//! ones it has not seen yet, so a scan with nothing new costs one SetupAPI enumeration.

pub mod k686;
pub mod qmk;
#[cfg(windows)]
mod win_hid;

use super::HwError;
use crate::model::DeviceInfo;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Gap after which the last frame is sent again so the device stays in direct mode.
pub const KEEPALIVE: Duration = Duration::from_millis(500);
/// Consecutive failed writes before a device is treated as unplugged.
const MAX_WRITE_ERRORS: u32 = 5;
/// Interval between hot-plug scans.
const RESCAN: Duration = Duration::from_secs(3);
/// Probe attempts for an interface that does not answer (busy right after plug-in) before it
/// is left alone until it is unplugged.
const MAX_PROBES: u8 = 3;
const DONE: u8 = u8::MAX;

/// Where a writer thread sends a frame (HID reports, or a fake in tests). A frame is whatever
/// the device's [`FrameEncoder`] produced: one feature report, or several raw reports.
pub trait FeatureSink: Send + 'static {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String>;
}

impl FeatureSink for Box<dyn FeatureSink> {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String> {
        (**self).set_feature(report)
    }
}

/// Turns packed RGB (3 bytes per LED, in the device's LED order) into the bytes for its sink.
/// Runs on the engine thread, so it must be cheap.
pub trait FrameEncoder: Send {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>);
}

#[derive(Default)]
struct WriterState {
    pending: Option<Vec<u8>>,
    last: Option<Vec<u8>>,
    stop: bool,
    error: Option<String>,
    writes: u64,
}

struct Shared {
    m: Mutex<WriterState>,
    cv: Condvar,
}

/// Owns a device's writer thread. Dropping it stops the thread (and drops the sink there).
pub struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// A writer that repeats the last frame every [`KEEPALIVE`].
    pub fn spawn(name: &str, sink: impl FeatureSink) -> Writer {
        Self::spawn_with(name, sink, Some(KEEPALIVE))
    }

    /// `keepalive`: repeat the last frame after this long without a new one (`None`: never).
    pub fn spawn_with(name: &str, mut sink: impl FeatureSink, keepalive: Option<Duration>) -> Writer {
        let shared = Arc::new(Shared { m: Mutex::new(WriterState::default()), cv: Condvar::new() });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name(format!("hid-{name}"))
            .stack_size(64 * 1024)
            .spawn(move || {
                let mut errors = 0u32;
                let mut st = s.m.lock().unwrap();
                loop {
                    if st.stop {
                        break;
                    }
                    let frame = match st.pending.take() {
                        Some(f) => Some(f),
                        None => {
                            let timed_out = match keepalive {
                                Some(k) => {
                                    let (g, to) = s.cv.wait_timeout(st, k).unwrap();
                                    st = g;
                                    to.timed_out()
                                }
                                None => {
                                    st = s.cv.wait(st).unwrap();
                                    false
                                }
                            };
                            if st.stop {
                                break;
                            }
                            match st.pending.take() {
                                Some(f) => Some(f),
                                None if timed_out => st.last.clone(),
                                None => None,
                            }
                        }
                    };
                    let Some(f) = frame else { continue };
                    drop(st);
                    let r = sink.set_feature(&f);
                    st = s.m.lock().unwrap();
                    match r {
                        Ok(()) => {
                            errors = 0;
                            st.writes += 1;
                            st.last = Some(f);
                        }
                        Err(e) => {
                            errors += 1;
                            if errors >= MAX_WRITE_ERRORS {
                                st.error = Some(e);
                                break;
                            }
                        }
                    }
                }
                drop(st);
                // The sink is dropped here, on this thread: drivers restore the keyboard's own
                // effect in their Drop without blocking the engine.
                drop(sink);
            })
            .expect("spawn HID writer thread");
        Writer { shared, thread: Some(thread) }
    }

    /// Queues a frame; replaces one that has not been written yet.
    pub fn submit(&self, report: &[u8]) -> Result<(), HwError> {
        let mut st = self.shared.m.lock().unwrap();
        if let Some(e) = &st.error {
            return Err(HwError(e.clone()));
        }
        match st.pending.as_mut() {
            Some(p) => {
                p.clear();
                p.extend_from_slice(report);
            }
            None => st.pending = Some(report.to_vec()),
        }
        drop(st);
        self.shared.cv.notify_one();
        Ok(())
    }

    /// Writes the last frame again right away (after another program took over the device).
    pub fn resend(&self) {
        let mut st = self.shared.m.lock().unwrap();
        if st.pending.is_none() {
            st.pending = st.last.clone();
        }
        drop(st);
        self.shared.cv.notify_one();
    }

    pub fn error(&self) -> Option<String> {
        self.shared.m.lock().unwrap().error.clone()
    }

    pub fn writes(&self) -> u64 {
        self.shared.m.lock().unwrap().writes
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shared.m.lock().unwrap().stop = true;
        self.shared.cv.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A device a scan found, ready to be driven.
pub struct Found {
    pub info: DeviceInfo,
    pub encoder: Box<dyn FrameEncoder>,
    pub sink: Box<dyn FeatureSink>,
    pub keepalive: Option<Duration>,
    /// USB VID/PID, to recognise the same keyboard in OpenRGB's device list.
    pub usb: (u16, u16),
    /// True for per-key drivers (they replace OpenRGB's entry for the same keyboard); false for
    /// one-color fallbacks, which give way to an OpenRGB driver for the same keyboard.
    pub prefer_native: bool,
    /// HID interface path, so later scans skip it while it is driven.
    pub path: String,
}

struct NativeDevice {
    info: DeviceInfo,
    usb: (u16, u16),
    prefer_native: bool,
    path: String,
    encoder: Box<dyn FrameEncoder>,
    writer: Writer,
    buf: Vec<u8>,
    last_rgb: Vec<u8>,
}

/// Result of a background scan.
struct ScanOut {
    found: Vec<Found>,
    seen: HashMap<String, u8>,
}

/// All natively driven devices. Polled by the composite backend.
pub struct NativeBackend {
    devices: Vec<NativeDevice>,
    infos: Vec<DeviceInfo>,
    next_scan: Instant,
    scan: Option<JoinHandle<ScanOut>>,
    /// HID interface path -> probe attempts ([`DONE`] = decided, not ours). Entries are dropped
    /// when the interface disappears, so a re-plugged keyboard is probed again.
    seen: HashMap<String, u8>,
}

impl Default for NativeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeBackend {
    pub fn new() -> Self {
        NativeBackend { devices: Vec::new(), infos: Vec::new(), next_scan: Instant::now(), scan: None, seen: HashMap::new() }
    }

    /// Drops devices whose writes keep failing (unplugged), picks up the result of a finished
    /// background scan, and starts the next scan every few seconds. Never blocks on USB.
    /// Returns true when the device list changed.
    pub fn poll(&mut self, now: Instant) -> bool {
        let before = self.devices.len();
        self.devices.retain(|d| match d.writer.error() {
            Some(e) => {
                crate::log::warn(&format!("{} stopped responding ({e}); will look for it again", d.info.name));
                false
            }
            None => true,
        });
        let mut changed = self.devices.len() != before;
        if self.scan.as_ref().is_some_and(|t| t.is_finished()) {
            if let Ok(out) = self.scan.take().unwrap().join() {
                self.seen = out.seen;
                for f in out.found {
                    crate::log::info(&format!("native driver: {} ({})", f.info.name, f.info.location));
                    self.add_found(f);
                    changed = true;
                }
            }
        }
        if self.scan.is_none() && now >= self.next_scan {
            self.next_scan = now + RESCAN;
            let driven: Vec<String> = self.devices.iter().map(|d| d.path.clone()).collect();
            let seen = std::mem::take(&mut self.seen);
            self.scan = std::thread::Builder::new()
                .name("hid-scan".into())
                .stack_size(256 * 1024)
                .spawn(move || scan(&driven, seen))
                .ok();
        }
        if changed {
            self.infos = self.devices.iter().map(|d| d.info.clone()).collect();
        }
        changed
    }

    pub fn devices(&self) -> &[DeviceInfo] {
        &self.infos
    }

    /// True if an OpenRGB device (by name and location) is the same physical keyboard as native
    /// device `i`.
    pub fn same_device(&self, i: usize, name: &str, location: &str) -> bool {
        let Some(d) = self.devices.get(i) else { return false };
        let (vid, pid) = d.usb;
        let l = location.to_ascii_lowercase();
        l.contains(&format!("vid_{vid:04x}&pid_{pid:04x}"))
            || l.contains(&format!("{vid:04x}:{pid:04x}"))
            || (d.info.key.starts_with(k686::KEY) && name.to_ascii_lowercase().contains("k686"))
    }

    /// Whether native device `i` should replace OpenRGB's entry for the same keyboard (per-key
    /// driver) or give way to it (one-color fallback).
    pub fn prefers_native(&self, i: usize) -> bool {
        self.devices.get(i).is_some_and(|d| d.prefer_native)
    }

    pub fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError> {
        let d = self.devices.get_mut(device).ok_or_else(|| HwError(format!("no native device {device}")))?;
        d.encoder.encode(rgb, &mut d.buf);
        d.last_rgb.clear();
        d.last_rgb.extend_from_slice(rgb);
        d.writer.submit(&d.buf)
    }

    pub fn last_frame(&self, device: usize) -> Option<&[u8]> {
        self.devices.get(device).map(|d| d.last_rgb.as_slice())
    }

    pub fn resync(&mut self) -> usize {
        for d in &self.devices {
            d.writer.resend();
        }
        self.devices.len()
    }

    /// Adds a K686 Pro driven through `sink` (tests and simulations).
    #[doc(hidden)]
    pub fn add_device(&mut self, info: DeviceInfo, sink: impl FeatureSink) {
        self.add_found(Found {
            info,
            encoder: Box::new(k686::Encoder),
            sink: Box::new(sink),
            keepalive: Some(KEEPALIVE),
            usb: (k686::VID, k686::PID),
            prefer_native: true,
            path: String::new(),
        });
        // Already populated: skip hardware scans.
        self.next_scan = Instant::now() + Duration::from_secs(3600);
    }

    /// Adds a found device. A second keyboard of the same model gets `#2`, `#3`... appended to
    /// its key, so the first one keeps its layout and settings on any USB port.
    #[doc(hidden)]
    pub fn add_found(&mut self, mut f: Found) {
        let base = f.info.key.clone();
        let mut n = 1;
        while self.devices.iter().any(|d| d.info.key == f.info.key) {
            n += 1;
            f.info.key = format!("{base}#{n}");
        }
        let thread_name = base.trim_start_matches("native:").chars().take(12).collect::<String>();
        let writer = Writer::spawn_with(&thread_name, f.sink, f.keepalive);
        self.devices.push(NativeDevice {
            info: f.info,
            usb: f.usb,
            prefer_native: f.prefer_native,
            path: f.path,
            encoder: f.encoder,
            writer,
            buf: Vec::new(),
            last_rgb: Vec::new(),
        });
        self.infos = self.devices.iter().map(|d| d.info.clone()).collect();
    }

    /// Simulated devices only: no hardware scans from now on.
    #[doc(hidden)]
    pub fn disable_scan(&mut self) {
        self.next_scan = Instant::now() + Duration::from_secs(3600 * 24);
    }

    pub fn writes(&self, device: usize) -> Option<u64> {
        self.devices.get(device).map(|d| d.writer.writes())
    }

    /// Stops every writer thread; keyboards get their own effect back (the K686 about a
    /// second later, by itself).
    pub fn shutdown(&mut self) {
        if let Some(t) = self.scan.take() {
            let _ = t.join();
        }
        self.devices.clear();
        self.infos.clear();
    }
}

/// Runs one hardware scan and returns what it found, without driving anything (found devices
/// are released before their first frame, so their lighting is never changed).
pub fn scan_once() -> Vec<DeviceInfo> {
    scan(&[], HashMap::new()).found.into_iter().map(|f| f.info).collect()
}

#[cfg(windows)]
struct HidSink(win_hid::HidDevice);

#[cfg(windows)]
impl FeatureSink for HidSink {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String> {
        self.0.set_feature(report)
    }
}

/// Lists HID interfaces and probes the new ones. Runs on the scan thread.
#[cfg(windows)]
fn scan(driven: &[String], mut seen: HashMap<String, u8>) -> ScanOut {
    let paths = win_hid::list();
    seen.retain(|p, _| paths.iter().any(|h| &h.path_str == p));
    let mut found = Vec::new();
    for hp in &paths {
        if driven.contains(&hp.path_str) || seen.get(&hp.path_str).is_some_and(|&n| n >= MAX_PROBES) {
            continue;
        }
        let Some(meta) = win_hid::query(&hp.path) else {
            seen.insert(hp.path_str.clone(), DONE);
            continue;
        };
        let result = if (meta.vid, meta.pid) == (k686::VID, k686::PID) && meta.usage_page == k686::USAGE_PAGE && meta.usage == 1 {
            probe_k686(hp, &meta)
        } else if meta.usage_page == qmk::USAGE_PAGE && meta.usage == qmk::USAGE && meta.out_len > 1 {
            probe_qmk(hp, &meta)
        } else {
            Ok(None)
        };
        match result {
            Ok(Some(f)) => {
                seen.remove(&hp.path_str);
                found.push(f);
            }
            Ok(None) => {
                seen.insert(hp.path_str.clone(), DONE);
            }
            Err(e) => {
                let n = seen.entry(hp.path_str.clone()).or_insert(0);
                *n += 1;
                if *n >= MAX_PROBES {
                    crate::log::info(&format!("{:04x}:{:04x} {}: {e}; giving up until it is re-plugged", meta.vid, meta.pid, meta.product));
                }
            }
        }
    }
    ScanOut { found, seen }
}

#[cfg(windows)]
fn probe_k686(hp: &win_hid::HidPath, meta: &win_hid::HidMeta) -> Result<Option<Found>, String> {
    if (meta.feature_len as usize) < k686::REPORT_LEN {
        return Ok(None);
    }
    let dev = win_hid::HidDevice::open(&hp.path).ok_or("cannot open")?;
    let mut q = [0u8; k686::REPORT_LEN];
    q[..k686::QUERY.len()].copy_from_slice(&k686::QUERY);
    let mut reply = [0u8; k686::REPORT_LEN];
    reply[0] = k686::REPORT_ID;
    dev.set_feature(&q)?;
    dev.get_feature(&mut reply)?;
    match k686::model_from_reply(&reply) {
        Some(m) if k686::is_k686(m) => Ok(Some(Found {
            info: k686::device_info(1, &hp.path_str),
            encoder: Box::new(k686::Encoder),
            sink: Box::new(HidSink(dev)),
            keepalive: Some(KEEPALIVE),
            usb: (k686::VID, k686::PID),
            prefer_native: true,
            path: hp.path_str.clone(),
        })),
        Some(m) => {
            crate::log::info(&format!("Sinowealth 010C keyboard with model id 0x{m:02x} is not a K686 Pro; not driving it"));
            Ok(None)
        }
        None => Ok(None),
    }
}

#[cfg(windows)]
fn probe_qmk(hp: &win_hid::HidPath, meta: &win_hid::HidMeta) -> Result<Option<Found>, String> {
    let mut port = win_hid::RawPort::open(&hp.path, meta.in_len as usize, meta.out_len as usize).ok_or("cannot open")?;
    let um = qmk::UsbMeta {
        vid: meta.vid,
        pid: meta.pid,
        product: meta.product.clone(),
        manufacturer: meta.manufacturer.clone(),
        path: hp.path_str.clone(),
    };
    let Some(plan) = qmk::detect(&mut port, &um)? else { return Ok(None) };
    Ok(Some(Found {
        info: plan.info,
        encoder: plan.encoder,
        sink: Box::new(qmk::RawSink::new(port, plan.activate, plan.restore)),
        keepalive: None,
        usb: (meta.vid, meta.pid),
        prefer_native: plan.prefer_native,
        path: hp.path_str.clone(),
    }))
}

#[cfg(not(windows))]
fn scan(_driven: &[String], seen: HashMap<String, u8>) -> ScanOut {
    ScanOut { found: Vec::new(), seen }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Fake {
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
        fail_after: Option<u32>,
        n: Arc<AtomicU32>,
    }

    impl FeatureSink for Fake {
        fn set_feature(&mut self, report: &[u8]) -> Result<(), String> {
            let n = self.n.fetch_add(1, Ordering::SeqCst);
            if self.fail_after.is_some_and(|f| n >= f) {
                return Err("device gone".into());
            }
            self.writes.lock().unwrap().push(report.to_vec());
            Ok(())
        }
    }

    fn fake(writes: &Arc<Mutex<Vec<Vec<u8>>>>) -> Fake {
        Fake { writes: writes.clone(), fail_after: None, n: Arc::new(AtomicU32::new(0)) }
    }

    #[test]
    fn writer_sends_frames_and_keeps_device_alive() {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn("t", fake(&writes));
        w.submit(&[1, 2, 3]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(writes.lock().unwrap().as_slice(), &[vec![1, 2, 3]]);
        // No new frame: the last one is repeated after KEEPALIVE.
        std::thread::sleep(KEEPALIVE + Duration::from_millis(200));
        let n = writes.lock().unwrap().len();
        assert!((2..=3).contains(&n), "{n} writes after one keepalive period");
        assert!(writes.lock().unwrap().iter().all(|f| f == &[1, 2, 3]));
    }

    #[test]
    fn writer_without_keepalive_stays_quiet() {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn_with("t", fake(&writes), None);
        w.submit(&[7]).unwrap();
        std::thread::sleep(KEEPALIVE + Duration::from_millis(200));
        assert_eq!(writes.lock().unwrap().len(), 1);
        w.resend();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(writes.lock().unwrap().len(), 2);
    }

    #[test]
    fn writer_reports_unplug() {
        let w = Writer::spawn("t", Fake { writes: Arc::new(Mutex::new(Vec::new())), fail_after: Some(0), n: Arc::new(AtomicU32::new(0)) });
        for _ in 0..MAX_WRITE_ERRORS {
            let _ = w.submit(&[0]);
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(w.error().is_some());
        assert!(w.submit(&[0]).is_err());
    }

    #[test]
    fn matches_openrgb_entries_of_the_same_keyboard() {
        let mut b = NativeBackend::new();
        b.add_device(k686::device_info(1, "x"), fake(&Arc::new(Mutex::new(Vec::new()))));
        assert!(b.same_device(0, "Redragon K686 Eisa Pro", "HID: \\\\?\\hid#vid_258a&pid_010c&mi_01&col06#..."));
        assert!(b.same_device(0, "Sinowealth Keyboard", "HID: /dev/hidraw3 (258a:010c)"));
        assert!(b.same_device(0, "Redragon K686", "HID: /dev/hidraw3"));
        assert!(!b.same_device(0, "Airgoo AG-DRGB16", "HID: 240750E001"));
        assert!(b.prefers_native(0));
        b.shutdown();
    }

    #[test]
    fn second_keyboard_of_a_model_gets_its_own_key() {
        let mut b = NativeBackend::new();
        let w = Arc::new(Mutex::new(Vec::new()));
        b.add_device(k686::device_info(1, "a"), fake(&w));
        b.add_device(k686::device_info(1, "b"), fake(&w));
        assert_eq!(b.devices()[0].key, "native:redragon-k686-pro");
        assert_eq!(b.devices()[1].key, "native:redragon-k686-pro#2");
        b.shutdown();
    }
}
