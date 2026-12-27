//! `betterrgb-cli`: preset tooling and a thin client for the running daemon.

use betterrgb_presets::validate::BenchResult;
use betterrgb_presets::{validate_source, ParamMap, PresetRuntime, ValidateOptions, ValidationReport};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// Usage text for the command line; its `status`, `devices`, `presets` and `params` entries advertise `--json` for status bars and scripts.
const HELP: &str = "betterrgb-cli - BetterRGB command line

PRESET TOOLS (no daemon needed):
  validate-preset <file.lua>...      Check schema, run with fuzzed params, benchmark 500 LEDs
      --all <dir>                    Validate every .lua file in a folder
      --builtin                      Validate the presets compiled into this binary
      --json                         Machine-readable output
      --leds <n> --frames <n>        Benchmark size (default 500 LEDs, 400 frames)
  new-preset <id> [--dir <dir>]      Create <id>.lua from the template
  preview <file.lua> [--seconds s] [--cols n] [--rows n] [--set key=value]...
                                     Animate a preset in the terminal (24-bit color)
  completions fish|bash              Print a tab completion script

DAEMON CLIENT:
  status [--json]                    Daemon, backend and active preset
  devices [--json]                   Devices with LED counts, bus, FPS cap, brightness
  presets [--json]                   Installed presets
  params [--json]                    Active preset's control keys, values and ranges
  set-preset <id> [key=value]...     Activate a preset (optionally with parameters)
  random-preset                      Switch to a random other preset (for a hotkey)
  set-param <key=value>...           Change parameters of the active preset
  step-param <id> <delta>            Step a slider of the active preset (+0.1 / -0.1)
  reset-params                       Restore the active preset's default parameters
  pause | resume                     Blank / resume lighting
  brightness [0-100|+n|-n]           Show, set or step global brightness (+10 / -10)
  device <key> [--enable|--disable] [--fps <n|auto>] [--brightness <0-100>]
         [--zone <name> [--reverse|--forward] [--color-order <RGB|GRB|BRG|...>]]
                                     Per-device settings; --zone ones apply to one channel
  identify <key> [zone] [--seconds s] Light only that device/channel for a few seconds
                                     (first LED green, last LED red); `identify --stop`
  resync                             Re-take direct mode and resend lighting (after another
                                     RGB app interfered)
  start-openrgb                      Start the OpenRGB SDK server now (when it is not running)
  shutdown                           Stop the daemon
";

// Every word `run` accepts as a command; both completion scripts are filled from this one list.
const COMMANDS: &str = "validate-preset validate new-preset preview completions status devices presets params set-preset \
random-preset set-param step-param reset-params pause resume brightness device identify resync start-openrgb shutdown help -h --help -V --version";

// Fish script. @COMMANDS@ is replaced with the list above.
const FISH: &str = include_str!("completions.fish");

// Bash script. @COMMANDS@ is replaced with the list above.
const BASH: &str = include_str!("completions.bash");

// Picks the script for exactly one known shell name and fills in the command list.
fn completion_script(args: &[String]) -> Result<String, String> {
    let template = match args {
        [shell] if shell == "fish" => FISH,
        [shell] if shell == "bash" => BASH,
        _ => return Err("usage: betterrgb-cli completions fish|bash".into()),
    };
    // include_str! keeps the CRLF of a Windows checkout, which shells reject, so line ends are normalised.
    Ok(template.replace("\r\n", "\n").replace("@COMMANDS@", COMMANDS))
}

// Ids that `set-preset` can activate, for tab completion.
fn preset_ids(presets: &Value) -> Vec<&str> {
    let list = presets.as_array().into_iter().flatten();
    // Failed presets cannot be activated. Invalid ids are dropped because `compgen -W` would expand shell syntax in them.
    list.filter(|p| p["loaded"] != false).filter_map(|p| p["id"].as_str()).filter(|id| betterrgb_presets::is_valid_id(id)).collect()
}

fn main() {
    #[cfg(unix)]
    {
        // Behave like a normal Unix tool when piped into `head` (exit quietly on SIGPIPE).
        extern "C" {
            fn signal(sig: i32, h: usize) -> usize;
        }
        unsafe { signal(13, 0) };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    };
    std::process::exit(code);
}

fn run(args: &[String]) -> Result<i32, String> {
    let Some(cmd) = args.first() else {
        print!("{HELP}");
        return Ok(0);
    };
    let rest = &args[1..];
    match cmd.as_str() {
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            Ok(0)
        }
        "-V" | "--version" => {
            println!("betterrgb-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "validate-preset" | "validate" => validate_cmd(rest),
        "new-preset" => new_preset(rest),
        "preview" => preview(rest),
        // Prints the script and exits 0 without ever contacting the daemon; bad arguments return the usage error.
        "completions" => completion_script(rest).map(|s| { print!("{s}"); 0 }),
        "status" => status_cmd(rest),
        "devices" => devices_cmd(rest),
        "presets" => presets_cmd(rest),
        "params" => params_cmd(rest),
        "set-preset" => {
            let id = rest.first().ok_or("set-preset needs a preset id")?;
            let params = parse_kv(&rest[1..])?;
            daemon_print(api("POST", "/api/active", Some(json!({ "id": id, "params": params })))?)
        }
        // One random switch per run, made for hotkeys.
        "random-preset" => random_preset_cmd(),
        "set-param" => daemon_print(api("PATCH", "/api/active/params", Some(Value::Object(parse_kv(rest)?)))?),
        // Moves one slider relative to its current value, made for hotkeys.
        "step-param" => step_param_cmd(rest),
        // Sends the same request as the Gallery's "Reset to defaults" button.
        "reset-params" => reset_params_cmd(rest),
        "pause" => daemon_print(api("POST", "/api/settings", Some(json!({ "paused": true })))?),
        "resume" => daemon_print(api("POST", "/api/settings", Some(json!({ "paused": false })))?),
        // Show, set or step the global (master) brightness.
        "brightness" => brightness_cmd(rest),
        "device" => device_cmd(rest),
        "identify" => identify_cmd(rest),
        "resync" => daemon_print(api("POST", "/api/resync", None)?),
        "start-openrgb" => daemon_print(api("POST", "/api/openrgb/start", None)?),
        "shutdown" => daemon_print(api("POST", "/api/shutdown", None)?),
        o => Err(format!("unknown command '{o}' (see --help)")),
    }
}

// ----------------------------------------------------------------------------------------
// validate-preset
// ----------------------------------------------------------------------------------------

fn validate_cmd(args: &[String]) -> Result<i32, String> {
    let mut files: Vec<(String, String)> = Vec::new(); // (id, source)
    let mut as_json = false;
    let mut opts = ValidateOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--builtin" => {
                for (id, src) in betterrgb_presets::BUILTIN_PRESETS {
                    files.push((id.to_string(), src.to_string()));
                }
            }
            "--all" => {
                i += 1;
                let dir = args.get(i).ok_or("--all needs a folder")?;
                let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
                    .map_err(|e| format!("{dir}: {e}"))?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().map(|x| x == "lua").unwrap_or(false))
                    .collect();
                paths.sort();
                for p in paths {
                    files.push(read_preset(&p)?);
                }
            }
            "--leds" => {
                i += 1;
                opts.leds = args.get(i).and_then(|s| s.parse().ok()).ok_or("bad --leds")?;
            }
            "--frames" => {
                i += 1;
                opts.bench_frames = args.get(i).and_then(|s| s.parse().ok()).ok_or("bad --frames")?;
            }
            f if f.starts_with("--") => return Err(format!("unknown option {f}")),
            f => files.push(read_preset(Path::new(f))?),
        }
        i += 1;
    }
    if files.is_empty() {
        return Err("validate-preset needs a .lua file, --all <dir> or --builtin".into());
    }
    let mut reports = Vec::new();
    for (id, src) in &files {
        let r = validate_source(id, src, &opts);
        if !as_json {
            print_report(&r);
        }
        reports.push(r);
    }
    let failed = reports.iter().filter(|r| !r.ok).count();
    if as_json {
        println!("{}", serde_json::to_string_pretty(&reports).unwrap());
    } else if reports.len() > 1 {
        let worst = reports.iter().filter_map(|r| r.bench.as_ref()).map(|b| b.mean_us).fold(0.0f64, f64::max);
        println!(
            "\n{} of {} presets passed, slowest mean frame {:.0} µs for {} LEDs (budget {:.0} µs)",
            reports.len() - failed,
            reports.len(),
            worst,
            opts.leds,
            opts.budget_us
        );
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

fn read_preset(p: &Path) -> Result<(String, String), String> {
    let src = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let id = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "preset".into());
    Ok((id, src))
}

