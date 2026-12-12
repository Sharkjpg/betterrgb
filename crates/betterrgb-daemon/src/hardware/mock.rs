//! Virtual hardware for development, tests, demos and benchmarks: no LEDs required.
//!
//! The `default` profile simulates a typical build: three front fans, a top LED strip, a GPU
//! light bar on SMBus and a keyboard. The `bench500` profile scales the same rig up to exactly
//! 500 LEDs for the resource benchmark.

use super::{BackendStatus, HardwareBackend, HwError, PollResult};
use crate::model::{Bus, DeviceInfo, DeviceKind, Zone, ZoneShape};
use std::time::Instant;

pub struct MockBackend {
    profile: String,
    devices: Vec<DeviceInfo>,
    frames: Vec<Vec<u8>>,
    writes: Vec<u64>,
    started: bool,
}

fn ring(name: &str, n: usize) -> Zone {
    Zone { name: name.into(), shape: ZoneShape::Ring, start: 0, count: n }
}

fn linear(name: &str, n: usize) -> Zone {
    Zone { name: name.into(), shape: ZoneShape::Linear, start: 0, count: n }
}

/// Keyboard matrix: `rows` x `cols`, with a few gaps like a real ANSI board when `gaps`.
fn keyboard(rows: u32, cols: u32, gaps: bool) -> Zone {
    let mut map = Vec::with_capacity((rows * cols) as usize);
    let mut n = 0u32;
    for r in 0..rows {
        for c in 0..cols {
            // Gaps between F-key groups, around the arrow cluster, etc.
            let gap = gaps
                && ((r == 0 && (c == 1 || c == 6 || c == 11 || c == 16))
                    || (r >= 2 && r <= 3 && (c == 15 || c == 16 || c == 17) && r != 3)
                    || (r == 4 && (c == 15 || c == 17))
                    || (r == 5 && (c >= 4 && c <= 8 && c != 6)));
            if gap {
                map.push(u32::MAX);
            } else {
                map.push(n);
                n += 1;
            }
        }
    }
    Zone { name: "Keys".into(), shape: ZoneShape::Matrix { width: cols, height: rows, map }, start: 0, count: n as usize }
}

fn dev(key: &str, name: &str, vendor: &str, kind: DeviceKind, bus: Bus, location: &str, zone: Zone) -> DeviceInfo {
    let mut d = DeviceInfo::new(format!("mock:{key}"), name, kind, bus, vec![zone]);
    d.vendor = vendor.into();
    d.location = location.into();
    d
}

/// Builds the simulated rig. `fan_leds`, `strip_leds`, `gpu_leds`, keyboard grid, optional extra strip.
fn rig(fan_leds: usize, strip_leds: usize, gpu_leds: usize, kb: (u32, u32, bool), extra: usize) -> Vec<DeviceInfo> {
    let mut v = Vec::new();
    for i in 1..=3 {
        v.push(dev(
            &format!("front-fan-{i}"),
            &format!("Front Fan {i}"),
            "Mock ARGB",
            DeviceKind::Fan,
            Bus::Usb,
            &format!("HID: mock-argb-hub, channel {i}"),
            ring("Fan Ring", fan_leds),
        ));
    }
    v.push(dev("top-strip", "Top LED Strip", "Mock ARGB", DeviceKind::LedStrip, Bus::Usb, "HID: mock-argb-hub, channel 4", linear("Strip", strip_leds)));
    v.push(dev("gpu-bar", "GPU Light Bar", "Mock GPU", DeviceKind::Gpu, Bus::Smbus, "I2C: /dev/i2c-mock, address 0x49", linear("Logo Bar", gpu_leds)));
    v.push(dev("keyboard", "Keyboard", "Mock Keys", DeviceKind::Keyboard, Bus::Usb, "HID: mock-keyboard", keyboard(kb.0, kb.1, kb.2)));
    if extra > 0 {
        v.push(dev("rear-strip", "Rear LED Strip", "Mock ARGB", DeviceKind::LedStrip, Bus::Usb, "HID: mock-argb-hub, channel 5", linear("Strip", extra)));
    }
    v
}

