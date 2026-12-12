//! Fast hardware fingerprint used to decide whether OpenRGB needs a full detector scan.
//!
//! The probe lists the device identities OpenRGB detectors key on, without WMI:
//!
//! * `hid:vvvv:pppp`: every present HID collection (SetupAPI, `HID\VID_..&PID_..`);
//! * `usb:vvvv:pppp`: WinUSB/libusb devices (class `USBDevice`), which several RGB controllers use;
//! * `pci:vvvv:dddd:ssss`: display adapters (GPU RGB over I2C) and SMBus controllers (RAM and
//!   motherboard lighting), with subsystem ids because OpenRGB's GPU detectors match on them;
//! * `ram_mb:n`: installed RAM (a new or removed DIMM changes it; reading SPD needs a driver);
//! * `openrgb:<size>`: the OpenRGB executable, so an OpenRGB update (new detectors) rescans.
//!
//! Items are deduplicated and sorted, so the hash is deterministic and order-independent.
//! Plain USB hubs, storage, audio and webcams are not listed: plugging in a USB stick does not
//! trigger a rescan. The probe takes a few milliseconds.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    /// Sorted, deduplicated items (`hid:046d:c539`, `pci:1002:7550:2424`, ...).
    pub items: Vec<String>,
    /// FNV-1a 64 of the items, hex.
    pub hash: String,
}

impl Fingerprint {
    pub fn from_items<I, S>(items: I) -> Fingerprint
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let set: BTreeSet<String> = items.into_iter().map(Into::into).map(|s: String| s.to_ascii_lowercase()).collect();
        let items: Vec<String> = set.into_iter().collect();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for it in &items {
            for b in it.bytes().chain(std::iter::once(b'\n')) {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        Fingerprint { items, hash: format!("{h:016x}") }
    }

    /// Items present here but not in `old` (added) and in `old` but not here (removed).
    pub fn diff(&self, old: &Fingerprint) -> (Vec<String>, Vec<String>) {
        let a: BTreeSet<&String> = self.items.iter().collect();
        let b: BTreeSet<&String> = old.items.iter().collect();
        (a.difference(&b).map(|s| s.to_string()).collect(), b.difference(&a).map(|s| s.to_string()).collect())
    }

    /// Short human description of a difference, for logs.
    pub fn describe_diff(&self, old: &Fingerprint) -> String {
        let (added, removed) = self.diff(old);
        let mut parts = Vec::new();
        if !added.is_empty() {
            parts.push(format!("added {}", added.join(", ")));
        }
        if !removed.is_empty() {
            parts.push(format!("removed {}", removed.join(", ")));
        }
        if parts.is_empty() {
            "no item changes".into()
        } else {
            parts.join("; ")
        }
    }
}

/// Parses `VID_xxxx&PID_yyyy` (any case) out of a device instance id.
pub fn parse_vid_pid(id: &str) -> Option<(u16, u16)> {
    let u = id.to_ascii_uppercase();
    let v = u.find("VID_")?;
    let p = u.find("PID_")?;
    let vid = u16::from_str_radix(u.get(v + 4..v + 8)?, 16).ok()?;
    let pid = u16::from_str_radix(u.get(p + 4..p + 8)?, 16).ok()?;
    Some((vid, pid))
}

/// Parses `PCI\VEN_vvvv&DEV_dddd&SUBSYS_ssssssss` into `pci:vvvv:dddd:ssssssss`.
pub fn parse_pci(id: &str) -> Option<String> {
    let u = id.to_ascii_uppercase();
    let ven = u.find("VEN_").and_then(|i| u.get(i + 4..i + 8))?;
    let dev = u.find("DEV_").and_then(|i| u.get(i + 4..i + 8))?;
    let sub = u.find("SUBSYS_").and_then(|i| u.get(i + 7..i + 15)).unwrap_or("00000000");
    Some(format!("pci:{ven}:{dev}:{sub}").to_ascii_lowercase())
}

/// Probes the current machine. `openrgb_exe` (if known) is folded in by file size.
pub fn probe(openrgb_exe: Option<&Path>, network_devices: bool) -> Fingerprint {
    let mut items = platform::probe_items();
    if let Some(m) = openrgb_exe.and_then(|p| std::fs::metadata(p).ok()) {
        items.push(format!("openrgb:{}", m.len()));
    }
    if network_devices {
        items.push("setting:network-devices".into());
    }
    Fingerprint::from_items(items)
}

#[cfg(windows)]
mod platform {
    use super::{parse_pci, parse_vid_pid};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW,
        SetupDiGetDeviceRegistryPropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, SPDRP_COMPATIBLEIDS, SP_DEVINFO_DATA,
    };

