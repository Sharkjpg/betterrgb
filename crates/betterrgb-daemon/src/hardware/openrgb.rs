//! OpenRGB SDK client backend.
//!
//! Talks the OpenRGB network protocol (TCP, default port 6742) to a local
//! `openrgb --server` (headless). Implemented from the protocol description; no C++ or
//! OpenRGB libraries are linked. Negotiates protocol version 3 (or lower if the server is
//! older), auto-starts the server if configured, reconnects with back-off and re-enumerates
//! devices when the server reports `DEVICE_LIST_UPDATED`.

use super::{BackendStatus, HardwareBackend, HwError, PollResult};
use crate::model::{slug, Bus, DeviceInfo, DeviceKind, Zone, ZoneShape};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const MAGIC: &[u8; 4] = b"ORGB";
pub const CLIENT_PROTOCOL_VERSION: u32 = 3;

pub mod pkt {
    pub const REQUEST_CONTROLLER_COUNT: u32 = 0;
    pub const REQUEST_CONTROLLER_DATA: u32 = 1;
    pub const REQUEST_PROTOCOL_VERSION: u32 = 40;
    pub const SET_CLIENT_NAME: u32 = 50;
    pub const DEVICE_LIST_UPDATED: u32 = 100;
    pub const UPDATE_LEDS: u32 = 1050;
    pub const SET_CUSTOM_MODE: u32 = 1100;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OpenRgbConfig {
    pub host: String,
    pub port: u16,
    /// Start `openrgb --server` automatically when no server is reachable.
    pub autostart: bool,
    /// Path to the OpenRGB executable used for auto-start. Empty = search PATH / default locations.
    pub executable: String,
    /// Stop the server on daemon exit if we started it.
    pub stop_on_exit: bool,
}

impl Default for OpenRgbConfig {
    fn default() -> Self {
        OpenRgbConfig {
            host: "127.0.0.1".into(),
            port: 6742,
            autostart: true,
            executable: String::new(),
            stop_on_exit: true,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Wire format helpers
// ---------------------------------------------------------------------------------------

pub fn header(dev: u32, id: u32, size: u32) -> [u8; 16] {
    let mut h = [0u8; 16];
    h[..4].copy_from_slice(MAGIC);
    h[4..8].copy_from_slice(&dev.to_le_bytes());
    h[8..12].copy_from_slice(&id.to_le_bytes());
    h[12..16].copy_from_slice(&size.to_le_bytes());
    h
}

/// Builds an UPDATE_LEDS packet payload from packed RGB bytes.
pub fn update_leds_payload(rgb: &[u8], out: &mut Vec<u8>) {
    let n = rgb.len() / 3;
    let size = 4 + 2 + 4 * n;
    out.clear();
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&(n as u16).to_le_bytes());
    for c in rgb.chunks_exact(3) {
        out.extend_from_slice(&[c[0], c[1], c[2], 0]);
    }
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn need(&self, n: usize) -> Result<(), HwError> {
        if self.p + n > self.b.len() {
            Err(HwError(format!("controller data truncated at byte {} (need {n})", self.p)))
        } else {
            Ok(())
        }
    }
    fn u16(&mut self) -> Result<u16, HwError> {
        self.need(2)?;
        let v = u16::from_le_bytes([self.b[self.p], self.b[self.p + 1]]);
        self.p += 2;
        Ok(v)
    }
    fn u32(&mut self) -> Result<u32, HwError> {
        self.need(4)?;
        let v = u32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        Ok(v)
    }
    fn i32(&mut self) -> Result<i32, HwError> {
        Ok(self.u32()? as i32)
    }
    fn skip(&mut self, n: usize) -> Result<(), HwError> {
        self.need(n)?;
        self.p += n;
        Ok(())
    }
    fn string(&mut self) -> Result<String, HwError> {
        let len = self.u16()? as usize;
        self.need(len)?;
        let raw = &self.b[self.p..self.p + len];
        self.p += len;
        let raw = raw.split(|&c| c == 0).next().unwrap_or(&[]);
        Ok(String::from_utf8_lossy(raw).into_owned())
    }
}

/// Parsed OpenRGB controller (only what BetterRGB needs).
#[derive(Clone, Debug, PartialEq)]
pub struct Controller {
    pub device_type: i32,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub serial: String,
    pub location: String,
    pub modes: Vec<String>,
    pub active_mode: i32,
    pub zones: Vec<Zone>,
    pub led_count: usize,
}

/// Parses a REQUEST_CONTROLLER_DATA response for the given protocol version (0..=3 supported;
/// newer fields are only present when explicitly requested, which we never do).
pub fn parse_controller(data: &[u8], proto: u32) -> Result<Controller, HwError> {
    let mut r = Reader { b: data, p: 0 };
    let _size = r.u32()?;
    let device_type = r.i32()?;
    let name = r.string()?;
    let vendor = if proto >= 1 { r.string()? } else { String::new() };
    let description = r.string()?;
    let _version = r.string()?;
    let serial = r.string()?;
    let location = r.string()?;
    let num_modes = r.u16()? as usize;
    let active_mode = r.i32()?;
    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        modes.push(r.string()?);
        r.skip(4 + 4 + 4 + 4)?; // value, flags, speed_min, speed_max
        if proto >= 3 {
            r.skip(8)?; // brightness_min, brightness_max
        }
        r.skip(4 + 4 + 4)?; // colors_min, colors_max, speed
        if proto >= 3 {
            r.skip(4)?; // brightness
        }
        r.skip(4 + 4)?; // direction, color_mode
        let nc = r.u16()? as usize;
        r.skip(nc * 4)?;
    }
    let num_zones = r.u16()? as usize;
    let mut zones = Vec::with_capacity(num_zones);
    let mut start = 0usize;
    for _ in 0..num_zones {
        let zname = r.string()?;
        let ztype = r.i32()?;
        let _min = r.u32()?;
        let _max = r.u32()?;
        let count = r.u32()? as usize;
        let matrix_len = r.u16()? as usize;
        let mut matrix = None;
        if matrix_len > 0 {
            let height = r.u32()?;
            let width = r.u32()?;
            let cells = (height as usize) * (width as usize);
            if matrix_len != 8 + cells * 4 {
                return Err(HwError(format!("zone '{zname}': matrix size mismatch")));
            }
            let mut map = Vec::with_capacity(cells);
            for _ in 0..cells {
                map.push(r.u32()?);
            }
            matrix = Some((width, height, map));
        }
        let lname = zname.to_lowercase();
        let shape = match (ztype, matrix) {
            (2, Some((width, height, map))) => ZoneShape::Matrix { width, height, map },
            (0, _) => ZoneShape::Single,
            _ if lname.contains("fan") || lname.contains("ring") || lname.contains("pump") => ZoneShape::Ring,
            _ => ZoneShape::Linear,
        };
        zones.push(Zone { name: zname, shape, start, count });
        start += count;
    }
    let num_leds = r.u16()? as usize;
    for _ in 0..num_leds {
        let _ = r.string()?;
        r.skip(4)?;
    }
    let num_colors = r.u16()? as usize;
    r.skip(num_colors * 4)?;
    Ok(Controller { device_type, name, vendor, description, serial, location, modes, active_mode, zones, led_count: num_leds })
}

pub fn kind_from_type(t: i32) -> DeviceKind {
    match t {
        0 => DeviceKind::Motherboard,
        1 => DeviceKind::Dram,
        2 => DeviceKind::Gpu,
        3 => DeviceKind::Cooler,
        4 => DeviceKind::LedStrip,
        5 => DeviceKind::Keyboard,
        6 => DeviceKind::Mouse,
        7 => DeviceKind::Mousemat,
        8 | 9 => DeviceKind::Headset,
        11 => DeviceKind::Light,
        15 => DeviceKind::Case,
        _ => DeviceKind::Other,
    }
}

/// Infers the bus from OpenRGB's location string (e.g. "I2C: /dev/i2c-3, address 0x29",
/// "HID: /dev/hidraw4", "E1.31: 192.168.1.20") and falls back to the device type.
pub fn bus_from(location: &str, kind: DeviceKind) -> Bus {
    let l = location.to_ascii_lowercase();
    if l.starts_with("i2c") || l.contains("smbus") || l.contains("i2c:") {
        Bus::Smbus
    } else if l.starts_with("hid") || l.starts_with("usb") || l.contains("hidraw") {
        Bus::Usb
    } else if l.starts_with("e1.31") || l.starts_with("ip") || l.starts_with("tcp") || l.starts_with("udp") {
        Bus::Network
    } else if matches!(kind, DeviceKind::Dram | DeviceKind::Gpu | DeviceKind::Motherboard) {
        Bus::Smbus
    } else {
        Bus::Usb
    }
}

pub fn controller_to_device(c: &Controller) -> DeviceInfo {
    let kind = kind_from_type(c.device_type);
    let id = if !c.serial.is_empty() { c.serial.clone() } else { c.location.clone() };
    let mut d = DeviceInfo::new(
        format!("openrgb:{}:{}", slug(&c.name), slug(&id)),
        c.name.clone(),
        kind,
        bus_from(&c.location, kind),
        c.zones.clone(),
    );
    d.led_count = c.led_count.max(d.led_count);
    d.vendor = c.vendor.clone();
    d.location = c.location.clone();
    d
}

// ---------------------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------------------

struct Conn {
    stream: TcpStream,
    proto: u32,
    list_dirty: bool,
}

impl Conn {
    fn send(&mut self, dev: u32, id: u32, payload: &[u8]) -> Result<(), HwError> {
        let mut buf = Vec::with_capacity(16 + payload.len());
        buf.extend_from_slice(&header(dev, id, payload.len() as u32));
        buf.extend_from_slice(payload);
        self.stream.write_all(&buf)?;
        Ok(())
    }

