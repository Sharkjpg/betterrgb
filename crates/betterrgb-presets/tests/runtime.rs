use betterrgb_presets::*;
use std::time::{Duration, Instant};

const META: &str = r#"meta = { name = "T", category = "Abstract", tags = { "t" }, author = "test", description = "d" },"#;

fn preset(body: &str) -> String {
    format!("return {{ {META} {body} }}")
}

fn render_one(src: &str) -> Result<Vec<u8>, PresetError> {
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("t", src)?;
    let mut inst = rt.instantiate(&m, &ParamMap::new())?;
    inst.set_positions(&rt, &[(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)])?;
    inst.update(&rt, 0.0)?;
    inst.render_range(&rt, 0.0, 0, 3)?;
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    Ok(out)
}

#[test]
fn renders_and_clamps() {
    let out = render_one(&preset("render = function(x, y, t) return x, 0.5, 2 end")).unwrap();
    assert_eq!(out, vec![0, 128, 255, 128, 128, 255, 255, 128, 255]);
}

#[test]
fn nan_becomes_black() {
    let out = render_one(&preset("render = function() return 0/0, -1, 0 end")).unwrap();
    assert_eq!(out, vec![0; 9]);
}

#[test]
fn wrong_return_type_is_reported() {
    let e = render_one(&preset("render = function() return 'red' end")).unwrap_err();
    assert!(e.message.contains("three numbers"), "{e}");
}

#[test]
fn schema_errors_are_specific() {
    let rt = PresetRuntime::new().unwrap();
    let cases = [
        ("return 5", "must `return"),
        ("return { render = function() return 0,0,0 end }", "meta"),
        (&*preset("controls = { { id = 'a', type = 'slider', min = 1, max = 0, default = 0 } }, render = function() return 0,0,0 end"), "min must be < max"),
        (&*preset("controls = { { id = 'a', type = 'knob' } }, render = function() return 0,0,0 end"), "unknown control type"),
        (&*preset("controls = { { id = 'a', type = 'color', default = 'blue' } }, render = function() return 0,0,0 end"), "hex color"),
        (&*preset("controls = { { id = 'a', type = 'toggle' }, { id = 'a', type = 'toggle' } }, render = function() return 0,0,0 end"), "duplicate"),
        (&*preset(""), "render"),
        ("return { meta = { name = 'x', category = 'Nope', tags = {}, author = 'a' }, render = function() return 0,0,0 end }", "category"),
        ("return {", "Syntax"),
    ];
    for (src, needle) in cases {
        let e = rt.load_module("t", src).unwrap_err();
        assert!(e.to_string().contains(needle), "expected '{needle}' in '{e}'");
    }
}

#[test]
fn sandbox_blocks_dangerous_globals() {
    let rt = PresetRuntime::new().unwrap();
    for g in ["os", "io", "debug", "require", "loadstring", "load", "getfenv", "setfenv", "collectgarbage", "dofile", "newproxy"] {
        let src = preset(&format!("render = function() return 0,0,0 end, probe = {g}"));
        let m = rt.load_module("t", &src);
        assert!(m.is_ok());
        let check = format!("assert({g} == nil, '{g} is reachable') return {{ {META} render = function() return 0,0,0 end }}");
        rt.load_module("t", &check).unwrap_or_else(|e| panic!("{g} leaked: {e}"));
    }
    // Shared libraries are frozen.
    let e = rt.load_module("t", "math.sin = nil return 1").unwrap_err();
    assert!(e.message.contains("readonly"), "{e}");
    // Bytecode loading is impossible (text mode only).
    let e = rt.load_module("t", "\x1bLua").unwrap_err();
    assert!(!e.message.is_empty());
}

#[test]
fn infinite_loops_are_interrupted() {
    let rt = PresetRuntime::new().unwrap();
    let start = Instant::now();
    let e = rt.load_module("t", "while true do end").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    assert!(start.elapsed() < Duration::from_secs(3));

    // A preset that swallows the interrupt with pcall still gets stopped.
    let src = preset("render = function() while true do pcall(function() while true do end end) end end");
    let m = rt.load_module("t", &src).unwrap();
    let mut inst = rt.instantiate(&m, &ParamMap::new()).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0)]).unwrap();
    let e = inst.render_range(&rt, 0.0, 0, 1).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);

    // The runtime keeps working afterwards.
    let ok = rt.load_module("t", &preset("render = function() return 1,1,1 end")).unwrap();
    let mut inst = rt.instantiate(&ok, &ParamMap::new()).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0)]).unwrap();
    inst.render_range(&rt, 0.0, 0, 1).unwrap();
}

