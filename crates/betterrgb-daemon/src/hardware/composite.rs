//! Combines the main backend (OpenRGB) with natively driven devices into one device list.
//! Index `i < primary count` goes to the main backend, the rest to [`NativeBackend`].
//!
//! When both see the same keyboard (same USB VID/PID), only one may drive it, or the two
//! streams flicker: a per-key native driver replaces OpenRGB's entry; a one-color native
//! fallback (VIA) gives way to OpenRGB, which then has a real driver for it.

use super::native::NativeBackend;
use super::{BackendStatus, HardwareBackend, HwError, PollResult};
use crate::model::DeviceInfo;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Src {
    Primary(usize),
    Native(usize),
}

pub struct CompositeBackend {
    primary: Box<dyn HardwareBackend>,
    native: NativeBackend,
    devices: Vec<DeviceInfo>,
    map: Vec<Src>,
}

impl CompositeBackend {
    pub fn new(primary: Box<dyn HardwareBackend>, native: NativeBackend) -> Self {
        let mut c = CompositeBackend { primary, native, devices: Vec::new(), map: Vec::new() };
        c.rebuild();
        c
    }

    fn rebuild(&mut self) {
        self.devices.clear();
        self.map.clear();
        let n_native = self.native.devices().len();
        let mut native_hidden = vec![false; n_native];
        for (i, d) in self.primary.devices().iter().enumerate() {
            if let Some(j) = (0..n_native).find(|&j| self.native.same_device(j, &d.name, &d.location)) {
                if self.native.prefers_native(j) {
                    continue;
                }
                native_hidden[j] = true;
            }
            self.devices.push(d.clone());
            self.map.push(Src::Primary(i));
        }
        for (i, d) in self.native.devices().iter().enumerate() {
            if native_hidden[i] {
                continue;
            }
            self.devices.push(d.clone());
            self.map.push(Src::Native(i));
        }
    }
}

impl HardwareBackend for CompositeBackend {
    fn id(&self) -> &'static str {
        self.primary.id()
    }

    fn poll(&mut self, now: Instant) -> PollResult {
        let a = self.primary.poll(now) == PollResult::DevicesChanged;
        let b = self.native.poll(now);
        if a || b {
            self.rebuild();
            PollResult::DevicesChanged
        } else {
            PollResult::Idle
        }
    }

    fn status(&self) -> BackendStatus {
        let n = self.native.devices().len();
        if n == 0 {
            return self.primary.status();
        }
        let extra = format!(" + {n} native HID device{}", if n == 1 { "" } else { "s" });
        match self.primary.status() {
            BackendStatus::Connected { detail } => BackendStatus::Connected { detail: detail + &extra },
            BackendStatus::Connecting { detail } => BackendStatus::Connecting { detail: detail + &extra },
            BackendStatus::Disconnected { detail } => BackendStatus::Disconnected { detail: detail + &extra },
        }
    }

    fn devices(&self) -> &[DeviceInfo] {
        &self.devices
    }

    fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError> {
        match self.map.get(device) {
            Some(Src::Primary(i)) => self.primary.update_leds(*i, rgb),
            Some(Src::Native(i)) => self.native.update_leds(*i, rgb),
            None => Err(HwError(format!("no device {device}"))),
        }
    }

    fn forget_frame(&mut self, device: usize) {
        if let Some(Src::Primary(i)) = self.map.get(device) {
            self.primary.forget_frame(*i);
        }
    }

    fn last_frame(&self, device: usize) -> Option<&[u8]> {
        match self.map.get(device)? {
            Src::Primary(i) => self.primary.last_frame(*i),
            Src::Native(i) => self.native.last_frame(*i),
        }
    }

    fn start_server(&mut self) -> Result<String, String> {
        self.primary.start_server()
    }

    fn resync(&mut self) -> Result<String, String> {
        let a = self.primary.resync();
        let n = self.native.resync();
        let mut msg = a.clone().unwrap_or_else(|e| e);
        if n > 0 {
            msg += &format!("; re-sent {n} native device{}", if n == 1 { "" } else { "s" });
        }
        if a.is_err() && n == 0 {
            Err(msg)
        } else {
            Ok(msg)
        }
    }

    fn shutdown(&mut self) {
        self.native.shutdown();
        self.primary.shutdown();
    }
}
