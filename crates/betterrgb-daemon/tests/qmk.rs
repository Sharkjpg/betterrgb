//! QMK-family keyboards against simulated firmware: each fake answers raw HID reports the way
//! the firmware source does (vial-qmk `vialrgb.c`, QMK `via.c` new and legacy, the QMK OpenRGB
//! protocol rev E as OpenRGB's controller uses it), so probing, frame encoding, activation and
//! restore are checked end to end without a keyboard.

use betterrgb_daemon::hardware::native::qmk::{detect, RawHid, RawSink, UsbMeta};
use betterrgb_daemon::hardware::native::{FeatureSink, Found, NativeBackend};
use betterrgb_daemon::hardware::composite::CompositeBackend;
use betterrgb_daemon::hardware::{BackendStatus, HardwareBackend, HwError, PollResult};
use betterrgb_daemon::model::{Bus, DeviceInfo, DeviceKind, Zone, ZoneShape};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fw {
    /// Vial with VialRGB; `direct`: built with the direct effect.
    Vial { direct: bool },
    /// QMK OpenRGB protocol, revision E.
    QmkOpenRgb,
    /// Stock QMK VIA protocol 13 with RGB Matrix.
    ViaMatrix,
    /// VIA protocol 13 without any lighting.
    ViaNoRgb,
    /// Legacy VIA / Vial without VialRGB, RGBLight.
    ViaLegacy,
}

#[derive(Default, Debug)]
struct State {
    mode: u16,
    speed: u8,
    hsv: (u8, u8, u8),
    enabled: bool,
    leds: Vec<[u8; 3]>,
    reports: usize,
    saved_to_eeprom: bool,
}

struct Kb {
    fw: Fw,
    len: usize,
    q: VecDeque<Vec<u8>>,
    st: Arc<Mutex<State>>,
}

const N_LEDS: usize = 30;

fn led_pos(i: usize) -> (u8, u8, u8) {
    // 3 rows of 10 keys spread over 224 x 64; LED 29 is underglow.
    let (r, c) = (i / 10, i % 10);
    let flags = if i == 29 { 2 } else { 4 };
    ((c * 224 / 9) as u8, (r * 32) as u8, flags)
}

impl Kb {
    fn new(fw: Fw) -> (Kb, Arc<Mutex<State>>) {
        let st = Arc::new(Mutex::new(State {
            mode: 7,
            speed: 100,
            hsv: (10, 20, 200),
            enabled: true,
            leds: vec![[0; 3]; N_LEDS],
            ..Default::default()
        }));
        let len = if fw == Fw::QmkOpenRgb { 64 } else { 32 };
        (Kb { fw, len, q: VecDeque::new(), st: st.clone() }, st)
    }

