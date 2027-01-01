//! OpenRGB SDK client backend.
//!
//! Talks the OpenRGB network protocol (TCP, default port 6742) to a local
//! `openrgb --server` (headless). Implemented from the protocol description; no C++ or
//! OpenRGB libraries are linked. Negotiates protocol version 3 (or lower if the server is
//! older), auto-starts the server if configured, reconnects with back-off and re-enumerates
//! devices when the server reports `DEVICE_LIST_UPDATED`.

use super::openrgb_mgr::process::{self as orgb_proc, ChildGuard};
use super::openrgb_mgr::{self as mgr, LaunchPlan, ManagedDir};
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
    /// Stop the server on daemon exit if we started it. When on, the server is also tied to the
    /// daemon process (Windows job object), so it never outlives a crashed daemon.
    pub stop_on_exit: bool,
    /// Run the auto-started server with BetterRGB's own config directory
    /// (`<config>/openrgb`), never the user's standalone OpenRGB settings.
    pub managed_config: bool,
    /// After a full detection scan, switch off every detector that found nothing, so later
    /// starts skip the slow bus probing. A hardware change triggers a new scan.
    pub prune_detectors: bool,
    /// Enable OpenRGB's network detectors (E1.31, WLED/DDP, Philips Hue, Nanoleaf, Yeelight...).
    pub network_devices: bool,
    /// Default frame-rate cap for USB/HID devices (per-device settings override it).
    pub usb_fps: u32,
    /// Default frame-rate cap for SMBus/I2C devices (RAM, motherboard).
    pub smbus_fps: u32,
    /// Default frame-rate cap for GPUs. Their lighting goes through the graphics driver's I2C
    /// path, which is far slower than a USB write (an RX 9070 XT costs OpenRGB ~55 ms of CPU per
    /// frame: 15 FPS kept a core 30% busy), so they get a low cap of their own.
    pub gpu_fps: u32,
}

impl Default for OpenRgbConfig {
    fn default() -> Self {
        OpenRgbConfig {
            host: "127.0.0.1".into(),
            port: 6742,
            autostart: true,
            executable: String::new(),
            stop_on_exit: true,
            managed_config: true,
            prune_detectors: true,
            network_devices: false,
            usb_fps: 30,
            smbus_fps: 15,
            gpu_fps: 2,
        }
    }
}

/// Managed OpenRGB config directory used by backends created without an explicit one (set
/// once by the daemon's `main`; tests and the mock backend leave it unset).
static MANAGED_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// `--rescan-hardware`: the next managed start runs a full scan. Consumed by the first start.
static FORCE_RESCAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_managed_dir(dir: std::path::PathBuf) {
    let _ = MANAGED_DIR.set(dir);
}

pub fn request_rescan() {
    FORCE_RESCAN.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// How the server we started was launched.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Launch {
    /// Not started by us, or started without a managed config.
    Unmanaged,
    /// Saved (pruned) detector config, no full scan.
    Normal,
    /// Full detection scan; prune and restart once enumerated.
    Scan { reason: String },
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
    last_launch: Option<Instant>,
    last_poll: Instant,
    payload: Vec<u8>,
    /// Last colors sent per device index: identical frames are not sent again.
    last_sent: Vec<Option<Vec<u8>>>,
    packets_sent: u64,
    packets_skipped: u64,
    /// Kills the server with the daemon (job object). Kept for the daemon's lifetime.
    guard: Option<ChildGuard>,
    managed_dir: Option<ManagedDir>,
    launch: Launch,
    spawned_at: std::time::SystemTime,
    /// The one automatic rescan after a partial detection has been used.
    fallback_used: bool,
    /// Use the managed config exactly as it is: no fingerprint check, scan or pruning (profiler).
    fixed_config: bool,
    /// The user's standalone OpenRGB config dir, seeded into the managed one on first run.
    standalone_dir: Option<std::path::PathBuf>,
}

impl OpenRgbSdkBackend {
    pub fn new(cfg: OpenRgbConfig) -> Self {
        let managed_dir = MANAGED_DIR.get().map(ManagedDir::new);
        OpenRgbSdkBackend {
            status: BackendStatus::Connecting { detail: format!("connecting to {}:{}", cfg.host, cfg.port) },
            cfg,
            conn: None,
            devices: Vec::new(),
            next_attempt: Instant::now(),
            backoff: Duration::from_millis(500),
            child: None,
            last_launch: None,
            last_poll: Instant::now() - Duration::from_secs(1),
            payload: Vec::new(),
            last_sent: Vec::new(),
            packets_sent: 0,
            packets_skipped: 0,
            guard: None,
            managed_dir,
            launch: Launch::Unmanaged,
            spawned_at: std::time::SystemTime::now(),
            fallback_used: false,
            fixed_config: false,
            standalone_dir: mgr::standalone_config_dir(),
        }
    }

