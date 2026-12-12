//! VIA lighting on stock QMK (any keyboard with VIA enabled, e.g. Keychron) and on Vial builds
//! without VialRGB. VIA cannot set single keys, so the whole keyboard shows one color: the
//! solid-color effect, with the color and brightness updated per frame.
//!
//! Two dialects (offsets without the report id; `07` = set, `08` = get, RAM only, `09` would
//! save to EEPROM and is never sent):
//! * VIA protocol 12+ (channels): `07 <channel> <value id> <data>`, channel 3 = RGB Matrix,
//!   2 = RGBLight; value ids 1 brightness, 2 effect, 4 color (h, s).
//! * Older VIA / Vial: `07 <value id> <data>`, value ids 0x80 brightness, 0x81 effect,
//!   0x83 color (h, s), routed to RGBLight or RGB Matrix, whichever the firmware has.
//!
//! Effect 1 is "solid color" in both RGB Matrix and RGBLight. The dialect is found by asking
//! for the current effect with a sentinel byte where the answer goes: the firmware only
//! overwrites it if it handles that request.

use super::{packet, request, rgb_to_hsv, single_color_info, Plan, RawHid, UsbMeta, SENTINEL};
use crate::hardware::native::FrameEncoder;

const SET: u8 = 0x07;
const GET: u8 = 0x08;
const EFFECT_SOLID: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dialect {
    /// Protocol 12+: value ids behind a channel byte.
    Channel(u8),
    /// Protocol 11 and older (and Vial).
    Legacy,
}

impl Dialect {
    const RGB_MATRIX: Dialect = Dialect::Channel(3);
    const RGBLIGHT: Dialect = Dialect::Channel(2);

    fn ids(self) -> (u8, u8, u8) {
        match self {
            Dialect::Channel(_) => (1, 2, 4),
            Dialect::Legacy => (0x80, 0x81, 0x83),
        }
    }

    /// Request header up to and including the value id.
    fn header(self, cmd: u8, value: u8) -> Vec<u8> {
        match self {
            Dialect::Channel(ch) => vec![cmd, ch, value],
            Dialect::Legacy => vec![cmd, value],
        }
    }

    fn set(self, len: usize, value: u8, data: &[u8]) -> Vec<u8> {
        let mut h = self.header(SET, value);
        h.extend_from_slice(data);
        packet(len, &h)
    }

    /// Value bytes of a get, or None if the firmware did not handle it.
    fn get<H: RawHid + ?Sized>(self, hid: &mut H, value: u8, probe: bool) -> Result<Option<Vec<u8>>, String> {
        let mut req = self.header(GET, value);
        let at = req.len();
        req.extend_from_slice(&[SENTINEL, SENTINEL]);
        let Some(r) = request(hid, &req, false)? else { return Ok(None) };
        // 0xFF = id_unhandled (unknown channel); probes also need the sentinel overwritten.
        if r[0] != GET || r[1..at] != req[1..at] || (probe && r[at] == SENTINEL) {
            return Ok(None);
        }
        Ok(Some(r[at..].to_vec()))
    }
}

pub fn detect<H: RawHid + ?Sized>(hid: &mut H, meta: &UsbMeta) -> Result<Option<Plan>, String> {
    for d in [Dialect::RGB_MATRIX, Dialect::RGBLIGHT, Dialect::Legacy] {
        let (bright, effect, color) = d.ids();
        let Some(e) = d.get(hid, effect, true)? else { continue };
        let orig_effect = e[0];
        let c = d.get(hid, color, false)?.unwrap_or(vec![0, 0]);
        let b = d.get(hid, bright, false)?.unwrap_or(vec![255]);
        let len = hid.payload_len();
        let name = meta.name();
        let what = match d {
            Dialect::Channel(3) => "RGB Matrix",
            Dialect::Channel(_) => "RGBLight",
            Dialect::Legacy => "lighting",
        };
        let key = format!("native:via-{:04x}{:04x}", meta.vid, meta.pid);
        let location = format!("HID (native, VIA {what}, one color): {}", meta.path);
        let info = single_color_info(key, name, meta.manufacturer.clone(), location);
        // Back to the saved effect, color and brightness (in that order, so a disabled
        // effect stays disabled).
        let restore = vec![d.set(len, color, &[c[0], c[1]]), d.set(len, bright, &[b[0]]), d.set(len, effect, &[orig_effect])];
        return Ok(Some(Plan {
            info,
            encoder: Box::new(SolidEncoder { dialect: d, len }),
            activate: vec![d.set(len, effect, &[EFFECT_SOLID])],
            restore,
            prefer_native: false,
        }));
    }
    Ok(None)
}

/// Two reports per frame: color (h, s), then brightness (v).
pub struct SolidEncoder {
    pub dialect: Dialect,
    pub len: usize,
}

impl FrameEncoder for SolidEncoder {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>) {
        let (bright, _, color) = self.dialect.ids();
        let (h, s, v) = if rgb.len() >= 3 { rgb_to_hsv(rgb[0], rgb[1], rgb[2]) } else { (0, 0, 0) };
        out.clear();
        out.extend(self.dialect.set(self.len, color, &[h, s]));
        out.extend(self.dialect.set(self.len, bright, &[v]));
    }
}
