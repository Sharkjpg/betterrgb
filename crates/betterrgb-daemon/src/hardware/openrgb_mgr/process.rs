//! OpenRGB child process: headless command line, kill-with-parent, CPU/RAM sampling.

use std::path::Path;
use std::process::Child;
use std::time::Duration;

/// Command line for a headless OpenRGB SDK server.
///
/// * `--server` without `--gui`: OpenRGB never creates a `QApplication`, so there is no window
///   and no tray icon (`startup.cpp` only builds the Qt UI for `RET_FLAG_START_GUI`).
/// * `--noautoconnect`: do not attach as a *client* to another OpenRGB already listening on
///   6742 (a user's standalone instance); always run our own detection.
/// * `--config <dir>`: BetterRGB's own `OpenRGB.json`, plugins and logs, so the user's
///   standalone OpenRGB settings are never touched and no third-party plugins load.
/// * `--loglevel debug` only for detector scans: the log then names every detector before it
///   runs, which is how controllers are mapped back to detector keys.
pub fn server_args(port: u16, config_dir: Option<&Path>, scan: bool) -> Vec<String> {
    let mut a = vec!["--server".to_string(), "--server-port".into(), port.to_string(), "--noautoconnect".into()];
    if let Some(d) = config_dir {
        a.push("--config".into());
        a.push(d.display().to_string());
    }
    if scan {
        a.push("--loglevel".into());
        a.push("debug".into());
    }
    a
}

/// Ties child processes to this process: when the daemon exits for any reason (clean exit,
/// crash, `taskkill /F`), the OS kills them. Windows: a job object with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; the handle closes when the daemon dies.
pub struct ChildGuard {
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

// The job handle is only used to assign processes and is closed on drop.
unsafe impl Send for ChildGuard {}

impl ChildGuard {
    #[cfg(windows)]
    pub fn new() -> Option<ChildGuard> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                windows_sys::Win32::Foundation::CloseHandle(job);
                return None;
            }
            Some(ChildGuard { job })
        }
    }

    #[cfg(not(windows))]
    pub fn new() -> Option<ChildGuard> {
        Some(ChildGuard {})
    }

    /// Puts `child` under the guard. Returns false if the OS refused.
    #[cfg(windows)]
    pub fn adopt(&self, child: &Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.job, child.as_raw_handle() as _) != 0 }
    }

    /// Linux: handled by `PR_SET_PDEATHSIG` in [`kill_with_parent`] before exec.
    #[cfg(not(windows))]
    pub fn adopt(&self, _child: &Child) -> bool {
        true
    }
}

#[cfg(windows)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

/// Linux: the child gets SIGKILL when the daemon thread that spawned it dies.
#[cfg(target_os = "linux")]
pub fn kill_with_parent(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn prctl(option: i32, arg2: u64, arg3: u64, arg4: u64, arg5: u64) -> i32;
    }
    // SAFETY: prctl(PR_SET_PDEATHSIG, SIGKILL) is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            prctl(1, 9, 0, 0, 0);
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub fn kill_with_parent(_cmd: &mut std::process::Command) {}

/// CPU time used so far and resident memory of a process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcSample {
    pub cpu: Duration,
    pub rss_bytes: u64,
}

#[cfg(windows)]
pub fn sample(pid: u32) -> Option<ProcSample> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };
    unsafe {
        let mut h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h.is_null() {
            h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        }
        if h.is_null() {
            return None;
        }
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        let mut mem: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        mem.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let rss = if K32GetProcessMemoryInfo(h, &mut mem, mem.cb) != 0 { mem.WorkingSetSize as u64 } else { 0 };
        CloseHandle(h);
        (ok != 0).then(|| ProcSample { cpu: Duration::from_nanos((ft(k) + ft(u)) * 100), rss_bytes: rss })
    }
}

#[cfg(not(windows))]
pub fn sample(pid: u32) -> Option<ProcSample> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Fields after the parenthesised command name; utime/stime are fields 14/15 (1-based).
    let rest = &stat[stat.rfind(')')? + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let rss_pages: u64 = f.get(21)?.parse().ok()?;
    // USER_HZ is 100 on every mainstream Linux build; pages are 4 KiB on x86-64.
    Some(ProcSample { cpu: Duration::from_millis(ticks * 10), rss_bytes: rss_pages * 4096 })
}

/// Logical CPU count (for "% of the whole machine").
pub fn logical_cpus() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// Measures a process for `dur`: returns (% of one core, peak-ish RSS at the end).
pub fn measure(pid: u32, dur: Duration) -> Option<(f64, u64)> {
    let a = sample(pid)?;
    let t = std::time::Instant::now();
    std::thread::sleep(dur);
    let b = sample(pid)?;
    let el = t.elapsed().as_secs_f64();
    Some(((b.cpu.saturating_sub(a.cpu)).as_secs_f64() / el * 100.0, b.rss_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_args() {
        let a = server_args(6742, Some(Path::new("C:/x/openrgb")), false);
        assert_eq!(a[..4], ["--server", "--server-port", "6742", "--noautoconnect"]);
        assert!(a.windows(2).any(|w| w[0] == "--config" && w[1] == "C:/x/openrgb"));
        assert!(!a.iter().any(|x| x == "--gui" || x == "--startminimized"), "never start the Qt UI or tray");
        assert!(!a.iter().any(|x| x == "--loglevel"));
        assert!(server_args(1, None, true).windows(2).any(|w| w == ["--loglevel", "debug"]));
    }

    #[test]
    fn samples_own_process() {
        let s = sample(std::process::id()).expect("own process is readable");
        assert!(s.rss_bytes > 0);
    }
}
