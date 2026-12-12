//! Redragon K686 Pro ("Eisa Pro") keyboard, Sinowealth USB 258a:010c.
//!
//! Protocol (matches OpenRGB's `SinowealthKeyboard10c` driver, checked on a real K686 Pro):
//! * Vendor collection: usage page 0xFF00, usage 1, interface 1, feature report 0x06 of
//!   520 bytes (report id included).
//! * Model query: send feature `06 82 01 00 01 00 06 ...`, read feature 0x06; byte 13 is the
//!   model id. 0x20 (and 0x05) = K686 Pro. Other 010C keyboards use other layouts and are
//!   left alone.
//! * Direct frame: `06 08 00 00 01 00 7A 01`, then R,G,B per hardware LED index from byte 8.
//!   The keyboard falls back to its own effect when no frame arrives for about a second, so
//!   the driver repeats the last frame every 500 ms.
//!
//! Key positions and hardware LED indices come from the manufacturer's software
//! (`Dev/kb/KB.ini` of "Redragon K686-RGB-PRO", rectangles in pixels at ~36 px per key).

use super::FrameEncoder;
use crate::model::{Bus, DeviceInfo, DeviceKind, Zone, ZoneShape};

/// Device key of the first K686 Pro (later ones get `#2`, `#3`...).
pub const KEY: &str = "native:redragon-k686-pro";
pub const VID: u16 = 0x258A;
pub const PID: u16 = 0x010C;
pub const USAGE_PAGE: u16 = 0xFF00;
pub const REPORT_ID: u8 = 0x06;
pub const REPORT_LEN: usize = 520;
/// Hardware LED slots addressed by one frame (0x7A).
pub const HW_SLOTS: usize = 0x7A;
// One frame must fit in the report.
const _: () = assert!(8 + HW_SLOTS * 3 <= REPORT_LEN);
/// Feature report that asks the keyboard for its model id.
pub const QUERY: [u8; 7] = [0x06, 0x82, 0x01, 0x00, 0x01, 0x00, 0x06];
const FRAME_HEADER: [u8; 8] = [0x06, 0x08, 0x00, 0x00, 0x01, 0x00, 0x7A, 0x01];
/// Local units per manufacturer pixel: one key pitch (36 px) = 14 units, like OpenRGB matrices.
const UNITS_PER_PX: f32 = 14.0 / 36.0;
/// A frame takes ~11.5 ms on the wire (measured), so 30 FPS keeps the USB link mostly idle.
pub const DEFAULT_FPS: u32 = 30;