fn print_report(r: &ValidationReport) {
    let color = std::env::var_os("NO_COLOR").is_none();
    let (ok, bad, dim, end) = if color { ("\x1b[32m", "\x1b[31m", "\x1b[2m", "\x1b[0m") } else { ("", "", "", "") };
    let name = r.meta.as_ref().map(|m| m.name.as_str()).unwrap_or("?");
    if r.ok {
        print!("{ok}PASS{end} {:<22} {dim}{name}{end}", r.id);
    } else {
        print!("{bad}FAIL{end} {:<22} {dim}{name}{end}", r.id);
    }
    if let Some(b) = &r.bench {
        print!("  {}", bench_line(b));
    }
    println!();
    for e in &r.errors {
        println!("     {bad}error:{end} {e}");
    }
    for w in &r.warnings {
        println!("     warning: {w}");
    }
}

fn bench_line(b: &BenchResult) -> String {
    format!(
        "{:>6.1} µs/frame (p99 {:>6.1}, {:>5.0} ns/LED, {:>3.0}% of budget)",
        b.mean_us,
        b.p99_us,
        b.per_led_ns,
        b.mean_us / b.budget_us * 100.0
    )
}

// ----------------------------------------------------------------------------------------
// new-preset
// ----------------------------------------------------------------------------------------

fn new_preset(args: &[String]) -> Result<i32, String> {
    let id = args.first().ok_or("new-preset needs an id, e.g. new-preset my-glow")?;
    if !betterrgb_presets::is_valid_id(id) {
        return Err("preset ids use lowercase letters, digits, '-' and '_' (max 48)".into());
    }
    let dir = match args.iter().position(|a| a == "--dir") {
        Some(i) => PathBuf::from(args.get(i + 1).ok_or("--dir needs a folder")?),
        None => PathBuf::from("."),
    };
    let path = dir.join(format!("{id}.lua"));
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    std::fs::write(&path, betterrgb_presets::PRESET_TEMPLATE).map_err(|e| e.to_string())?;
    println!("created {}", path.display());
    println!("next: betterrgb-cli validate-preset {}", path.display());
    Ok(0)
}

// ----------------------------------------------------------------------------------------
// preview
// ----------------------------------------------------------------------------------------