    fn handle(&mut self, p: &mut [u8]) {
        let mut st = self.st.lock().unwrap();
        st.reports += 1;
        match self.fw {
            Fw::Vial { direct } => match (p[0], p[1]) {
                (0x01, _) => p[1..3].copy_from_slice(&[0, 9]),
                (0x08, 0x40) => p[2..5].copy_from_slice(&[1, 0, 180]),
                (0x08, 0x41) => {
                    let m = st.mode.to_le_bytes();
                    p[2..8].copy_from_slice(&[m[0], m[1], st.speed, st.hsv.0, st.hsv.1, st.hsv.2]);
                }
                (0x08, 0x42) => {
                    let gt = u16::from_le_bytes([p[2], p[3]]);
                    let ids: Vec<u16> = [0u16, 1, 2, 7].into_iter().filter(|&i| (direct || i != 1) && i > gt).collect();
                    p[2..].fill(0xFF);
                    for (k, id) in ids.iter().enumerate() {
                        p[2 + k * 2..4 + k * 2].copy_from_slice(&id.to_le_bytes());
                    }
                }
                (0x08, 0x43) if direct => p[2..4].copy_from_slice(&(N_LEDS as u16).to_le_bytes()),
                (0x08, 0x44) if direct => {
                    let (x, y, f) = led_pos(p[2] as usize);
                    p[2..7].copy_from_slice(&[x, y, f, 0, 0]);
                }
                (0x07, 0x41) => {
                    st.mode = u16::from_le_bytes([p[2], p[3]]);
                    st.speed = p[4];
                    st.hsv = (p[5], p[6], p[7].min(180));
                }
                (0x07, 0x42) if direct => {
                    let first = u16::from_le_bytes([p[2], p[3]]) as usize;
                    for i in 0..p[4] as usize {
                        let o = 5 + i * 3;
                        assert!(p[o + 2] <= 180, "V above the firmware's max brightness");
                        st.leds[first + i] = [p[o], p[o + 1], p[o + 2]];
                    }
                }
                (0x09, _) => st.saved_to_eeprom = true,
                _ => {} // unknown lighting value: echoed unchanged
            },
            Fw::QmkOpenRgb => match p[0] {
                1 => p[1] = 0x0E,
                3 => {
                    p[1] = (N_LEDS - 2) as u8; // two matrix slots have no LED
                    p[2] = N_LEDS as u8;
                    let s = b"Planck OpenRGB\0Ergo Co\0";
                    p[3..3 + s.len()].copy_from_slice(s);
                }
                4 => p[1..6].copy_from_slice(&[st.mode as u8, st.speed, st.hsv.0, st.hsv.1, st.hsv.2]),
                5 => {
                    let (start, count) = (p[1] as usize, p[2] as usize);
                    p.fill(0);
                    for k in 0..count {
                        let i = start + k;
                        let (x, y, f) = led_pos(i);
                        let b = k * 7;
                        // Slots 5 and 6 are empty (flags = FAILURE).
                        let f = if i == 5 || i == 6 { 25 } else { f };
                        p[b + 1..b + 8].copy_from_slice(&[x, y, f, 0, 0, 0, 0]);
                    }
                }
                6 => p[1..5].copy_from_slice(&[2, 7, 1, 0]),
                7 => {
                    st.hsv = (p[1], p[2], p[3]);
                    st.mode = p[4] as u16;
                    st.speed = p[5];
                    st.saved_to_eeprom |= p[6] != 0;
                }
                9 => {
                    for k in 0..p[1] as usize {
                        let b = 2 + k * 4;
                        st.leds[p[b] as usize] = [p[b + 1], p[b + 2], p[b + 3]];
                    }
                }
                _ => {}
            },
            Fw::ViaMatrix | Fw::ViaNoRgb => match p[0] {
                1 => p[1..3].copy_from_slice(&[0, 0x0D]),
                0x07 | 0x08 if self.fw == Fw::ViaMatrix && p[1] == 3 => {
                    let get = p[0] == 0x08;
                    match (get, p[2]) {
                        (true, 1) => p[3] = st.hsv.2,
                        (true, 2) => p[3] = if st.enabled { st.mode as u8 } else { 0 },
                        (true, 4) => p[3..5].copy_from_slice(&[st.hsv.0, st.hsv.1]),
                        (false, 1) => st.hsv.2 = p[3],
                        (false, 2) => {
                            st.enabled = p[3] != 0;
                            if p[3] != 0 {
                                st.mode = p[3] as u16;
                            }
                        }
                        (false, 4) => (st.hsv.0, st.hsv.1) = (p[3], p[4]),
                        _ => p[0] = 0xFF,
                    }
                }
                0x09 => st.saved_to_eeprom = true,
                _ => p[0] = 0xFF, // unknown command or channel: id_unhandled
            },
            Fw::ViaLegacy => match (p[0], p[1]) {
                (0x01, _) => p[1..3].copy_from_slice(&[0, 9]),
                (0x08, 0x80) => p[2] = st.hsv.2,
                (0x08, 0x81) => p[2] = st.mode as u8,
                (0x08, 0x83) => p[2..4].copy_from_slice(&[st.hsv.0, st.hsv.1]),
                (0x07, 0x80) => st.hsv.2 = p[2],
                (0x07, 0x81) => st.mode = p[2] as u16,
                (0x07, 0x83) => (st.hsv.0, st.hsv.1) = (p[2], p[3]),
                (0x09, _) => st.saved_to_eeprom = true,
                _ => {} // echoed unchanged
            },
        }
    }
}

impl RawHid for Kb {
    fn payload_len(&self) -> usize {
        self.len
    }

