//! Persistent daemon configuration (`config.json` in the config directory).

use crate::canvas::{default_split, CanvasSize, Placement};
use crate::model::{DeviceInfo, ZoneShape};
use crate::hardware::openrgb::OpenRgbConfig;
use betterrgb_presets::ParamMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    Openrgb,
    Mock,
}

/// Layout shape a zone is drawn as, overriding what the hardware reports (OpenRGB reports
/// every ARGB hub channel as a plain strip, even when a fan is plugged in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShapeChoice {
    Linear,
    Ring,
    Single,
}

impl ShapeChoice {
    pub fn shape(self) -> ZoneShape {
        match self {
            ShapeChoice::Linear => ZoneShape::Linear,
            ShapeChoice::Ring => ZoneShape::Ring,
            ShapeChoice::Single => ZoneShape::Single,
        }
    }
}

/// Byte order a device or channel expects. Many ARGB strips are wired GRB: when BetterRGB
/// sends red they show green. Picking the order the hardware uses makes the colors right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ColorOrder {
    #[default]
    Rgb,
    Rbg,
    Grb,
    Gbr,
    Brg,
    Bgr,
}

impl ColorOrder {
    /// For each byte sent to the hardware, which logical channel (0 = R, 1 = G, 2 = B) goes there.
    pub fn permutation(self) -> [usize; 3] {
        match self {
            ColorOrder::Rgb => [0, 1, 2],
            ColorOrder::Rbg => [0, 2, 1],
            ColorOrder::Grb => [1, 0, 2],
            ColorOrder::Gbr => [1, 2, 0],
            ColorOrder::Brg => [2, 0, 1],
            ColorOrder::Bgr => [2, 1, 0],
        }
    }

    /// Reorders packed RGB triples in place.
    pub fn apply(self, rgb: &mut [u8]) {
        if self == ColorOrder::Rgb {
            return;
        }
        let p = self.permutation();
        for c in rgb.chunks_exact_mut(3) {
            let src = [c[0], c[1], c[2]];
            c[0] = src[p[0]];
            c[1] = src[p[1]];
            c[2] = src[p[2]];
        }
    }
}

/// Per-zone settings, keyed by the zone name in [`DeviceSettings::zones`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneSettings {
    /// Where the zone sits when its device is split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    /// `None` = the shape the hardware reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeChoice>,
    /// Display name, e.g. "Front top fan" for "Channel A1".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// LED order is reversed (strip or fan ring wired the other way round).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    /// Byte order the channel expects. `None` = RGB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_order: Option<ColorOrder>,
}

impl ZoneSettings {
    fn is_empty(&self) -> bool {
        self.placement.is_none() && self.shape.is_none() && self.name.is_none() && !self.reverse && self.color_order.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub enabled: bool,
    /// Frames per second cap; `None` = automatic: OpenRGB devices 30 USB / 15 SMBus/I2C /
    /// 2 GPU (`openrgb.usb_fps` / `smbus_fps` / `gpu_fps`), 30 network, 60 virtual.
    pub fps_cap: Option<u32>,
    /// 0..=100
    pub brightness: u8,
    /// Placement of the whole device (used when it is not split).
    pub placement: Option<Placement>,
    /// Lay out every zone as its own item (ARGB hub channels). `None` = automatic: split
    /// ARGB controllers with more than one connected channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub zones: BTreeMap<String, ZoneSettings>,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        DeviceSettings { enabled: true, fps_cap: None, brightness: 100, placement: None, split: None, zones: BTreeMap::new() }
    }
}

impl DeviceSettings {
    pub fn is_split(&self, dev: &DeviceInfo) -> bool {
        self.split.unwrap_or_else(|| default_split(dev))
    }

    /// The device as it should be laid out: zone shape overrides applied.
    pub fn effective_info(&self, dev: &DeviceInfo) -> DeviceInfo {
        let mut d = dev.clone();
        for z in &mut d.zones {
            if let Some(c) = self.zones.get(&z.name).and_then(|s| s.shape) {
                z.shape = c.shape();
            }
        }
        d
    }

    /// Placement of a layout item: the device (`zone == None`) or one of its zones.
    pub fn item_placement(&self, zone: Option<&str>) -> Option<Placement> {
        match zone {
            None => self.placement,
            Some(z) => self.zones.get(z).and_then(|s| s.placement),
        }
    }

    pub fn set_item_placement(&mut self, zone: Option<&str>, p: Option<Placement>) {
        match zone {
            None => self.placement = p,
            Some(z) => {
                let e = self.zones.entry(z.to_string()).or_default();
                e.placement = p;
                if e.is_empty() {
                    self.zones.remove(z);
                }
            }
        }
    }

    /// Zones whose LED order is reversed.
    pub fn is_reversed(&self, zone: &str) -> bool {
        self.zones.get(zone).map(|z| z.reverse).unwrap_or(false)
    }