/// (key, center x px, center y px, hardware LED index), in the order the manufacturer lists them.
pub const KEYS: &[(&str, f32, f32, u8)] = &[
    ("Esc", 45.5, 46.5, 0),
    ("F1", 91.5, 46.5, 6),
    ("F2", 128.5, 46.5, 12),
    ("F3", 164.5, 46.5, 18),
    ("F4", 200.5, 46.5, 24),
    ("F5", 246.5, 46.5, 30),
    ("F6", 282.5, 46.5, 36),
    ("F7", 319.5, 46.5, 42),
    ("F8", 355.5, 46.5, 48),
    ("F9", 400.5, 46.5, 54),
    ("F10", 436.5, 46.5, 60),
    ("F11", 473.5, 46.5, 66),
    ("F12", 509.5, 46.5, 72),
    ("`", 46.5, 92.5, 1),
    ("1", 82.5, 92.5, 7),
    ("2", 118.5, 92.5, 13),
    ("3", 154.5, 92.5, 19),
    ("4", 191.5, 92.5, 25),
    ("5", 227.5, 92.5, 31),
    ("6", 264.5, 92.5, 37),
    ("7", 300.5, 92.5, 43),
    ("8", 336.5, 92.5, 49),
    ("9", 373.5, 92.5, 55),
    ("0", 409.5, 92.5, 61),
    ("-", 445.5, 92.5, 67),
    ("=", 482.5, 92.5, 73),
    ("Backspace", 536.0, 92.5, 79),
    ("Insert", 608.5, 46.5, 90),
    ("PgDn", 680.5, 46.5, 102),
    ("NumLock", 608.5, 92.5, 91),
    ("Num /", 644.5, 92.5, 97),
    ("Num*", 681.5, 92.5, 103),
    ("Num-", 717.5, 92.5, 109),
    ("Tab", 55.5, 128.5, 2),
    ("Q", 100.5, 128.5, 8),
    ("W", 136.5, 128.5, 14),
    ("E", 172.5, 128.5, 20),
    ("R", 209.5, 128.5, 26),
    ("T", 246.5, 128.5, 32),
    ("Y", 282.5, 128.5, 38),
    ("U", 318.5, 128.5, 44),
    ("I", 355.5, 128.5, 50),
    ("O", 391.5, 128.5, 56),
    ("P", 428.5, 128.5, 62),
    ("[", 464.5, 128.5, 68),
    ("]", 500.5, 128.5, 74),
    ("\\", 546.5, 128.5, 80),
    ("PgUp", 644.5, 46.5, 96),
    ("RAlt", 410.5, 236.5, 53),
    ("Num7", 608.5, 128.5, 92),
    ("Num8", 644.5, 128.5, 98),
    ("Num9", 680.5, 128.5, 104),
    ("Num+", 717.5, 147.0, 110),
    ("CapsLock", 60.5, 164.5, 3),
    ("A", 109.5, 164.5, 9),
    ("S", 146.5, 164.5, 15),
    ("D", 182.5, 164.5, 21),
    ("F", 218.5, 164.5, 27),
    ("G", 255.5, 164.5, 33),
    ("H", 291.5, 164.5, 39),
    ("J", 327.5, 164.5, 45),
    ("K", 364.5, 164.5, 51),
    ("L", 400.5, 164.5, 57),
    (";", 437.5, 164.5, 63),
    ("'", 473.5, 164.5, 69),
    ("Enter", 531.5, 164.5, 81),
    ("Num4", 608.5, 164.5, 93),
    ("Num5", 644.5, 164.5, 99),
    ("Num6", 681.5, 164.5, 105),
    ("LShift", 69.5, 201.5, 4),
    ("Z", 127.5, 201.5, 10),
    ("X", 164.5, 201.5, 16),
    ("C", 200.5, 201.5, 22),
    ("V", 236.5, 201.5, 28),
    ("B", 272.5, 201.5, 34),
    ("N", 309.5, 201.5, 40),
    ("M", 345.5, 201.5, 46),
    (",", 382.5, 201.5, 52),
    (".", 418.5, 201.5, 58),
    ("/", 454.5, 201.5, 64),
    ("RShift", 504.5, 201.5, 82),
    ("Up", 564.5, 208.5, 88),
    ("Num1", 608.5, 201.5, 94),
    ("Num2", 644.5, 201.5, 100),
    ("Num3", 681.5, 201.5, 106),
    ("LCtrl", 50.5, 237.5, 5),
    ("LWin", 96.5, 237.5, 11),
    ("LAlt", 141.5, 237.5, 17),
    ("Space", 278.0, 236.5, 35),
    ("FN", 446.5, 236.5, 59),
    ("RCtrl", 483.5, 236.5, 65),
    ("Left", 528.5, 244.5, 83),
    ("Down", 564.5, 244.5, 89),
    ("Right", 599.5, 244.5, 95),
    ("Num0", 645.5, 237.5, 101),
    ("Num .", 681.5, 237.5, 107),
    ("Enter", 717.5, 219.5, 112),
    ("Delete", 555.5, 46.5, 78),
    ("Knob", 717.5, 46.5, 108),
];

/// Model ids (byte 13 of the query reply) that are a K686 Pro.
pub fn is_k686(model_id: u8) -> bool {
    matches!(model_id, 0x20 | 0x05)
}