    fn write(&mut self, payload: &[u8]) -> Result<(), String> {
        assert!(payload.len() <= self.len, "report of {} bytes on a {}-byte endpoint", payload.len(), self.len);
        let mut p = vec![0u8; self.len];
        p[..payload.len()].copy_from_slice(payload);
        self.handle(&mut p);
        self.q.push_back(p);
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<bool, String> {
        match self.q.pop_front() {
            Some(r) => {
                let k = r.len().min(buf.len());
                buf[..k].copy_from_slice(&r[..k]);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn flush(&mut self) {
        self.q.clear();
    }
}

fn meta() -> UsbMeta {
    UsbMeta { vid: 0xFEED, pid: 0x6060, product: "Test Board".into(), manufacturer: "Maker".into(), path: "\\\\?\\hid#x".into() }
}

/// Runs a frame through the plan's encoder and a RawSink, then drops the sink.
fn drive(fw: Fw, rgb: &[u8]) -> (betterrgb_daemon::model::DeviceInfo, Arc<Mutex<State>>, State) {
    let (mut kb, st) = Kb::new(fw);
    let plan = detect(&mut kb, &meta()).unwrap().expect("detected");
    let info = plan.info.clone();
    let mut enc = plan.encoder;
    let mut sink = RawSink::new(kb, plan.activate, plan.restore);
    let mut out = Vec::new();
    enc.encode(rgb, &mut out);
    sink.set_feature(&out).unwrap();
    let during = {
        let s = st.lock().unwrap();
        State { mode: s.mode, speed: s.speed, hsv: s.hsv, enabled: s.enabled, leds: s.leds.clone(), reports: s.reports, saved_to_eeprom: s.saved_to_eeprom }
    };
    drop(sink);
    (info, st, during)
}

#[test]
fn vialrgb_per_key() {
    let mut rgb = vec![0u8; N_LEDS * 3];
    rgb[0] = 255; // LED 0 red
    rgb[29 * 3 + 2] = 255; // LED 29 blue
    rgb[12 * 3 + 1] = 128; // LED 12 half green
    let (info, st, during) = drive(Fw::Vial { direct: true }, &rgb);
    assert_eq!(info.led_count, N_LEDS);
    assert_eq!(info.key, "native:vial-feed6060");
    assert_eq!(info.name, "Test Board");
    let ZoneShape::Positions { points } = &info.zones[0].shape else { panic!("positions") };
    assert!((points[1][0] - points[0][0] - 14.0).abs() < 1.5, "key pitch ~14 units");
    assert_eq!(during.mode, 1, "direct mode while driven");
    // V scaled into the firmware's max brightness (180).
    assert_eq!(during.leds[0], [0, 255, 180]);
    assert_eq!(during.leds[29], [171, 255, 180]);
    assert_eq!(during.leds[12], [85, 255, 90]);
    let s = st.lock().unwrap();
    assert_eq!((s.mode, s.speed, s.hsv), (7, 100, (10, 20, 180)), "own effect restored");
    assert!(!s.saved_to_eeprom);
}

#[test]
fn vialrgb_without_direct_is_one_color() {
    let (info, st, during) = drive(Fw::Vial { direct: false }, &[0, 0, 255]);
    assert_eq!(info.led_count, 1);
    assert_eq!(during.mode, 2, "solid color");
    assert_eq!(during.hsv, (171, 255, 180));
    assert_eq!(st.lock().unwrap().mode, 7);
}

#[test]
fn qmk_openrgb_per_key() {
    let mut rgb = vec![0u8; (N_LEDS - 2) * 3];
    // LED list skips the empty slots 5 and 6: list position 5 is firmware LED 7.
    rgb[5 * 3..5 * 3 + 3].copy_from_slice(&[1, 2, 3]);
    let last = N_LEDS - 3;
    rgb[last * 3..last * 3 + 3].copy_from_slice(&[9, 8, 7]);
    let (info, st, during) = drive(Fw::QmkOpenRgb, &rgb);
    assert_eq!(info.name, "Planck OpenRGB");
    assert_eq!(info.vendor, "Ergo Co");
    assert_eq!(info.led_count, N_LEDS - 2);
    assert_eq!(during.mode, 1, "OpenRGB direct mode");
    assert_eq!(during.leds[7], [1, 2, 3]);
    assert_eq!(during.leds[29], [9, 8, 7]);
    assert_eq!(during.leds[5], [0, 0, 0]);
    let s = st.lock().unwrap();
    assert_eq!((s.mode, s.hsv), (7, (10, 20, 200)), "own effect restored");
    assert!(!s.saved_to_eeprom);
}

#[test]
fn via_rgb_matrix_one_color() {
    let (info, st, during) = drive(Fw::ViaMatrix, &[255, 0, 255]);
    assert_eq!(info.led_count, 1);
    assert_eq!(info.key, "native:via-feed6060");
    assert!(info.location.contains("RGB Matrix"));
    assert_eq!(during.mode, 1, "solid color");
    assert_eq!(during.hsv, (213, 255, 255));
    let s = st.lock().unwrap();
    assert_eq!((s.mode, s.hsv), (7, (10, 20, 200)), "own effect restored");
    assert!(!s.saved_to_eeprom);
}

#[test]
fn via_legacy_one_color() {
    let (info, st, during) = drive(Fw::ViaLegacy, &[0, 255, 0]);
    assert!(info.location.contains("VIA lighting"));
    assert_eq!(during.mode, 1);
    assert_eq!(during.hsv, (85, 255, 255));
    let s = st.lock().unwrap();
    assert_eq!((s.mode, s.hsv), (7, (10, 20, 200)));
    assert!(!s.saved_to_eeprom);
}

#[test]
fn via_without_lighting_is_left_alone() {
    let (mut kb, st) = Kb::new(Fw::ViaNoRgb);
    assert!(detect(&mut kb, &meta()).unwrap().is_none());
    assert_eq!(st.lock().unwrap().mode, 7);
}

#[test]
fn silent_interface_is_retried_later() {
    struct Dead;
    impl RawHid for Dead {
        fn payload_len(&self) -> usize {
            32
        }
        fn write(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> Result<bool, String> {
            Ok(false)
        }
    }
    assert!(detect(&mut Dead, &meta()).is_err());
}

/// OpenRGB stand-in that lists one keyboard at USB 1532:0203.
struct FakeOpenRgb {
    devs: Vec<DeviceInfo>,
    first: bool,
}

impl FakeOpenRgb {
    fn new() -> Self {
        let zone = Zone { name: "Keys".into(), shape: ZoneShape::Linear, start: 0, count: 10 };
        let mut d = DeviceInfo::new("openrgb:kb", "Some Keyboard", DeviceKind::Keyboard, Bus::Usb, vec![zone]);
        d.location = r"HID: \?\hid#vid_1532&pid_0203&mi_01&col02#8&2a".into();
        FakeOpenRgb { devs: vec![d], first: true }
    }
}

impl HardwareBackend for FakeOpenRgb {
    fn id(&self) -> &'static str {
        "openrgb"
    }
    fn poll(&mut self, _: Instant) -> PollResult {
        if std::mem::take(&mut self.first) { PollResult::DevicesChanged } else { PollResult::Idle }
    }
    fn status(&self) -> BackendStatus {
        BackendStatus::Connected { detail: "fake".into() }
    }
    fn devices(&self) -> &[DeviceInfo] {
        &self.devs
    }
    fn update_leds(&mut self, _: usize, _: &[u8]) -> Result<(), HwError> {
        Ok(())
    }
}

fn found_at_1532(fw: Fw) -> (Found, Arc<Mutex<State>>) {
    let (mut kb, st) = Kb::new(fw);
    let mut m = meta();
    (m.vid, m.pid) = (0x1532, 0x0203);
    let plan = detect(&mut kb, &m).unwrap().unwrap();
    let f = Found {
        info: plan.info,
        encoder: plan.encoder,
        sink: Box::new(RawSink::new(kb, plan.activate, plan.restore)),
        keepalive: None,
        usb: (m.vid, m.pid),
        prefer_native: plan.prefer_native,
        path: String::new(),
    };
    (f, st)
}

fn composite(f: Found) -> CompositeBackend {
    let mut native = NativeBackend::new();
    native.disable_scan();
    native.add_found(f);
    let mut b = CompositeBackend::new(Box::new(FakeOpenRgb::new()), native);
    b.poll(Instant::now());
    b
}

#[test]
fn one_color_fallback_gives_way_to_openrgb() {
    let (f, st) = found_at_1532(Fw::ViaMatrix);
    let mut b = composite(f);
    let keys: Vec<&str> = b.devices().iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["openrgb:kb"]);
    b.shutdown();
    let s = st.lock().unwrap();
    assert_eq!((s.mode, s.hsv), (7, (10, 20, 200)), "never activated, so never changed");
}

#[test]
fn per_key_driver_replaces_openrgb_entry() {
    let (f, st) = found_at_1532(Fw::Vial { direct: true });
    let mut b = composite(f);
    let keys: Vec<&str> = b.devices().iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["native:vial-15320203"]);
    let mut rgb = vec![0u8; N_LEDS * 3];
    rgb[3..6].copy_from_slice(&[255, 255, 255]);
    b.update_leds(0, &rgb).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(st.lock().unwrap().leds[1], [0, 0, 180]);
    assert_eq!(st.lock().unwrap().mode, 1);
    b.shutdown();
    assert_eq!(st.lock().unwrap().mode, 7, "own effect back after shutdown");
}