fn preview(args: &[String]) -> Result<i32, String> {
    let mut file = None;
    let (mut seconds, mut cols, mut rows) = (5.0f64, 60usize, 18usize);
    let mut params = serde_json::Map::new();
    let mut i = 0;
    while i < args.len() {
        let next = |i: usize| args.get(i + 1).cloned().ok_or(format!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--seconds" => seconds = next(i)?.parse().map_err(|_| "bad --seconds")?,
            "--cols" => cols = next(i)?.parse().map_err(|_| "bad --cols")?,
            "--rows" => rows = next(i)?.parse().map_err(|_| "bad --rows")?,
            "--set" => params.extend(parse_kv(&[next(i)?])?),
            // Any other option is a typo; accepting it as a file name would silently ignore it.
            f if f.starts_with("--") => return Err(format!("unknown option {f}")),
            f => {
                file = Some(f.to_string());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    let file = file.ok_or("preview needs a .lua file")?;
    let (id, src) = read_preset(Path::new(&file))?;
    let rt = PresetRuntime::new().map_err(|e| e.to_string())?;
    let module = rt.load_module(&id, &src).map_err(|e| e.to_string())?;
    let overrides: ParamMap = serde_json::from_value(Value::Object(params)).map_err(|e| format!("bad parameter: {e}"))?;
    let mut inst = rt.instantiate(&module, &overrides).map_err(|e| e.to_string())?;
    // Two pixels per character cell (upper half block), aspect roughly matching the 1000x600 canvas.
    let (w, h) = (cols.max(4), rows.max(2) * 2);
    let mut pos = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            pos.push(((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32));
        }
    }
    inst.set_positions(&rt, &pos).map_err(|e| e.to_string())?;
    let mut rgb = Vec::new();
    let start = Instant::now();
    let mut out = std::io::stdout();
    print!("\x1b[?25l");
    let mut first = true;
    loop {
        let t = start.elapsed().as_secs_f64();
        inst.update(&rt, t).map_err(|e| e.to_string())?;
        inst.render_range(&rt, t, 0, w * h).map_err(|e| e.to_string())?;
        inst.read_rgb(&mut rgb);
        let mut s = String::with_capacity(w * h * 20);
        if !first {
            s.push_str(&format!("\x1b[{}A", h / 2));
        }
        first = false;
        for row in 0..h / 2 {
            for x in 0..w {
                let a = &rgb[((row * 2) * w + x) * 3..][..3];
                let b = &rgb[((row * 2 + 1) * w + x) * 3..][..3];
                s.push_str(&format!("\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m▀", a[0], a[1], a[2], b[0], b[1], b[2]));
            }
            s.push_str("\x1b[0m\n");
        }
        let _ = out.write_all(s.as_bytes());
        let _ = out.flush();
        for l in rt.take_logs() {
            eprintln!("[print] {l}");
        }
        if t >= seconds {
            break;
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    print!("\x1b[?25h");
    println!("{} ({})", module.meta.name, module.meta.category);
    Ok(0)
}

fn parse_kv(items: &[String]) -> Result<serde_json::Map<String, Value>, String> {
    let mut m = serde_json::Map::new();
    for it in items {
        let (k, v) = it.split_once('=').ok_or_else(|| format!("expected key=value, got '{it}'"))?;
        let val = if v == "true" || v == "false" {
            Value::Bool(v == "true")
        } else if let Ok(n) = v.parse::<f64>() {
            json!(n)
        } else {
            Value::String(v.to_string())
        };
        m.insert(k.to_string(), val);
    }
    Ok(m)
}

// ----------------------------------------------------------------------------------------
// daemon client (plain HTTP/1.0 over 127.0.0.1, token from daemon.json)
// ----------------------------------------------------------------------------------------

fn runtime_info() -> Result<(u16, String), String> {
    let dir = betterrgb_daemon::paths::config_dir();
    let f = betterrgb_daemon::paths::runtime_file(&dir);
    let s = std::fs::read_to_string(&f).map_err(|_| format!("the BetterRGB daemon is not running ({} not found)", f.display()))?;
    let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    let port = v["port"].as_u64().ok_or("daemon.json has no port")? as u16;
    let token = v["token"].as_str().ok_or("daemon.json has no token")?.to_string();
    Ok((port, token))
}

pub fn api(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let (port, token) = runtime_info()?;
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("cannot reach the daemon on port {port}: {e}"))?;
    c.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let data = body.map(|b| serde_json::to_vec(&b).unwrap()).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nX-BetterRGB-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        data.len()
    );
    c.write_all(head.as_bytes()).and_then(|_| c.write_all(&data)).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    c.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&resp);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("malformed response from daemon")?;
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let v: Value = serde_json::from_str(body).unwrap_or(Value::String(body.to_string()));
    if !(200..300).contains(&status) {
        return Err(v.get("error").and_then(|e| e.as_str()).map(String::from).unwrap_or_else(|| format!("HTTP {status}")));
    }
    Ok(v)
}

fn daemon_print(v: Value) -> Result<i32, String> {
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    Ok(0)
}

/// Turns the `brightness` arguments into the percentage to send, or `None` to only show it.
/// `current` is the daemon's present value; only the signed step forms use it.
fn brightness_target(args: &[String], current: u8) -> Result<Option<u8>, String> {
    const HINT: &str = "brightness takes nothing, 0-100, +n or -n (e.g. +10)";
    let arg = match args {
        [] => return Ok(None), // no value: the caller prints the current percentage
        [one] => one.as_str(),
        _ => return Err(HINT.into()), // more than one value is ambiguous
    };
    // A leading sign marks a relative step; a bare number is an absolute percentage.
    let (sign, digits) = match arg.split_at_checked(1) {
        Some(("+", rest)) => (1, rest),
        Some(("-", rest)) => (-1, rest),
        _ => (0, arg),
    };
    // Parsing as unsigned rejects empty text, words and a doubled sign such as "+-5".
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HINT.into());
    }
    let n: u32 = digits.parse().map_err(|_| HINT)?;
    // No sign means the number is the new percentage itself rather than a step.
    if sign == 0 {
        // Absolute values are rejected, not clamped, so a typo never changes the lights.
        return u8::try_from(n).ok().filter(|v| *v <= 100).map(Some).ok_or_else(|| HINT.into());
    }
    // Steps stop at the ends of the range; i64 holds any u32 step without overflow.
    Ok(Some((i64::from(current) + sign * i64::from(n)).clamp(0, 100) as u8))
}

// Runs the brightness command: reads the daemon's current level and writes a new one if asked.
fn brightness_cmd(args: &[String]) -> Result<i32, String> {
    // Validate before contacting the daemon, so bad input is reported even when it is not running.
    brightness_target(args, 0)?;
    // The daemon stores whole percentages (0-100), so no unit conversion is needed.
    let status = api("GET", "/api/status", None)?;
    let current = status["brightness"].as_u64().ok_or("daemon status has no brightness")?.min(100) as u8;
    // A target means state changes: write it through the existing settings route.
    let result = match brightness_target(args, current)? {
        Some(v) => {
            api("POST", "/api/settings", Some(json!({ "brightness": v })))?;
            v
        }
        None => current, // query only: nothing is sent
    };
    println!("brightness: {result}%");
    Ok(0)
}

/// Reads the arguments of `status`, `devices`, `presets` and `params`: `true` for `--json`, an error for anything else.
fn json_flag(cmd: &str, args: &[String]) -> Result<bool, String> {
    // A typo such as `--jsn` must fail, or a script would be handed the human-readable text.
    if args.iter().any(|a| a != "--json") {
        return Err(format!("usage: betterrgb-cli {cmd} [--json]"));
    }
    // Only `--json` can be left, so any argument at all means JSON mode.
    Ok(!args.is_empty())
}

/// Removes credential fields at any depth, so script output and status bar logs never hold them.
fn strip_secrets(v: &mut Value) {
    match v {
        Value::Object(map) => {
            // Token removal: the daemon sends none today; this guards against a later response field.
            map.retain(|k, _| !["token", "authorization", "x-betterrgb-token"].iter().any(|s| k.eq_ignore_ascii_case(s)));
            // The fields that stay can still hold nested objects.
            map.values_mut().for_each(strip_secrets);
        }
        // Device lists are arrays, so each entry needs the same check.
        Value::Array(items) => items.iter_mut().for_each(strip_secrets),
        // Strings, numbers, booleans and null have no field names to check.
        _ => {}
    }
}