    /// Overrides the managed OpenRGB config directory (`None` = run OpenRGB with its defaults).
    pub fn with_managed_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.managed_dir = dir.map(ManagedDir::new);
        self
    }

    /// Overrides where the user's standalone OpenRGB config is read from (tests).
    pub fn with_standalone_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.standalone_dir = dir;
        self
    }

    /// Start OpenRGB with the managed config as it is (no hardware check, scan or pruning).
    pub fn with_fixed_config(mut self) -> Self {
        self.fixed_config = true;
        self
    }

    /// UPDATE_LEDS packets written to the server so far.
    pub fn packets_sent(&self) -> u64 {
        self.packets_sent
    }

    /// Frames dropped because they matched the last frame sent to that device.
    pub fn packets_skipped(&self) -> u64 {
        self.packets_skipped
    }

    /// PID of the OpenRGB server this backend started, while it runs.
    pub fn server_pid(&mut self) -> Option<u32> {
        if self.child_running() {
            self.child.as_ref().map(|c| c.id())
        } else {
            None
        }
    }

    /// Stops the server this backend started (if any) and starts it again with the current
    /// managed config. Used by the profiler after it edits `OpenRGB.json`.
    pub fn restart_server(&mut self) -> Result<String, String> {
        self.kill_child();
        self.conn = None;
        self.devices.clear();
        self.last_sent.clear();
        self.spawn_server()
    }

    fn kill_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn managed(&self) -> Option<&ManagedDir> {
        if self.cfg.managed_config {
            self.managed_dir.as_ref()
        } else {
            None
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
            let mut d = controller_to_device(&c);
            d.default_fps = match d.bus {
                _ if d.kind == DeviceKind::Gpu => Some(self.cfg.gpu_fps.clamp(1, 60)),
                Bus::Usb => Some(self.cfg.usb_fps.clamp(1, 60)),
                Bus::Smbus => Some(self.cfg.smbus_fps.clamp(1, 60)),
                _ => None,
            };
            devices.push(d);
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
        // Device indices may have moved: forget what was sent.
        self.last_sent.clear();
        Ok(())
    }

    fn disconnect(&mut self, why: String) {
        self.conn = None;
        self.last_sent.clear();
        self.status = BackendStatus::Disconnected { detail: why };
        if self.child_running() {
            // Our server is still detecting devices: its port opens the moment detection
            // ends, so poll it steadily instead of backing off to 15 s.
            self.backoff = Duration::from_millis(500);
            self.next_attempt = Instant::now() + self.backoff;
            return;
        }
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
        if !self.cfg.autostart || !self.is_local() {
            return;
        }
        // Limit repeated launches when detection or startup keeps failing.
        if self.last_launch.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        // A server we started is still detecting devices (port not open yet): never start a
        // second one, it would fail on the busy port or leave the first one orphaned.
        if self.child_running() {
            return;
        }
        if let Err(e) = self.spawn_server() {
            crate::log::warn(&e);
        }
    }

    /// True while a server we started is still running (it may still be detecting devices).
    fn child_running(&mut self) -> bool {
        match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(r) => {
                let how = match r {
                    Ok(Some(s)) => format!("{s}"),
                    Err(e) => e.to_string(),
                    Ok(None) => unreachable!(),
                };
                crate::log::warn(&format!("the OpenRGB server BetterRGB started has exited ({how})"));
                self.child = None;
                false
            }
            None => false,
        }
    }

    /// Decides scan vs normal start and prepares the managed config directory. Returns the
    /// config dir to pass with `--config` and whether this is a scan.
    fn prepare_launch(&mut self, exe: &str) -> (Option<std::path::PathBuf>, bool) {
        let Some(m) = self.managed().cloned() else {
            self.launch = Launch::Unmanaged;
            return (None, false);
        };
        if self.fixed_config {
            self.launch = Launch::Unmanaged;
            return (Some(m.dir.clone()), false);
        }
        let existed = match m.prepare(self.standalone_dir.as_deref()) {
            Ok(e) => e,
            Err(e) => {
                crate::log::warn(&format!("cannot prepare {}: {e}; starting OpenRGB with its default config", m.dir.display()));
                self.launch = Launch::Unmanaged;
                return (None, false);
            }
        };
        let saved = m.load_state();
        let plan = match &self.launch {
            // A scan was requested (fallback after a partial detection): keep it.
            Launch::Scan { reason } => LaunchPlan::Scan { reason: reason.clone() },
            _ => {
                let t = Instant::now();
                let fp = mgr::fingerprint::probe(Some(std::path::Path::new(exe)), self.cfg.network_devices);
                crate::log::debug(&format!("hardware fingerprint {} ({} items) in {:?}", fp.hash, fp.items.len(), t.elapsed()));
                let force = FORCE_RESCAN.swap(false, std::sync::atomic::Ordering::SeqCst);
                let p = mgr::decide(existed && m.json_path().exists(), saved.as_ref(), &fp, force, self.cfg.prune_detectors);
                // Pruning off but a pruned config is in place: rescan to restore all detectors.
                if p == LaunchPlan::Normal && !self.cfg.prune_detectors && saved.as_ref().map(|s| !s.pruned.is_empty()).unwrap_or(false) {
                    LaunchPlan::Scan { reason: "detector pruning was turned off".into() }
                } else {
                    p
                }
            }
        };
        match plan {
            LaunchPlan::Normal => {
                self.launch = Launch::Normal;
                (Some(m.dir.clone()), false)
            }
            LaunchPlan::Scan { reason } => {
                let mut json = m.load_json().unwrap_or_else(|| serde_json::json!({}));
                let pruned = saved.map(|s| s.pruned).unwrap_or_default();
                mgr::prepare_scan_config(&mut json, &pruned, self.cfg.network_devices);
                if let Err(e) = m.save_json(&json) {
                    crate::log::warn(&format!("cannot write {}: {e}", m.json_path().display()));
                }
                crate::log::info(&format!("OpenRGB full detector scan: {reason}"));
                self.launch = Launch::Scan { reason };
                (Some(m.dir.clone()), true)
            }
        }
    }

    /// Spawns a headless `openrgb --server` and schedules a prompt reconnect.
    fn spawn_server(&mut self) -> Result<String, String> {
        self.last_launch = Some(Instant::now());
        let exe = self.find_executable().ok_or("OpenRGB executable not found")?;
        let (config_dir, scan) = self.prepare_launch(&exe);
        let args = orgb_proc::server_args(self.cfg.port, config_dir.as_deref(), scan);
        let mut cmd = Command::new(&exe);
        cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if self.cfg.stop_on_exit {
            orgb_proc::kill_with_parent(&mut cmd);
        }
        self.spawned_at = std::time::SystemTime::now();
        // Started on purpose (auto-start, Start button, restart): auto-start must not add another.
        match cmd.spawn() {
            Ok(child) => {
                if self.cfg.stop_on_exit {
                    if self.guard.is_none() {
                        self.guard = ChildGuard::new();
                    }
                    if !self.guard.as_ref().map(|g| g.adopt(&child)).unwrap_or(false) {
                        crate::log::warn("could not tie OpenRGB to the daemon process; it is still stopped on a clean exit");
                    }
                }
                let msg = format!("started OpenRGB server: {exe} {}", args.join(" "));
                crate::log::info(&msg);
                self.child = Some(child);
                let what = if scan { "scanning for RGB hardware (first start or hardware change)" } else { "device detection can take a few seconds" };
                self.status = BackendStatus::Connecting { detail: format!("starting OpenRGB server ({what})") };
                // OpenRGB needs a moment to open its port.
                self.next_attempt = Instant::now() + Duration::from_millis(1500);
                self.backoff = Duration::from_millis(500);
                Ok(msg)
            }
            Err(e) => Err(format!(
                "could not start OpenRGB ('{exe}'): {e}. Set the OpenRGB executable path in Devices if it is not installed in a standard location."
            )),
        }
    }

    /// Runs right after a successful connect to a server we started with a managed config:
    /// finishes a detector scan (prune + restart) or checks a normal start for missing devices.
    /// Returns true if the server is being restarted (the connection was dropped).
    fn after_connect(&mut self) -> bool {
        let Some(m) = self.managed().cloned() else { return false };
        if self.child.is_none() || self.launch == Launch::Unmanaged {
            return false;
        }
        let found: Vec<String> = self.devices.iter().map(|d| d.name.clone()).collect();
        match self.launch.clone() {
            Launch::Scan { .. } => {
                // Stop the scan instance first: OpenRGB must not rewrite OpenRGB.json under us.
                self.kill_child();
                self.conn = None;
                let log_text = m.scan_log(self.spawned_at, self.standalone_dir.as_deref()).unwrap_or_default();
                if log_text.is_empty() {
                    crate::log::warn("OpenRGB detection log not found; mapping controllers to detectors by name only");
                }
                let exe = self.find_executable().unwrap_or_default();
                let fp = mgr::fingerprint::probe(Some(std::path::Path::new(&exe)), self.cfg.network_devices);
                let prior_state = m.load_state().unwrap_or_default();
                let prior = prior_state.pruned.clone();
                let mut json = m.load_json().unwrap_or_else(|| serde_json::json!({}));
                let total = mgr::detectors_mut(&mut json).len();
                let state = if self.cfg.prune_detectors {
                    let r = mgr::finish_scan(&mut json, &found, &log_text, fp, &prior, self.cfg.network_devices);
                    let mut r = r;
                    if !r.state.prune_ok {
                        r.state.failed_scans = prior_state.failed_scans + 1;
                    }
                    if r.state.prune_ok {
                        if let Err(e) = m.save_json(&json) {
                            crate::log::warn(&format!("cannot write pruned {}: {e}", m.json_path().display()));
                        }
                        crate::log::info(&format!(
                            "OpenRGB detectors pruned: {} active ({}), {} of {} switched off; restarting OpenRGB",
                            r.state.active_detectors.len(),
                            r.state.active_detectors.join(", "),
                            r.state.pruned.len(),
                            total
                        ));
                    } else {
                        crate::log::warn(&format!(
                            "not pruning OpenRGB detectors: could not tell which detector found {}",
                            r.unmapped.join(", ")
                        ));
                    }
                    r.state
                } else {
                    let mut c = found.clone();
                    c.sort();
                    mgr::HardwareState {
                        version: mgr::STATE_VERSION,
                        fingerprint: fp,
                        controllers: c,
                        prune_ok: false,
                        saved_at: mgr::now_unix(),
                        ..Default::default()
                    }
                };
                if let Err(e) = m.save_state(&state) {
                    crate::log::warn(&format!("cannot write {}: {e}", m.state_path().display()));
                }
                self.launch = Launch::Normal;
                self.devices.clear();
                // Restart with the final config (the scan instance ran with debug logging).
                if let Err(e) = self.spawn_server() {
                    crate::log::warn(&e);
                    self.disconnect(e);
                    return true;
                }
                self.status = BackendStatus::Connecting { detail: "restarting OpenRGB with the pruned detector list".into() };
                true
            }
            Launch::Normal => {
                let Some(saved) = m.load_state() else { return false };
                if mgr::detection_regressed(&saved, &found) && !self.fallback_used {
                    self.fallback_used = true;
                    let reason = format!(
                        "OpenRGB found {} of {} known devices ({}); running one full rescan",
                        found.len(),
                        saved.controllers.len(),
                        found.join(", ")
                    );
                    crate::log::warn(&reason);
                    self.kill_child();
                    self.conn = None;
                    self.devices.clear();
                    self.launch = Launch::Scan { reason };
                    if let Err(e) = self.spawn_server() {
                        crate::log::warn(&e);
                        self.disconnect(e);
                    }
                    return true;
                }
                false
            }
            Launch::Unmanaged => false,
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
                    if self.after_connect() {
                        // Restarting OpenRGB (pruned config or rescan): devices come back soon.
                        return if had_devices { PollResult::DevicesChanged } else { PollResult::Idle };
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
        // Dirty check: the server (and the USB/SMBus bus behind it) never sees a frame that
        // matches what this device already shows.
        if self.last_sent.get(device).and_then(|f| f.as_deref()) == Some(rgb) {
            self.packets_skipped += 1;
            return Ok(());
        }
        update_leds_payload(rgb, &mut self.payload);
        let payload = std::mem::take(&mut self.payload);
        let r = conn.send(device as u32, pkt::UPDATE_LEDS, &payload);
        self.payload = payload;
        match &r {
            Ok(()) => {
                self.packets_sent += 1;
                if self.last_sent.len() <= device {
                    self.last_sent.resize(device + 1, None);
                }
                match &mut self.last_sent[device] {
                    Some(f) => {
                        f.clear();
                        f.extend_from_slice(rgb);
                    }
                    slot => *slot = Some(rgb.to_vec()),
                }
            }
            Err(e) => {
                let msg = format!("write failed: {e}");
                self.devices.clear();
                self.disconnect(msg);
            }
        }
        r
    }

    fn forget_frame(&mut self, device: usize) {
        if let Some(f) = self.last_sent.get_mut(device) {
            *f = None;
        }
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
        // The engine re-sends every device next: those frames must not be dropped as duplicates.
        self.last_sent.clear();
        Ok(format!("re-applied direct mode on {n} OpenRGB device{}", if n == 1 { "" } else { "s" }))
    }

    fn shutdown(&mut self) {
        self.conn = None;
        if self.cfg.stop_on_exit {
            self.kill_child();
        }
    }
}

impl Drop for OpenRgbSdkBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
