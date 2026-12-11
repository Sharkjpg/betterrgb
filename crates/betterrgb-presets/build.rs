// Embeds the repository's `presets/*.lua` into the binary (used to seed a fresh install and
// by `betterrgb-cli validate-preset --builtin`).
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let dir = manifest.join("../../presets");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "lua").unwrap_or(false)).collect())
        .unwrap_or_default();
    files.sort();
    let mut code = String::from("/// Built-in presets: (id, source).\npub const BUILTIN_PRESETS: &[(&str, &str)] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let id = f.file_stem().unwrap().to_string_lossy();
        let abs = f.canonicalize().unwrap();
        code.push_str(&format!("    ({:?}, include_str!({:?})),\n", id, abs.to_string_lossy()));
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("builtin.rs");
    std::fs::write(out, code).unwrap();
}
