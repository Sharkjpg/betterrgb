//! Minimal Windows HID access (SetupAPI + hid.dll): enumerate interfaces of one VID/PID, read
//! their top-level usage, and exchange feature reports. No driver install, no admin rights:
//! vendor collections of a keyboard are opened like any HID device.

use std::ffi::c_void;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_SetFeature, HidP_GetCaps,
    HIDP_CAPS, HIDP_STATUS_SUCCESS,
};
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

/// One HID top-level collection.
#[derive(Clone, Debug)]
pub struct HidInfo {
    /// NUL-terminated device path for `CreateFileW`.
    pub path: Vec<u16>,
    pub path_str: String,
    pub usage_page: u16,
    pub usage: u16,
    pub feature_len: u16,
}

/// Lists the HID collections of `vid:pid` that can be opened for read/write.
pub fn enumerate(vid: u16, pid: u16) -> Vec<HidInfo> {
    let needle = format!("vid_{vid:04x}&pid_{pid:04x}");
    let mut out = Vec::new();
    unsafe {
        let mut guid = std::mem::zeroed();
        HidD_GetHidGuid(&mut guid);
        let set = SetupDiGetClassDevsW(&guid, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set == -1 {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut ifd: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            ifd.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, i, &mut ifd) == 0 {
                break;
            }
            i += 1;
            let mut need = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &ifd, std::ptr::null_mut(), 0, &mut need, std::ptr::null_mut());
            if need < 8 {
                continue;
            }
            // u64 backing keeps the detail struct aligned.
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &ifd, detail, need, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                continue;
            }
            let p = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let mut len = 0usize;
            while *p.add(len) != 0 && len < 1024 {
                len += 1;
            }
            let wide = std::slice::from_raw_parts(p, len);
            let path_str = String::from_utf16_lossy(wide);
            if !path_str.to_ascii_lowercase().contains(&needle) {
                continue;
            }
            let mut path = wide.to_vec();
            path.push(0);
            let Some(dev) = HidDevice::open(&path) else { continue };
            if let Some(caps) = dev.caps() {
                out.push(HidInfo {
                    path,
                    path_str,
                    usage_page: caps.UsagePage,
                    usage: caps.Usage,
                    feature_len: caps.FeatureReportByteLength,
                });
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// An open HID collection. Closed on drop.
pub struct HidDevice {
    h: HANDLE,
}

// The handle is only used by one thread at a time (the device's writer thread owns it).
unsafe impl Send for HidDevice {}

impl HidDevice {
    pub fn open(path: &[u16]) -> Option<HidDevice> {
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(HidDevice { h })
    }

    fn caps(&self) -> Option<HIDP_CAPS> {
        unsafe {
            let mut pp = 0isize;
            if HidD_GetPreparsedData(self.h, &mut pp) == 0 {
                return None;
            }
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            let st = HidP_GetCaps(pp, &mut caps);
            HidD_FreePreparsedData(pp);
            (st == HIDP_STATUS_SUCCESS).then_some(caps)
        }
    }

    /// Sends a feature report; `data[0]` is the report id.
    pub fn set_feature(&self, data: &[u8]) -> Result<(), String> {
        let ok = unsafe { HidD_SetFeature(self.h, data.as_ptr() as *const c_void, data.len() as u32) };
        if ok == 0 {
            Err(format!("HidD_SetFeature: {}", std::io::Error::last_os_error()))
        } else {
            Ok(())
        }
    }

    /// Reads a feature report; set `buf[0]` to the report id first.
    pub fn get_feature(&self, buf: &mut [u8]) -> Result<(), String> {
        let ok = unsafe { HidD_GetFeature(self.h, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
        if ok == 0 {
            Err(format!("HidD_GetFeature: {}", std::io::Error::last_os_error()))
        } else {
            Ok(())
        }
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.h);
        }
    }
}
