//! Minimal logger (stderr or a size-capped file). No dependencies, no background thread.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LEVEL: AtomicU8 = AtomicU8::new(2);
static FILE: Mutex<Option<File>> = Mutex::new(None);

/// 0 = error, 1 = warn, 2 = info, 3 = debug
pub fn set_level(l: u8) {
    LEVEL.store(l, Ordering::Relaxed);
}

pub fn parse_level(s: &str) -> u8 {
    match s {
        "error" => 0,
        "warn" => 1,
        "debug" => 3,
        _ => 2,
    }
}

/// Logs to `path` instead of stderr. The file is truncated when it is larger than 1 MiB.
pub fn to_file(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let big = std::fs::metadata(path).map(|m| m.len() > 1 << 20).unwrap_or(false);
    let f = OpenOptions::new().create(true).append(!big).write(true).truncate(big).open(path)?;
    *FILE.lock().unwrap() = Some(f);
    Ok(())
}

fn write(level: u8, tag: &str, msg: &str) {
    if level > LEVEL.load(Ordering::Relaxed) {
        return;
    }
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let line = format!("{h:02}:{m:02}:{s:02} UTC {tag} {msg}\n");
    let mut g = FILE.lock().unwrap();
    match g.as_mut() {
        Some(f) => {
            let _ = f.write_all(line.as_bytes());
        }
        None => {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }
}

pub fn error(msg: &str) {
    write(0, "ERROR", msg)
}
pub fn warn(msg: &str) {
    write(1, "WARN ", msg)
}
pub fn info(msg: &str) {
    write(2, "INFO ", msg)
}
pub fn debug(msg: &str) {
    write(3, "DEBUG", msg)
}