/// Formats a daemon response as the one JSON document that `--json` prints, keeping field names.
fn json_document(mut v: Value) -> String {
    strip_secrets(&mut v);
    // `Value` displays as JSON, and `{:#}` selects the indented form.
    format!("{v:#}")
}

/// Fetches the device list from the daemon and prints it as a table, or as JSON with `--json`.
fn devices_cmd(args: &[String]) -> Result<i32, String> {
    // Checked first, so a bad argument is reported even when the daemon is not running.
    let as_json = json_flag("devices", args)?;
    let v = api("GET", "/api/devices", None)?;
    // JSON mode returns before the table header, so stdout holds only the document.
    if as_json {
        println!("{}", json_document(v));
        return Ok(0);
    }
    println!("{:<34} {:>5}  {:<10} {:>6} {:>5} {:>4}  {}", "KEY", "LEDS", "BUS", "FPS", "BRT", "ON", "NAME");
    // One table line per device, in the order the daemon reports them.
    for d in v.as_array().cloned().unwrap_or_default() {
        println!("{}", device_row(&d));
    }
    Ok(0)
}

/// Formats one `/api/devices` entry as a row under the `devices` table header.
fn device_row(d: &Value) -> String {
    format!(
        "{:<34} {:>5}  {:<10} {:>6} {:>4}% {:>4}  {}",
        d["key"].as_str().unwrap_or(""),
        // `Value` ignores width and alignment, so numbers are turned into strings before padding.
        d["led_count"].to_string(),
        d["bus_label"].as_str().unwrap_or(""),
        format!("{:.0}/{}", d["stats"]["fps"].as_f64().unwrap_or(0.0), d["fps_cap"]),
        d["brightness"].to_string(),
        // The ON column reads "yes" only for an explicit `true`; a missing or non-boolean `enabled` shows as "no".
        if d["enabled"].as_bool().unwrap_or(false) { "yes" } else { "no" },
        d["name"].as_str().unwrap_or(""),
    )
}

/// Fetches the preset list from the daemon and prints it as a table, or as JSON with `--json`.
fn presets_cmd(args: &[String]) -> Result<i32, String> {
    // Hidden mode for the completion scripts: one id per line, so they never parse the table.
    if args.len() == 1 && args[0] == "--ids" {
        preset_ids(&api("GET", "/api/presets", None)?).iter().for_each(|id| println!("{id}"));
        return Ok(0);
    }
    // Checked first, so a bad argument is reported even when the daemon is not running.
    let as_json = json_flag("presets", args)?;
    let v = api("GET", "/api/presets", None)?;
    // JSON mode returns before the table rows, so stdout holds only the document.
    if as_json {
        println!("{}", json_document(v));
        return Ok(0);
    }
    // One line per preset, in the order the daemon reports them.
    for p in v.as_array().cloned().unwrap_or_default() {
        let star = if p["favorite"].as_bool().unwrap_or(false) { "★" } else { " " };
        let active = if p["active"].as_bool().unwrap_or(false) { "▶" } else { " " };
        let err = if p["error"].is_null() { String::new() } else { format!("  [error: {}]", p["error"]["message"].as_str().unwrap_or("?")) };
        println!(
            "{active}{star} {:<22} {:<10} {}{err}",
            p["id"].as_str().unwrap_or(""),
            p["category"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or("")
        );
    }
    Ok(0)
}

/// Lists the active preset's controls from an `/api/status` response, one object per control.
/// The list is empty when no preset is active or the preset declares no controls.
fn param_rows(status: &Value) -> Vec<Value> {
    let active = &status["active"];
    let controls = active["controls"].as_array().cloned().unwrap_or_default();
    controls
        .iter()
        .map(|c| {
            // A missing or null entry in `params` means nothing is set, so the schema default applies.
            let saved = c["id"].as_str().and_then(|id| active["params"].get(id)).filter(|v| !v.is_null());
            let mut row = json!({ "key": c["id"], "type": c["type"], "value": saved.unwrap_or(&c["default"]) });
            // Only sliders have a range and only dropdowns have choices; other types get neither field.
            for field in ["min", "max", "step", "options"] {
                if let Some(v) = c.get(field) {
                    row[field] = v.clone();
                }
            }
            row
        })
        .collect()
}

/// Control names that `set-param` can complete, taken from an `/api/status` response.
fn param_ids(status: &Value) -> Vec<String> {
    // Only ASCII letters, digits, `_` and `-` pass: `compgen -W` would expand shell syntax in anything else.
    let safe = |k: &&str| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    param_rows(status).iter().filter_map(|r| r["key"].as_str()).filter(safe).map(String::from).collect()
}

/// Formats the text that `params` prints: a JSON array, or one line per control.
fn params_output(status: &Value, as_json: bool) -> String {
    let rows = param_rows(status);
    if as_json {
        return json_document(Value::Array(rows));
    }
    // With nothing to list, say which of the two reasons applies.
    if rows.is_empty() {
        return match status["active"]["name"].as_str() {
            Some(name) => format!("{name} has no controls"),
            None => "no preset is active".to_string(),
        };
    }
    // Strings are shown without JSON quotes, so they can be copied into `set-param`.
    let text = |v: &Value| v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            let mut line = format!("{:<20} {:<8} {}", text(&r["key"]), text(&r["type"]), text(&r["value"]));
            // A slider shows its limits; a dropdown shows every accepted choice.
            if let (Some(min), Some(max)) = (r.get("min"), r.get("max")) {
                line.push_str(&format!("  [{min}..{max}]"));
            }
            if let Some(options) = r["options"].as_array() {
                line.push_str(&format!("  [{}]", options.iter().map(text).collect::<Vec<_>>().join(", ")));
            }
            line
        })
        .collect();
    lines.join("\n")
}

/// Runs `params`: reads the daemon status and prints the active preset's controls.
fn params_cmd(args: &[String]) -> Result<i32, String> {
    // Hidden mode for the completion scripts, like `presets --ids`: one name per line, nothing when there are none.
    if args.len() == 1 && args[0] == "--ids" {
        param_ids(&api("GET", "/api/status", None)?).iter().for_each(|id| println!("{id}"));
        return Ok(0);
    }
    // Checked first, so a bad argument is reported even when the daemon is not running.
    let as_json = json_flag("params", args)?;
    println!("{}", params_output(&api("GET", "/api/status", None)?, as_json));
    Ok(0)
}

