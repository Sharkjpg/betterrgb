//! BetterRGB-managed OpenRGB instance: its own config directory, automatic detector pruning
//! and the startup hardware check.
//!
//! Layout of the managed directory (`<BetterRGB config>/openrgb/`):
//!
//! * `OpenRGB.json`: OpenRGB's settings. Seeded once from the user's standalone OpenRGB
//!   config (detector toggles, SMBus quirks), then owned by BetterRGB.
//! * `sizes.ors`: ARGB zone sizes. Re-copied from the standalone config whenever that one is
//!   newer, because zone sizes are set in OpenRGB's own UI and BetterRGB never resizes zones.
//! * `hardware_fingerprint.json`: [`HardwareState`]: the fingerprint the pruned config was
//!   made for, the controllers found (last known good) and the detectors BetterRGB disabled.
//! * `logs/`: OpenRGB's logs; a scan runs with `--loglevel debug` so the log names each
//!   detector before it runs, which maps controllers back to detector keys.
//!
//! Flow (driven by the OpenRGB backend, see `openrgb.rs`):
//!
//! 1. [`decide`]: full scan on first run, when the fingerprint changed, when the last scan
//!    could not be pruned safely, or on `--rescan-hardware`; otherwise a normal start.
//! 2. Scan: [`prepare_scan_config`] re-enables the detectors BetterRGB pruned earlier (never the
//!    ones the user disabled) and keeps network detectors off unless network devices are on.
//! 3. After the scan instance has been enumerated and stopped, [`finish_scan`] maps controllers
//!    to detectors and turns every unused detector off, then OpenRGB restarts with that config.
//! 4. A normal start that finds fewer controllers than the last known good state triggers one
//!    automatic full rescan.

pub mod fingerprint;
pub mod process;
pub mod profile;

pub use fingerprint::Fingerprint;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const OPENRGB_JSON: &str = "OpenRGB.json";
pub const SIZES_FILE: &str = "sizes.ors";
pub const STATE_FILE: &str = "hardware_fingerprint.json";
pub const STATE_VERSION: u32 = 1;
/// A scan that could not prune is retried on later starts this many times, then given up
/// until the hardware changes (a scan costs one extra OpenRGB restart).
pub const MAX_FAILED_SCANS: u32 = 3;

/// Detectors that probe the network (UDP broadcasts, mDNS, HTTP polling) or need a configured
/// IP. Off unless network devices are enabled in BetterRGB; never pruned while enabled,
/// because the hardware fingerprint cannot see new network lights.
pub const NETWORK_DETECTORS: &[&str] = &[
    "DDP",
    "E1.31",
    "Elgato Light Strip",
    "ElgatoKeyLight",
    "Espurna",
    "Govee",
    "KasaSmart",
    "LIFX",
    "Nanoleaf",
    "Philips Hue",
    "Philips Wiz",
    "WLED",
    "Yeelight",
];

