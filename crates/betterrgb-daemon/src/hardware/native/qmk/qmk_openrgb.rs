//! The QMK OpenRGB protocol (QMK-OpenRGB firmware fork), revisions D (0x0D) and E (0x0E), as
//! OpenRGB's `QMKOpenRGBRevDController` speaks it. Offsets below are without the report id.
//! * `01` -> `01 <revision>`
//! * `03` device info -> total LEDs, total incl. empty matrix slots, name NUL, vendor NUL
//! * `04` mode info -> mode, speed, h, s, v
//! * `05 <start> <count>` LED info -> 7-byte records from byte 1: x, y, flags, r, g, b, keycode
//!   (flags 25 = no LED at this index)
//! * `06` enabled modes -> mode ids from byte 1, 0-terminated (1 = OpenRGB direct)
//! * `07 h s v mode speed save` set mode (save 0 = RAM only)
//! * `09 <count> (index r g b)*count` direct colors, at most 15 LEDs in a 64-byte report.

use super::{packet, per_key_info, request, Plan, RawHid, UsbMeta};
use crate::hardware::native::FrameEncoder;

pub const REV_D: u8 = 0x0D;
pub const REV_E: u8 = 0x0E;
const GET_DEVICE_INFO: u8 = 3;
const GET_MODE_INFO: u8 = 4;
const GET_LED_INFO: u8 = 5;
const GET_ENABLED_MODES: u8 = 6;
const SET_MODE: u8 = 7;
const DIRECT_MODE_SET_LEDS: u8 = 9;
const FAILURE: u8 = 25;
pub const MODE_DIRECT: u8 = 1;
const LED_RECORD: usize = 7;

fn ask<H: RawHid + ?Sized>(hid: &mut H, req: &[u8]) -> Result<Vec<u8>, String> {
    request(hid, req, false)?.ok_or_else(|| format!("no reply to QMK OpenRGB command {}", req[0]))
}

fn cstr(b: &[u8]) -> (String, &[u8]) {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let s = String::from_utf8_lossy(&b[..end]).trim().to_string();
    (s, b.get(end + 1..).unwrap_or(&[]))
}

pub fn detect<H: RawHid + ?Sized>(hid: &mut H, meta: &UsbMeta, rev: u8) -> Result<Option<Plan>, String> {
    let len = hid.payload_len();
    let info = ask(hid, &[GET_DEVICE_INFO])?;
    let total = info[1].max(info[2]) as usize;
    let (name, rest) = cstr(&info[3..]);
    let (vendor, _) = cstr(rest);
    let name = if name.is_empty() { meta.name() } else { name };
    let vendor = if vendor.is_empty() { meta.manufacturer.clone() } else { vendor };

    let modes = ask(hid, &[GET_ENABLED_MODES])?;
    if !modes[1..].iter().take_while(|&&m| m != 0).any(|&m| m == MODE_DIRECT) {
        crate::log::info(&format!("{name}: QMK OpenRGB firmware without the OpenRGB direct mode; not driving it"));
        return Ok(None);
    }
    let m = ask(hid, &[GET_MODE_INFO])?;
    let (mode, speed, h, s, v) = (m[1], m[2], m[3], m[4], m[5]);

    // LEDs with their firmware index (matrix slots without an LED are skipped).
    let per_req = 8.min((len - 1) / LED_RECORD).max(1);
    let mut indices = Vec::new();
    let mut pts = Vec::new();
    let mut start = 0usize;
    while start < total {
        let count = per_req.min(total - start);
        let r = ask(hid, &[GET_LED_INFO, start as u8, count as u8])?;
        for k in 0..count {
            let b = k * LED_RECORD;
            if r[b + 3] != FAILURE {
                indices.push((start + k) as u8);
                pts.push((r[b + 1], r[b + 2], r[b + 3]));
            }
        }
        start += count;
    }
    if indices.is_empty() {
        return Ok(None);
    }
    let key = format!("native:qmk-openrgb-{:04x}{:04x}", meta.vid, meta.pid);
    let location = format!("HID (native, QMK OpenRGB rev {:X}): {}", rev, meta.path);
    let info = per_key_info(key, name, vendor, location, &pts);
    let back = if mode == MODE_DIRECT { 2 } else { mode }; // 2 = solid color
    Ok(Some(Plan {
        info,
        encoder: Box::new(DirectEncoder { indices, len }),
        activate: vec![packet(len, &[SET_MODE, h, s, 255, MODE_DIRECT, speed, 0])],
        restore: vec![packet(len, &[SET_MODE, h, s, v, back, speed, 0])],
        prefer_native: true,
    }))
}

/// `09 <count> (index r g b)...` reports.
pub struct DirectEncoder {
    pub indices: Vec<u8>,
    pub len: usize,
}

impl DirectEncoder {
    pub fn per_packet(&self) -> usize {
        ((self.len - 2) / 4).min(15)
    }
}

impl FrameEncoder for DirectEncoder {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>) {
        out.clear();
        let per = self.per_packet();
        let n = self.indices.len().min(rgb.len() / 3);
        for (chunk_no, chunk) in self.indices[..n].chunks(per).enumerate() {
            let start = out.len();
            out.resize(start + self.len, 0);
            let p = &mut out[start..];
            p[0] = DIRECT_MODE_SET_LEDS;
            p[1] = chunk.len() as u8;
            for (i, &idx) in chunk.iter().enumerate() {
                let led = chunk_no * per + i;
                p[2 + i * 4] = idx;
                p[3 + i * 4..6 + i * 4].copy_from_slice(&rgb[led * 3..led * 3 + 3]);
            }
        }
    }
}