/// Splits the `step-param` arguments into the control id and a finite delta.
fn step_param_args(args: &[String]) -> Result<(&str, f64), String> {
    // Taken by position, so a delta such as `-5` is never mistaken for a flag.
    let [id, delta] = args else {
        return Err("usage: betterrgb-cli step-param <id> <delta> (e.g. speed +0.1)".into());
    };
    // Rust also parses "NaN" and "inf" as numbers, and overflows 1e999 to infinity.
    let step = delta.parse::<f64>().ok().filter(|d| d.is_finite());
    Ok((id, step.ok_or_else(|| format!("delta must be a finite number, got '{delta}'"))?))
}

/// Calculates the value of control `id` after a step of `delta`, from an `/api/status` response.
fn step_param_value(status: &Value, id: &str, delta: f64) -> Result<f64, String> {
    // Without a preset every id would look unknown, so name the real reason.
    if status["active"].is_null() {
        return Err("no active preset".into());
    }
    let rows = param_rows(status);
    let row = rows.iter().find(|r| r["key"] == id).ok_or_else(|| format!("unknown control '{id}' (see `betterrgb-cli params`)"))?;
    // Only sliders carry a numeric value and a range; colors, toggles and dropdowns stop here.
    let (Some(value), Some(min), Some(max)) = (row["value"].as_f64(), row["min"].as_f64(), row["max"].as_f64()) else {
        return Err(format!("'{id}' is a {} control, not a number", row["type"].as_str().unwrap_or("non-numeric")));
    };
    // `f64::clamp` panics on reversed limits, so malformed status data must stop here.
    if min > max {
        return Err(format!("'{id}' has invalid limits: min {min} is above max {max}"));
    }
    // An exact decimal sum has no more decimals than its longer operand, so rounding there drops only binary noise.
    let decimals = |n: f64| n.to_string().split_once('.').map_or(0, |(_, d)| d.len());
    let places = decimals(value).max(decimals(delta));
    let next: f64 = format!("{:.places$}", value + delta).parse().map_err(|_| "bad result")?;
    // No whole-number rounding: the schema has no integer type, and `Control::coerce` accepts fractions on every slider.
    // Clamping last keeps the limits exact; adding 0.0 turns -0 into 0 for printing.
    Ok(next.clamp(min, max) + 0.0)
}

/// Runs `step-param`: reads the current value, sends the stepped one and prints it.
/// The read and the write are separate requests, so a change made between them (e.g. by a second run) is lost.
fn step_param_cmd(args: &[String]) -> Result<i32, String> {
    // Validation comes first, so a usage error returns before the daemon is contacted.
    let (id, delta) = step_param_args(args)?;
    let value = step_param_value(&api("GET", "/api/status", None)?, id, delta)?;
    // Same request as `set-param`; at a limit it resends the limit and still succeeds.
    api("PATCH", "/api/active/params", Some(json!({ id: value })))?;
    println!("{id}={value}");
    Ok(0)
}

/// Rejects any argument to `reset-params`; it has none to take.
fn reset_params_args(args: &[String]) -> Result<(), String> {
    // Anything extra is a mistyped call, which must not change the lights.
    if !args.is_empty() {
        return Err("usage: betterrgb-cli reset-params".into());
    }
    Ok(())
}

/// Turns the daemon's reply (the status after the reset) into the line to print.
fn reset_params_line(status: &Value) -> Result<String, String> {
    // Without an active preset id there is no preset to name, so this is an error.
    let id = status["active"]["id"].as_str().ok_or("no active preset")?;
    Ok(format!("reset {id} to its default parameters"))
}

/// Runs `reset-params`: validates, sends the reset request and prints which preset was reset.
fn reset_params_cmd(args: &[String]) -> Result<i32, String> {
    // Validation comes first, so a usage error returns before the daemon is contacted.
    reset_params_args(args)?;
    // A stopped daemon and its own "no active preset" refusal pass through unchanged.
    let status = api("POST", "/api/active/reset", None)?;
    println!("{}", reset_params_line(&status)?);
    Ok(0)
}

/// Picks a preset id from `ids` using `seed`, or `None` when nothing is eligible.
/// An `active` id that is unknown or not in the list excludes nothing.
fn random_preset<'a>(ids: &[&'a str], active: Option<&str>, seed: u64) -> Option<&'a str> {
    // Skip the active preset so every press visibly changes the lights, and test-pattern
    // because it is a diagnostic pattern for checking LED order, not decoration.
    let eligible: Vec<&str> = ids.iter().copied().filter(|id| Some(*id) != active && *id != "test-pattern").collect();
    // Clocks may tick in coarse steps (e.g. 100 ns), so the raw seed shares factors with the list
    // length and its remainder would favor some presets. The SplitMix64 steps spread every bit.
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    // checked_rem is None for an empty list, which means there is no preset to switch to.
    let index = z.checked_rem(eligible.len() as u64)?;
    Some(eligible[index as usize])
}

/// Runs `random-preset`: reads the preset list, then makes at most one switch.
fn random_preset_cmd() -> Result<i32, String> {
    let v = api("GET", "/api/presets", None)?;
    let presets = v.as_array().ok_or("daemon returned no preset list")?;
    let active = presets.iter().find(|p| p["active"] == true).and_then(|p| p["id"].as_str());
    // Presets that failed to load are left out because the daemon refuses to activate them.
    let ids: Vec<&str> = presets.iter().filter(|p| p["loaded"] != false).filter_map(|p| p["id"].as_str()).collect();
    // Truncating the nanoseconds to 64 bits keeps the fast-changing low bits.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?;
    // Without a candidate this returns before the POST, and main exits with a non-zero code.
    let id = random_preset(&ids, active, now.as_nanos() as u64).ok_or("no other preset to switch to")?;
    // Unlike set-preset, send no params: an empty set would erase the preset's saved parameters.
    daemon_print(api("POST", "/api/active", Some(json!({ "id": id })))?)
}

