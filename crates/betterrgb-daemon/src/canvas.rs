//! The spatial 2D canvas (SignalRGB style).
//!
//! Every layout item gets a placement (center position, rotation, X/Y scale) on a canvas
//! measured in canvas units (default 1000 x 600). A layout item is a whole device, or one zone
//! of a device that is split up (each channel of an ARGB hub is a separate fan or strip). Each
//! LED's position is derived from the zone geometry (strip, ring, keyboard matrix...),
//! transformed by the placement and normalized to 0..1, which is the `(x, y)` presets
//! receive. Effects therefore flow across all devices as one picture.

use crate::model::{slug, DeviceInfo, DeviceKind, Zone, ZoneShape};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;

/// Spacing between neighbouring LEDs in device-local units (before scale).
pub const LED_PITCH: f32 = 10.0;

pub const MIN_SCALE: f32 = 0.1;
pub const MAX_SCALE: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Placement {
    /// Center of the item on the canvas, in canvas units.
    pub x: f32,
    pub y: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// Stretch along the item's own X axis (along a strip), applied before rotation.
    pub scale_x: f32,
    /// Stretch along the item's own Y axis, applied before rotation.
    pub scale_y: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Placement { x: 500.0, y: 300.0, rotation: 0.0, scale_x: 1.0, scale_y: 1.0 }
    }
}

/// Accepts the current form and the older single `scale` (config files from 0.1.0).
#[derive(Deserialize)]
#[serde(default)]
struct PlacementIn {
    x: f32,
    y: f32,
    rotation: f32,
    scale: Option<f32>,
    scale_x: Option<f32>,
    scale_y: Option<f32>,
}

impl Default for PlacementIn {
    fn default() -> Self {
        let d = Placement::default();
        PlacementIn { x: d.x, y: d.y, rotation: d.rotation, scale: None, scale_x: None, scale_y: None }
    }
}

impl<'de> Deserialize<'de> for Placement {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let p = PlacementIn::deserialize(d)?;
        let s = p.scale.unwrap_or(1.0);
        Ok(Placement { x: p.x, y: p.y, rotation: p.rotation, scale_x: p.scale_x.unwrap_or(s), scale_y: p.scale_y.unwrap_or(s) })
    }
}

impl Placement {
    pub fn sanitized(mut self, canvas: &CanvasSize) -> Self {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.x = fin(self.x, canvas.width / 2.0).clamp(-canvas.width, canvas.width * 2.0);
        self.y = fin(self.y, canvas.height / 2.0).clamp(-canvas.height, canvas.height * 2.0);
        self.rotation = fin(self.rotation, 0.0).rem_euclid(360.0);
        self.scale_x = fin(self.scale_x, 1.0).clamp(MIN_SCALE, MAX_SCALE);
        self.scale_y = fin(self.scale_y, 1.0).clamp(MIN_SCALE, MAX_SCALE);
        self
    }

    /// Same scale on both axes.
    pub fn uniform(mut self, s: f32) -> Self {
        self.scale_x = s;
        self.scale_y = s;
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
            ZoneShape::Positions { points } => {
                let mut pts: Vec<(f32, f32)> = points.iter().map(|p| (p[0], p[1])).collect();
                pts.resize(n, (0.0, 0.0));
                let (miny, maxy) = pts.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
                (pts, (maxy - miny).max(0.0) + LED_PITCH)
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
            let (x, y) = (x * pl.scale_x, y * pl.scale_y);
            (pl.x + x * c - y * s, pl.y + x * s + y * c)
        })
        .collect()
}

/// Normalizes canvas units to the 0..1 space presets see (clamped).
pub fn normalize(p: (f32, f32), size: &CanvasSize) -> (f32, f32) {
    ((p.0 / size.width).clamp(0.0, 1.0), (p.1 / size.height).clamp(0.0, 1.0))
}

/// One thing the user places on the canvas: a whole device, or one zone of a split device.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutItem {
    /// Device key, or `<device key>/<zone slug>` for a zone of a split device.
    pub key: String,
    /// Zone name when this item is one zone of a split device.
    pub zone: Option<String>,
    pub name: String,
    /// What the item looks like (a split hub channel drawn as a ring counts as a fan).
    pub kind: DeviceKind,
    /// LED indices within the device that this item covers.
    pub leds: Range<usize>,
    /// Item-local LED coordinates, centered on (0, 0).
    pub local: Vec<(f32, f32)>,
}

