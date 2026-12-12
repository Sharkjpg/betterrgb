//! Composite backend: OpenRGB-style primary devices plus natively driven HID devices
//! (Redragon K686 Pro), with a fake feature-report sink instead of real USB.

use betterrgb_daemon::hardware::composite::CompositeBackend;
use betterrgb_daemon::hardware::mock::MockBackend;
use betterrgb_daemon::hardware::native::{k686, FeatureSink, NativeBackend};
use betterrgb_daemon::hardware::{HardwareBackend, PollResult};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Sink(Arc<Mutex<Vec<Vec<u8>>>>);

impl FeatureSink for Sink {
    fn set_feature(&mut self, report: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().push(report.to_vec());
        Ok(())
    }
}

#[test]
fn native_keyboard_joins_the_device_list_and_gets_hardware_reports() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let mut native = NativeBackend::new();
    native.add_device(k686::device_info(1, "test"), Sink(writes.clone()));
    let mut b = CompositeBackend::new(Box::new(MockBackend::new("default").unwrap()), native);
    assert_eq!(b.poll(Instant::now()), PollResult::DevicesChanged, "mock devices appear on first poll");
    let devs = b.devices().to_vec();
    assert_eq!(devs.len(), 7);
    let kb = devs.len() - 1;
    assert_eq!(devs[kb].name, "Redragon K686 Pro");
    assert_eq!(devs[kb].led_count, 99);
    assert_eq!(devs[kb].default_fps(), 30);
    assert!(b.status_detail_contains("native HID device"));

    // Esc red, everything else off: report has the header and Esc in hardware slot 0.
    let mut rgb = vec![0u8; 99 * 3];
    rgb[0] = 255;
    b.update_leds(kb, &rgb).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let w = writes.lock().unwrap().clone();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].len(), k686::REPORT_LEN);
    assert_eq!(&w[0][..11], &[0x06, 0x08, 0, 0, 0x01, 0, 0x7A, 0x01, 255, 0, 0]);
    assert_eq!(b.last_frame(kb).unwrap(), &rgb[..]);
    // Primary devices still go to the primary backend.
    let n0 = devs[0].led_count;
    b.update_leds(0, &vec![9u8; n0 * 3]).unwrap();
    assert!(b.last_frame(0).unwrap().iter().all(|&x| x == 9));
    // Resync re-sends the keyboard frame immediately.
    let msg = b.resync().unwrap();
    assert!(msg.contains("native"), "{msg}");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(writes.lock().unwrap().len(), 2);
    b.shutdown();
}

trait StatusText {
    fn status_detail_contains(&self, s: &str) -> bool;
}

impl StatusText for CompositeBackend {
    fn status_detail_contains(&self, s: &str) -> bool {
        serde_json::to_string(&self.status()).unwrap().contains(s)
    }
}