    fn read_packet(&mut self) -> Result<(u32, u32, Vec<u8>), HwError> {
        let mut h = [0u8; 16];
        self.stream.read_exact(&mut h)?;
        if &h[..4] != MAGIC {
            return Err(HwError("bad packet magic from OpenRGB server".into()));
        }
        let dev = u32::from_le_bytes(h[4..8].try_into().unwrap());
        let id = u32::from_le_bytes(h[8..12].try_into().unwrap());
        let size = u32::from_le_bytes(h[12..16].try_into().unwrap()) as usize;
        if size > 16 * 1024 * 1024 {
            return Err(HwError("oversized packet from OpenRGB server".into()));
        }
        let mut data = vec![0u8; size];
        self.stream.read_exact(&mut data)?;
        Ok((dev, id, data))
    }

    /// Waits for a response with the given id, noting any DEVICE_LIST_UPDATED seen meanwhile.
    fn request(&mut self, dev: u32, id: u32, payload: &[u8]) -> Result<Vec<u8>, HwError> {
        self.send(dev, id, payload)?;
        loop {
            let (_d, rid, data) = self.read_packet()?;
            if rid == id {
                return Ok(data);
            }
            if rid == pkt::DEVICE_LIST_UPDATED {
                self.list_dirty = true;
            }
        }
    }

