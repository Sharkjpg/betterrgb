fn main() {
    let path = std::env::args().nth(1).unwrap();
    let src = std::fs::read_to_string(&path).unwrap();
    let id = std::path::Path::new(&path).file_stem().unwrap().to_str().unwrap().to_string();
    let r = betterrgb_presets::validate_source(&id, &src, &Default::default());
    println!("{}", serde_json::to_string_pretty(&r).unwrap());
}