fn device_cmd(args: &[String]) -> Result<i32, String> {
    let key = args.first().ok_or("device needs a device key (see `betterrgb-cli devices`)")?;
    let mut patch = serde_json::Map::new();
    let mut zone_patch = serde_json::Map::new();
    let mut zone: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--enable" => {
                patch.insert("enabled".into(), json!(true));
            }
            "--disable" => {
                patch.insert("enabled".into(), json!(false));
            }
            "--fps" => {
                i += 1;
                let v = args.get(i).ok_or("--fps needs a number or 'auto'")?;
                patch.insert("fps_cap".into(), if v == "auto" { Value::Null } else { json!(v.parse::<u32>().map_err(|_| "bad --fps")?) });
            }
            "--brightness" => {
                i += 1;
                patch.insert("brightness".into(), json!(args.get(i).and_then(|s| s.parse::<u8>().ok()).ok_or("bad --brightness")?));
            }
            "--zone" => {
                i += 1;
                zone = Some(args.get(i).ok_or("--zone needs a zone name")?.clone());
            }
            "--reverse" | "--forward" => {
                zone_patch.insert("reverse".into(), json!(args[i] == "--reverse"));
            }
            "--color-order" => {
                i += 1;
                let v = args.get(i).ok_or("--color-order needs RGB, RBG, GRB, GBR, BRG or BGR")?.to_ascii_uppercase();
                zone_patch.insert("color_order".into(), json!(v));
            }
            o => return Err(format!("unknown option {o}")),
        }
        i += 1;
    }
    if !zone_patch.is_empty() {
        let z = zone.ok_or("--reverse/--forward/--color-order need --zone <name> (see `betterrgb-cli devices`)")?;
        let mut zones = serde_json::Map::new();
        zones.insert(z, Value::Object(zone_patch));
        patch.insert("zones".into(), Value::Object(zones));
    }
    let path = format!("/api/devices/{}", percent_encode(key));
    daemon_print(api("PATCH", &path, Some(Value::Object(patch)))?)
}

fn identify_cmd(args: &[String]) -> Result<i32, String> {
    if args.first().map(|s| s.as_str()) == Some("--stop") {
        return daemon_print(api("POST", "/api/identify/stop", None)?);
    }
    let key = args.first().ok_or("identify needs a device key (see `betterrgb-cli devices`)")?;
    let mut body = json!({ "device": key });
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--seconds" {
            i += 1;
            body["seconds"] = json!(args.get(i).and_then(|s| s.parse::<f64>().ok()).ok_or("bad --seconds")?);
        } else {
            body["zone"] = json!(args[i]);
        }
        i += 1;
    }
    daemon_print(api("POST", "/api/identify", Some(body))?)
}

fn percent_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn status_cmd(rest: &[String]) -> Result<i32, String> {
    // Checked first, so a bad argument is reported even when the daemon is not running.
    let as_json = json_flag("status", rest)?;
    let s = api("GET", "/api/status", None)?;
    // JSON mode returns before any of the readable lines below.
    if as_json {
        println!("{}", json_document(s));
        return Ok(0);
    }
    let st = &s["backend"]["status"];
    println!("BetterRGB daemon {}, up {} s", s["version"].as_str().unwrap_or("?"), s["uptime"]);
    println!("backend:    {} ({}): {}", s["backend"]["id"].as_str().unwrap_or("?"),
        st["state"].as_str().unwrap_or("?"), st["detail"].as_str().unwrap_or(""));
    println!("devices:    {} with {} LEDs", s["devices"], s["leds"]);
    match s["active"]["name"].as_str() {
        Some(n) => println!("preset:     {} ({})", n, s["active"]["id"].as_str().unwrap_or("")),
        None => println!("preset:     none"),
    }
    if let Some(e) = s["active_error"].as_object() {
        println!("error:      {}: {}", e.get("kind").and_then(|v| v.as_str()).unwrap_or(""), e.get("message").and_then(|v| v.as_str()).unwrap_or(""));
    }
    println!("brightness: {}%{}", s["brightness"], if s["paused"].as_bool() == Some(true) { " (paused)" } else { "" });
    println!("render:     {:.0} us per frame, Lua memory {:.1} MB", s["render_us"].as_f64().unwrap_or(0.0),
        s["lua_memory"].as_f64().unwrap_or(0.0) / 1_048_576.0);
    println!("presets:    {}", s["presets_dir"].as_str().unwrap_or(""));
    Ok(0)
}

// Unit tests for argument parsing, output formatting and the random preset choice; they need no running daemon.
#[cfg(test)]
mod tests {
    use super::{brightness_target, completion_script, device_row, json_document, json_flag, param_ids, params_output, preset_ids, preview, random_preset, reset_params_args, reset_params_line, run, step_param_value};
    use super::{COMMANDS, HELP};
    use betterrgb_presets::schema::{Control, ParamValue};
    use serde_json::{json, Value};

    #[test]
    // An extra argument is a usage error; no argument passes.
    fn reset_params_rejects_extra_argument() {
        assert_eq!(reset_params_args(&["fire".to_string()]), Err("usage: betterrgb-cli reset-params".to_string()));
        assert_eq!(reset_params_args(&[]), Ok(()));
    }

    #[test]
    // A reply with no active preset must end in a clear error.
    fn reset_params_reports_no_active_preset() {
        assert_eq!(reset_params_line(&json!({ "active": null })), Err("no active preset".to_string()));
    }

    #[test]
    // The success line names the preset the daemon says was reset.
    fn reset_params_names_reset_preset() {
        let line = reset_params_line(&json!({ "active": { "id": "plasma" } })).unwrap();
        assert!(line.contains("plasma"), "{line}");
    }

    /// Steps control `id` of a sample preset: `speed`, `bad` with reversed limits, toggle, color and dropdown.
    fn step(id: &str, delta: f64) -> Result<f64, String> {
        let s = json!({ "active": { "params": { "speed": 0.2 }, "controls": [
            { "id": "speed", "type": "slider", "min": 0.05, "max": 1.0, "step": 0.05, "default": 0.5 },
            { "id": "bad", "type": "slider", "min": 2.0, "max": 1.0, "step": 0.1, "default": 1.5 },
            { "id": "glow", "type": "toggle", "default": true }, { "id": "tint", "type": "color", "default": "#ff0000" },
            { "id": "mode", "type": "dropdown", "options": ["a"], "default": "a" } ] } });
        step_param_value(&s, id, delta)
    }

    #[test]
    // Steps go both ways without float noise, and tiny ones are kept.
    fn step_param_up_down_without_float_noise() {
        assert_eq!(step("speed", 0.1).unwrap().to_string(), "0.3");
        assert_eq!(step("speed", -0.1).unwrap().to_string(), "0.1");
        assert_eq!(step("speed", 1e-10).unwrap().to_string(), "0.2000000001");
    }

    #[test]
    // Both limits hold, even for the largest finite delta.
    fn step_param_clamps_at_both_limits() {
        assert_eq!((step("speed", f64::MAX), step("speed", -5.0)), (Ok(1.0), Ok(0.05)));
    }

