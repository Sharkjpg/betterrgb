//! Open-source QMK-family keyboards, driven over QMK's raw HID interface (usage page 0xFF60,
//! usage 0x61). The protocol is picked by probing the keyboard, not from a VID/PID list, so any
//! keyboard running one of these firmwares works without configuration:
//!
//! * **VialRGB** (Vial firmware with `VIALRGB_ENABLE`): per-key direct mode, with the LED
//!   positions the firmware reports.
//! * **QMK OpenRGB protocol** revisions D and E (the QMK-OpenRGB firmware fork): per-key direct
//!   mode. OpenRGB itself only drives these after the VID/PID is added to its settings by hand.
//! * **VIA lighting** (stock QMK with VIA, e.g. Keychron, and Vial without VialRGB): one color
//!   for the whole keyboard, set through the effect/color/brightness values VIA exposes. If
//!   OpenRGB also detects the keyboard (with a real per-key driver), OpenRGB wins.
//!
//! Nothing is written to the keyboard's EEPROM: every command used is a RAM-only setter
//! (`*_noeeprom` in the firmware). The keyboard's own effect is put back when BetterRGB lets
//! go of it, and unplugging it restores the saved effect anyway.

pub mod qmk_openrgb;
pub mod via;
pub mod vialrgb;

use super::{FeatureSink, FrameEncoder};
use crate::model::{Bus, DeviceInfo, DeviceKind, Zone, ZoneShape};
use std::time::{Duration, Instant};

pub const USAGE_PAGE: u16 = 0xFF60;
pub const USAGE: u16 = 0x61;
const REPLY_TIMEOUT: Duration = Duration::from_millis(150);
/// A full frame is several reports; 30 FPS keeps the raw HID endpoint mostly idle.
pub const DEFAULT_FPS: u32 = 30;
/// Placed in request bytes the firmware overwrites when it handles the request: an unchanged
/// echo means "not supported" (VIA echoes unknown lighting requests unchanged).
pub(crate) const SENTINEL: u8 = 0xA5;

/// QMK's raw HID endpoint: fixed-size output and input reports, report id 0.
pub trait RawHid: Send + 'static {
    /// Bytes per report without the report id (32 on stock QMK, 64 on QMK-OpenRGB builds).
    fn payload_len(&self) -> usize;
    /// Sends one report. `payload` is zero-padded to [`payload_len`](Self::payload_len).
    fn write(&mut self, payload: &[u8]) -> Result<(), String>;
    /// Reads one input report into `buf` (without report id). `Ok(false)` on timeout.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<bool, String>;
    /// Drops queued input reports (echoes of earlier writes).
    fn flush(&mut self) {}
}

/// Who the keyboard says it is (USB descriptor strings), for names and stable keys.
#[derive(Clone, Debug, Default)]
pub struct UsbMeta {
    pub vid: u16,
    pub pid: u16,
    pub product: String,
    pub manufacturer: String,
    pub path: String,
}

impl UsbMeta {
    fn name(&self) -> String {
        let p = self.product.trim();
        if p.is_empty() {
            format!("QMK keyboard {:04x}:{:04x}", self.vid, self.pid)
        } else {
            p.to_string()
        }
    }
}

/// What a protocol probe found: the device and how to drive it.
pub struct Plan {
    pub info: DeviceInfo,
    pub encoder: Box<dyn FrameEncoder>,
    /// Reports sent once, before the first frame (enter direct/solid mode).
    pub activate: Vec<Vec<u8>>,
    /// Reports sent when BetterRGB lets go (the keyboard's own effect, as it was).
    pub restore: Vec<Vec<u8>>,
    /// False when this is only a fallback that a per-key OpenRGB driver should replace.
    pub prefer_native: bool,
}

/// Sends a request and waits for its reply. `echo`: only accept a reply whose first byte is
/// the request's command byte. `Ok(None)` when nothing (matching) arrives in time.
pub fn request<H: RawHid + ?Sized>(hid: &mut H, req: &[u8], echo: bool) -> Result<Option<Vec<u8>>, String> {
    hid.flush();
    hid.write(req)?;
    let deadline = Instant::now() + REPLY_TIMEOUT;
    let n = hid.payload_len();
    let mut buf = vec![0u8; n];
    loop {
        let now = Instant::now();
        if now >= deadline || !hid.read(&mut buf, deadline - now)? {
            return Ok(None);
        }
        if !echo || buf[0] == req[0] {
            return Ok(Some(buf));
        }
    }
}

