//! Hardware-independent device description.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Motherboard,
    Dram,
    Gpu,
    Cooler,
    Fan,
    LedStrip,
    Keyboard,
    Mouse,
    Mousemat,
    Headset,
    Case,
    Light,
    Other,
}

/// How the device is attached. Drives the default frame-rate cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bus {
    /// USB HID / ARGB controllers: fast.
    Usb,
    /// SMBus / I2C (GPUs, RAM, many motherboard zones): slow, flaky under load.
    Smbus,
    /// E1.31, network lights.
    Network,
    /// Simulated devices.
    Virtual,
}

impl Bus {
    pub fn default_fps(self) -> u32 {
        match self {
            Bus::Usb | Bus::Virtual => 60,
            Bus::Network => 30,
            Bus::Smbus => 15,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Bus::Usb => "USB",
            Bus::Smbus => "SMBus/I2C",
            Bus::Network => "Network",
            Bus::Virtual => "Virtual",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ZoneShape {
    /// One LED (or one color for the whole zone).
    Single,
    /// LEDs in a row.
    Linear,
    /// LEDs evenly spaced on a circle (fans, rings).
    Ring,
    /// Grid; `map[row * width + col]` = LED index within the zone, or `u32::MAX` for no LED.
    Matrix { width: u32, height: u32, map: Vec<u32> },
    /// Exact LED positions in zone-local units (about 14 units per keyboard key), one per LED.
    /// Used by native drivers that know the physical layout (e.g. key rectangles).
    Positions { points: Vec<[f32; 2]> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    pub shape: ZoneShape,
    /// Index of the first LED of this zone in the device's LED list.
    pub start: usize,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stable key used to persist layout/settings across restarts.
    pub key: String,
    pub name: String,
    pub vendor: String,
    pub kind: DeviceKind,
    pub bus: Bus,
    pub location: String,
    pub zones: Vec<Zone>,
    pub led_count: usize,
    /// Frame-rate cap when the user has not set one. `None` = the bus default. Native drivers
    /// set this for devices whose writes are slow (a K686 Pro frame takes ~11 ms on the wire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_fps: Option<u32>,
}

impl DeviceInfo {
    /// The frame-rate cap used when the user has not set one.
    pub fn default_fps(&self) -> u32 {
        self.default_fps.unwrap_or_else(|| self.bus.default_fps())
    }

    pub fn new(key: impl Into<String>, name: impl Into<String>, kind: DeviceKind, bus: Bus, zones: Vec<Zone>) -> Self {
        let led_count = zones.iter().map(|z| z.start + z.count).max().unwrap_or(0);
        DeviceInfo {
            key: key.into(),
            name: name.into(),
            vendor: String::new(),
            kind,
            bus,
            location: String::new(),
            zones,
            led_count,
            default_fps: None,
        }
    }
}

/// Makes a string safe to use inside a device key.
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dash = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}
