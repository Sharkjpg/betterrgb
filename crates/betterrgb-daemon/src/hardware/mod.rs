//! Hardware abstraction. Every backend (OpenRGB SDK, mock, future native drivers) implements
//! [`HardwareBackend`]; the engine never talks to devices directly.

pub mod composite;
pub mod mock;
pub mod native;
pub mod openrgb;
pub mod openrgb_mgr;

use crate::model::DeviceInfo;
use serde::Serialize;
use std::fmt;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct HwError(pub String);

impl fmt::Display for HwError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HwError {}

impl From<std::io::Error> for HwError {
    fn from(e: std::io::Error) -> Self {
        HwError(e.to_string())
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum BackendStatus {
    Connected { detail: String },
    Connecting { detail: String },
    Disconnected { detail: String },
}

/// Result of [`HardwareBackend::poll`].
#[derive(Debug, PartialEq, Eq)]
pub enum PollResult {
    /// Nothing changed.
    Idle,
    /// The device list changed (connect, reconnect, hot-plug): call `devices()` again.
    DevicesChanged,
}

pub trait HardwareBackend {
    /// Short identifier, e.g. `"openrgb"` or `"mock"`.
    fn id(&self) -> &'static str;

    /// Housekeeping: (re)connect, process notifications. Called a few times per second, never
    /// on the per-frame hot path. Must not block for long.
    fn poll(&mut self, now: Instant) -> PollResult;

    fn status(&self) -> BackendStatus;

    /// Currently known devices. Index = device index used by `update_leds`.
    fn devices(&self) -> &[DeviceInfo];

    /// Pushes one frame to a device. `rgb` holds 3 bytes per LED, `led_count` LEDs.
    fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError>;

    /// Forgets what was last sent to `device`, so the next `update_leds` reaches the hardware
    /// even if it repeats the same frame (backends that skip duplicate frames).
    fn forget_frame(&mut self, _device: usize) {}

    /// Optional: the last colors actually held by the hardware (mock backend). Used by tests.
    fn last_frame(&self, _device: usize) -> Option<&[u8]> {
        None
    }

    /// Starts the helper server this backend talks to, on the user's request (OpenRGB:
    /// `openrgb --server`). Returns a short message for the UI.
    fn start_server(&mut self) -> Result<String, String> {
        Err(format!("the {} backend has no server to start", self.id()))
    }

    /// Takes the hardware back after another RGB program changed it: re-applies direct/custom
    /// mode where the backend has one. The engine then re-sends the current frame to every
    /// device. Returns a short message for the UI.
    fn resync(&mut self) -> Result<String, String> {
        Ok(format!("{}: nothing to re-apply", self.id()))
    }

    /// Called before the daemon exits (e.g. to stop an auto-started OpenRGB server).
    fn shutdown(&mut self) {}
}