/// Key of the layout item for zone `zone` of device `device_key`.
pub fn zone_key(device_key: &str, zone: &str) -> String {
    format!("{device_key}/{}", slug(zone))
}

/// Default for "split this device into one item per zone": ARGB hubs/controllers with more
/// than one connected channel, where every channel is a separate fan or strip.
pub fn default_split(dev: &DeviceInfo) -> bool {
    dev.kind == DeviceKind::LedStrip && dev.zones.iter().filter(|z| z.count > 0).count() > 1
}

/// The layout items of a device: one for the whole device, or one per non-empty zone.
pub fn layout_items(dev: &DeviceInfo, split: bool) -> Vec<LayoutItem> {
    layout_items_with(dev, split, &|_| false)
}

/// Like [`layout_items`], with some zones' LED order reversed (a strip or fan ring wired the
/// other way round): LED `i` of a reversed zone takes the position of LED `count - 1 - i`.
pub fn layout_items_with(dev: &DeviceInfo, split: bool, reversed: &dyn Fn(&str) -> bool) -> Vec<LayoutItem> {
    if !split {
        let mut local = local_led_positions(dev);
        for z in &dev.zones {
            if reversed(&z.name) {
                let end = (z.start + z.count).min(local.len());
                if z.start < end {
                    local[z.start..end].reverse();
                }
            }
        }
        return vec![LayoutItem {
            key: dev.key.clone(),
            zone: None,
            name: dev.name.clone(),
            kind: dev.kind,
            leds: 0..dev.led_count,
            local,
        }];
    }
    dev.zones
        .iter()
        .filter(|z| z.count > 0 && z.start < dev.led_count)
        .map(|z| {
            let count = z.count.min(dev.led_count - z.start);
            let kind = match z.shape {
                ZoneShape::Ring => DeviceKind::Fan,
                ZoneShape::Linear => DeviceKind::LedStrip,
                _ => dev.kind,
            };
            let sub = DeviceInfo::new(
                zone_key(&dev.key, &z.name),
                z.name.clone(),
                kind,
                dev.bus,
                vec![Zone { name: z.name.clone(), shape: z.shape.clone(), start: 0, count }],
            );
            let mut local = local_led_positions(&sub);
            if reversed(&z.name) {
                local.reverse();
            }
            LayoutItem { key: sub.key.clone(), zone: Some(z.name.clone()), name: z.name.clone(), kind, leds: z.start..z.start + count, local }
        })
        .collect()
}

