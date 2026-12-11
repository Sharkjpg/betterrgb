//! Platform paths: config directory, presets directory, runtime info file.

use std::path::{Path, PathBuf};

/// `%APPDATA%\BetterRGB` on Windows, `$XDG_CONFIG_HOME/betterrgb` (or `~/.config/betterrgb`) elsewhere.
pub fn config_dir() -> PathBuf {
    if let Ok(p) = std::env::var("BETTERRGB_CONFIG_DIR") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            return PathBuf::from(a).join("BetterRGB");
        }
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("betterrgb");
        }
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("betterrgb")
}

/// Written by the daemon at startup: `{ "port", "token", "pid", "version" }`. The UI and CLI read
/// it to find and authenticate to the daemon.
pub fn runtime_file(config_dir: &Path) -> PathBuf {
    config_dir.join("daemon.json")
}

fn has_lua_files(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("lua")))
        .unwrap_or(false)
}

/// Resolves the presets directory:
/// 1. explicit argument / `BETTERRGB_PRESETS_DIR`;
/// 2. `presets/` next to the executable (portable installs, release archives);
/// 3. a `presets/` folder in a parent of the executable (running from a source checkout);
/// 4. `<config dir>/presets`, seeded with the built-in presets on first run.
pub fn resolve_presets_dir(explicit: Option<PathBuf>, config_dir: &Path) -> PathBuf {
    if let Some(p) = explicit.or_else(|| std::env::var("BETTERRGB_PRESETS_DIR").ok().map(PathBuf::from)) {
        return p;
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for depth in 0..5 {
            let Some(d) = dir else { break };
            let cand = d.join("presets");
            if has_lua_files(&cand) && (depth == 0 || d.join("Cargo.toml").exists()) {
                return cand;
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
    }
    config_dir.join("presets")
}

/// Copies the built-in presets into `dir` if it has no presets yet.
pub fn seed_presets(dir: &Path) -> std::io::Result<usize> {
    if has_lua_files(dir) {
        return Ok(0);
    }
    std::fs::create_dir_all(dir)?;
    let mut n = 0;
    for (id, src) in betterrgb_presets::BUILTIN_PRESETS {
        let p = dir.join(format!("{id}.lua"));
        if !p.exists() {
            std::fs::write(p, src)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Writes a file atomically (temp file + rename) with owner-only permissions on Unix.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// 128-bit random hex token from the OS-seeded std hasher keys.
pub fn random_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}
