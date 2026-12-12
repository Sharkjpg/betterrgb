//! Minimal Windows HID access (SetupAPI + hid.dll): list HID interfaces, read their top-level
//! usage, VID/PID and strings, exchange feature reports (Sinowealth keyboards) and raw
//! input/output reports (QMK). No driver install, no admin rights: vendor collections of a
//! keyboard are opened like any HID device.

use std::ffi::c_void;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FlushQueue, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid, HidD_GetManufacturerString,
    HidD_GetPreparsedData, HidD_GetProductString, HidD_SetFeature, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};

/// One HID top-level collection (interface path).
#[derive(Clone, Debug)]
pub struct HidPath {
    /// NUL-terminated device path for `CreateFileW`.
    pub path: Vec<u16>,
    pub path_str: String,
}

/// What a collection is: usage, report sizes (report id included), USB ids and strings.
#[derive(Clone, Debug, Default)]
pub struct HidMeta {
    pub usage_page: u16,
    pub usage: u16,
    pub feature_len: u16,
    pub in_len: u16,
    pub out_len: u16,
    pub vid: u16,
    pub pid: u16,
    pub product: String,
    pub manufacturer: String,
}

/// Lists present HID collections without opening them (one SetupAPI enumeration).
pub fn list() -> Vec<HidPath> {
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
            let mut path = wide.to_vec();
            path.push(0);
            out.push(HidPath { path, path_str });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

fn hid_string(h: HANDLE, f: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> u8) -> String {
    let mut buf = [0u16; 128];
    let ok = unsafe { f(h, buf.as_mut_ptr() as *mut c_void, (buf.len() * 2) as u32) };
    if ok == 0 {
        return String::new();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Reads a collection's usage, report sizes, ids and strings. Opens it without read/write
/// access, which also works for keyboards and mice that Windows holds exclusively.
pub fn query(path: &[u16]) -> Option<HidMeta> {
    let h = unsafe {
        CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return None;
    }
    let dev = HidDevice { h };
    let caps = dev.caps()?;
    let mut attr: HIDD_ATTRIBUTES = unsafe { std::mem::zeroed() };
    attr.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
    if unsafe { HidD_GetAttributes(dev.h, &mut attr) } == 0 {
        return None;
    }
    let mut m = HidMeta {
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        feature_len: caps.FeatureReportByteLength,
        in_len: caps.InputReportByteLength,
        out_len: caps.OutputReportByteLength,
        vid: attr.VendorID,
        pid: attr.ProductID,
        ..Default::default()
    };
    // Strings are only worth a USB round trip for interfaces BetterRGB may drive.
    if m.usage_page >= 0xFF00 {
        m.product = hid_string(dev.h, HidD_GetProductString);
        m.manufacturer = hid_string(dev.h, HidD_GetManufacturerString);
    }
    Some(m)
}

/// An open HID collection with synchronous feature-report access. Closed on drop.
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

/// Interrupt-endpoint reports with timeouts (overlapped I/O), report id 0, as QMK's raw HID
/// interface uses them. A stuck device cannot hang the writer thread.
pub struct RawPort {
    h: HANDLE,
    ev: HANDLE,
    wbuf: Vec<u8>,
    rbuf: Vec<u8>,
}

unsafe impl Send for RawPort {}

const WRITE_TIMEOUT_MS: u32 = 1000;

impl RawPort {
    /// `in_len`/`out_len`: report sizes including the report id byte.
    pub fn open(path: &[u16], in_len: usize, out_len: usize) -> Option<RawPort> {
        if in_len < 2 || out_len < 2 {
            return None;
        }
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return None;
        }
        let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if ev.is_null() {
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(RawPort { h, ev, wbuf: vec![0; out_len], rbuf: vec![0; in_len] })
    }

    /// One overlapped transfer. `Ok(None)` = timed out (the transfer is cancelled).
    fn transfer(&mut self, write: bool, timeout_ms: u32) -> Result<Option<u32>, String> {
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.ev;
            let ok = if write {
                WriteFile(self.h, self.wbuf.as_ptr(), self.wbuf.len() as u32, std::ptr::null_mut(), &mut ov)
            } else {
                ReadFile(self.h, self.rbuf.as_mut_ptr(), self.rbuf.len() as u32, std::ptr::null_mut(), &mut ov)
            };
            if ok == 0 && GetLastError() != ERROR_IO_PENDING {
                return Err(format!("{}: {}", if write { "WriteFile" } else { "ReadFile" }, std::io::Error::last_os_error()));
            }
            let mut n = 0u32;
            if WaitForSingleObject(self.ev, timeout_ms) != WAIT_OBJECT_0 {
                CancelIo(self.h);
                // Wait for the cancellation so the buffers are free again.
                GetOverlappedResult(self.h, &ov, &mut n, 1);
                return Ok(None);
            }
            if GetOverlappedResult(self.h, &ov, &mut n, 0) == 0 {
                return Err(format!("HID transfer: {}", std::io::Error::last_os_error()));
            }
            Ok(Some(n))
        }
    }
}

impl super::qmk::RawHid for RawPort {
    fn payload_len(&self) -> usize {
        self.wbuf.len() - 1
    }

    fn write(&mut self, payload: &[u8]) -> Result<(), String> {
        self.wbuf.fill(0);
        let n = payload.len().min(self.wbuf.len() - 1);
        self.wbuf[1..1 + n].copy_from_slice(&payload[..n]);
        match self.transfer(true, WRITE_TIMEOUT_MS)? {
            Some(_) => Ok(()),
            None => Err("HID write timed out".into()),
        }
    }

    fn read(&mut self, buf: &mut [u8], timeout: std::time::Duration) -> Result<bool, String> {
        let ms = timeout.as_millis().clamp(1, u32::MAX as u128) as u32;
        match self.transfer(false, ms)? {
            Some(n) => {
                let n = (n as usize).min(self.rbuf.len());
                // Byte 0 is the report id.
                let data = &self.rbuf[1.min(n)..n];
                let k = data.len().min(buf.len());
                buf[..k].copy_from_slice(&data[..k]);
                buf[k..].fill(0);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn flush(&mut self) {
        unsafe {
            HidD_FlushQueue(self.h);
        }
    }
}

impl Drop for RawPort {
    fn drop(&mut self) {
        unsafe {
            CancelIo(self.h);
            CloseHandle(self.ev);
            CloseHandle(self.h);
        }
    }
}