#[test]
fn memory_bombs_are_contained() {
    let rt = PresetRuntime::new().unwrap();
    let e = rt.load_module("t", "local t = {} for i = 1, 1e9 do t[i] = string.rep('x', 1000) .. i end").unwrap_err();
    assert!(matches!(e.kind, ErrorKind::Runtime | ErrorKind::Timeout), "{e}");
    rt.collect_garbage();
    assert!(rt.used_memory() < 8 * 1024 * 1024);
}

#[test]
fn params_and_state_flow_through() {
    let src = preset(
        r##"
        controls = {
          { id = "c", type = "color", default = "#ff0000" },
          { id = "k", type = "slider", min = 0, max = 1, step = 0.1, default = 1 },
          { id = "on", type = "toggle", default = true },
          { id = "mode", type = "dropdown", options = { "a", "b" }, default = "b" },
        },
        init = function(p) return { frames = 0 } end,
        update = function(t, dt, p, s) s.frames = s.frames + 1 end,
        render = function(x, y, t, p, s)
          assert(p.on == true and p.mode == "b" and p.c.hex == "#ff0000")
          return p.c.r * p.k, s.frames / 255, 0
        end,
    "##,
    );
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("t", &src).unwrap();
    let mut inst = rt.instantiate(&m, &ParamMap::new()).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0)]).unwrap();
    for f in 0..3 {
        inst.update(&rt, f as f64 * 0.1).unwrap();
    }
    inst.render_range(&rt, 0.3, 0, 1).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    assert_eq!(out, vec![255, 3, 0]);

    let mut ch = ParamMap::new();
    ch.insert("k".into(), ParamValue::Number(0.5));
    inst.set_params(&rt, &ch).unwrap();
    inst.render_range(&rt, 0.3, 0, 1).unwrap();
    inst.read_rgb(&mut out);
    assert_eq!(out[0], 128);
    ch.insert("mode".into(), ParamValue::Choice("zzz".into()));
    assert!(inst.set_params(&rt, &ch).is_err());
    // params are read-only from Lua
    let bad = preset("render = function(x, y, t, p) p.x = 1 return 0,0,0 end");
    let m = rt.load_module("t", &bad).unwrap();
    let mut inst = rt.instantiate(&m, &ParamMap::new()).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0)]).unwrap();
    assert!(inst.render_range(&rt, 0.0, 0, 1).is_err());
}

#[test]
fn print_goes_to_console() {
    let rt = PresetRuntime::new().unwrap();
    rt.load_module("t", &format!("print('hello', 42) {}", preset("render = function() return 0,0,0 end"))).unwrap();
    assert_eq!(rt.take_logs(), vec!["hello\t42".to_string()]);
}