    #[test]
    // Built from the real schema type: whole bounds and step do not make a slider an integer, so 4.5 (default 4 plus 0.5) is kept.
    fn step_param_keeps_fractions_the_schema_accepts() {
        let c = Control::Slider { id: "n".into(), label: "N".into(), min: 1.0, max: 8.0, step: 1.0, default: 4.0 };
        assert_eq!(c.coerce(&ParamValue::Number(4.5)), Ok(ParamValue::Number(4.5)));
        assert_eq!(step_param_value(&json!({ "active": { "params": {}, "controls": [c] } }), "n", 0.5), Ok(4.5));
    }

    #[test]
    // Each unusable target names its own reason; reversed limits must not panic.
    fn step_param_rejects_unknown_and_non_numeric() {
        assert!(step("nope", 1.0).unwrap_err().contains("unknown control 'nope'"));
        assert!(step("bad", 0.1).unwrap_err().contains("invalid limits"));
        for id in ["glow", "tint", "mode"] {
            assert!(step(id, 1.0).unwrap_err().contains("not a number"), "{id}");
        }
        assert_eq!(step_param_value(&json!({ "active": null }), "speed", 1.0), Err("no active preset".to_string()));
    }

    #[test]
    // Going through `run` shows these errors come before any daemon call; signed deltas parse.
    fn step_param_checks_arguments() {
        let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for bad in [&["step-param"][..], &["step-param", "speed"], &["step-param", "speed", "1", "2"]] {
            assert!(run(&words(bad)).unwrap_err().starts_with("usage: betterrgb-cli step-param"));
        }
        // Rust parses the first four as f64 NaN or infinity (1e999 overflows), so a parse check alone would let them through.
        for bad in ["NaN", "inf", "-inf", "1e999", "x", ""] {
            assert!(run(&words(&["step-param", "speed", bad])).unwrap_err().starts_with("delta must be"), "{bad}");
        }
        assert_eq!(["-5", "+0.1"].map(|d| super::step_param_args(&words(&["speed", d])).unwrap().1), [-5.0, 0.1]);
    }

    /// Runs the parser on a single argument with the given current brightness.
    fn one(arg: &str, current: u8) -> Result<Option<u8>, String> {
        brightness_target(&[arg.to_string()], current)
    }

    #[test]
    // No argument only queries, while bare numbers, including both ends, are taken as given.
    fn brightness_absolute_and_query() {
        assert_eq!(brightness_target(&[], 70), Ok(None));
        assert_eq!(one("0", 70), Ok(Some(0)));
        assert_eq!(one("40", 70), Ok(Some(40)));
        assert_eq!(one("100", 70), Ok(Some(100)));
    }

    #[test]
    // Signed values move from the current level and stop at 0 and 100, even for huge steps.
    fn brightness_steps_and_clamps() {
        assert_eq!(one("+10", 40), Ok(Some(50)));
        assert_eq!(one("-10", 40), Ok(Some(30)));
        assert_eq!(one("+10", 95), Ok(Some(100)));
        assert_eq!(one("-10", 5), Ok(Some(0)));
        assert_eq!(one("+4294967295", 100), Ok(Some(100)));
        // Ten hotkey presses from dark must land exactly on full brightness.
        let end = (0..10).fold(0, |v, _| one("+10", v).unwrap().unwrap());
        assert_eq!(end, 100);
    }

    #[test]
    // Out-of-range, empty and malformed values must all be errors, so the lights are never changed.
    fn brightness_rejects_bad_input() {
        // Each entry is one kind of mistake, tried alone against a mid-range brightness.
        for bad in ["101", "300", "", "+", "-", "abc", "+x", "+-5", "4.5", " 40", "é"] {
            assert!(one(bad, 50).is_err(), "{bad:?} was accepted");
        }
        assert!(brightness_target(&["40".into(), "50".into()], 50).is_err());
    }

    #[test]
    // Short numbers must be right-aligned so every column stays under its header.
    fn device_row_pads_numeric_columns() {
        // A device with one-digit values, the case where missing padding shifts the most.
        let d = json!({ "key": "k", "led_count": 8, "bus_label": "USB", "stats": { "fps": 0.0 },
            "fps_cap": 30, "brightness": 5, "enabled": true, "name": "Fan" });
        let want = format!("{:<34} {:>5}  {:<10} {:>6} {:>4}% {:>4}  {}", "k", "8", "USB", "0/30", "5", "yes", "Fan");
        assert_eq!(device_row(&d), want);
    }

    #[test]
    // A mistyped option must stop the preview instead of being taken as the file name.
    fn preview_rejects_unknown_option() {
        let args = ["--second".to_string(), "3".to_string(), "x.lua".to_string()];
        assert_eq!(preview(&args), Err("unknown option --second".to_string()));
    }

    #[test]
    // Without arguments the readable output stays selected.
    fn json_output_flag_absent() {
        assert_eq!(json_flag("status", &[]), Ok(false));
    }

    #[test]
    // The flag alone selects JSON mode.
    fn json_output_flag_present() {
        assert_eq!(json_flag("devices", &["--json".into()]), Ok(true));
    }

    #[test]
    // Both commands must stop with the usage message, which also shows they check before the daemon call.
    fn json_output_rejects_unknown_argument() {
        for cmd in ["status", "devices"] {
            // A typo alone, and a stray word after the valid flag.
            for bad in [vec!["--jsn"], vec!["--json", "extra"]] {
                let args: Vec<String> = std::iter::once(cmd).chain(bad).map(String::from).collect();
                assert_eq!(run(&args), Err(format!("usage: betterrgb-cli {cmd} [--json]")));
            }
        }
    }

    #[test]
    // The printed text must parse back to the daemon's values under the same field names.
    fn json_output_parses_as_json() {
        let v = json!([{ "key": "k", "led_count": 8, "stats": { "fps": 29.5 }, "fps_cap": null }]);
        assert_eq!(serde_json::from_str::<Value>(&json_document(v.clone())).unwrap(), v);
    }

    #[test]
    // Credential fields go at every depth and in any letter case, while their neighbours stay.
    fn json_output_removes_token_field() {
        let v = json!({ "token": "a", "Authorization": "b", "leds": 8,
            "list": [{ "X-BetterRGB-Token": "c", "key": "k" }] });
        let out: Value = serde_json::from_str(&json_document(v)).unwrap();
        assert_eq!(out, json!({ "leds": 8, "list": [{ "key": "k" }] }));
    }