/// Sensible starting positions that look like a PC case viewed from the front-side:
/// fans stacked on the left, strips along the top, bottom and right edges, GPU in the middle,
/// peripherals below. Items that already have a placement keep it.
pub fn auto_layout(items: &[&LayoutItem], size: &CanvasSize, existing: &BTreeMap<String, Placement>) -> BTreeMap<String, Placement> {
    let mut out = BTreeMap::new();
    let (mut fans, mut strips, mut others) = (0, 0, 0);
    for it in items {
        if let Some(p) = existing.get(&it.key) {
            out.insert(it.key.clone(), *p);
            continue;
        }
        let (w, _h) = local_bounds(&it.local);
        let mut p = Placement::default();
        match it.kind {
            DeviceKind::Fan | DeviceKind::Cooler => {
                // Columns of four, each fan about 110 units across.
                p.x = 110.0 + (fans / 4) as f32 * 140.0;
                p.y = 120.0 + (fans % 4) as f32 * 140.0;
                p = p.uniform((110.0 / w).clamp(0.3, 6.0));
                fans += 1;
            }
            DeviceKind::LedStrip | DeviceKind::Case | DeviceKind::Light => {
                // Top edge, bottom edge, right edge, then rows under the top edge.
                let (x, y, rot, len) = match strips {
                    0 => (size.width * 0.58, 40.0, 0.0, size.width * 0.75),
                    1 => (size.width * 0.58, size.height - 40.0, 0.0, size.width * 0.75),
                    2 => (size.width - 40.0, size.height * 0.5, 90.0, size.height * 0.8),
                    n => (size.width * 0.58, 40.0 + (n - 2) as f32 * 30.0, 0.0, size.width * 0.6),
                };
                p.x = x;
                p.y = y;
                p.rotation = rot;
                p = p.uniform((len / w).clamp(0.2, 4.0));
                strips += 1;
            }
            DeviceKind::Gpu => {
                p.x = size.width * 0.58;
                p.y = size.height * 0.45;
                p = p.uniform(((size.width * 0.45) / w).clamp(0.3, 4.0));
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
                p = p.uniform(((size.width * 0.55) / w).clamp(0.3, 4.0));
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
        out.insert(it.key.clone(), p.sanitized(size));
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
        let pl = Placement { x: 100.0, y: 100.0, rotation: 90.0, scale_x: 2.0, scale_y: 2.0 };
        let placed = place(&local, &pl);
        assert!((placed[0].0 - 100.0).abs() < 1e-3 && (placed[0].1 - 80.0).abs() < 1e-3, "{placed:?}");
        assert!((placed[2].1 - 120.0).abs() < 1e-3);
    }

    #[test]
    fn scale_x_and_y_are_independent() {
        let d = DeviceInfo::new("f", "f", DeviceKind::Fan, Bus::Usb, vec![Zone { name: "Fan".into(), shape: ZoneShape::Ring, start: 0, count: 4 }]);
        let local = local_led_positions(&d);
        let pl = Placement { x: 0.0, y: 0.0, rotation: 0.0, scale_x: 3.0, scale_y: 1.0 };
        let placed = place(&local, &pl);
        for (l, p) in local.iter().zip(&placed) {
            assert!((p.0 - l.0 * 3.0).abs() < 1e-3 && (p.1 - l.1).abs() < 1e-3, "{placed:?}");
        }
    }

    #[test]
    fn old_single_scale_still_loads() {
        let p: Placement = serde_json::from_str(r#"{"x":1,"y":2,"rotation":3,"scale":1.5}"#).unwrap();
        assert_eq!((p.scale_x, p.scale_y), (1.5, 1.5));
        let p: Placement = serde_json::from_str(r#"{"x":1,"y":2,"rotation":0,"scale_x":2,"scale_y":0.5}"#).unwrap();
        assert_eq!((p.scale_x, p.scale_y), (2.0, 0.5));
    }

    #[test]
    fn hubs_split_into_one_item_per_connected_channel() {
        let z = |name: &str, start: usize, count: usize| Zone { name: name.into(), shape: ZoneShape::Linear, start, count };
        let hub = DeviceInfo::new("hub", "Hub", DeviceKind::LedStrip, Bus::Usb, vec![z("Channel A1", 0, 8), z("Channel A2", 8, 0), z("Channel B1", 8, 40)]);
        assert!(default_split(&hub));
        let items = layout_items(&hub, true);
        assert_eq!(items.len(), 2, "empty channels are skipped");
        assert_eq!(items[0].key, "hub/channel-a1");
        assert_eq!(items[1].leds, 8..48);
        assert_eq!(items[1].local.len(), 40);
        assert_eq!(layout_items(&hub, false).len(), 1);
        assert!(!default_split(&strip(10)), "a single-zone strip stays whole");
    }

    #[test]
    fn reversed_zone_flips_led_order() {
        let fwd = layout_items(&strip(4), false);
        let rev = layout_items_with(&strip(4), false, &|z| z == "z");
        let mut expect = fwd[0].local.clone();
        expect.reverse();
        assert_eq!(rev[0].local, expect);
        assert!(rev[0].local[0].0 > rev[0].local[3].0, "LED 0 now sits at the right end");
        // Split items reverse inside their own zone only.
        let z = |name: &str, start: usize, count: usize| Zone { name: name.into(), shape: ZoneShape::Linear, start, count };
        let hub = DeviceInfo::new("hub", "Hub", DeviceKind::LedStrip, Bus::Usb, vec![z("A", 0, 3), z("B", 3, 3)]);
        let items = layout_items_with(&hub, true, &|n| n == "B");
        assert!(items[0].local[0].0 < items[0].local[2].0);
        assert!(items[1].local[0].0 > items[1].local[2].0);
    }

    #[test]
    fn exact_positions_are_kept() {
        let pts = vec![[0.0, 0.0], [20.0, 0.0], [10.0, 14.0]];
        let d = DeviceInfo::new("k", "k", DeviceKind::Keyboard, Bus::Usb, vec![Zone { name: "Keys".into(), shape: ZoneShape::Positions { points: pts }, start: 0, count: 3 }]);
        let p = local_led_positions(&d);
        assert_eq!(p[1].0 - p[0].0, 20.0);
        assert_eq!(p[2].1 - p[0].1, 14.0);
        assert!((p[0].0 + p[1].0).abs() < 1e-3, "centered: {p:?}");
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