#[test]
fn library_hot_reloads_and_keeps_last_good_version() {
    let dir = std::env::temp_dir().join(format!("brgb-lib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rt = PresetRuntime::new().unwrap();
    let mut lib = PresetLibrary::new(&dir);
    std::fs::write(dir.join("one.lua"), preset("render = function() return 1,0,0 end")).unwrap();
    std::fs::write(dir.join("Bad Name.lua"), "ignored").unwrap();
    assert_eq!(lib.scan(&rt), vec![LibraryChange::Added("one".into())]);
    assert!(lib.scan(&rt).is_empty());

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(dir.join("one.lua"), "return { broken").unwrap();
    assert_eq!(lib.scan(&rt), vec![LibraryChange::Failed("one".into())]);
    let e = lib.get("one").unwrap();
    assert!(e.module.is_some(), "last good version kept");
    assert!(e.error.is_some());

    std::fs::write(dir.join("one.lua"), preset("render = function() return 0,1,0.5 end")).unwrap();
    assert_eq!(lib.scan(&rt), vec![LibraryChange::Reloaded("one".into())]);
    assert!(lib.get("one").unwrap().error.is_none());

    std::fs::remove_file(dir.join("one.lua")).unwrap();
    assert_eq!(lib.scan(&rt), vec![LibraryChange::Removed("one".into())]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn template_validates() {
    let r = validate_source("template", PRESET_TEMPLATE, &ValidateOptions::default());
    assert!(r.ok, "{:?}", r.errors);
    assert!(r.bench.unwrap().mean_us < validate::FRAME_BUDGET_US);
}

#[test]
fn validator_catches_nan_and_slowness() {
    let r = validate_source("nan", &preset("render = function(x) return math.log(x - 2), 0, 0 end"), &Default::default());
    assert!(!r.ok);
    assert!(r.errors[0].contains("NaN"), "{:?}", r.errors);

    let slow = preset("render = function(x) local s = 0 for i = 1, 4000 do s = s + math.sin(i * x) end return 0,0,0 end");
    let r = validate_source("slow", &slow, &Default::default());
    assert!(!r.ok);
    assert!(r.errors.iter().any(|e| e.contains("too slow")), "{:?}", r.errors);
}

/// Instantiate Split with distinct test colors to detect blending or ignored controls.
fn split_instance(direction: &str, divider: f64, points: &[(f32, f32)]) -> (PresetRuntime, PresetInstance) {
    // Load the bundled preset so a missing library entry fails the test.
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "split").expect("split is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let module = rt.load_module("split", src).unwrap();
    // Even identical frames cannot qualify as static with an update hook.
    assert!(!module.has_update());
    // Override every control so ignored values show up in the frame.
    let mut params = ParamMap::new();
    params.insert("color_1".into(), ParamValue::Color(Rgb::new(255, 0, 0)));
    params.insert("color_2".into(), ParamValue::Color(Rgb::new(0, 0, 255)));
    params.insert("direction".into(), ParamValue::Choice(direction.into()));
    params.insert("divider".into(), ParamValue::Number(divider));
    let mut inst = rt.instantiate(&module, &params).unwrap();
    inst.set_positions(&rt, points).unwrap();
    // The runtime owns the VM behind the instance, so both are handed to the caller.
    (rt, inst)
}

/// Render one frame at time `t` on an existing Split instance.
fn split_render(rt: &PresetRuntime, inst: &mut PresetInstance, t: f64, len: usize) -> Vec<[u8; 3]> {
    inst.render_range(rt, t, 0, len).unwrap();
    // Compare complete RGB triples for each LED.
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out.chunks(3).map(|c| [c[0], c[1], c[2]]).collect()
}

/// Render the first frame of a fresh Split instance.
fn split_frame(direction: &str, divider: f64, points: &[(f32, f32)]) -> Vec<[u8; 3]> {
    let (rt, mut inst) = split_instance(direction, divider, points);
    split_render(&rt, &mut inst, 0.0, points.len())
}

/// LEDs crossing the quarter mark in opposite directions, which tells the axes apart, plus both edges.
const SPLIT_POINTS: [(f32, f32); 5] = [(0.0, 1.0), (0.24, 0.26), (0.25, 0.25), (0.26, 0.24), (1.0, 0.0)];

#[test]
/// Only LEDs strictly left of or above the quarter divider receive the first color.
fn split_respects_orientation_and_exact_divider() {
    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    assert_eq!(split_frame("Vertical", 0.25, &SPLIT_POINTS), [red, red, blue, blue, blue]);
    assert_eq!(split_frame("Horizontal", 0.25, &SPLIT_POINTS), [blue, blue, blue, red, red]);
}

#[test]
/// The closest coordinate below a divider takes the first color; the divider itself takes the second.
fn split_divider_is_strict_at_coordinate_precision() {
    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    // The slider keeps the double-precision number while the coordinate is single precision.
    // 0.7 has no exact binary form: as single precision it is slightly below the slider's value.
    for (slider, divider) in [(0.25, 0.25_f32), (0.7, 0.7_f32)] {
        // Step one single-precision value down, the smallest gap two LED positions can have.
        let below = divider.next_down();
        assert_eq!(split_frame("Vertical", slider, &[(below, 0.0), (divider, 0.0)]), [red, blue], "{divider}");
        assert_eq!(split_frame("Horizontal", slider, &[(0.0, below), (0.0, divider)]), [red, blue], "{divider}");
    }
}

#[test]
/// Both endpoints fill every LED, including coordinates zero and one on either axis.
fn split_endpoints_fill_the_canvas() {
    for direction in ["Vertical", "Horizontal"] {
        assert_eq!(split_frame(direction, 0.0, &SPLIT_POINTS), [[0, 0, 255]; 5]);
        assert_eq!(split_frame(direction, 1.0, &SPLIT_POINTS), [[255, 0, 0]; 5]);
    }
}

#[test]
/// Consecutive renders on one instance, at the daemon's STATIC_PROBES offsets, must not change.
fn split_is_static() {
    // Reusing the instance exposes state carried from one frame to the next.
    let (rt, mut inst) = split_instance("Vertical", 0.25, &SPLIT_POINTS);
    let first = split_render(&rt, &mut inst, 0.0, SPLIT_POINTS.len());
    for t in [7.31, 1234.567] {
        assert_eq!(first, split_render(&rt, &mut inst, t, SPLIT_POINTS.len()), "frame changed at {t} s");
    }
}

/// Renders 60 s of the built-in Candle preset at 30 FPS in white, so each byte is the brightness.
/// Returns one RGB buffer per frame for a row of 20 LEDs.
fn candle_frames(strength: f64, floor: f64) -> Vec<Vec<u8>> {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "candle").expect("candle is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("candle", src).unwrap();
    let mut params = ParamMap::new();
    params.insert("color".into(), ParamValue::Color(Rgb::new(255, 255, 255)));
    params.insert("strength".into(), ParamValue::Number(strength));
    params.insert("speed".into(), ParamValue::Number(2.0)); // fastest setting: worst case for smoothness
    params.insert("floor".into(), ParamValue::Number(floor));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    let row: Vec<(f32, f32)> = (0..20).map(|i| (i as f32 / 19.0, 0.4)).collect();
    inst.set_positions(&rt, &row).unwrap();
    // Update before every render, as the engine does, so the flicker clock advances.
    (0..1800)
        .map(|f| {
            let t = f as f64 / 30.0;
            inst.update(&rt, t).unwrap();
            inst.render_range(&rt, t, 0, row.len()).unwrap();
            let mut out = Vec::new();
            inst.read_rgb(&mut out);
            out
        })
        .collect()
}

#[test]
/// With flicker strength 0, every LED must keep the full base color in every frame, even though the minimum brightness is only 0.3.
fn candle_is_steady_without_flicker() {
    assert!(candle_frames(0.0, 0.3).iter().flatten().all(|&v| v == 255));
}

#[test]
/// At full strength the flicker must dim visibly, respect the minimum brightness, vary along the row and never strobe.
fn candle_flickers_smoothly_above_minimum_brightness() {
    let frames = candle_frames(1.0, 0.6);
    let min = *frames.iter().flatten().min().unwrap();
    // 0.6 * 255 = 153 is the floor; the upper bound proves that the flicker really dims the light.
    assert!((153..200).contains(&min), "darkest value {min}");
    // LEDs must differ within a frame, or the row would pulse as one block.
    assert!(frames.iter().any(|f| f.iter().any(|v| *v != f[0])));
    // Consecutive frames may only differ by a small step, so nothing strobes.
    let step = frames.windows(2).flat_map(|w| w[0].iter().zip(&w[1]).map(|(a, b)| a.abs_diff(*b))).max().unwrap();
    assert!(step <= 12, "largest frame step {step}");
}

/// Renders the built-in Gradient preset in red to blue at time `t`, returning RGB bytes for
/// the left edge, the point just left of the middle, the right edge and the bottom edge.
fn gradient_frame(angle: f64, softness: f64, t: f64) -> Vec<u8> {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "gradient").expect("gradient is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("gradient", src).unwrap();
    // Pure red and blue make each end of the gradient unambiguous.
    let mut params = ParamMap::new();
    params.insert("color_start".into(), ParamValue::Color(Rgb::new(255, 0, 0)));
    params.insert("color_end".into(), ParamValue::Color(Rgb::new(0, 0, 255)));
    params.insert("angle".into(), ParamValue::Number(angle));
    params.insert("softness".into(), ParamValue::Number(softness));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.5), (0.45, 0.5), (1.0, 0.5), (0.5, 1.0)]).unwrap();
    inst.render_range(&rt, t, 0, 4).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out
}

#[test]
/// The edges show the pure colors along the angle, 180 degrees swaps them and time changes nothing.
fn gradient_is_static_and_follows_the_angle() {
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    let right = gradient_frame(0.0, 1.0, 0.0);
    assert_eq!((&right[0..3], &right[6..9]), (&RED[..], &BLUE[..]));
    let left = gradient_frame(180.0, 1.0, 0.0);
    assert_eq!((&left[0..3], &left[6..9]), (&BLUE[..], &RED[..]));
    // At 90 degrees the gradient is vertical, so the bottom edge reaches the end color.
    assert_eq!(&gradient_frame(90.0, 1.0, 0.0)[9..12], &BLUE[..]);
    // Lowest softness: a point close to the middle is already the pure start color.
    assert_eq!(&gradient_frame(0.0, 0.0, 0.0)[3..6], &RED[..]);
    // The daemon calls a preset static when it has no `update` hook and renders the same frame
    // at later times. 7.31 and 1234.567 s are the offsets it probes (`STATIC_PROBES`).
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "gradient").unwrap().1;
    let module = PresetRuntime::new().unwrap().load_module("gradient", src).unwrap();
    assert!(!module.has_update(), "an update hook would keep the daemon rendering");
    for t in [7.31, 1234.567] {
        assert_eq!(right, gradient_frame(0.0, 1.0, t), "frame changed at {t} s");
    }
}