    /// Drops empty per-zone entries so config.json stays tidy.
    pub fn prune_zones(&mut self) {
        self.zones.retain(|_, z| !z.is_empty());
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub backend: BackendKind,
    pub mock_profile: String,
    pub openrgb: OpenRgbConfig,
    pub canvas: CanvasSize,
    /// 0..=100
    pub brightness: u8,
    pub paused: bool,
    pub active_preset: String,
    pub preset_params: BTreeMap<String, ParamMap>,
    pub favorites: BTreeSet<String>,
    pub devices: BTreeMap<String, DeviceSettings>,
    /// Local HTTP API port (127.0.0.1 only).
    pub api_port: u16,
    /// Path to the UI executable launched from the tray. Empty = next to the daemon.
    pub ui_executable: String,
    /// Drive supported devices directly over USB HID (Redragon K686 Pro) next to OpenRGB.
    pub native_hid: bool,
    /// Static GPU lighting: GPUs get the preset's colors once when it is switched (or when
    /// brightness, parameters or device settings change), then are left alone. GPU lighting
    /// writes are the most expensive in OpenRGB, so this keeps its CPU near idle.
    pub static_gpu: bool,
    /// Optional daily dark window, `{"start": "HH:MM", "end": "HH:MM"}` in local time. Kept as raw
    /// JSON so a malformed entry cannot fail the whole file, and is saved back as the user wrote it.
    /// Read it through [`Config::quiet_window`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<serde_json::Value>,
    /// "Play random": switches to a random preset on a timer.
    pub shuffle: ShuffleConfig,
    /// Named groups of presets, in the order they were created.
    pub playlists: Vec<Playlist>,
}

pub const PLAYLIST_NAME_MAX: usize = 40;
pub const PLAYLISTS_MAX: usize = 50;

/// A named group of presets, for filtering the gallery and for "Play random".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    /// Stable id, so renaming a playlist breaks nothing that refers to it.
    pub id: String,
    pub name: String,
    /// Preset ids in the order they were added. Ids of deleted presets stay and are ignored.
    pub presets: Vec<String>,
}

/// Which presets "Play random" picks from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShuffleMode {
    /// Every preset that loads.
    #[default]
    All,
    /// Only the presets in [`ShuffleConfig::selected`].
    Selected,
    /// Only the presets in the playlist [`ShuffleConfig::playlist`].
    Playlist,
}

pub const SHUFFLE_MIN_SECS: u32 = 5;
pub const SHUFFLE_MAX_SECS: u32 = 7 * 24 * 3600;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShuffleConfig {
    /// Random play is running (survives daemon restarts).
    pub enabled: bool,
    /// Seconds each preset plays before the next random one.
    pub interval_secs: u32,
    pub mode: ShuffleMode,
    /// Preset ids used in [`ShuffleMode::Selected`].
    pub selected: Vec<String>,
    /// Playlist id used in [`ShuffleMode::Playlist`].
    pub playlist: String,
}

impl Default for ShuffleConfig {
    fn default() -> Self {
        ShuffleConfig { enabled: false, interval_secs: 300, mode: ShuffleMode::All, selected: Vec::new(), playlist: String::new() }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            backend: BackendKind::Openrgb,
            mock_profile: "default".into(),
            openrgb: OpenRgbConfig::default(),
            canvas: CanvasSize::default(),
            brightness: 100,
            paused: false,
            active_preset: "cyber-blue-purple".into(),
            preset_params: BTreeMap::new(),
            favorites: BTreeSet::new(),
            devices: BTreeMap::new(),
            api_port: 47215,
            ui_executable: String::new(),
            native_hid: true,
            static_gpu: false,
            quiet_hours: None,
            shuffle: ShuffleConfig::default(),
            playlists: Vec::new(),
        }
    }
}

/// Minutes since midnight of a strict 24-hour "HH:MM" string.
fn parse_hhmm(s: &str) -> Option<u16> {
    let (h, m) = s.split_once(':')?;
    // Exactly two digits each: rejects "7:00", "+7:00" and trailing seconds.
    if [h, m].iter().any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether `now` lies in the window from `start` (inclusive) to `end` (exclusive), all in
/// minutes since midnight. Equal bounds are an empty window.
pub fn in_quiet_window(now: u16, start: u16, end: u16) -> bool {
    if start <= end {
        now >= start && now < end
    } else {
        // The window crosses midnight: it is the evening part or the morning part.
        now >= start || now < end
    }
}

impl Config {
    /// The quiet-hours window as (start, end) minutes since midnight. `Ok(None)` when not
    /// configured, `Err` with the reason when the entry cannot be used.
    pub fn quiet_window(&self) -> Result<Option<(u16, u16)>, String> {
        let Some(v) = &self.quiet_hours else { return Ok(None) };
        // A missing or non-string bound is reported the same way as a badly formatted one.
        let bound = |key: &str| v.get(key).and_then(|x| x.as_str()).and_then(parse_hhmm).ok_or_else(|| format!("'{key}' must be a time \"HH:MM\""));
        let (start, end) = (bound("start")?, bound("end")?);
        if start == end {
            return Err("'start' and 'end' are equal".into());
        }
        Ok(Some((start, end)))
    }

    pub fn load(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
                crate::log::warn(&format!("config {} is invalid ({e}); using defaults", path.display()));
                let _ = std::fs::copy(path, path.with_extension("json.bad"));
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let s = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::paths::write_private(path, &s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_order_reorders_bytes() {
        let mut px = [255u8, 10, 0, 1, 2, 3];
        ColorOrder::Grb.apply(&mut px);
        assert_eq!(px, [10, 255, 0, 2, 1, 3], "GRB hardware receives green first");
        let mut px = [1u8, 2, 3];
        ColorOrder::Bgr.apply(&mut px);
        assert_eq!(px, [3, 2, 1]);
        let s: ColorOrder = serde_json::from_str("\"GRB\"").unwrap();
        assert_eq!(s, ColorOrder::Grb);
    }

    #[test]
    fn zone_flags_are_not_pruned() {
        let mut d = DeviceSettings::default();
        d.zones.insert("A".into(), ZoneSettings { reverse: true, ..Default::default() });
        d.zones.insert("B".into(), ZoneSettings::default());
        d.prune_zones();
        assert!(d.is_reversed("A"));
        assert!(!d.zones.contains_key("B"));
    }
}
