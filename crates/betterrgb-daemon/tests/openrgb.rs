//! OpenRGB SDK client tests against an in-process fake OpenRGB server that speaks the real
//! wire format (protocol 3 controller blobs, UPDATE_LEDS, DEVICE_LIST_UPDATED).

use betterrgb_daemon::hardware::openrgb::{pkt, OpenRgbConfig, OpenRgbSdkBackend};
use betterrgb_daemon::hardware::{BackendStatus, HardwareBackend, PollResult};
use betterrgb_daemon::model::{Bus, ZoneShape};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn s(out: &mut Vec<u8>, v: &str) {
    out.extend_from_slice(&((v.len() + 1) as u16).to_le_bytes());
    out.extend_from_slice(v.as_bytes());
    out.push(0);
}
fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

struct FakeZone {
    name: &'static str,
    ztype: u32, // 0 single, 1 linear, 2 matrix
    leds: u32,
    matrix: Option<(u32, u32)>,
}

struct FakeDevice {
    dtype: u32,
    name: &'static str,
    serial: &'static str,
    location: &'static str,
    zones: Vec<FakeZone>,
}

/// Serializes a controller exactly like OpenRGB's RGBController::GetDeviceDescription (protocol 3).
fn controller_blob(d: &FakeDevice) -> Vec<u8> {
    let mut b = Vec::new();
    u32le(&mut b, d.dtype);
    s(&mut b, d.name);
    s(&mut b, "FakeVendor");
    s(&mut b, "A fake device");
    s(&mut b, "1.0");
    s(&mut b, d.serial);
    s(&mut b, d.location);
    // two modes: Direct (with 0 colors) and Static (with one color)
    u16le(&mut b, 2);
    u32le(&mut b, 0); // active mode
    for (name, ncolors) in [("Direct", 0u16), ("Static", 1u16)] {
        s(&mut b, name);
        for _ in 0..13 {
            u32le(&mut b, 0); // value flags speed_min speed_max bright_min bright_max colors_min colors_max speed brightness direction color_mode
        }
        // 13 above is one too many (12 u32 fields); undo the last one
        b.truncate(b.len() - 4);
        u16le(&mut b, ncolors);
        for _ in 0..ncolors {
            u32le(&mut b, 0x00ff00ff);
        }
    }
    u16le(&mut b, d.zones.len() as u16);
    let mut total = 0;
    for z in &d.zones {
        s(&mut b, z.name);
        u32le(&mut b, z.ztype);
        u32le(&mut b, z.leds);
        u32le(&mut b, z.leds);
        u32le(&mut b, z.leds);
        match z.matrix {
            Some((h, w)) => {
                u16le(&mut b, (8 + h * w * 4) as u16);
                u32le(&mut b, h);
                u32le(&mut b, w);
                let mut idx = 0;
                for _ in 0..h * w {
                    // leave every 5th cell empty like real keyboards do
                    if idx % 5 == 4 || idx >= z.leds {
                        u32le(&mut b, 0xffff_ffff);
                    } else {
                        u32le(&mut b, idx);
                    }
                    idx += 1;
                }
            }
            None => u16le(&mut b, 0),
        }
        total += z.leds;
    }
    u16le(&mut b, total as u16);
    for i in 0..total {
        s(&mut b, &format!("LED {i}"));
        u32le(&mut b, i);
    }
    u16le(&mut b, total as u16);
    for _ in 0..total {
        u32le(&mut b, 0);
    }
    let mut out = Vec::new();
    u32le(&mut out, (b.len() + 4) as u32);
    out.extend_from_slice(&b);
    out
}

#[derive(Default)]
struct Seen {
    client_name: String,
    custom_mode: Vec<u32>,
    updates: Vec<(u32, Vec<u8>)>,
    connections: u32,
}

struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    devices: Arc<Mutex<Vec<FakeDevice>>>,
    conn: Arc<Mutex<Option<TcpStream>>>,
}

fn read_packet(s: &mut TcpStream) -> std::io::Result<(u32, u32, Vec<u8>)> {
    let mut h = [0u8; 16];
    s.read_exact(&mut h)?;
    assert_eq!(&h[..4], b"ORGB");
    let dev = u32::from_le_bytes(h[4..8].try_into().unwrap());
    let id = u32::from_le_bytes(h[8..12].try_into().unwrap());
    let n = u32::from_le_bytes(h[12..16].try_into().unwrap()) as usize;
    let mut d = vec![0; n];
    s.read_exact(&mut d)?;
    Ok((dev, id, d))
}