/// Renders the built-in Stripes preset at time `t` with `sliders` set over the defaults. Returns one
/// digit per position: the number (1-4) of the color control that lit it, or 0 for a blended color.
fn stripes_frame(sliders: &[(&str, f64)], t: f64, positions: &[(f32, f32)]) -> String {
    const COLORS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "stripes").expect("stripes is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("stripes", src).unwrap();
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    let mut params: ParamMap = sliders.iter().map(|(id, v)| (id.to_string(), ParamValue::Number(*v))).collect();
    // Give each color control its own known color, so a rendered LED can be traced back to its control.
    for (i, [r, g, b]) in COLORS.into_iter().enumerate() {
        params.insert(format!("color_{}", i + 1), ParamValue::Color(Rgb::new(r, g, b)));
    }
    let mut inst = rt.instantiate(&m, &params).unwrap();
    inst.set_positions(&rt, positions).unwrap();
    inst.render_range(&rt, t, 0, positions.len()).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    // Only an exact match counts as a stripe color, so any blending shows up as 0.
    out.chunks(3).map(|c| COLORS.iter().position(|k| k == c).map_or(0, |i| i + 1).to_string()).collect()
}

#[test]
/// Three equal hard-edged bands by default, the sequence twice at repeat 2, and vertical at 90 degrees.
fn stripes_bands_follow_repeat_and_angle() {
    // Points just either side of 1/3 and 2/3 prove the bands are equal and unblended.
    let thirds = [(0.0, 0.5), (0.33, 0.5), (0.34, 0.5), (0.66, 0.5), (0.67, 0.5), (1.0, 0.5)];
    assert_eq!(stripes_frame(&[], 0.0, &thirds), "112233");
    // One point in the middle of each sixth of the canvas.
    let sixths: Vec<_> = (0..6).map(|i| ((i as f32 + 0.5) / 6.0, 0.5)).collect();
    assert_eq!(stripes_frame(&[("repeats", 2.0)], 0.0, &sixths), "123123");
    // At 90 degrees only y matters: the first two points share a band despite opposite x.
    let column = [(0.0, 0.1), (1.0, 0.1), (0.5, 0.5), (0.5, 0.9)];
    assert_eq!(stripes_frame(&[("angle", 90.0)], 0.0, &column), "1123");
}