/// An ARGB hub like the 16-channel controllers OpenRGB exposes: one device, one linear zone
/// per channel (fans included), some channels empty. Plus a GPU.
fn hub_rig() -> Vec<DeviceInfo> {
    let mut zones = Vec::new();
    let mut start = 0;
    for (name, n) in [("Channel A1", 8), ("Channel A2", 8), ("Channel A3", 8), ("Channel A4", 0), ("Channel A8", 38), ("Channel B1", 40), ("Channel B2", 40)] {
        zones.push(Zone { name: name.into(), shape: ZoneShape::Linear, start, count: n });
        start += n;
    }
    let mut hub = DeviceInfo::new("mock:argb-hub", "ARGB Hub", DeviceKind::LedStrip, Bus::Usb, zones);
    hub.vendor = "Mock ARGB".into();
    hub.location = "HID: mock-argb-hub".into();
    vec![hub, dev("gpu-bar", "GPU Light Bar", "Mock GPU", DeviceKind::Gpu, Bus::Smbus, "I2C: /dev/i2c-mock, address 0x49", linear("Logo Bar", 22))]
}

pub const PROFILES: &[&str] = &["default", "bench500", "hub"];

impl MockBackend {
    pub fn new(profile: &str) -> Result<Self, HwError> {
        let devices = match profile {
            // 3x16 + 60 + 22 + 95 keys = 225 LEDs
            "default" => rig(16, 60, 22, (6, 18, true), 0),
            // 3x24 + 144 + 36 + 126 keys + 122 rear = 500 LEDs
            "bench500" => rig(24, 144, 36, (6, 21, false), 122),
            // 3x8 fans + 38 + 40 + 40 strips on one hub = 142, + 22 GPU = 164 LEDs
            "hub" => hub_rig(),
            other => return Err(HwError(format!("unknown mock profile '{other}' (available: {PROFILES:?})"))),
        };
        let frames = devices.iter().map(|d| vec![0u8; d.led_count * 3]).collect();
        let writes = vec![0; devices.len()];
        Ok(MockBackend { profile: profile.into(), devices, frames, writes, started: false })
    }

    pub fn total_leds(&self) -> usize {
        self.devices.iter().map(|d| d.led_count).sum()
    }

    pub fn write_counts(&self) -> &[u64] {
        &self.writes
    }
}

impl HardwareBackend for MockBackend {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn poll(&mut self, _now: Instant) -> PollResult {
        if !self.started {
            self.started = true;
            return PollResult::DevicesChanged;
        }
        PollResult::Idle
    }

    fn status(&self) -> BackendStatus {
        BackendStatus::Connected {
            detail: format!("Mock hardware ({} profile, {} devices, {} LEDs)", self.profile, self.devices.len(), self.total_leds()),
        }
    }

    fn devices(&self) -> &[DeviceInfo] {
        if self.started {
            &self.devices
        } else {
            &[]
        }
    }

    fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError> {
        let f = self.frames.get_mut(device).ok_or_else(|| HwError(format!("no mock device {device}")))?;
        if rgb.len() != f.len() {
            return Err(HwError(format!("expected {} bytes, got {}", f.len(), rgb.len())));
        }
        f.copy_from_slice(rgb);
        self.writes[device] += 1;
        Ok(())
    }

    fn last_frame(&self, device: usize) -> Option<&[u8]> {
        self.frames.get(device).map(|v| v.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_have_expected_led_counts() {
        let m = MockBackend::new("default").unwrap();
        assert_eq!(m.devices.len(), 6);
        assert_eq!(m.total_leds(), 3 * 16 + 60 + 22 + 95);
        let b = MockBackend::new("bench500").unwrap();
        assert_eq!(b.total_leds(), 500);
        assert!(MockBackend::new("nope").is_err());
    }

    #[test]
    fn matrix_maps_are_consistent() {
        let m = MockBackend::new("default").unwrap();
        let kb = m.devices.iter().find(|d| d.kind == DeviceKind::Keyboard).unwrap();
        if let ZoneShape::Matrix { width, height, map } = &kb.zones[0].shape {
            assert_eq!(map.len(), (*width * *height) as usize);
            let mut ids: Vec<u32> = map.iter().copied().filter(|&x| x != u32::MAX).collect();
            ids.sort();
            assert_eq!(ids, (0..kb.led_count as u32).collect::<Vec<_>>());
        } else {
            panic!("keyboard should be a matrix");
        }
    }
}