fn send_packet(s: &mut TcpStream, dev: u32, id: u32, data: &[u8]) {
    let mut p = Vec::new();
    p.extend_from_slice(b"ORGB");
    u32le(&mut p, dev);
    u32le(&mut p, id);
    u32le(&mut p, data.len() as u32);
    p.extend_from_slice(data);
    let _ = s.write_all(&p);
}

impl FakeServer {
    fn start(devices: Vec<FakeDevice>) -> FakeServer {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let devices = Arc::new(Mutex::new(devices));
        let conn: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
        let (seen2, dev2, conn2) = (seen.clone(), devices.clone(), conn.clone());
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut st) = stream else { continue };
                seen2.lock().unwrap().connections += 1;
                *conn2.lock().unwrap() = Some(st.try_clone().unwrap());
                let (seen3, dev3) = (seen2.clone(), dev2.clone());
                std::thread::spawn(move || {
                    while let Ok((dev, id, data)) = read_packet(&mut st) {
                        match id {
                            pkt::REQUEST_PROTOCOL_VERSION => send_packet(&mut st, 0, id, &3u32.to_le_bytes()),
                            pkt::SET_CLIENT_NAME => seen3.lock().unwrap().client_name = String::from_utf8_lossy(&data).trim_end_matches('\0').into(),
                            pkt::REQUEST_CONTROLLER_COUNT => {
                                let n = dev3.lock().unwrap().len() as u32;
                                send_packet(&mut st, 0, id, &n.to_le_bytes())
                            }
                            pkt::REQUEST_CONTROLLER_DATA => {
                                assert_eq!(data, 3u32.to_le_bytes(), "client must request protocol 3 data");
                                let blob = controller_blob(&dev3.lock().unwrap()[dev as usize]);
                                send_packet(&mut st, dev, id, &blob)
                            }
                            pkt::SET_CUSTOM_MODE => seen3.lock().unwrap().custom_mode.push(dev),
                            pkt::UPDATE_LEDS => seen3.lock().unwrap().updates.push((dev, data)),
                            other => panic!("unexpected packet id {other}"),
                        }
                    }
                });
            }
        });
        FakeServer { port, seen, devices, conn }
    }

    fn notify_list_changed(&self) {
        if let Some(c) = self.conn.lock().unwrap().as_mut() {
            send_packet(c, 0, pkt::DEVICE_LIST_UPDATED, &[]);
        }
    }

    fn drop_client(&self) {
        if let Some(c) = self.conn.lock().unwrap().take() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn rig() -> Vec<FakeDevice> {
    vec![
        FakeDevice {
            dtype: 5, // ledstrip
            name: "ARGB Header 1",
            serial: "",
            location: "HID: /dev/hidraw3",
            zones: vec![FakeZone { name: "Fan Ring", ztype: 1, leds: 16, matrix: None }, FakeZone { name: "Strip", ztype: 1, leds: 30, matrix: None }],
        },
        FakeDevice {
            dtype: 2, // GPU
            name: "Fake RTX",
            serial: "",
            location: "I2C: /dev/i2c-5, address 0x49",
            zones: vec![FakeZone { name: "Logo", ztype: 0, leds: 1, matrix: None }],
        },
        FakeDevice {
            dtype: 5,
            name: "Keyboard",
            serial: "KB-123",
            location: "HID: /dev/hidraw7",
            zones: vec![FakeZone { name: "Keys", ztype: 2, leds: 20, matrix: Some((5, 5)) }],
        },
    ]
}

fn backend(port: u16) -> OpenRgbSdkBackend {
    OpenRgbSdkBackend::new(OpenRgbConfig { port, autostart: false, ..Default::default() })
}

fn poll_until(b: &mut OpenRgbSdkBackend, mut f: impl FnMut(&OpenRgbSdkBackend) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        b.poll(Instant::now());
        if f(b) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("condition not reached; status = {:?}", b.status());
}

#[test]
fn connects_enumerates_and_streams_frames() {
    let srv = FakeServer::start(rig());
    let mut b = backend(srv.port);
    poll_until(&mut b, |b| b.devices().len() == 3);
    assert!(matches!(b.status(), BackendStatus::Connected { .. }));
    let d = b.devices();
    assert_eq!(d[0].led_count, 46);
    assert_eq!(d[0].zones.len(), 2);
    assert_eq!(d[0].zones[0].shape, ZoneShape::Ring, "zone named 'Fan' is laid out as a ring");
    assert_eq!(d[0].zones[1].start, 16);
    assert_eq!(d[1].bus, Bus::Smbus, "I2C location means a slow SMBus device");
    assert_eq!(d[0].bus, Bus::Usb);
    assert!(matches!(d[2].zones[0].shape, ZoneShape::Matrix { width: 5, height: 5, .. }));
    assert!(d[2].key.contains("kb-123"), "serial is used in the stable device key");
    // SET_CUSTOM_MODE has no reply; give the server thread a moment to read it.
    let deadline = Instant::now() + Duration::from_secs(5);
    while srv.seen.lock().unwrap().custom_mode.len() < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    {
        let seen = srv.seen.lock().unwrap();
        assert_eq!(seen.client_name, "BetterRGB");
        assert_eq!(seen.custom_mode, vec![0, 1, 2], "every controller is switched to Direct mode");
    }

    let rgb: Vec<u8> = (0..46 * 3).map(|i| i as u8).collect();
    b.update_leds(0, &rgb).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while srv.seen.lock().unwrap().updates.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let seen = srv.seen.lock().unwrap();
    let (dev, data) = &seen.updates[0];
    assert_eq!(*dev, 0);
    assert_eq!(u32::from_le_bytes(data[..4].try_into().unwrap()) as usize, data.len());
    assert_eq!(u16::from_le_bytes(data[4..6].try_into().unwrap()), 46);
    assert_eq!(&data[6..10], &[0, 1, 2, 0], "colors are R, G, B, pad");
    assert_eq!(&data[10..14], &[3, 4, 5, 0]);
}

#[test]
fn re_enumerates_on_device_list_update() {
    let srv = FakeServer::start(rig());
    let mut b = backend(srv.port);
    poll_until(&mut b, |b| b.devices().len() == 3);
    srv.devices.lock().unwrap().pop();
    srv.notify_list_changed();
    let mut changed = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !(changed && b.devices().len() == 2) {
        if b.poll(Instant::now()) == PollResult::DevicesChanged {
            changed = true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(changed);
    assert_eq!(b.devices().len(), 2);
}

#[test]
fn reconnects_after_server_drops_connection() {
    let srv = FakeServer::start(rig());
    let mut b = backend(srv.port);
    poll_until(&mut b, |b| b.devices().len() == 3);
    srv.drop_client();
    // Writes fail or the poll notices the closed socket; either way the backend must recover.
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && srv.seen.lock().unwrap().connections < 2 {
        let _ = b.update_leds(0, &vec![0u8; 46 * 3]);
        b.poll(Instant::now());
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(srv.seen.lock().unwrap().connections >= 2, "client reconnected");
    poll_until(&mut b, |b| b.devices().len() == 3 && matches!(b.status(), BackendStatus::Connected { .. }));
}

#[test]
fn reports_disconnected_without_server() {
    // Grab a free port and close it again so nothing listens there.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut b = backend(port);
    for _ in 0..5 {
        b.poll(Instant::now());
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(b.devices().is_empty());
    assert!(!matches!(b.status(), BackendStatus::Connected { .. }));
    assert!(b.update_leds(0, &[0, 0, 0]).is_err());
}

#[test]
fn start_server_is_a_no_op_when_already_connected() {
    let srv = FakeServer::start(rig());
    let mut b = backend(srv.port);
    poll_until(&mut b, |b| b.devices().len() == 3);
    let msg = b.start_server().expect("connected server counts as running");
    assert!(msg.contains("already running"), "{msg}");
}

#[test]
fn start_server_refuses_remote_hosts() {
    let mut b = OpenRgbSdkBackend::new(OpenRgbConfig { host: "192.0.2.10".into(), autostart: false, ..Default::default() });
    let e = b.start_server().unwrap_err();
    assert!(e.contains("192.0.2.10"), "{e}");
}

#[test]
fn start_server_reports_a_missing_executable_even_with_autostart_off() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut b = OpenRgbSdkBackend::new(OpenRgbConfig {
        port,
        autostart: false,
        executable: "definitely-not-openrgb-betterrgb-test.exe".into(),
        ..Default::default()
    });
    let e = b.start_server().unwrap_err();
    assert!(e.contains("could not start OpenRGB"), "{e}");
}