    // {4d36e968-e325-11ce-bfc1-08002be10318}
    const DISPLAY: GUID = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);
    // {88bae032-5a81-49f0-bc3d-a4ff138216d6}
    const USB_DEVICE: GUID = GUID::from_u128(0x88bae032_5a81_49f0_bc3d_a4ff138216d6);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn same(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    /// Calls `f(instance_id, class_guid, compatible_ids)` for every present device of `enumerator`.
    fn each_device(enumerator: &str, mut f: impl FnMut(&str, &GUID, &str)) {
        let en = wide(enumerator);
        unsafe {
            let set = SetupDiGetClassDevsW(std::ptr::null(), en.as_ptr(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
            if set == -1 {
                return;
            }
            let mut i = 0u32;
            loop {
                let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
                dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
                if SetupDiEnumDeviceInfo(set, i, &mut dev) == 0 {
                    break;
                }
                i += 1;
                let mut buf = [0u16; 512];
                let mut need = 0u32;
                if SetupDiGetDeviceInstanceIdW(set, &dev, buf.as_mut_ptr(), buf.len() as u32, &mut need) == 0 {
                    continue;
                }
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let id = String::from_utf16_lossy(&buf[..len]);
                let mut compat = String::new();
                if enumerator == "PCI" {
                    let mut cb = [0u16; 1024];
                    let mut ty = 0u32;
                    if SetupDiGetDeviceRegistryPropertyW(
                        set,
                        &dev,
                        SPDRP_COMPATIBLEIDS,
                        &mut ty,
                        cb.as_mut_ptr() as *mut u8,
                        (cb.len() * 2) as u32,
                        &mut need,
                    ) != 0
                    {
                        compat = String::from_utf16_lossy(&cb).replace('\0', " ");
                    }
                }
                f(&id, &dev.ClassGuid, &compat);
            }
            SetupDiDestroyDeviceInfoList(set);
        }
    }

    pub fn probe_items() -> Vec<String> {
        let mut items = Vec::new();
        each_device("HID", |id, _, _| {
            if let Some((v, p)) = parse_vid_pid(id) {
                items.push(format!("hid:{v:04x}:{p:04x}"));
            }
        });
        each_device("USB", |id, class, _| {
            if same(class, &USB_DEVICE) {
                if let Some((v, p)) = parse_vid_pid(id) {
                    items.push(format!("usb:{v:04x}:{p:04x}"));
                }
            }
        });
        each_device("PCI", |id, class, compat| {
            let smbus = compat.to_ascii_uppercase().contains("CC_0C05");
            if same(class, &DISPLAY) || smbus {
                if let Some(p) = parse_pci(id) {
                    items.push(if smbus { p.replacen("pci:", "smbus:", 1) } else { p });
                }
            }
        });
        let mut kb = 0u64;
        // SAFETY: plain out-parameter.
        if unsafe { windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory(&mut kb) } != 0 {
            items.push(format!("ram_mb:{}", kb / 1024));
        }
        items
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).map(|s| s.trim().trim_start_matches("0x").to_string()).unwrap_or_default()
    }

    pub fn probe_items() -> Vec<String> {
        let mut items = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/sys/bus/usb/devices") {
            for e in rd.flatten() {
                let (v, p) = (read(&e.path().join("idVendor")), read(&e.path().join("idProduct")));
                if !v.is_empty() && !p.is_empty() && v != "1d6b" {
                    items.push(format!("usb:{v}:{p}"));
                }
            }
        }
        if let Ok(rd) = std::fs::read_dir("/sys/bus/pci/devices") {
            for e in rd.flatten() {
                let class = read(&e.path().join("class"));
                let tag = if class.starts_with("03") {
                    "pci"
                } else if class.starts_with("0c05") {
                    "smbus"
                } else {
                    continue;
                };
                let p = e.path();
                let sub = format!("{}{}", read(&p.join("subsystem_device")), read(&p.join("subsystem_vendor")));
                items.push(format!("{tag}:{}:{}:{sub}", read(&p.join("vendor")), read(&p.join("device"))));
            }
        }
        if let Ok(m) = std::fs::read_to_string("/proc/meminfo") {
            if let Some(kb) = m.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()) {
                // MemTotal excludes reserved memory; round to GiB so it is stable across boots.
                items.push(format!("ram_gb:{}", (kb + 512 * 1024) / (1024 * 1024)));
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_order_and_case_independent() {
        let a = Fingerprint::from_items(["hid:046d:c539", "PCI:1002:7550:24241458", "hid:046d:c539"]);
        let b = Fingerprint::from_items(["pci:1002:7550:24241458", "hid:046d:c539"]);
        assert_eq!(a, b);
        assert_eq!(a.items.len(), 2);
    }

    #[test]
    fn parses_instance_ids() {
        assert_eq!(parse_vid_pid(r"HID\VID_2486&PID_3216\7&47994be&0&0000"), Some((0x2486, 0x3216)));
        assert_eq!(parse_vid_pid(r"USB\ROOT_HUB30\4&1"), None);
        assert_eq!(
            parse_pci(r"PCI\VEN_1002&DEV_7550&SUBSYS_24241458&REV_C0\6&1").as_deref(),
            Some("pci:1002:7550:24241458")
        );
    }

    #[test]
    fn probe_runs_and_is_stable() {
        let a = probe(None, false);
        let b = probe(None, false);
        assert_eq!(a, b, "two probes of the same machine must match");
        assert_ne!(probe(None, true).hash, a.hash, "the network setting is part of the fingerprint");
    }
}