    /// Non-blocking check for server notifications. Returns Err if the server went away.
    fn drain_notifications(&mut self) -> Result<(), HwError> {
        self.stream.set_nonblocking(true)?;
        let mut peek = [0u8; 16];
        let r = self.stream.peek(&mut peek);
        self.stream.set_nonblocking(false)?;
        match r {
            Ok(0) => Err(HwError("OpenRGB server closed the connection".into())),
            Ok(n) if n >= 16 => {
                let (_d, id, _data) = self.read_packet()?;
                if id == pkt::DEVICE_LIST_UPDATED {
                    self.list_dirty = true;
                }
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

pub struct OpenRgbSdkBackend {
    cfg: OpenRgbConfig,
    conn: Option<Conn>,
    devices: Vec<DeviceInfo>,
    status: BackendStatus,
    next_attempt: Instant,
    backoff: Duration,
    child: Option<Child>,
    autostart_tried: bool,
    last_poll: Instant,
    payload: Vec<u8>,
}

impl OpenRgbSdkBackend {
    pub fn new(cfg: OpenRgbConfig) -> Self {
        OpenRgbSdkBackend {
            status: BackendStatus::Connecting { detail: format!("connecting to {}:{}", cfg.host, cfg.port) },
            cfg,
            conn: None,
            devices: Vec::new(),
            next_attempt: Instant::now(),
            backoff: Duration::from_millis(500),
            child: None,
            autostart_tried: false,
            last_poll: Instant::now() - Duration::from_secs(1),
            payload: Vec::new(),
        }
    }

    fn addr(&self) -> Option<SocketAddr> {
        (self.cfg.host.as_str(), self.cfg.port).to_socket_addrs().ok()?.next()
    }

    fn connect(&mut self) -> Result<(), HwError> {
        let addr = self.addr().ok_or_else(|| HwError(format!("cannot resolve {}", self.cfg.host)))?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(Duration::from_millis(500)))?;
        let mut conn = Conn { stream, proto: 0, list_dirty: false };
        // Protocol negotiation: servers older than protocol 1 never answer this request.
        conn.stream.set_read_timeout(Some(Duration::from_millis(800)))?;
        conn.proto = match conn.request(0, pkt::REQUEST_PROTOCOL_VERSION, &CLIENT_PROTOCOL_VERSION.to_le_bytes()) {
            Ok(d) if d.len() >= 4 => u32::from_le_bytes(d[..4].try_into().unwrap()).min(CLIENT_PROTOCOL_VERSION),
            _ => 0,
        };
        conn.stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        conn.send(0, pkt::SET_CLIENT_NAME, b"BetterRGB\0")?;
        self.conn = Some(conn);
        self.enumerate()?;
        Ok(())
    }

    fn enumerate(&mut self) -> Result<(), HwError> {
        let conn = self.conn.as_mut().ok_or_else(|| HwError("not connected".into()))?;
        conn.list_dirty = false;
        let d = conn.request(0, pkt::REQUEST_CONTROLLER_COUNT, &[])?;
        let count = u32::from_le_bytes(d.get(..4).ok_or_else(|| HwError("short count".into()))?.try_into().unwrap());
        let mut devices = Vec::new();
        for i in 0..count.min(256) {
            let payload = if conn.proto >= 1 { conn.proto.to_le_bytes().to_vec() } else { Vec::new() };
            let data = conn.request(i, pkt::REQUEST_CONTROLLER_DATA, &payload)?;
            let c = parse_controller(&data, conn.proto)?;
            // Per-LED control requires the "Direct" (custom) mode.
            conn.send(i, pkt::SET_CUSTOM_MODE, &[])?;
            devices.push(controller_to_device(&c));
        }
        // Disambiguate identical keys (e.g. two identical RAM sticks without serials).
        for i in 0..devices.len() {
            let dup = devices[..i].iter().filter(|d| d.key == devices[i].key).count();
            if dup > 0 {
                devices[i].key = format!("{}#{}", devices[i].key, dup + 1);
            }
        }
        let leds: usize = devices.iter().map(|d| d.led_count).sum();
        self.status = BackendStatus::Connected {
            detail: format!(
                "OpenRGB {}:{} (protocol {}), {} devices, {} LEDs",
                self.cfg.host, self.cfg.port, conn.proto, devices.len(), leds
            ),
        };
        self.devices = devices;
        Ok(())
    }

    fn disconnect(&mut self, why: String) {
        self.conn = None;
        self.status = BackendStatus::Disconnected { detail: why };
        self.next_attempt = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(Duration::from_secs(15));
    }

    fn find_executable(&self) -> Option<String> {
        if !self.cfg.executable.is_empty() {
            return Some(self.cfg.executable.clone());
        }
        #[cfg(windows)]
        {
            for p in [
                r"C:\Program Files\OpenRGB\OpenRGB.exe",
                r"C:\Program Files (x86)\OpenRGB\OpenRGB.exe",
            ] {
                if std::path::Path::new(p).exists() {
                    return Some(p.into());
                }
            }
            return Some("OpenRGB.exe".into());
        }
        #[cfg(not(windows))]
        {
            for p in ["/usr/bin/openrgb", "/usr/local/bin/openrgb", "/app/bin/openrgb"] {
                if std::path::Path::new(p).exists() {
                    return Some(p.into());
                }
            }
            Some("openrgb".into())
        }
    }

    fn is_local(&self) -> bool {
        matches!(self.cfg.host.as_str(), "127.0.0.1" | "localhost" | "::1")
    }

    fn autostart(&mut self) {
        if !self.cfg.autostart || self.autostart_tried || !self.is_local() {
            return;
        }
        self.autostart_tried = true;
        if let Err(e) = self.spawn_server() {
            crate::log::warn(&e);
        }
    }

    /// True while a server we started is still running (it may still be detecting devices).
    fn child_running(&mut self) -> bool {
        match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                self.child = None;
                false
            }
            None => false,
        }
    }

    /// Spawns `openrgb --server --server-port <port>` and schedules a prompt reconnect.
    fn spawn_server(&mut self) -> Result<String, String> {
        let exe = self.find_executable().ok_or("OpenRGB executable not found")?;
        let mut cmd = Command::new(&exe);
        cmd.args(["--server", "--server-port", &self.cfg.port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.spawn() {
            Ok(child) => {
                let msg = format!("started OpenRGB server: {exe} --server --server-port {}", self.cfg.port);
                crate::log::info(&msg);
                self.child = Some(child);
                self.status = BackendStatus::Connecting { detail: "starting OpenRGB server (device detection can take a few seconds)".into() };
                // OpenRGB needs a moment to open its port.
                self.next_attempt = Instant::now() + Duration::from_millis(1500);
                self.backoff = Duration::from_millis(1000);
                Ok(msg)
            }
            Err(e) => Err(format!(
                "could not start OpenRGB ('{exe}'): {e}. Set the OpenRGB executable path in Devices if it is not installed in a standard location."
            )),
        }
    }
}

impl HardwareBackend for OpenRgbSdkBackend {
    fn id(&self) -> &'static str {
        "openrgb"
    }

    fn poll(&mut self, now: Instant) -> PollResult {
        if self.conn.is_none() {
            if now < self.next_attempt {
                return PollResult::Idle;
            }
            let had_devices = !self.devices.is_empty();
            match self.connect() {
                Ok(()) => {
                    self.backoff = Duration::from_millis(500);
                    if let BackendStatus::Connected { detail } = &self.status {
                        crate::log::info(&format!("connected: {detail}"));
                    }
                    return PollResult::DevicesChanged;
                }
                Err(e) => {
                    self.devices.clear();
                    self.disconnect(format!("cannot reach OpenRGB at {}:{}: {e}", self.cfg.host, self.cfg.port));
                    self.autostart();
                    return if had_devices { PollResult::DevicesChanged } else { PollResult::Idle };
                }
            }
        }
        // Check for notifications at most 4x per second.
        if now.duration_since(self.last_poll) < Duration::from_millis(250) {
            return PollResult::Idle;
        }
        self.last_poll = now;
        let res = self.conn.as_mut().map(|c| c.drain_notifications());
        match res {
            Some(Err(e)) => {
                self.devices.clear();
                self.disconnect(format!("connection lost: {e}"));
                PollResult::DevicesChanged
            }
            _ => {
                if self.conn.as_ref().map(|c| c.list_dirty).unwrap_or(false) {
                    match self.enumerate() {
                        Ok(()) => PollResult::DevicesChanged,
                        Err(e) => {
                            self.devices.clear();
                            self.disconnect(format!("re-enumeration failed: {e}"));
                            PollResult::DevicesChanged
                        }
                    }
                } else {
                    PollResult::Idle
                }
            }
        }
    }

    fn status(&self) -> BackendStatus {
        self.status.clone()
    }

    fn devices(&self) -> &[DeviceInfo] {
        &self.devices
    }

    fn update_leds(&mut self, device: usize, rgb: &[u8]) -> Result<(), HwError> {
        let conn = self.conn.as_mut().ok_or_else(|| HwError("not connected".into()))?;
        update_leds_payload(rgb, &mut self.payload);
        let payload = std::mem::take(&mut self.payload);
        let r = conn.send(device as u32, pkt::UPDATE_LEDS, &payload);
        self.payload = payload;
        if let Err(e) = &r {
            let msg = format!("write failed: {e}");
            self.devices.clear();
            self.disconnect(msg);
        }
        r
    }

    fn start_server(&mut self) -> Result<String, String> {
        if self.conn.is_some() {
            return Ok("OpenRGB server is already running".into());
        }
        if !self.is_local() {
            return Err(format!("OpenRGB is set to {}; start the server on that machine", self.cfg.host));
        }
        if self.child_running() {
            // Started earlier but not reachable yet: just retry the connection now.
            self.next_attempt = Instant::now();
            return Ok("OpenRGB server is already starting (device detection can take a few seconds)".into());
        }
        self.spawn_server()
    }

    fn resync(&mut self) -> Result<String, String> {
        let n = self.devices.len();
        let conn = self.conn.as_mut().ok_or("not connected to OpenRGB")?;
        for i in 0..n {
            if let Err(e) = conn.send(i as u32, pkt::SET_CUSTOM_MODE, &[]) {
                let msg = format!("re-applying direct mode failed: {e}");
                self.devices.clear();
                self.disconnect(msg.clone());
                return Err(msg);
            }
        }
        Ok(format!("re-applied direct mode on {n} OpenRGB device{}", if n == 1 { "" } else { "s" }))
    }

    fn shutdown(&mut self) {
        self.conn = None;
        if self.cfg.stop_on_exit {
            if let Some(mut c) = self.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl Drop for OpenRgbSdkBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
