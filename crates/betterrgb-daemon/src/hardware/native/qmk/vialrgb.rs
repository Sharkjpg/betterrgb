//! VialRGB (vial-qmk `quantum/vialrgb.c`, protocol version 1).
//!
//! Requests are VIA lighting commands: `07` (set) / `08` (get), then a VialRGB sub-command,
//! arguments from byte 2. Little-endian 16-bit values.
//! * get info `08 40` -> protocol version (u16), max brightness
//! * get mode `08 41` -> effect id (u16), speed, h, s, v
//! * get supported `08 42 <gt u16>` -> effect ids > gt (u16 each), 0xFFFF padded
//! * get LED count `08 43` -> u16; get LED info `08 44 <idx u16>` -> x, y, flags, row, col
//! * set mode `07 41 <id u16> speed h s v`
//! * direct fastset `07 42 <first u16> <count> (h s v)*count`, at most 9 LEDs in 32 bytes.
//!   Colors are HSV; V is clamped by the firmware to its max brightness.

use super::{packet, per_key_info, request, rgb_to_hsv, scale, single_color_info, Plan, RawHid, UsbMeta, SENTINEL};
use crate::hardware::native::FrameEncoder;

const SET: u8 = 0x07;
const GET: u8 = 0x08;
const GET_INFO: u8 = 0x40;
const GET_MODE: u8 = 0x41;
const GET_SUPPORTED: u8 = 0x42;
const GET_NUMBER_LEDS: u8 = 0x43;
const GET_LED_INFO: u8 = 0x44;
const SET_MODE: u8 = 0x41;
const DIRECT_FASTSET: u8 = 0x42;
pub const EFFECT_DIRECT: u16 = 1;
pub const EFFECT_SOLID_COLOR: u16 = 2;
/// More LEDs than any keyboard has: a reply above this is garbage.
const MAX_LEDS: u16 = 1024;

fn get<H: RawHid + ?Sized>(hid: &mut H, args: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut req = vec![GET];
    req.extend_from_slice(args);
    Ok(request(hid, &req, true)?.filter(|r| r[1] == args[0]))
}

fn set_mode(len: usize, id: u16, speed: u8, h: u8, s: u8, v: u8) -> Vec<u8> {
    let [lo, hi] = id.to_le_bytes();
    packet(len, &[SET, SET_MODE, lo, hi, speed, h, s, v])
}

/// Effect ids the firmware offers (it may be built without direct mode).
fn supported<H: RawHid + ?Sized>(hid: &mut H) -> Result<Vec<u16>, String> {
    let mut out = Vec::new();
    let mut gt = 0u16;
    for _ in 0..64 {
        let [lo, hi] = gt.to_le_bytes();
        let Some(r) = get(hid, &[GET_SUPPORTED, lo, hi])? else { break };
        let ids: Vec<u16> = r[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&id| id != 0xFFFF && id > gt)
            .collect();
        match ids.last() {
            Some(&last) => {
                out.extend_from_slice(&ids);
                gt = last;
            }
            None => break,
        }
    }
    Ok(out)
}

pub fn detect<H: RawHid + ?Sized>(hid: &mut H, meta: &UsbMeta) -> Result<Option<Plan>, String> {
    let Some(info) = get(hid, &[GET_INFO, SENTINEL, SENTINEL, SENTINEL])? else { return Ok(None) };
    if info[2..5] == [SENTINEL; 3] || u16::from_le_bytes([info[2], info[3]]) != 1 {
        return Ok(None);
    }
    let max_v = if info[4] == 0 { 255 } else { info[4] };
    let len = hid.payload_len();
    let ids = supported(hid)?;
    let (mode, speed, h, s, v) = match get(hid, &[GET_MODE])? {
        Some(r) => (u16::from_le_bytes([r[2], r[3]]), r[4], r[5], r[6], r[7]),
        None => (EFFECT_SOLID_COLOR, 128, 0, 0, max_v),
    };
    // A keyboard left in direct mode (BetterRGB crashed) goes back to a plain color.
    let back = if mode == EFFECT_DIRECT { EFFECT_SOLID_COLOR } else { mode };
    let restore = vec![set_mode(len, back, speed, h, s, v)];
    let name = meta.name();
    let key_base = format!("native:vial-{:04x}{:04x}", meta.vid, meta.pid);
    let location = format!("HID (native, VialRGB): {}", meta.path);

    if ids.contains(&EFFECT_DIRECT) {
        let n = match get(hid, &[GET_NUMBER_LEDS])? {
            Some(r) => u16::from_le_bytes([r[2], r[3]]),
            None => 0,
        };
        if n > 0 && n <= MAX_LEDS {
            let mut pts = Vec::with_capacity(n as usize);
            for i in 0..n {
                let [lo, hi] = i.to_le_bytes();
                let r = get(hid, &[GET_LED_INFO, lo, hi])?.ok_or_else(|| format!("no reply for LED {i}"))?;
                pts.push((r[2], r[3], r[4]));
            }
            let info = per_key_info(key_base, name, meta.manufacturer.clone(), location, &pts);
            return Ok(Some(Plan {
                info,
                encoder: Box::new(DirectEncoder { leds: n as usize, max_v, len }),
                activate: vec![set_mode(len, EFFECT_DIRECT, speed, h, s, v)],
                restore,
                prefer_native: true,
            }));
        }
    }
    if ids.contains(&EFFECT_SOLID_COLOR) {
        crate::log::info(&format!("{name}: VialRGB without direct mode; driving it as one color"));
        let info = single_color_info(key_base, name, meta.manufacturer.clone(), location);
        return Ok(Some(Plan {
            info,
            encoder: Box::new(SolidEncoder { speed, max_v, len }),
            activate: Vec::new(),
            restore,
            prefer_native: false,
        }));
    }
    crate::log::info(&format!("{name}: VialRGB firmware offers neither direct nor solid color mode"));
    Ok(None)
}

/// Per-key frames: `07 42 <first> <count> HSV...` reports, 9 LEDs each in 32-byte reports.
pub struct DirectEncoder {
    pub leds: usize,
    pub max_v: u8,
    pub len: usize,
}

impl DirectEncoder {
    pub fn per_packet(&self) -> usize {
        (self.len - 5) / 3
    }
}

impl FrameEncoder for DirectEncoder {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>) {
        out.clear();
        let per = self.per_packet();
        let n = self.leds.min(rgb.len() / 3);
        let mut first = 0;
        while first < n {
            let count = per.min(n - first);
            let start = out.len();
            out.resize(start + self.len, 0);
            let p = &mut out[start..];
            let [lo, hi] = (first as u16).to_le_bytes();
            p[..5].copy_from_slice(&[SET, DIRECT_FASTSET, lo, hi, count as u8]);
            for i in 0..count {
                let c = &rgb[(first + i) * 3..(first + i) * 3 + 3];
                let (h, s, v) = rgb_to_hsv(c[0], c[1], c[2]);
                p[5 + i * 3..8 + i * 3].copy_from_slice(&[h, s, scale(v, self.max_v)]);
            }
            first += count;
        }
    }
}

/// One color through the solid-color effect (one report per frame).
pub struct SolidEncoder {
    pub speed: u8,
    pub max_v: u8,
    pub len: usize,
}

impl FrameEncoder for SolidEncoder {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>) {
        let (h, s, v) = if rgb.len() >= 3 { rgb_to_hsv(rgb[0], rgb[1], rgb[2]) } else { (0, 0, 0) };
        *out = set_mode(self.len, EFFECT_SOLID_COLOR, self.speed, h, s, scale(v, self.max_v));
    }
}
