//! Persistent daemon configuration (`config.json` in the config directory).

use crate::canvas::{CanvasSize, Placement};
use crate::hardware::openrgb::OpenRgbConfig;
use betterrgb_presets::ParamMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    Openrgb,
    Mock,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub enabled: bool,
    /// Frames per second cap; `None` = automatic (60 USB, 15 SMBus/I2C, 30 network).
    pub fps_cap: Option<u32>,
    /// 0..=100
    pub brightness: u8,
    pub placement: Option<Placement>,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        DeviceSettings { enabled: true, fps_cap: None, brightness: 100, placement: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub backend: BackendKind,
    pub mock_profile: String,
    pub openrgb: OpenRgbConfig,
    pub canvas: CanvasSize,
    /// 0..=100
    pub brightness: u8,
    pub paused: bool,
    pub active_preset: String,
    pub preset_params: BTreeMap<String, ParamMap>,
    pub favorites: BTreeSet<String>,
    pub devices: BTreeMap<String, DeviceSettings>,
    /// Local HTTP API port (127.0.0.1 only).
    pub api_port: u16,
    /// Path to the UI executable launched from the tray. Empty = next to the daemon.
    pub ui_executable: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            backend: BackendKind::Openrgb,
            mock_profile: "default".into(),
            openrgb: OpenRgbConfig::default(),
            canvas: CanvasSize::default(),
            brightness: 100,
            paused: false,
            active_preset: "cyber-blue-purple".into(),
            preset_params: BTreeMap::new(),
            favorites: BTreeSet::new(),
            devices: BTreeMap::new(),
            api_port: 47215,
            ui_executable: String::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
                crate::log::warn(&format!("config {} is invalid ({e}); using defaults", path.display()));
                let _ = std::fs::copy(path, path.with_extension("json.bad"));
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let s = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::paths::write_private(path, &s)
    }
}