#[test]
/// The far edge gets the last used color for every count and repeat, never the first or an unused one.
fn stripes_far_edge_keeps_the_last_color() {
    for (count, last) in [(2.0, "2"), (3.0, "3"), (4.0, "4")] {
        for repeats in 1..=8 {
            let sliders = [("count", count), ("repeats", repeats as f64)];
            assert_eq!(stripes_frame(&sliders, 0.0, &[(1.0, 0.5)]), last, "{sliders:?}");
        }
    }
}

#[test]
/// Frames are identical at the offsets the daemon probes (`STATIC_PROBES`) to classify a static preset.
fn stripes_are_static() {
    let row: Vec<_> = (0..=20).map(|i| (i as f32 / 20.0, 0.3)).collect();
    let first = stripes_frame(&[("angle", 30.0)], 0.0, &row);
    for t in [7.31, 1234.567] {
        assert_eq!(first, stripes_frame(&[("angle", 30.0)], t, &row), "frame changed at {t} s");
    }
}

/// Renders the built-in Spotlight preset at time `t` with `sliders` set over the defaults and
/// returns one RGB triple per position.
fn spotlight_frame(sliders: &[(&str, f64)], t: f64, positions: &[(f32, f32)]) -> Vec<[u8; 3]> {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "spotlight").expect("spotlight is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("spotlight", src).unwrap();
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    let mut params: ParamMap = sliders.iter().map(|(id, v)| (id.to_string(), ParamValue::Number(*v))).collect();
    // Colors whose halfway blend is a whole number in every channel.
    params.insert("color_foreground".into(), ParamValue::Color(Rgb::new(200, 100, 0)));
    params.insert("color_background".into(), ParamValue::Color(Rgb::new(0, 0, 200)));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    inst.set_positions(&rt, positions).unwrap();
    inst.render_range(&rt, t, 0, positions.len()).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out.chunks(3).map(|c| [c[0], c[1], c[2]]).collect()
}