/// The keyboard as BetterRGB sees it: one zone with exact key positions, LEDs in [`KEYS`] order.
/// `ordinal` (1, 2, ...) keeps the key stable when the keyboard moves to another USB port;
/// `location` is the HID path, for display.
pub fn device_info(ordinal: usize, location: &str) -> DeviceInfo {
    let points = KEYS.iter().map(|k| [k.1 * UNITS_PER_PX, k.2 * UNITS_PER_PX]).collect();
    let zone = Zone { name: "Keyboard".into(), shape: ZoneShape::Positions { points }, start: 0, count: KEYS.len() };
    let key = if ordinal <= 1 { KEY.to_string() } else { format!("{KEY}#{ordinal}") };
    let mut d = DeviceInfo::new(key, "Redragon K686 Pro", DeviceKind::Keyboard, Bus::Usb, vec![zone]);
    d.vendor = "Redragon".into();
    d.location = format!("HID (native): {location}");
    d.default_fps = Some(DEFAULT_FPS);
    d
}

/// Builds the direct-mode feature report from packed RGB in [`KEYS`] order.
pub fn frame_report(rgb: &[u8], out: &mut [u8; REPORT_LEN]) {
    out.fill(0);
    out[..FRAME_HEADER.len()].copy_from_slice(&FRAME_HEADER);
    for (k, c) in KEYS.iter().zip(rgb.chunks_exact(3)) {
        let o = 8 + k.3 as usize * 3;
        out[o..o + 3].copy_from_slice(c);
    }
}

/// [`frame_report`] for the native backend's writer thread.
pub struct Encoder;

impl FrameEncoder for Encoder {
    fn encode(&mut self, rgb: &[u8], out: &mut Vec<u8>) {
        out.resize(REPORT_LEN, 0);
        let report: &mut [u8; REPORT_LEN] = out.as_mut_slice().try_into().expect("REPORT_LEN bytes");
        frame_report(rgb, report);
    }
}

/// Model id from a query reply, if the reply looks like one.
pub fn model_from_reply(reply: &[u8]) -> Option<u8> {
    (reply.len() > 13 && reply[0] == REPORT_ID && reply[1] == 0x82).then(|| reply[13])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_consistent() {
        assert_eq!(KEYS.len(), 99);
        let mut idx: Vec<u8> = KEYS.iter().map(|k| k.3).collect();
        idx.sort();
        idx.dedup();
        assert_eq!(idx.len(), KEYS.len(), "hardware indices are unique");
        assert!((*idx.last().unwrap() as usize) < HW_SLOTS);
        let d = device_info(1, "x");
        assert_eq!(d.key, "native:redragon-k686-pro");
        assert_eq!(device_info(2, "y").key, "native:redragon-k686-pro#2");
        assert_eq!(d.led_count, 99);
        assert_eq!(d.default_fps(), DEFAULT_FPS);
    }

    #[test]
    fn frame_puts_each_key_at_its_hardware_slot() {
        let mut rgb = vec![0u8; KEYS.len() * 3];
        // Esc (first key, hw 0) red, Enter on the numpad (hw 112) blue.
        rgb[0] = 255;
        let np_enter = KEYS.iter().position(|k| k.3 == 112).unwrap();
        rgb[np_enter * 3 + 2] = 200;
        let mut out = [0u8; REPORT_LEN];
        frame_report(&rgb, &mut out);
        assert_eq!(&out[..8], &[0x06, 0x08, 0, 0, 0x01, 0, 0x7A, 0x01]);
        assert_eq!(&out[8..11], &[255, 0, 0]);
        assert_eq!(&out[8 + 112 * 3..8 + 112 * 3 + 3], &[0, 0, 200]);
        assert_eq!(out.iter().filter(|&&b| b != 0).count(), 8 - 3 + 2, "only the header and two keys are set");
    }

    #[test]
    fn reply_parsing() {
        // Captured from the real keyboard: 06 82 01 00 01 00 06 00 03 00 00 00 01 20 ...
        let mut r = [0u8; 32];
        r[..14].copy_from_slice(&[0x06, 0x82, 0x01, 0x00, 0x01, 0x00, 0x06, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x20]);
        assert_eq!(model_from_reply(&r), Some(0x20));
        assert!(is_k686(0x20));
        assert!(!is_k686(0xA4), "AULA F99 shares the PID but not the layout");
        assert_eq!(model_from_reply(&[0u8; 32]), None);
    }
}