    #[test]
    // A menu built from the document must be able to offer every preset the daemon listed.
    fn presets_json_keeps_every_id() {
        // One loaded preset and one that failed to load, which the daemon still lists.
        let v = json!([{ "id": "fire", "name": "Fire", "loaded": true },
            { "id": "broken", "category": null, "loaded": false }]);
        let out: Value = serde_json::from_str(&json_document(v.clone())).unwrap();
        assert_eq!(out, v);
    }

    #[test]
    // Scripts must get an empty array, not empty output, when there are no presets.
    fn presets_json_empty_list_is_valid() {
        assert_eq!(serde_json::from_str::<Value>(&json_document(json!([]))).unwrap(), json!([]));
    }

    #[test]
    // A typo or an extra word must give the usage error before the daemon is contacted.
    fn presets_json_rejects_unknown_argument() {
        for bad in [vec!["--jsn"], vec!["--json", "extra"]] {
            let args: Vec<String> = std::iter::once("presets").chain(bad).map(String::from).collect();
            assert_eq!(run(&args), Err("usage: betterrgb-cli presets [--json]".to_string()));
        }
    }

    #[test]
    // Each script must carry the whole shared list.
    fn completions_scripts_list_every_command() {
        for shell in ["fish", "bash"] {
            let script = completion_script(&[shell.to_string()]).unwrap();
            assert!(script.contains(COMMANDS) && !script.contains('@'), "{shell}");
        }
    }

    #[test]
    // A command added to HELP but not to the list would be missing from Tab completion.
    fn completions_list_covers_help() {
        // Command lines in HELP are indented by exactly two spaces; "a | b" names two commands.
        for line in HELP.lines().filter(|l| l.starts_with("  ") && !l.starts_with("   ")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let second = words.get(2).filter(|_| words.get(1) == Some(&"|"));
            for name in std::iter::once(&words[0]).chain(second) {
                assert!(COMMANDS.split_whitespace().any(|c| c == *name), "{name}");
            }
        }
    }

    #[test]
    // A missing shell, an unknown one and an extra word all give the usage error.
    fn completions_rejects_bad_arguments() {
        for bad in [&["completions"][..], &["completions", "zsh"], &["completions", "fish", "x"]] {
            let args: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
            assert_eq!(run(&args), Err("usage: betterrgb-cli completions fish|bash".to_string()));
        }
    }

    #[test]
    // Names holding shell syntax or spaces must not reach the shell; no preset gives no names.
    fn completions_param_ids_skip_unsafe_names() {
        let s = json!({ "active": { "controls": [{ "id": "Speed_2-x" }, { "id": "$(x)" }, { "id": "a b" }, { "id": "" }] } });
        assert_eq!(param_ids(&s), ["Speed_2-x"]);
        assert!(param_ids(&json!({ "active": null })).is_empty());
    }

    #[test]
    // Both scripts must handle `set-param` and ask `params` for the names.
    fn completions_scripts_complete_set_param() {
        for shell in ["fish", "bash"] {
            let script = completion_script(&[shell.to_string()]).unwrap();
            assert!(script.contains("set-param") && script.contains("betterrgb-cli params --ids 2>/dev/null"), "{shell}");
        }
    }

    #[test]
    // Failed presets and ids holding shell syntax must not reach the shell.
    fn completions_ids_skip_unusable_presets() {
        let v = json!([{ "id": "fire", "loaded": true }, { "id": "broken", "loaded": false }, { "id": "$(x)" }]);
        assert_eq!(preset_ids(&v), ["fire"]);
    }

    #[test]
    // The set value wins, a missing one falls back, and a control without a range prints none.
    fn params_merge_values_with_defaults() {
        let s = json!({ "active": { "name": "P", "params": { "speed": 2.5 }, "controls": [
            { "id": "speed", "type": "slider", "min": 0.0, "max": 5.0, "step": 0.5, "default": 1.0 },
            { "id": "glow", "type": "toggle", "default": true } ] } });
        let out: Value = serde_json::from_str(&params_output(&s, true)).unwrap();
        assert_eq!((&out[0]["value"], &out[1]["value"]), (&json!(2.5), &json!(true)));
        let want = format!("{:<20} {:<8} 2.5  [0.0..5.0]\n{:<20} {:<8} true", "speed", "slider", "glow", "toggle");
        assert_eq!(params_output(&s, false), want);
    }

    #[test]
    // No controls and no preset each give their own message, and an empty array as JSON.
    fn params_empty_control_list() {
        let bare = json!({ "active": { "name": "P", "params": {}, "controls": [] } });
        assert_eq!(params_output(&bare, false), "P has no controls");
        assert_eq!(params_output(&json!({ "active": null }), false), "no preset is active");
        assert_eq!(params_output(&bare, true), "[]");
    }

    const IDS: [&str; 5] = ["aurora", "fire", "plasma", "test-pattern", "wave"];

    /// Choices from `IDS` for 1000 seeds spaced 1 ms apart, like a coarse clock.
    fn picks(active: Option<&str>) -> Vec<&'static str> {
        (0..1000).map(|i| random_preset(&IDS, active, i * 1_000_000).unwrap()).collect()
    }

    #[test]
    // A repeat would make a hotkey press look like it did nothing.
    fn random_preset_never_returns_active() {
        assert!(!picks(Some("fire")).contains(&"fire"));
    }

    #[test]
    // The diagnostic pattern stays out even though it is in the list.
    fn random_preset_never_returns_test_pattern() {
        assert!(!picks(Some("fire")).contains(&"test-pattern"));
    }

    #[test]
    // The exclusions and the seed mixing must not make any normal preset unreachable.
    fn random_preset_reaches_every_other_id() {
        let seen = picks(Some("fire"));
        assert!(["aurora", "plasma", "wave"].iter().all(|id| seen.contains(id)));
    }

    #[test]
    // A missing or removed active preset must leave all four normal presets eligible.
    fn random_preset_accepts_unknown_active() {
        for active in [None, Some("deleted")] {
            let seen = picks(active);
            assert!(["aurora", "fire", "plasma", "wave"].iter().all(|id| seen.contains(id)));
        }
    }

    #[test]
    // With only excluded presets, or none at all, there is nothing to switch to.
    fn random_preset_returns_none_without_alternative() {
        assert_eq!(random_preset(&["fire"], Some("fire"), 7), None);
        assert_eq!(random_preset(&["fire", "test-pattern"], Some("fire"), 7), None);
        assert_eq!(random_preset(&[], None, 7), None);
    }
}