/// Spotlight test color at the center.
const SPOT: [u8; 3] = [200, 100, 0];
/// Spotlight test color at and beyond the radius.
const SURROUND: [u8; 3] = [0, 0, 200];
/// Halfway blend of the two, expected at half the radius.
const HALFWAY: [u8; 3] = [100, 50, 100];

#[test]
/// Pure spotlight color at the center, an even blend at half the radius and pure background outside.
fn spotlight_fades_from_center_to_background() {
    // Default center (0.5, 0.5) and radius 0.5: center, halfway, on the edge and a far corner.
    let frame = spotlight_frame(&[], 0.0, &[(0.5, 0.5), (0.75, 0.5), (1.0, 0.5), (1.0, 1.0)]);
    assert_eq!(frame, [SPOT, HALFWAY, SURROUND, SURROUND]);
    // A quarter of the way out stays closer to the center color than a linear blend (150 red) would.
    assert!(spotlight_frame(&[], 0.0, &[(0.625, 0.5)])[0][0] > 160);
}

#[test]
/// The center and radius controls move and resize the pool on both axes.
fn spotlight_follows_center_and_radius() {
    let sliders = [("center_x", 0.25), ("center_y", 0.75), ("radius", 0.25)];
    // New center, half the new radius straight up, then the old center, which is now outside.
    let frame = spotlight_frame(&sliders, 0.0, &[(0.25, 0.75), (0.25, 0.625), (0.5, 0.5)]);
    assert_eq!(frame, [SPOT, HALFWAY, SURROUND]);
}

#[test]
/// Frames are identical at the offsets the daemon probes (`STATIC_PROBES`) to classify a static preset.
fn spotlight_is_static() {
    let row: Vec<_> = (0..=20).map(|i| (i as f32 / 20.0, 0.3)).collect();
    let first = spotlight_frame(&[], 0.0, &row);
    for t in [7.31, 1234.567] {
        assert_eq!(first, spotlight_frame(&[], t, &row), "frame changed at {t} s");
    }
}

/// Render four edge midpoints, two inset LEDs and the center with distinct custom colors.
fn border_frame(thickness: f64, t: f64) -> Vec<[u8; 3]> {
    // Load the bundled preset so a missing library entry or an update hook fails the test.
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "border").expect("border is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("border", src).unwrap();
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");

    // Override both defaults to catch ignored or reversed color controls.
    let mut params = ParamMap::new();
    params.insert("color_border".into(), ParamValue::Color(Rgb::new(255, 0, 0)));
    params.insert("color_interior".into(), ParamValue::Color(Rgb::new(0, 0, 255)));
    params.insert("thickness".into(), ParamValue::Number(thickness));
    let mut inst = rt.instantiate(&m, &params).unwrap();

    // The inset LEDs test the inclusive quarter-width boundary and a point just beyond it.
    let positions = [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0), (0.75, 0.5), (0.5, 0.74), (0.5, 0.5)];
    inst.set_positions(&rt, &positions).unwrap();
    inst.render_range(&rt, t, 0, positions.len()).unwrap();
    // Compare complete RGB triples in LED order.
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out.chunks(3).map(|c| [c[0], c[1], c[2]]).collect()
}

#[test]
/// Widening the border reaches the inset LEDs and eventually fills the canvas.
fn border_covers_all_edges_and_respects_thickness() {
    let edge = [255, 0, 0];
    let fill = [0, 0, 255];
    assert_eq!(border_frame(0.01, 0.0), [edge, edge, edge, edge, fill, fill, fill]);
    assert_eq!(border_frame(0.25, 0.0), [edge, edge, edge, edge, edge, fill, fill]);
    assert_eq!(border_frame(0.5, 0.0), [edge; 7]);
}

