//! The spatial 2D canvas (SignalRGB style).
//!
//! Every device gets a placement (center position, rotation, scale) on a canvas measured in
//! canvas units (default 1000 x 600). Each LED's position is derived from the device's
//! zone geometry (strip, ring, keyboard matrix...), transformed by the placement and
//! normalized to 0..1, which is the `(x, y)` presets receive. Effects therefore flow across
//! all devices as one picture.

use crate::model::{DeviceInfo, DeviceKind, ZoneShape};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Spacing between neighbouring LEDs in device-local units (before scale).
pub const LED_PITCH: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Center of the device on the canvas, in canvas units.
    pub x: f32,
    pub y: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    pub scale: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Placement { x: 500.0, y: 300.0, rotation: 0.0, scale: 1.0 }
    }
}

impl Placement {
    pub fn sanitized(mut self, canvas: &CanvasSize) -> Self {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.x = fin(self.x, canvas.width / 2.0).clamp(-canvas.width, canvas.width * 2.0);
        self.y = fin(self.y, canvas.height / 2.0).clamp(-canvas.height, canvas.height * 2.0);
        self.rotation = fin(self.rotation, 0.0).rem_euclid(360.0);
        self.scale = fin(self.scale, 1.0).clamp(0.1, 10.0);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasSize {
    pub width: f32,
    pub height: f32,
}

impl Default for CanvasSize {
    fn default() -> Self {
        CanvasSize { width: 1000.0, height: 600.0 }
    }
}

/// Device-local LED coordinates, centered on (0, 0), in local units.
pub fn local_led_positions(dev: &DeviceInfo) -> Vec<(f32, f32)> {
    let mut pts = vec![(0.0f32, 0.0f32); dev.led_count];
    // Zones are laid out top to bottom inside the device.
    let mut y_cursor = 0.0f32;
    for zone in &dev.zones {
        let n = zone.count;
        if n == 0 {
            continue;
        }
        let (zone_pts, h): (Vec<(f32, f32)>, f32) = match &zone.shape {
            ZoneShape::Single => (vec![(0.0, 0.0)], LED_PITCH),
            ZoneShape::Linear => ((0..n).map(|i| (i as f32 * LED_PITCH, 0.0)).collect(), LED_PITCH),
            ZoneShape::Ring => {
                let r = (n as f32 * LED_PITCH / std::f32::consts::TAU).max(LED_PITCH);
                let pts = (0..n)
                    .map(|i| {
                        // Start at 12 o'clock, clockwise.
                        let a = i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                        (r * a.cos(), r * a.sin())
                    })
                    .collect();
                (pts, 2.0 * r + LED_PITCH)
            }
            ZoneShape::Matrix { width, height, map } => {
                let mut pts = vec![(0.0, 0.0); n];
                for row in 0..*height {
                    for col in 0..*width {
                        let idx = map.get((row * width + col) as usize).copied().unwrap_or(u32::MAX);
                        if (idx as usize) < n {
                            pts[idx as usize] = (col as f32 * LED_PITCH * 1.4, row as f32 * LED_PITCH * 1.4);
                        }
                    }
                }
                (pts, *height as f32 * LED_PITCH * 1.4)
            }
        };
        // Center the zone horizontally, stack vertically.
        let (minx, maxx, miny) = zone_pts.iter().fold((f32::MAX, f32::MIN, f32::MAX), |(a, b, c), p| {
            (a.min(p.0), b.max(p.0), c.min(p.1))
        });
        let cx = (minx + maxx) / 2.0;
        for (i, p) in zone_pts.iter().enumerate() {
            let led = zone.start + if matches!(zone.shape, ZoneShape::Single) { 0 } else { i };
            if led < pts.len() {
                pts[led] = (p.0 - cx, p.1 - miny + y_cursor);
            }
        }
        if matches!(zone.shape, ZoneShape::Single) {
            for led in zone.start..(zone.start + n).min(pts.len()) {
                pts[led] = (0.0, y_cursor);
            }
        }
        y_cursor += h + LED_PITCH;
    }
    // Center the whole device on (0, 0).
    if !pts.is_empty() {
        let (mut minx, mut maxx, mut miny, mut maxy) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &pts {
            minx = minx.min(p.0);
            maxx = maxx.max(p.0);
            miny = miny.min(p.1);
            maxy = maxy.max(p.1);
        }
        let (cx, cy) = ((minx + maxx) / 2.0, (miny + maxy) / 2.0);
        for p in &mut pts {
            p.0 -= cx;
            p.1 -= cy;
        }
    }
    pts
}

/// Size of a device's local bounding box (for drawing it in the layout editor).
pub fn local_bounds(local: &[(f32, f32)]) -> (f32, f32) {
    let mut w: f32 = 0.0;
    let mut h: f32 = 0.0;
    for p in local {
        w = w.max(p.0.abs() * 2.0);
        h = h.max(p.1.abs() * 2.0);
    }
    (w + LED_PITCH, h + LED_PITCH)
}

/// Canvas-space positions (canvas units) for a device with the given placement.
pub fn place(local: &[(f32, f32)], pl: &Placement) -> Vec<(f32, f32)> {
    let (s, c) = pl.rotation.to_radians().sin_cos();
    local
        .iter()
        .map(|&(x, y)| {
            let (x, y) = (x * pl.scale, y * pl.scale);
            (pl.x + x * c - y * s, pl.y + x * s + y * c)
        })
        .collect()
}

/// Normalizes canvas units to the 0..1 space presets see (clamped).
pub fn normalize(p: (f32, f32), size: &CanvasSize) -> (f32, f32) {
    ((p.0 / size.width).clamp(0.0, 1.0), (p.1 / size.height).clamp(0.0, 1.0))
}

/// Sensible starting positions that look like a PC case viewed from the front-side:
/// fans stacked on the left, strips across the top, GPU in the middle, peripherals below.
pub fn auto_layout(devices: &[DeviceInfo], size: &CanvasSize, existing: &BTreeMap<String, Placement>) -> BTreeMap<String, Placement> {
    let mut out = BTreeMap::new();
    let (mut fans, mut strips, mut others) = (0, 0, 0);
    for d in devices {
        if let Some(p) = existing.get(&d.key) {
            out.insert(d.key.clone(), *p);
            continue;
        }
        let local = local_led_positions(d);
        let (w, _h) = local_bounds(&local);
        let mut p = Placement::default();
        match d.kind {
            DeviceKind::Fan | DeviceKind::Cooler => {
                p.x = 110.0;
                p.y = 120.0 + fans as f32 * 140.0;
                fans += 1;
            }
            DeviceKind::LedStrip | DeviceKind::Case | DeviceKind::Light => {
                p.x = size.width * 0.58;
                p.y = 40.0 + strips as f32 * 520.0;
                p.scale = ((size.width * 0.75) / w).clamp(0.2, 4.0);
                strips += 1;
            }
            DeviceKind::Gpu => {
                p.x = size.width * 0.58;
                p.y = size.height * 0.45;
                p.scale = ((size.width * 0.45) / w).clamp(0.3, 4.0);
            }
            DeviceKind::Dram => {
                p.x = size.width * 0.5 + others as f32 * 30.0;
                p.y = size.height * 0.22;
                p.rotation = 90.0;
                others += 1;
            }
            DeviceKind::Keyboard => {
                p.x = size.width * 0.6;
                p.y = size.height * 0.75;
                p.scale = ((size.width * 0.55) / w).clamp(0.3, 4.0);
            }
            DeviceKind::Mouse | DeviceKind::Mousemat | DeviceKind::Headset => {
                p.x = size.width * 0.92;
                p.y = size.height * 0.75;
            }
            _ => {
                p.x = size.width * (0.3 + 0.1 * (others % 6) as f32);
                p.y = size.height * 0.3;
                others += 1;
            }
        }
        out.insert(d.key.clone(), p.sanitized(size));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Bus, Zone};

    fn strip(n: usize) -> DeviceInfo {
        DeviceInfo::new("s", "s", DeviceKind::LedStrip, Bus::Usb, vec![Zone { name: "z".into(), shape: ZoneShape::Linear, start: 0, count: n }])
    }

    #[test]
    fn linear_is_centered_and_spaced() {
        let p = local_led_positions(&strip(3));
        assert_eq!(p, vec![(-10.0, 0.0), (0.0, 0.0), (10.0, 0.0)]);
    }

    #[test]
    fn rotation_and_scale() {
        let local = local_led_positions(&strip(3));
        let pl = Placement { x: 100.0, y: 100.0, rotation: 90.0, scale: 2.0 };
        let placed = place(&local, &pl);
        assert!((placed[0].0 - 100.0).abs() < 1e-3 && (placed[0].1 - 80.0).abs() < 1e-3, "{placed:?}");
        assert!((placed[2].1 - 120.0).abs() < 1e-3);
    }

    #[test]
    fn ring_is_round() {
        let d = DeviceInfo::new("f", "f", DeviceKind::Fan, Bus::Usb, vec![Zone { name: "Fan".into(), shape: ZoneShape::Ring, start: 0, count: 16 }]);
        let p = local_led_positions(&d);
        let r0 = (p[0].0.powi(2) + p[0].1.powi(2)).sqrt();
        for q in &p {
            assert!(((q.0.powi(2) + q.1.powi(2)).sqrt() - r0).abs() < 1e-3);
        }
    }

    #[test]
    fn normalize_clamps() {
        let s = CanvasSize::default();
        assert_eq!(normalize((500.0, 300.0), &s), (0.5, 0.5));
        assert_eq!(normalize((-5.0, 9000.0), &s), (0.0, 1.0));
    }
}
