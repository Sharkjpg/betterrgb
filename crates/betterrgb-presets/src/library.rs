//! The `presets/` directory: discovery and mtime-polling hot reload.
//!
//! Polling (default every 500 ms) is used instead of OS file-watch APIs: it is
//! dependency-free, identical on Windows and Linux, works on network/WSL mounts and costs a
//! handful of `stat` calls per tick.

use crate::runtime::{PresetError, PresetModule, PresetRuntime};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

pub struct PresetEntry {
    pub id: String,
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub len: u64,
    /// Last successfully loaded version (kept when a later edit fails to load).
    pub module: Option<Rc<PresetModule>>,
    /// Error of the most recent load attempt, if it failed.
    pub error: Option<PresetError>,
    /// Bumped on every successful (re)load.
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryChange {
    Added(String),
    Reloaded(String),
    Failed(String),
    Removed(String),
}

pub struct PresetLibrary {
    dir: PathBuf,
    entries: BTreeMap<String, PresetEntry>,
}

/// Preset ids are file stems restricted to `[a-z0-9_-]`, max 48 chars.
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl PresetLibrary {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        PresetLibrary { dir: dir.into(), entries: BTreeMap::new() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn entries(&self) -> impl Iterator<Item = &PresetEntry> {
        self.entries.values()
    }

    pub fn get(&self, id: &str) -> Option<&PresetEntry> {
        self.entries.get(id)
    }

    pub fn module(&self, id: &str) -> Option<Rc<PresetModule>> {
        self.entries.get(id).and_then(|e| e.module.clone())
    }

    pub fn path_for(&self, id: &str) -> Option<PathBuf> {
        is_valid_id(id).then(|| self.dir.join(format!("{id}.lua")))
    }

    /// Scans the directory, (re)loading new or modified files. Returns what changed.
    pub fn scan(&mut self, rt: &PresetRuntime) -> Vec<LibraryChange> {
        let mut changes = Vec::new();
        let mut seen = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                if path.extension().and_then(|e| e.to_str()) != Some("lua") {
                    continue;
                }
                let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string()) else {
                    continue;
                };
                if !is_valid_id(&id) {
                    continue;
                }
                let md = match ent.metadata() {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                seen.push(id.clone());
                let (modified, len) = (md.modified().ok(), md.len());
                let unchanged = self
                    .entries
                    .get(&id)
                    .map(|e| e.modified == modified && e.len == len)
                    .unwrap_or(false);
                if unchanged {
                    continue;
                }
                let is_new = !self.entries.contains_key(&id);
                let result = fs::read_to_string(&path)
                    .map_err(|e| PresetError { kind: crate::ErrorKind::Syntax, message: format!("read failed: {e}") })
                    .and_then(|src| rt.load_module(&id, &src));
                let entry = self.entries.entry(id.clone()).or_insert_with(|| PresetEntry {
                    id: id.clone(),
                    path: path.clone(),
                    modified: None,
                    len: 0,
                    module: None,
                    error: None,
                    revision: 0,
                });
                entry.modified = modified;
                entry.len = len;
                match result {
                    Ok(m) => {
                        entry.module = Some(m);
                        entry.error = None;
                        entry.revision += 1;
                        changes.push(if is_new { LibraryChange::Added(id) } else { LibraryChange::Reloaded(id) });
                    }
                    Err(e) => {
                        entry.error = Some(e);
                        changes.push(LibraryChange::Failed(id));
                    }
                }
            }
        }
        let removed: Vec<String> = self.entries.keys().filter(|k| !seen.contains(k)).cloned().collect();
        for id in removed {
            self.entries.remove(&id);
            changes.push(LibraryChange::Removed(id));
        }
        changes
    }
}