#[test]
/// Both colors must remain unchanged at each of the daemon's static probe offsets.
fn border_is_static() {
    let first = border_frame(0.1, 0.0);
    for t in [7.31, 1234.567] {
        assert_eq!(first, border_frame(0.1, t), "frame changed at {t} s");
    }
}

/// Renders the built-in Corners preset at time `t` with red, green, blue and white corners, returning
/// RGB bytes for the four corners, the center and two points beyond opposite corners.
fn corners_frame(t: f64) -> Vec<u8> {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "corners").expect("corners is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("corners", src).unwrap();
    // The daemon treats a preset with an `update` hook as animated.
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    // A distinct known color per control shows which corner each one reaches.
    let mut params = ParamMap::new();
    params.insert("color_top_left".into(), ParamValue::Color(Rgb::new(255, 0, 0)));
    params.insert("color_top_right".into(), ParamValue::Color(Rgb::new(0, 255, 0)));
    params.insert("color_bottom_left".into(), ParamValue::Color(Rgb::new(0, 0, 255)));
    params.insert("color_bottom_right".into(), ParamValue::Color(Rgb::new(255, 255, 255)));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    // Top left, top right, bottom left, bottom right, center, then two LEDs outside the canvas.
    let points = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5), (-0.5, -0.5), (1.5, 1.5)];
    inst.set_positions(&rt, &points).unwrap();
    inst.render_range(&rt, t, 0, points.len()).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out
}

#[test]
/// Each corner shows its own color, the center averages all four, outside points clamp and time changes nothing.
fn corners_is_static_and_blends_the_four_colors() {
    let first = corners_frame(0.0);
    assert_eq!(&first[0..12], &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    // Every channel is full in two of the four colors, so the average is 127.5; either rounding passes.
    assert!(first[12..15].iter().all(|v| (127..=128).contains(v)), "center {:?}", &first[12..15]);
    // Past an edge the color stays that of the nearest corner.
    assert_eq!(&first[15..21], &[255, 0, 0, 255, 255, 255]);
    // 7.31 and 1234.567 s are the offsets the daemon probes to classify a preset as static.
    for t in [7.31, 1234.567] {
        assert_eq!(first, corners_frame(t), "frame changed at {t} s");
    }
}

/// Renders the built-in White preset at `kelvin` and time `t` on two LEDs at different positions.
fn white_frame(kelvin: f64, t: f64) -> Vec<u8> {
    // Load the shipped file, so the test covers exactly what users get.
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "white").expect("white is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("white", src).unwrap();
    // The daemon treats a preset with an `update` hook as animated.
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    // Only the temperature is set; brightness keeps its default of 1.
    let mut params = ParamMap::new();
    params.insert("temperature".into(), ParamValue::Number(kelvin));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0), (0.8, 0.3)]).unwrap();
    inst.render_range(&rt, t, 0, 2).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out
}

#[test]
/// Known temperatures give the expected whites, every LED matches and time changes nothing.
fn white_follows_color_temperature_and_is_static() {
    // Warm and neutral reference points, each within 2 steps per channel on the first LED.
    for (kelvin, expected) in [(2700.0, [255u8, 167, 87]), (6600.0, [255, 255, 255])] {
        let out = white_frame(kelvin, 0.0);
        assert!(out.iter().zip(expected).all(|(v, e)| v.abs_diff(e) <= 2), "{kelvin} K gave {out:?}");
    }
    // The cool end leans blue.
    let cool = white_frame(9000.0, 0.0);
    assert!(cool[0] < cool[2], "9000 K gave {cool:?}");
    // Both LEDs get one color despite their different positions.
    assert_eq!(cool[0..3], cool[3..6]);
    // 7.31 and 1234.567 s are the offsets the daemon probes to classify a preset as static.
    for t in [7.31, 1234.567] {
        assert_eq!(cool, white_frame(9000.0, t), "frame changed at {t} s");
    }
}

/// Renders the built-in Static Rainbow preset at `angle` and time `t`, returning RGB bytes for the
/// top left, top right, bottom left and a point a third of the way along the top edge.
fn static_rainbow_frame(angle: f64, t: f64) -> Vec<u8> {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "static-rainbow").expect("static-rainbow is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("static-rainbow", src).unwrap();
    // The daemon treats a preset with an `update` hook as animated.
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    // Only the angle is set; the other controls keep their defaults.
    let mut params = ParamMap::new();
    params.insert("angle".into(), ParamValue::Number(angle));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    inst.set_positions(&rt, &[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0 / 3.0, 0.0)]).unwrap();
    inst.render_range(&rt, t, 0, 4).unwrap();
    let mut out = Vec::new();
    inst.read_rgb(&mut out);
    out
}