/// Finds out which protocol the keyboard speaks. `Err` = no usable answer (try again later),
/// `Ok(None)` = a definite "not a keyboard BetterRGB can drive".
pub fn detect<H: RawHid + ?Sized>(hid: &mut H, meta: &UsbMeta) -> Result<Option<Plan>, String> {
    // Both VIA and the QMK OpenRGB protocol use command 0x01 for their protocol version. VIA
    // replies 01 <hi> <lo> (hi is 0), QMK OpenRGB replies 01 <revision>.
    let r = request(hid, &[0x01], false)?.ok_or("no reply to the protocol version request")?;
    if r[1] != 0 {
        return match r[1] {
            qmk_openrgb::REV_D | qmk_openrgb::REV_E => qmk_openrgb::detect(hid, meta, r[1]),
            rev => {
                crate::log::info(&format!(
                    "{}: QMK OpenRGB protocol revision 0x{rev:02x} is not supported (D and E are)",
                    meta.name()
                ));
                Ok(None)
            }
        };
    }
    if r[0] != 0x01 {
        return Ok(None);
    }
    if let Some(p) = vialrgb::detect(hid, meta)? {
        return Ok(Some(p));
    }
    via::detect(hid, meta)
}

/// Sends `activate` before the first frame, splits frames into reports, and sends `restore`
/// when dropped (the writer thread ends when the device is released).
pub struct RawSink<H: RawHid> {
    hid: H,
    activate: Vec<Vec<u8>>,
    restore: Vec<Vec<u8>>,
    active: bool,
}

impl<H: RawHid> RawSink<H> {
    pub fn new(hid: H, activate: Vec<Vec<u8>>, restore: Vec<Vec<u8>>) -> Self {
        RawSink { hid, activate, restore, active: false }
    }
}

impl<H: RawHid> FeatureSink for RawSink<H> {
    fn set_feature(&mut self, frame: &[u8]) -> Result<(), String> {
        if !self.active {
            for p in &self.activate {
                self.hid.write(p)?;
            }
            self.active = true;
        }
        let n = self.hid.payload_len();
        for pkt in frame.chunks(n) {
            self.hid.write(pkt)?;
        }
        Ok(())
    }
}

impl<H: RawHid> Drop for RawSink<H> {
    fn drop(&mut self) {
        if self.active {
            for p in &self.restore {
                if self.hid.write(p).is_err() {
                    break;
                }
            }
        }
    }
}

/// RGB to QMK's HSV (hue 0..=255 for a full turn), the inverse of QMK's `hsv_to_rgb`.
pub fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (ri, gi, bi) = (r as i32, g as i32, b as i32);
    let max = ri.max(gi).max(bi);
    let min = ri.min(gi).min(bi);
    let delta = max - min;
    if max == 0 || delta == 0 {
        return (0, 0, max as u8);
    }
    let s = (delta * 255 + max / 2) / max;
    let h = if max == ri {
        43 * (gi - bi) / delta
    } else if max == gi {
        85 + 43 * (bi - ri) / delta
    } else {
        171 + 43 * (ri - gi) / delta
    };
    (h.rem_euclid(256) as u8, s.min(255) as u8, max as u8)
}

/// Scales a 0..=255 value into 0..=`max` (the firmware's brightness limit), so full white
/// reaches the limit instead of being clipped flat at it.
pub fn scale(v: u8, max: u8) -> u8 {
    ((v as u16 * max as u16 + 127) / 255) as u8
}

