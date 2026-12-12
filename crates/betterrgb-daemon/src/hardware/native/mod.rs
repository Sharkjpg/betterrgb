//! Native USB HID drivers, used next to OpenRGB for devices that released OpenRGB builds do
//! not drive (currently the Redragon K686 Pro). Windows only for now; on other systems the
//! backend finds nothing and costs nothing (OpenRGB's development builds also support the
//! K686 Pro).
//!
//! Each device gets a small writer thread: a HID feature-report write blocks for ~11 ms, which
//! must not stall the engine thread that feeds every other device. The engine hands the
//! newest frame over (older pending frames are dropped), and the thread repeats the last frame
//! every 500 ms because the keyboard leaves direct mode after about a second without one.

pub mod k686;
#[cfg(windows)]
mod win_hid;

use super::HwError;
use crate::model::DeviceInfo;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Gap after which the last frame is sent again so the device stays in direct mode.
pub const KEEPALIVE: Duration = Duration::from_millis(500);
/// Consecutive failed writes before a device is treated as unplugged.
const MAX_WRITE_ERRORS: u32 = 5;
const RESCAN: Duration = Duration::from_secs(3);

/// Where a writer thread sends its reports (a HID handle, or a fake in tests).
pub trait FeatureSink: Send + 'static {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String>;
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

/// Owns a device's writer thread. Dropping it stops the thread.
pub struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn spawn(name: &str, mut sink: impl FeatureSink) -> Writer {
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
                            let (g, to) = s.cv.wait_timeout(st, KEEPALIVE).unwrap();
                            st = g;
                            if st.stop {
                                break;
                            }
                            match st.pending.take() {
                                Some(f) => Some(f),
                                None if to.timed_out() => st.last.clone(),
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
            })
            .expect("spawn HID writer thread");
        Writer { shared, thread: Some(thread) }
    }

    /// Queues a report; replaces one that has not been written yet.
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

struct NativeDevice {
    info: DeviceInfo,
    writer: Writer,
    report: Box<[u8; k686::REPORT_LEN]>,
    last_rgb: Vec<u8>,
}

/// All natively driven devices. Polled by the composite backend.
pub struct NativeBackend {
    devices: Vec<NativeDevice>,
    infos: Vec<DeviceInfo>,
    next_scan: Instant,
}

impl Default for NativeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeBackend {
    pub fn new() -> Self {
        NativeBackend { devices: Vec::new(), infos: Vec::new(), next_scan: Instant::now() }
    }

    /// Drops devices whose writes keep failing (unplugged) and looks for new ones every 3 s
    /// while none is connected. Returns true when the device list changed.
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
        if self.devices.is_empty() && now >= self.next_scan {
            self.next_scan = now + RESCAN;
            for d in scan() {
                crate::log::info(&format!("native driver: {} ({})", d.info.name, d.info.location));
                self.devices.push(d);
                changed = true;
            }
        }
        if changed {
            self.infos = self.devices.iter().map(|d| d.info.clone()).collect();
        }
        changed
    }

    pub fn devices(&self) -> &[DeviceInfo] {
        &self.infos
    }

    pub fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError> {
        let d = self.devices.get_mut(device).ok_or_else(|| HwError(format!("no native device {device}")))?;
        k686::frame_report(rgb, &mut d.report);
        d.last_rgb.clear();
        d.last_rgb.extend_from_slice(rgb);
        d.writer.submit(&d.report[..])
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

    /// Adds a device driven through `sink` (tests and simulations).
    #[doc(hidden)]
    pub fn add_device(&mut self, info: DeviceInfo, sink: impl FeatureSink) {
        let writer = Writer::spawn("dev", sink);
        self.devices.push(NativeDevice { info, writer, report: Box::new([0u8; k686::REPORT_LEN]), last_rgb: Vec::new() });
        self.infos = self.devices.iter().map(|d| d.info.clone()).collect();
        // Already populated: skip hardware scans.
        self.next_scan = Instant::now() + Duration::from_secs(3600);
    }

    pub fn writes(&self, device: usize) -> Option<u64> {
        self.devices.get(device).map(|d| d.writer.writes())
    }

    /// Stops every writer thread; the devices return to their own effects about a second later.
    pub fn shutdown(&mut self) {
        self.devices.clear();
        self.infos.clear();
    }
}

#[cfg(windows)]
struct HidSink(win_hid::HidDevice);

#[cfg(windows)]
impl FeatureSink for HidSink {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String> {
        self.0.set_feature(report)
    }
}

/// Finds connected K686 Pro keyboards.
#[cfg(windows)]
fn scan() -> Vec<NativeDevice> {
    let mut out = Vec::new();
    for hid in win_hid::enumerate(k686::VID, k686::PID) {
        if hid.usage_page != k686::USAGE_PAGE || hid.usage != 1 || (hid.feature_len as usize) < k686::REPORT_LEN {
            continue;
        }
        let Some(dev) = win_hid::HidDevice::open(&hid.path) else { continue };
        let mut q = [0u8; k686::REPORT_LEN];
        q[..k686::QUERY.len()].copy_from_slice(&k686::QUERY);
        let mut reply = [0u8; k686::REPORT_LEN];
        reply[0] = k686::REPORT_ID;
        let model = dev.set_feature(&q).and_then(|_| dev.get_feature(&mut reply)).ok().and_then(|_| k686::model_from_reply(&reply));
        match model {
            Some(m) if k686::is_k686(m) => {
                let info = k686::device_info(out.len() + 1, &hid.path_str);
                let writer = Writer::spawn("k686", HidSink(dev));
                out.push(NativeDevice { info, writer, report: Box::new([0u8; k686::REPORT_LEN]), last_rgb: Vec::new() });
            }
            Some(m) => crate::log::info(&format!("Sinowealth 010C keyboard with model id 0x{m:02x} is not a K686 Pro; not driving it")),
            None => {}
        }
    }
    out
}

#[cfg(not(windows))]
fn scan() -> Vec<NativeDevice> {
    Vec::new()
}

/// True if an OpenRGB device is a keyboard this backend drives itself (newer OpenRGB builds
/// also detect the K686 Pro; two programs streaming to it would flicker).
pub fn handled_natively(name: &str, location: &str) -> bool {
    let l = location.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    l.contains("vid_258a&pid_010c") || l.contains("258a:010c") || n.contains("k686")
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

    #[test]
    fn writer_sends_frames_and_keeps_device_alive() {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn("t", Fake { writes: writes.clone(), fail_after: None, n: Arc::new(AtomicU32::new(0)) });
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
    fn detects_openrgb_duplicates() {
        assert!(handled_natively("Redragon K686 Eisa Pro", "HID: \\\\?\\hid#vid_258a&pid_010c&mi_01&col06#..."));
        assert!(handled_natively("Sinowealth Keyboard", "HID: /dev/hidraw3 (258a:010c)"));
        assert!(!handled_natively("Airgoo AG-DRGB16", "HID: 240750E001"));
    }
}