#[test]
/// Hue follows only x at 0 degrees and only y at 90, a third of the way is green and time changes nothing.
fn static_rainbow_follows_the_angle_and_is_static() {
    let across = static_rainbow_frame(0.0, 0.0);
    // A full turn: both ends are red, and moving down changes nothing.
    assert_eq!(&across[0..9], &[255, 0, 0, 255, 0, 0, 255, 0, 0]);
    assert_eq!(&across[9..12], &[0, 255, 0]);
    // At 90 degrees, points that differ only in x share one color.
    let down = static_rainbow_frame(90.0, 0.0);
    assert_eq!((&down[0..3], &down[3..6]), (&down[9..12], &down[9..12]));
    // 7.31 and 1234.567 s are the offsets the daemon probes to classify a preset as static.
    for t in [7.31, 1234.567] {
        assert_eq!(across, static_rainbow_frame(0.0, t), "frame changed at {t} s");
    }
}

#[test]
/// Bands alternate outward from the chosen center, the first color in the middle, at every time.
fn rings_alternate_from_the_center_and_are_static() {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "rings").expect("rings is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("rings", src).unwrap();
    // The daemon treats a preset with an `update` hook as animated.
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    // Red and blue make the band of each LED readable. Four bands around the default center.
    let mut params = ParamMap::new();
    params.insert("color_1".into(), ParamValue::Color(Rgb::new(255, 0, 0)));
    params.insert("color_2".into(), ParamValue::Color(Rgb::new(0, 0, 255)));
    let mut inst = rt.instantiate(&m, &params).unwrap();
    // The center (band 0), two samples to its right (middle of bands 1 and 2), then two opposite
    // corners (outer edge of the last band, 3).
    inst.set_positions(&rt, &[(0.5, 0.5), (0.76, 0.5), (0.95, 0.5), (0.0, 0.0), (1.0, 1.0)]).unwrap();
    // 7.31 and 1234.567 s are the offsets the daemon probes to classify a preset as static.
    for t in [0.0, 7.31, 1234.567] {
        inst.render_range(&rt, t, 0, 5).unwrap();
        let mut out = Vec::new();
        inst.read_rgb(&mut out);
        let (red, blue) = ([255, 0, 0], [0, 0, 255]);
        assert_eq!(out, [red, blue, red, blue, blue].concat(), "wrong bands at {t} s");
    }
}

#[test]
/// Hues sit a quarter turn apart around the center, the direction mirrors them and time changes nothing.
fn color_wheel_follows_the_angle_and_is_static() {
    let src = BUILTIN_PRESETS.iter().find(|(id, _)| *id == "color-wheel").expect("color-wheel is built in").1;
    let rt = PresetRuntime::new().unwrap();
    let m = rt.load_module("color-wheel", src).unwrap();
    // The daemon treats a preset with an `update` hook as animated.
    assert!(!m.has_update(), "an update hook would keep the daemon rendering");
    // Hues 0, 1/4, 1/2 and 3/4 of a turn.
    let (red, lime, cyan, violet) = ([255, 0, 0], [128, 255, 0], [0, 255, 255], [128, 0, 255]);
    // Reversing swaps the points below and above the center; right and left keep their hues.
    for (direction, below, above) in [("Clockwise", lime, violet), ("Counterclockwise", violet, lime)] {
        let mut params = ParamMap::new();
        params.insert("direction".into(), ParamValue::Choice(direction.into()));
        let mut inst = rt.instantiate(&m, &params).unwrap();
        // Right of, below, left of and above the default center, then the center itself.
        inst.set_positions(&rt, &[(1.0, 0.5), (0.5, 1.0), (0.0, 0.5), (0.5, 0.0), (0.5, 0.5)]).unwrap();
        // 7.31 and 1234.567 s are the offsets the daemon probes to classify a preset as static.
        for t in [0.0, 7.31, 1234.567] {
            // A NaN color at the center would read back black and fail the comparison below.
            inst.render_range(&rt, t, 0, 5).unwrap();
            let mut out = Vec::new();
            inst.read_rgb(&mut out);
            // The center has no angle and takes the starting hue, red.
            assert_eq!(out, [red, below, cyan, above, red].concat(), "wrong hues: {direction} at {t} s");
        }
    }
}