/// QMK LED coordinates (x 0..=224, y 0..=64 across the board) to zone units of about 14 per key
/// pitch, like OpenRGB matrices. The key pitch on each axis is estimated from the key LEDs
/// (QMK stretches both axes to the full range, so x and y pitches differ).
/// `points[i] = (x, y, flags)`; flag 0x02 = underglow, which does not count as a key.
pub fn layout_points(points: &[(u8, u8, u8)]) -> Vec<[f32; 2]> {
    let keys: Vec<(u8, u8)> = points.iter().filter(|p| p.2 & 0x02 == 0).map(|p| (p.0, p.1)).collect();
    let keys = if keys.len() >= 4 { keys } else { points.iter().map(|p| (p.0, p.1)).collect() };
    let median = |mut v: Vec<f32>| -> Option<f32> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        Some(v[v.len() / 2])
    };
    // x pitch: gaps between neighbouring keys of the same row.
    let mut gaps = Vec::new();
    let mut rows: Vec<u8> = keys.iter().map(|k| k.1).collect();
    rows.sort_unstable();
    rows.dedup();
    for &y in &rows {
        let mut xs: Vec<u8> = keys.iter().filter(|k| k.1 == y).map(|k| k.0).collect();
        xs.sort_unstable();
        gaps.extend(xs.windows(2).map(|w| (w[1] - w[0]) as f32).filter(|&g| g > 3.0));
    }
    let px = median(gaps).filter(|p| (6.0..=40.0).contains(p)).unwrap_or(16.0);
    let ygaps = rows.windows(2).map(|w| (w[1] - w[0]) as f32).filter(|&g| g > 3.0).collect();
    let py = median(ygaps).filter(|p| (6.0..=40.0).contains(p)).unwrap_or(12.8);
    let (sx, sy) = (14.0 / px, 14.0 / py);
    points.iter().map(|p| [p.0 as f32 * sx, p.1 as f32 * sy]).collect()
}

/// A keyboard with per-key LEDs at the given QMK positions.
pub(crate) fn per_key_info(key: String, name: String, vendor: String, location: String, pts: &[(u8, u8, u8)]) -> DeviceInfo {
    let points = layout_points(pts);
    let zone = Zone { name: "Keyboard".into(), shape: ZoneShape::Positions { points }, start: 0, count: pts.len() };
    let mut d = DeviceInfo::new(key, name, DeviceKind::Keyboard, Bus::Usb, vec![zone]);
    d.vendor = vendor;
    d.location = location;
    d.default_fps = Some(if pts.len() > 150 { 20 } else { DEFAULT_FPS });
    d
}

/// A keyboard lit in one color.
pub(crate) fn single_color_info(key: String, name: String, vendor: String, location: String) -> DeviceInfo {
    let zone = Zone { name: "Whole keyboard".into(), shape: ZoneShape::Single, start: 0, count: 1 };
    let mut d = DeviceInfo::new(key, name, DeviceKind::Keyboard, Bus::Usb, vec![zone]);
    d.vendor = vendor;
    d.location = location;
    d.default_fps = Some(DEFAULT_FPS);
    d
}

/// Zero-padded report of `len` bytes.
pub(crate) fn packet(len: usize, bytes: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; len];
    p[..bytes.len()].copy_from_slice(bytes);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_matches_qmk_hue_scale() {
        assert_eq!(rgb_to_hsv(255, 0, 0), (0, 255, 255));
        assert_eq!(rgb_to_hsv(0, 255, 0), (85, 255, 255));
        assert_eq!(rgb_to_hsv(0, 0, 255), (171, 255, 255));
        assert_eq!(rgb_to_hsv(255, 0, 255).0, 213);
        assert_eq!(rgb_to_hsv(0, 0, 0), (0, 0, 0));
        assert_eq!(rgb_to_hsv(128, 128, 128), (0, 0, 128));
        assert_eq!(scale(255, 120), 120);
        assert_eq!(scale(0, 120), 0);
    }

    #[test]
    fn layout_uses_key_pitch_per_axis() {
        // 4 rows x 12 keys, QMK spreads them over 224 x 64: x pitch ~20.4, y pitch ~21.3.
        let mut pts = Vec::new();
        for r in 0..4u32 {
            for c in 0..12u32 {
                pts.push(((c * 224 / 11) as u8, (r * 64 / 3) as u8, 4u8));
            }
        }
        pts.push((112, 32, 2)); // underglow LED in the middle
        let p = layout_points(&pts);
        let dx = p[1][0] - p[0][0];
        let dy = p[12][1] - p[0][1];
        assert!((dx - 14.0).abs() < 1.5, "x pitch {dx}");
        assert!((dy - 14.0).abs() < 1.5, "y pitch {dy}");
        assert_eq!(p.len(), 49);
    }
}