pub fn is_network_detector(name: &str) -> bool {
    NETWORK_DETECTORS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Persisted next to the managed `OpenRGB.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareState {
    pub version: u32,
    pub fingerprint: Fingerprint,
    /// Controller names OpenRGB reported after the last good scan (sorted, with duplicates).
    pub controllers: Vec<String>,
    /// Detector keys that produced those controllers.
    pub active_detectors: Vec<String>,
    /// Detector keys BetterRGB switched off. Only these are re-enabled for a rescan.
    pub pruned: Vec<String>,
    /// False when the scan could not map every controller to a detector (nothing was pruned).
    pub prune_ok: bool,
    /// Scans in a row that could not prune; retried on the next starts up to [`MAX_FAILED_SCANS`].
    pub failed_scans: u32,
    /// Unix seconds.
    pub saved_at: u64,
}

/// The managed OpenRGB config directory.
#[derive(Clone, Debug)]
pub struct ManagedDir {
    pub dir: PathBuf,
}

impl ManagedDir {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ManagedDir { dir: dir.into() }
    }

    pub fn json_path(&self) -> PathBuf {
        self.dir.join(OPENRGB_JSON)
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.dir.join("logs")
    }

    pub fn load_state(&self) -> Option<HardwareState> {
        let s = std::fs::read_to_string(self.state_path()).ok()?;
        serde_json::from_str::<HardwareState>(&s).ok().filter(|s| s.version == STATE_VERSION)
    }

    pub fn save_state(&self, st: &HardwareState) -> std::io::Result<()> {
        write_atomic(&self.state_path(), &serde_json::to_vec_pretty(st).map_err(std::io::Error::other)?)
    }

    pub fn load_json(&self) -> Option<Value> {
        let s = std::fs::read_to_string(self.json_path()).ok()?;
        serde_json::from_str::<Value>(&s).ok().filter(Value::is_object)
    }

    pub fn save_json(&self, v: &Value) -> std::io::Result<()> {
        write_atomic(&self.json_path(), &serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?)
    }

    /// Creates the directory and seeds it from the user's standalone OpenRGB config (once for
    /// `OpenRGB.json`; `sizes.ors` whenever the standalone copy is newer). Returns true if a
    /// managed `OpenRGB.json` existed before this call.
    pub fn prepare(&self, standalone: Option<&Path>) -> std::io::Result<bool> {
        std::fs::create_dir_all(&self.dir)?;
        let existed = self.json_path().exists();
        if let Some(src) = standalone {
            if !existed {
                let user = src.join(OPENRGB_JSON);
                if std::fs::read_to_string(&user).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).is_some() {
                    std::fs::copy(&user, self.json_path())?;
                    crate::log::info(&format!("seeded managed OpenRGB config from {}", user.display()));
                }
            }
            let (us, ours) = (src.join(SIZES_FILE), self.dir.join(SIZES_FILE));
            let newer = match (std::fs::metadata(&us).and_then(|m| m.modified()), std::fs::metadata(&ours).and_then(|m| m.modified())) {
                (Ok(a), Ok(b)) => a > b,
                (Ok(_), Err(_)) => true,
                _ => false,
            };
            if newer {
                std::fs::copy(&us, &ours)?;
            }
        }
        Ok(existed)
    }

    /// Text of the detection log written by the OpenRGB we started at `since`.
    ///
    /// OpenRGB 1.0 opens its log before it parses `--config`, so the log lands in the
    /// standalone config's `logs/` folder, next to logs of any other OpenRGB instance. A log
    /// there only counts if it names our config dir (`[CLI] Setting config directory to ...`).
    /// Logs inside the managed dir (other OpenRGB versions) are ours by location.
    pub fn scan_log(&self, since: std::time::SystemTime, standalone: Option<&Path>) -> Option<String> {
        let marker = format!("Setting config directory to {}", self.dir.display());
        let mut cands: Vec<(std::time::SystemTime, PathBuf, bool)> = Vec::new();
        let dirs = std::iter::once((self.logs_dir(), false)).chain(standalone.map(|s| (s.join("logs"), true)));
        for (dir, need_marker) in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let Some(t) = e.metadata().ok().and_then(|m| m.modified().ok()) else { continue };
                if t + std::time::Duration::from_secs(2) >= since {
                    cands.push((t, e.path(), need_marker));
                }
            }
        }
        cands.sort_by_key(|c| std::cmp::Reverse(c.0));
        cands.into_iter().find_map(|(_, p, need_marker)| {
            let text = std::fs::read_to_string(&p).ok()?;
            (!need_marker || text.contains(&marker)).then_some(text)
        })
    }
}

/// The user's standalone OpenRGB config directory (`%APPDATA%\OpenRGB`, `~/.config/OpenRGB`).
pub fn standalone_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("APPDATA").ok().map(|a| PathBuf::from(a).join("OpenRGB"))
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("OpenRGB"))
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------------------------------
// Startup decision
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlan {
    /// Start with the saved (pruned) config; no full bus scan.
    Normal,
    /// Full detector scan, then prune and restart.
    Scan { reason: String },
}

pub fn decide(json_exists: bool, saved: Option<&HardwareState>, current: &Fingerprint, force: bool, prune: bool) -> LaunchPlan {
    let scan = |r: &str| LaunchPlan::Scan { reason: r.to_string() };
    if force {
        return scan("rescan requested (--rescan-hardware)");
    }
    if !json_exists {
        return scan("first run: no managed OpenRGB.json");
    }
    let Some(st) = saved else { return scan("no saved hardware fingerprint") };
    if st.fingerprint.hash != current.hash {
        return LaunchPlan::Scan { reason: format!("hardware changed: {}", current.describe_diff(&st.fingerprint)) };
    }
    if prune && !st.prune_ok && st.failed_scans < MAX_FAILED_SCANS {
        return LaunchPlan::Scan { reason: format!("retrying detector pruning (attempt {})", st.failed_scans + 1) };
    }
    LaunchPlan::Normal
}

/// True if a normal start found fewer controllers than the last known good state, i.e. some
/// detection failed (bus busy, device asleep) and one full rescan should run.
pub fn detection_regressed(saved: &HardwareState, found: &[String]) -> bool {
    if found.len() < saved.controllers.len() {
        return true;
    }
    // Same count but a known controller is missing (a different one appeared instead).
    let mut have: BTreeMap<&str, usize> = BTreeMap::new();
    for f in found {
        *have.entry(f.as_str()).or_default() += 1;
    }
    let mut want: BTreeMap<&str, usize> = BTreeMap::new();
    for c in &saved.controllers {
        *want.entry(c.as_str()).or_default() += 1;
    }
    want.iter().any(|(k, n)| have.get(k).copied().unwrap_or(0) < *n)
}

// ---------------------------------------------------------------------------------------
// OpenRGB.json detector section
// ---------------------------------------------------------------------------------------

/// `json["Detectors"]["detectors"]`, created if missing.
pub fn detectors_mut(json: &mut Value) -> &mut Map<String, Value> {
    if !json.is_object() {
        *json = Value::Object(Map::new());
    }
    let root = json.as_object_mut().unwrap();
    let det = root.entry("Detectors").or_insert_with(|| Value::Object(Map::new()));
    if !det.is_object() {
        *det = Value::Object(Map::new());
    }
    let inner = det.as_object_mut().unwrap().entry("detectors").or_insert_with(|| Value::Object(Map::new()));
    if !inner.is_object() {
        *inner = Value::Object(Map::new());
    }
    inner.as_object_mut().unwrap()
}

/// Detector keys currently enabled. OpenRGB treats a missing key as enabled; only listed keys
/// are returned here.
pub fn enabled_detectors(json: &Value) -> Vec<String> {
    json.get("Detectors")
        .and_then(|d| d.get("detectors"))
        .and_then(Value::as_object)
        .map(|m| m.iter().filter(|(_, v)| v.as_bool().unwrap_or(true)).map(|(k, _)| k.clone()).collect())
        .unwrap_or_default()
}

/// Before a full scan: re-enable what BetterRGB pruned before, set network detectors to the
/// user's network setting. Detectors the user disabled (not in `pruned`) stay disabled.
pub fn prepare_scan_config(json: &mut Value, pruned: &[String], network: bool) {
    let det = detectors_mut(json);
    for name in pruned {
        if !is_network_detector(name) {
            det.insert(name.clone(), Value::Bool(true));
        }
    }
    for name in NETWORK_DETECTORS {
        det.insert((*name).to_string(), Value::Bool(network));
    }
}

/// Turns off every enabled detector not in `active` (network detectors are left as they are
/// when `network` is on). Returns the keys that were switched off, sorted.
pub fn prune(json: &mut Value, active: &BTreeSet<String>, network: bool) -> Vec<String> {
    let det = detectors_mut(json);
    let mut off = Vec::new();
    for (k, v) in det.iter_mut() {
        let enabled = v.as_bool().unwrap_or(true);
        if !enabled || active.contains(k) || (network && is_network_detector(k)) {
            continue;
        }
        *v = Value::Bool(false);
        off.push(k.clone());
    }
    off.sort();
    off
}

// ---------------------------------------------------------------------------------------
// Detection log → detector mapping
// ---------------------------------------------------------------------------------------

/// The message part of an OpenRGB log line (`5261  |Info:    [X] Registering RGB controller`).
fn log_message(line: &str) -> &str {
    let after_bar = line.split_once('|').map(|(_, r)| r).unwrap_or(line);
    let msg = match after_bar.split_once(':') {
        Some((lvl, rest)) if lvl.len() <= 8 && lvl.chars().all(|c| c.is_ascii_alphabetic()) => rest,
        _ => after_bar,
    };
    msg.trim()
}

/// Reads a debug-level detection log: returns, for every registered controller in order, the
/// detector that was running when it registered (`[X] is enabled` immediately before it).
pub fn parse_detection_log(text: &str) -> Vec<(String, Option<String>)> {
    const ENABLED: &str = "] is enabled";
    const REG: &str = "] Registering RGB controller";
    let mut current: Option<String> = None;
    let mut out = Vec::new();
    for line in text.lines() {
        let m = log_message(line);
        if !m.starts_with('[') {
            continue;
        }
        if let Some(name) = m.strip_suffix(ENABLED) {
            current = Some(name[1..].to_string());
        } else if let Some(name) = m.strip_suffix(REG) {
            out.push((name[1..].to_string(), current.clone()));
        } else if m.starts_with("[ResourceManager] Calling Post-detection") {
            current = None;
        }
    }
    out
}

/// Maps every controller name to the detector key(s) that produced it: first from the debug
/// log, then by name (detector key equal to, or containing, the controller name, if unique).
/// `Err` lists the controllers that could not be mapped; nothing must be pruned then.
pub fn map_controllers(
    controllers: &[String],
    log: &[(String, Option<String>)],
    detector_keys: &[String],
) -> Result<BTreeSet<String>, Vec<String>> {
    let keys: BTreeSet<&str> = detector_keys.iter().map(String::as_str).collect();
    let mut active = BTreeSet::new();
    let mut unmapped = Vec::new();
    for c in controllers {
        let from_log: Vec<&String> =
            log.iter().filter(|(n, d)| n == c && d.as_deref().map(|d| keys.contains(d)).unwrap_or(false)).filter_map(|(_, d)| d.as_ref()).collect();
        if !from_log.is_empty() {
            active.extend(from_log.into_iter().cloned());
            continue;
        }
        if keys.contains(c.as_str()) {
            active.insert(c.clone());
            continue;
        }
        let lc = c.to_lowercase();
        let cands: Vec<&&str> = keys.iter().filter(|k| {
            let lk = k.to_lowercase();
            lk.contains(&lc) || (lk.len() >= 6 && lc.contains(&lk))
        }).collect();
        if cands.len() == 1 {
            active.insert(cands[0].to_string());
        } else {
            unmapped.push(c.clone());
        }
    }
    if unmapped.is_empty() {
        Ok(active)
    } else {
        Err(unmapped)
    }
}

/// Outcome of [`finish_scan`].
#[derive(Debug, PartialEq)]
pub struct ScanResult {
    pub state: HardwareState,
    pub pruned_now: usize,
    pub unmapped: Vec<String>,
}

/// After a full scan (OpenRGB already stopped, so it cannot rewrite the file): map the found
/// controllers to detectors, prune `json` in place and build the new [`HardwareState`].
pub fn finish_scan(
    json: &mut Value,
    controllers: &[String],
    log_text: &str,
    fingerprint: Fingerprint,
    prior_pruned: &[String],
    network: bool,
) -> ScanResult {
    let mut controllers: Vec<String> = controllers.to_vec();
    controllers.sort();
    let keys: Vec<String> = detectors_mut(json).keys().cloned().collect();
    let log = parse_detection_log(log_text);
    // Nothing found (no permissions, everything failed): never prune down to zero detectors.
    let mapped = if controllers.is_empty() { Err(Vec::new()) } else { map_controllers(&controllers, &log, &keys) };
    match mapped {
        Ok(active) => {
            let pruned_now = prune(json, &active, network);
            // Still-off detectors pruned earlier stay ours, so a later rescan re-enables them.
            let mut pruned: BTreeSet<String> = pruned_now.iter().cloned().collect();
            pruned.extend(prior_pruned.iter().filter(|p| keys.contains(p) && !active.contains(*p)).cloned());
            ScanResult {
                pruned_now: pruned_now.len(),
                unmapped: Vec::new(),
                state: HardwareState {
                    version: STATE_VERSION,
                    fingerprint,
                    controllers,
                    active_detectors: active.into_iter().collect(),
                    pruned: pruned.into_iter().collect(),
                    prune_ok: true,
                    failed_scans: 0,
                    saved_at: now_unix(),
                },
            }
        }
        Err(unmapped) => ScanResult {
            pruned_now: 0,
            unmapped,
            state: HardwareState {
                version: STATE_VERSION,
                fingerprint,
                controllers,
                active_detectors: Vec::new(),
                pruned: Vec::new(),
                prune_ok: false,
                failed_scans: 0,
                saved_at: now_unix(),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LOG: &str = "\
5248  |Info:    |               Detecting I2C PCI devices            |
5249  |Debug:   [Gigabyte Radeon RX 9070 XT GAMING] is enabled
5250  |Debug:   [Gigabyte Radeon RX 9070 XT GAMING OC] is enabled
5261  |Info:    [Gigabyte Radeon RX 9070 XT GAMING OC] Registering RGB controller
5262  |Debug:   [ASUS TUF Radeon RX 9070 XT Gaming OC] is enabled
5263  |Debug:   [Airgoo AG-DRGB16] is enabled
5272  |Info:    [Airgoo AG-DRGB16] Registering RGB controller
5300  |Debug:   [Logitech Lightspeed Receiver] is enabled
5343  |Info:    Count of connected devices to C539: 1
6455  |Info:    [G Pro Wireless Gaming Mouse] Registering RGB controller
6456  |Debug:   [E1.31] is disabled
6605  |Info:    [ResourceManager] Calling Post-detection callbacks
";

    fn cfg() -> Value {
        json!({ "UserInterface": {"x": 1}, "Detectors": { "detectors": {
            "Gigabyte Radeon RX 9070 XT GAMING": true,
            "Gigabyte Radeon RX 9070 XT GAMING OC": true,
            "ASUS TUF Radeon RX 9070 XT Gaming OC": true,
            "Airgoo AG-DRGB16": true,
            "Logitech Lightspeed Receiver": true,
            "Logitech G Pro Wireless Gaming Mouse (wired)": true,
            "Corsair Vengeance": false,
            "E1.31": false
        }}})
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn log_maps_controllers_to_the_detector_that_ran() {
        let pairs = parse_detection_log(LOG);
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[2], ("G Pro Wireless Gaming Mouse".into(), Some("Logitech Lightspeed Receiver".into())));
    }

    #[test]
    fn prune_disables_unused_and_keeps_active() {
        let mut j = cfg();
        let ctrls = names(&["Airgoo AG-DRGB16", "Gigabyte Radeon RX 9070 XT GAMING OC", "G Pro Wireless Gaming Mouse"]);
        let r = finish_scan(&mut j, &ctrls, LOG, Fingerprint::from_items(["hid:1:2"]), &[], false);
        assert!(r.state.prune_ok);
        let d = &j["Detectors"]["detectors"];
        for on in ["Airgoo AG-DRGB16", "Gigabyte Radeon RX 9070 XT GAMING OC", "Logitech Lightspeed Receiver"] {
            assert_eq!(d[on], true, "{on} produced a controller and must stay enabled");
        }
        for off in ["Gigabyte Radeon RX 9070 XT GAMING", "ASUS TUF Radeon RX 9070 XT Gaming OC", "Logitech G Pro Wireless Gaming Mouse (wired)"] {
            assert_eq!(d[off], false, "{off} found nothing and must be pruned");
        }
        assert_eq!(r.pruned_now, 3);
        assert_eq!(r.state.pruned.len(), 3, "user-disabled detectors are not recorded as ours");
        assert_eq!(j["UserInterface"]["x"], 1, "other settings are preserved");
        assert_eq!(enabled_detectors(&j).len(), 3);
    }

    #[test]
    fn rescan_reenables_only_what_betterrgb_pruned() {
        let mut j = cfg();
        let ctrls = names(&["Airgoo AG-DRGB16"]);
        let r = finish_scan(&mut j, &ctrls, LOG, Fingerprint::default(), &[], false);
        prepare_scan_config(&mut j, &r.state.pruned, false);
        let d = &j["Detectors"]["detectors"];
        assert_eq!(d["ASUS TUF Radeon RX 9070 XT Gaming OC"], true);
        assert_eq!(d["Corsair Vengeance"], false, "the user's own choice survives a rescan");
        assert_eq!(d["E1.31"], false);
        assert_eq!(d["Philips Hue"], false, "network detectors are written explicitly off");
        prepare_scan_config(&mut j, &[], true);
        assert_eq!(j["Detectors"]["detectors"]["Philips Hue"], true);
    }

    #[test]
    fn network_detectors_are_not_pruned_when_enabled() {
        let mut j = cfg();
        prepare_scan_config(&mut j, &[], true);
        let off = prune(&mut j, &BTreeSet::new(), true);
        assert!(!off.iter().any(|k| is_network_detector(k)));
        assert_eq!(j["Detectors"]["detectors"]["Nanoleaf"], true);
    }

    #[test]
    fn unmapped_controller_blocks_pruning() {
        let mut j = cfg();
        let before = j.clone();
        let r = finish_scan(&mut j, &names(&["Mystery Light"]), "", Fingerprint::default(), &[], false);
        assert!(!r.state.prune_ok);
        assert_eq!(r.unmapped, names(&["Mystery Light"]));
        assert_eq!(j, before, "nothing is disabled when a controller cannot be mapped");
        let r = finish_scan(&mut j, &[], LOG, Fingerprint::default(), &[], false);
        assert!(!r.state.prune_ok, "a scan that found nothing must not disable every detector");
        assert_eq!(j, before);
    }

    #[test]
    fn name_fallback_without_debug_log() {
        let keys = names(&["Airgoo AG-DRGB16", "Airgoo AG-DRGB04", "Logitech G203 Lightsync"]);
        let m = map_controllers(&names(&["Airgoo AG-DRGB16", "G203 Lightsync"]), &[], &keys).unwrap();
        assert_eq!(m.into_iter().collect::<Vec<_>>(), names(&["Airgoo AG-DRGB16", "Logitech G203 Lightsync"]));
    }

    #[test]
    fn fingerprint_diff_drives_rescan() {
        let base = Fingerprint::from_items(["hid:2486:3216", "hid:046d:c539", "pci:1002:7550:24241458"]);
        let st = HardwareState { version: STATE_VERSION, fingerprint: base.clone(), prune_ok: true, ..Default::default() };
        assert_eq!(decide(true, Some(&st), &base, false, true), LaunchPlan::Normal, "identical hardware skips the scan");
        let same_reordered = Fingerprint::from_items(["pci:1002:7550:24241458", "hid:046d:c539", "hid:2486:3216"]);
        assert_eq!(decide(true, Some(&st), &same_reordered, false, true), LaunchPlan::Normal);

        let added = Fingerprint::from_items(["hid:2486:3216", "hid:046d:c539", "pci:1002:7550:24241458", "hid:1b1c:0c32"]);
        match decide(true, Some(&st), &added, false, true) {
            LaunchPlan::Scan { reason } => assert!(reason.contains("added hid:1b1c:0c32"), "{reason}"),
            p => panic!("new VID:PID must rescan, got {p:?}"),
        }
        let removed = Fingerprint::from_items(["hid:2486:3216", "pci:1002:7550:24241458"]);
        match decide(true, Some(&st), &removed, false, true) {
            LaunchPlan::Scan { reason } => assert!(reason.contains("removed hid:046d:c539"), "{reason}"),
            p => panic!("removed VID:PID must rescan, got {p:?}"),
        }
        assert!(matches!(decide(false, Some(&st), &base, false, true), LaunchPlan::Scan { .. }), "no OpenRGB.json = first run");
        assert!(matches!(decide(true, None, &base, false, true), LaunchPlan::Scan { .. }));
        assert!(matches!(decide(true, Some(&st), &base, true, true), LaunchPlan::Scan { .. }), "--rescan-hardware");
        let failed = HardwareState { prune_ok: false, failed_scans: 1, ..st.clone() };
        assert!(matches!(decide(true, Some(&failed), &base, false, true), LaunchPlan::Scan { .. }), "unpruned config is retried");
        assert_eq!(decide(true, Some(&failed), &base, false, false), LaunchPlan::Normal, "not when pruning is off");
        let gave_up = HardwareState { failed_scans: MAX_FAILED_SCANS, ..failed };
        assert_eq!(decide(true, Some(&gave_up), &base, false, true), LaunchPlan::Normal, "bounded retries");
    }

    #[test]
    fn detection_regression_guard() {
        let st = HardwareState { controllers: names(&["A", "B", "B"]), ..Default::default() };
        assert!(!detection_regressed(&st, &names(&["B", "A", "B"])));
        assert!(!detection_regressed(&st, &names(&["B", "A", "B", "C"])), "extra devices are fine");
        assert!(detection_regressed(&st, &names(&["A", "B"])));
        assert!(detection_regressed(&st, &names(&["A", "B", "C"])), "same count, a known one missing");
    }

    #[test]
    fn scan_log_only_accepts_our_instance_in_the_shared_log_folder() {
        let base = std::env::temp_dir().join(format!("brgb-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let m = ManagedDir::new(base.join("managed"));
        let logs = base.join("standalone").join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let since = std::time::SystemTime::now();
        std::fs::write(logs.join("a.log"), format!("1 |Info:    [CLI] Setting config directory to {}\n{LOG}", m.dir.display())).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(logs.join("b.log"), "another OpenRGB instance, newer\n").unwrap();
        let t = m.scan_log(since, Some(&base.join("standalone"))).expect("our log");
        assert!(t.contains("Registering"), "picked the log that names our config dir");
        assert!(m.scan_log(since, None).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn managed_dir_seeds_from_standalone_and_roundtrips() {
        let base = std::env::temp_dir().join(format!("brgb-mgr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let user = base.join("user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join(OPENRGB_JSON), serde_json::to_vec(&cfg()).unwrap()).unwrap();
        std::fs::write(user.join(SIZES_FILE), b"sizes").unwrap();
        let m = ManagedDir::new(base.join("managed"));
        assert!(!m.prepare(Some(&user)).unwrap());
        assert_eq!(m.load_json().unwrap(), cfg());
        assert_eq!(std::fs::read(m.dir.join(SIZES_FILE)).unwrap(), b"sizes");
        // A second prepare does not overwrite the managed (possibly pruned) config.
        let mut j = m.load_json().unwrap();
        detectors_mut(&mut j).insert("Airgoo AG-DRGB16".into(), Value::Bool(false));
        m.save_json(&j).unwrap();
        assert!(m.prepare(Some(&user)).unwrap());
        assert_eq!(m.load_json().unwrap()["Detectors"]["detectors"]["Airgoo AG-DRGB16"], false);
        let st = HardwareState { version: STATE_VERSION, controllers: names(&["A"]), ..Default::default() };
        m.save_state(&st).unwrap();
        assert_eq!(m.load_state().unwrap(), st);
        let _ = std::fs::remove_dir_all(&base);
    }
}
