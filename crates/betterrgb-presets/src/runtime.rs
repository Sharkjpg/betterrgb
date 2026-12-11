//! Sandboxed Luau runtime for BetterRGB presets.
//!
//! One [`PresetRuntime`] (one Luau VM) hosts every loaded preset. Each preset file is
//! loaded into its own environment table that only contains a whitelisted, frozen copy
//! of the safe standard library plus the `brgb` helper library. There is no file,
//! network, OS, `require`, `load`/`loadstring`, `getfenv`/`setfenv` or debug access.
//!
//! Hot path: rendering a frame is a *single* Rust→Lua call per device. A trusted Lua
//! batch function loops over the LEDs, calls the preset's `render(x, y, t, params, state)`
//! and writes clamped bytes into a Luau `buffer`, which Rust then copies out.
//!
//! Safety nets:
//! * a watchdog thread interrupts any call that runs longer than its time limit
//!   (infinite loops cannot hang the daemon);
//! * a VM-wide memory limit;
//! * every error is caught and reported; the engine keeps the previous good version
//!   of a preset when a hot-reload fails.

use crate::schema::{resolve_params, Control, ParamMap, ParamValue, PresetMeta, Rgb, CATEGORIES};
use mlua::{
    chunk::{ChunkMode, Compiler}, Buffer, Function, Lua, LuaOptions, MultiValue, StdLib, Table, Value, VmState,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Hard VM-wide heap limit for preset code.
pub const LUA_MEMORY_LIMIT: usize = 24 * 1024 * 1024;
/// Time limit for loading a preset file (top-level chunk + schema).
pub const LOAD_TIME_LIMIT: Duration = Duration::from_millis(1000);
/// Time limit for a single render/update/init call.
pub const CALL_TIME_LIMIT: Duration = Duration::from_millis(250);
/// Number of `print` lines kept for the Preset Studio console.
const LOG_CAPACITY: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorKind {
    Syntax,
    Schema,
    Runtime,
    Timeout,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PresetError {
    pub kind: ErrorKind,
    pub message: String,
}

impl PresetError {
    fn schema(msg: impl Into<String>) -> Self {
        PresetError { kind: ErrorKind::Schema, message: msg.into() }
    }

    fn from_lua(e: mlua::Error, timed_out: bool) -> Self {
        let kind = if timed_out {
            ErrorKind::Timeout
        } else if matches!(e, mlua::Error::SyntaxError { .. }) {
            ErrorKind::Syntax
        } else {
            ErrorKind::Runtime
        };
        PresetError { kind, message: clean_lua_error(&e) }
    }
}

impl fmt::Display for PresetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} error: {}", self.kind, self.message)
    }
}

impl std::error::Error for PresetError {}

/// Strips mlua's verbose wrapping down to the useful first lines + Lua traceback location.
fn clean_lua_error(e: &mlua::Error) -> String {
    let mut base = e;
    while let mlua::Error::CallbackError { cause, .. } = base {
        base = cause;
    }
    let s = match base {
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        mlua::Error::RuntimeError(m) => m.clone(),
        mlua::Error::MemoryError(m) => format!("out of memory: {m}"),
        other => other.to_string(),
    };
    // Keep the message, drop the (long) stack traceback.
    s.split("\nstack traceback:").next().unwrap_or(&s).trim().to_string()
}

// ---------------------------------------------------------------------------------------
// Watchdog
// ---------------------------------------------------------------------------------------

struct WatchdogShared {
    /// Milliseconds since `epoch` when the current guarded call started, 0 when idle.
    started_ms: AtomicU64,
    limit_ms: AtomicU64,
    /// Set when the watchdog decided the current call must be aborted.
    tripped: AtomicBool,
    shutdown: AtomicBool,
    epoch: Instant,
    handle: OnceLock<mlua::InterruptHandle>,
}

impl WatchdogShared {
    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64 + 1
    }
}

struct Watchdog {
    shared: Arc<WatchdogShared>,
}

impl Watchdog {
    fn new(lua: &Lua) -> Self {
        let shared = Arc::new(WatchdogShared {
            started_ms: AtomicU64::new(0),
            limit_ms: AtomicU64::new(0),
            tripped: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            epoch: Instant::now(),
            handle: OnceLock::new(),
        });
        let cb_shared = shared.clone();
        let handle = lua.set_interrupt_oneshot(move |_| {
            if cb_shared.tripped.load(Ordering::Acquire) {
                // Re-arm so a preset cannot swallow the timeout with pcall and keep looping.
                if let Some(h) = cb_shared.handle.get() {
                    h.arm();
                }
                return Err(mlua::Error::runtime(format!(
                    "preset exceeded its time budget ({} ms) and was stopped",
                    cb_shared.limit_ms.load(Ordering::Relaxed)
                )));
            }
            Ok(VmState::Continue)
        });
        let _ = shared.handle.set(handle);

        let th = shared.clone();
        std::thread::Builder::new()
            .name("lua-watchdog".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                // Polls 10x per second; costs a few microseconds of CPU per second.
                while !th.shutdown.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(100));
                    let started = th.started_ms.load(Ordering::Acquire);
                    if started == 0 || th.tripped.load(Ordering::Acquire) {
                        continue;
                    }
                    let limit = th.limit_ms.load(Ordering::Relaxed);
                    if th.now_ms().saturating_sub(started) > limit {
                        th.tripped.store(true, Ordering::Release);
                        if let Some(h) = th.handle.get() {
                            h.arm();
                        }
                    }
                }
            })
            .expect("spawn watchdog");
        Watchdog { shared }
    }

    fn guard(&self, limit: Duration) -> WatchdogGuard<'_> {
        if let Some(h) = self.shared.handle.get() {
            h.disarm();
        }
        self.shared.tripped.store(false, Ordering::Release);
        self.shared.limit_ms.store(limit.as_millis() as u64, Ordering::Relaxed);
        self.shared.started_ms.store(self.shared.now_ms(), Ordering::Release);
        WatchdogGuard { wd: self }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
    }
}

struct WatchdogGuard<'a> {
    wd: &'a Watchdog,
}

impl WatchdogGuard<'_> {
    fn timed_out(&self) -> bool {
        self.wd.shared.tripped.load(Ordering::Acquire)
    }
}

impl Drop for WatchdogGuard<'_> {
    fn drop(&mut self) {
        self.wd.shared.started_ms.store(0, Ordering::Release);
        if self.wd.shared.tripped.swap(false, Ordering::AcqRel) {
            if let Some(h) = self.wd.shared.handle.get() {
                h.disarm();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Trusted Lua prelude: the `brgb` helper library and the batch renderer.
// ---------------------------------------------------------------------------------------

/// Helper library exposed to presets as the global `brgb`. Documented in PRESET_AUTHORING.md.
pub const BRGB_PRELUDE: &str = r#"
local floor, sin, cos, abs, sqrt, clamp, noise, max, min =
  math.floor, math.sin, math.cos, math.abs, math.sqrt, math.clamp, math.noise, math.max, math.min
local TAU = math.pi * 2
local B = {}
B.PI = math.pi
B.TAU = TAU

function B.clamp(x, a, b) return clamp(x, a or 0, b or 1) end
function B.lerp(a, b, t) return a + (b - a) * t end
function B.fract(x) return x - floor(x) end
function B.smoothstep(e0, e1, x)
  local t = clamp((x - e0) / (e1 - e0), 0, 1)
  return t * t * (3 - 2 * t)
end
function B.wave(x) return 0.5 + 0.5 * sin(TAU * x) end
function B.tri(x) local f = x - floor(x) return 1 - abs(2 * f - 1) end
function B.dist(x1, y1, x2, y2) local dx, dy = x1 - x2, y1 - y2 return sqrt(dx * dx + dy * dy) end

-- HSV -> RGB, all components 0..1 (hue wraps)
function B.hsv(h, s, v)
  h = (h - floor(h)) * 6
  local i = floor(h)
  local f = h - i
  local p, q, t = v * (1 - s), v * (1 - s * f), v * (1 - s * (1 - f))
  if i == 0 then return v, t, p
  elseif i == 1 then return q, v, p
  elseif i == 2 then return p, v, t
  elseif i == 3 then return p, q, v
  elseif i == 4 then return t, p, v
  else return v, p, q end
end

-- Unpack a color parameter ({r,g,b} in 0..1) into three numbers.
function B.rgb(c) return c.r, c.g, c.b end

-- Linear blend of two color parameters.
function B.mix(c1, c2, t)
  return c1.r + (c2.r - c1.r) * t, c1.g + (c2.g - c1.g) * t, c1.b + (c2.b - c1.b) * t
end

-- Linear blend of two colors given as six numbers.
function B.mix3(r1, g1, b1, r2, g2, b2, t)
  return r1 + (r2 - r1) * t, g1 + (g2 - g1) * t, b1 + (b2 - b1) * t
end

-- Multiply a color by k.
function B.scale(r, g, b, k) return r * k, g * k, b * k end

-- Smooth 3D gradient noise, roughly -1..1.
function B.noise(x, y, z) return noise(x, y or 0, z or 0) end

-- Fractal noise (sum of octaves), roughly -1..1.
function B.fbm(x, y, z, octaves)
  local sum, amp, freq, norm = 0, 0.5, 1, 0
  for _ = 1, octaves or 4 do
    sum = sum + amp * noise(x * freq, (y or 0) * freq, (z or 0) * freq)
    norm = norm + amp
    amp = amp * 0.5
    freq = freq * 2
  end
  return sum / norm
end

-- Deterministic pseudo random 0..1 from up to three numbers.
function B.hash(x, y, z)
  local h = sin((x or 0) * 127.1 + (y or 0) * 311.7 + (z or 0) * 74.7) * 43758.5453123
  return h - floor(h)
end

-- Inigo Quilez cosine palette: a + b*cos(TAU*(c*t + d)), each argument a {r,g,b} array.
function B.palette(t, a, b, c, d)
  return a[1] + b[1] * cos(TAU * (c[1] * t + d[1])),
         a[2] + b[2] * cos(TAU * (c[2] * t + d[2])),
         a[3] + b[3] * cos(TAU * (c[3] * t + d[3]))
end

-- Rotate point (x, y) around (cx, cy) by angle a (radians).
function B.rotate(x, y, a, cx, cy)
  cx, cy = cx or 0.5, cy or 0.5
  local s, c = sin(a), cos(a)
  x, y = x - cx, y - cy
  return x * c - y * s + cx, x * s + y * c + cy
end

table.freeze(B)
return B
"#;

/// Trusted batch renderer. Arguments:
/// (render, xs, ys, i0, i1, t, params, state, out[, checked])
/// Writes 3 bytes per LED at (i-1)*3. In `checked` mode returns (bad_count, oob_count, first_bad_index).
const BATCH_SRC: &str = r#"
-- Globals (not upvalues) on purpose: in a safeenv environment Luau turns `type`,
-- `buffer.writeu32` etc. into inlined fastcalls, which is several times faster.
return function(render, xs, ys, i0, i1, t, params, state, out, checked)
  local bad, oob, first_bad = 0, 0, nil
  for i = i0, i1 do
    local r, g, b = render(xs[i], ys[i], t, params, state)
    if type(r) ~= "number" or type(g) ~= "number" or type(b) ~= "number" then
      error(string.format("render must return three numbers (r, g, b), got %s, %s, %s at LED %d",
        type(r), type(g), type(b), i), 0)
    end
    if checked then
      if r ~= r or g ~= g or b ~= b or r == math.huge or g == math.huge or b == math.huge
        or r == -math.huge or g == -math.huge or b == -math.huge then
        bad = bad + 1
        if not first_bad then first_bad = i end
      elseif r < -0.001 or r > 1.001 or g < -0.001 or g > 1.001 or b < -0.001 or b > 1.001 then
        oob = oob + 1
      end
    end
    r = r * 255 + 0.5
    g = g * 255 + 0.5
    b = b * 255 + 0.5
    if not (r > 0) then r = 0 elseif r > 255 then r = 255 end
    if not (g > 0) then g = 0 elseif g > 255 then g = 255 end
    if not (b > 0) then b = 0 elseif b > 255 then b = 255 end
    -- One 32-bit little-endian write per LED; the 4th byte is overwritten by the next LED
    -- (the buffer has one spare byte at the end).
    buffer.writeu32(out, (i - 1) * 3, (r // 1) + (g // 1) * 256 + (b // 1) * 65536)
  end
  return bad, oob, first_bad
end
"#;

/// Whitelisted global names copied into each preset environment.
const SAFE_GLOBALS: &[&str] = &[
    "assert", "error", "ipairs", "next", "pairs", "pcall", "select", "tonumber", "tostring",
    "type", "typeof", "unpack", "xpcall", "rawequal", "rawget", "rawset", "rawlen",
    "setmetatable", "getmetatable", "math", "string", "table", "bit32", "buffer", "vector",
    "utf8",
];

// ---------------------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------------------

/// A fresh environment: a copy of the safe globals, flagged `safeenv` so Luau can resolve
/// imports at load time and inline builtins (math.*, type, buffer.*) as fastcalls.
fn new_env(lua: &Lua, safe: &Table) -> mlua::Result<Table> {
    let env = lua.create_table_with_capacity(0, SAFE_GLOBALS.len() + 4)?;
    for pair in safe.pairs::<Value, Value>() {
        let (k, v) = pair?;
        env.raw_set(k, v)?;
    }
    env.set_safeenv(true);
    Ok(env)
}

pub struct PresetRuntime {
    lua: Lua,
    safe_globals: Table,
    batch: Function,
    watchdog: Watchdog,
    logs: Rc<RefCell<VecDeque<String>>>,
}

impl PresetRuntime {
    pub fn new() -> Result<Self, PresetError> {
        let wrap = |e: mlua::Error| PresetError::from_lua(e, false);
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::BIT | StdLib::BUFFER
            | StdLib::UTF8 | StdLib::VECTOR;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(wrap)?;
        lua.set_compiler(Compiler::new().set_optimization_level(2));
        let globals = lua.globals();

        // Freeze shared library tables so presets cannot monkey-patch each other.
        for lib in ["math", "string", "table", "bit32", "buffer", "vector", "utf8"] {
            if let Ok(Value::Table(t)) = globals.raw_get::<Value>(lib) {
                t.set_readonly(true);
            }
        }

        let safe = lua.create_table().map_err(wrap)?;
        for name in SAFE_GLOBALS {
            let v: Value = globals.raw_get(*name).map_err(wrap)?;
            if !v.is_nil() {
                safe.raw_set(*name, v).map_err(wrap)?;
            }
        }

        // `print` goes to an in-memory console (shown in Preset Studio / CLI).
        let logs: Rc<RefCell<VecDeque<String>>> = Rc::new(RefCell::new(VecDeque::new()));
        let plogs = logs.clone();
        let print = lua
            .create_function(move |_, args: MultiValue| {
                let line = args
                    .iter()
                    .map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}")))
                    .collect::<Vec<_>>()
                    .join("\t");
                let mut l = plogs.borrow_mut();
                if l.len() >= LOG_CAPACITY {
                    l.pop_front();
                }
                l.push_back(line.chars().take(500).collect());
                Ok(())
            })
            .map_err(wrap)?;
        safe.raw_set("print", print).map_err(wrap)?;

        let brgb: Table = lua
            .load(BRGB_PRELUDE)
            .set_name("=brgb")
            .set_mode(ChunkMode::Text)
            .eval()
            .map_err(wrap)?;
        safe.raw_set("brgb", brgb).map_err(wrap)?;
        safe.set_readonly(true);

        lua.set_memory_limit(LUA_MEMORY_LIMIT).map_err(wrap)?;
        let watchdog = Watchdog::new(&lua);
        let env = new_env(&lua, &safe).map_err(wrap)?;
        let batch: Function = lua
            .load(BATCH_SRC)
            .set_name("=batch")
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .eval()
            .map_err(wrap)?;
        Ok(PresetRuntime { lua, safe_globals: safe, batch, watchdog, logs })
    }

    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Memory currently used by the Luau heap (bytes).
    pub fn used_memory(&self) -> usize {
        self.lua.used_memory()
    }

    /// Drains `print` output collected since the last call.
    pub fn take_logs(&self) -> Vec<String> {
        self.logs.borrow_mut().drain(..).collect()
    }

    /// Runs a full GC cycle (call after dropping many instances, e.g. gallery previews).
    pub fn collect_garbage(&self) {
        let _ = self.lua.gc_collect();
        let _ = self.lua.gc_collect();
    }

    fn new_env(&self) -> mlua::Result<Table> {
        new_env(&self.lua, &self.safe_globals)
    }

    /// Loads (compiles + executes the top level of) a preset file and validates its schema.
    pub fn load_module(&self, id: &str, source: &str) -> Result<Rc<PresetModule>, PresetError> {
        if source.len() > 256 * 1024 {
            return Err(PresetError::schema("preset file is larger than 256 KiB"));
        }
        let env = self.new_env().map_err(|e| PresetError::from_lua(e, false))?;
        let guard = self.watchdog.guard(LOAD_TIME_LIMIT);
        let res: mlua::Result<Value> = self
            .lua
            .load(source)
            .set_name(format!("={id}.lua"))
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .eval();
        let timed_out = guard.timed_out();
        drop(guard);
        let value = res.map_err(|e| PresetError::from_lua(e, timed_out))?;
        let table = match value {
            Value::Table(t) => t,
            other => {
                return Err(PresetError::schema(format!(
                    "a preset file must `return {{ meta = ..., controls = ..., render = function(x, y, t, params, state) ... end }}`, got {}",
                    other.type_name()
                )))
            }
        };
        PresetModule::from_table(id, table)
    }

    /// Creates a running instance of a preset with the given parameter overrides.
    pub fn instantiate(
        &self,
        module: &Rc<PresetModule>,
        overrides: &ParamMap,
    ) -> Result<PresetInstance, PresetError> {
        let params = resolve_params(&module.controls, overrides);
        let params_table = self.params_table(&params).map_err(|e| PresetError::from_lua(e, false))?;
        let state = self.call_init(module, &params_table)?;
        let empty = self.lua.create_table().map_err(|e| PresetError::from_lua(e, false))?;
        let out = self.lua.create_buffer_with_capacity(0).map_err(|e| PresetError::from_lua(e, false))?;
        Ok(PresetInstance {
            module: module.clone(),
            params,
            params_table,
            state,
            xs: empty.clone(),
            ys: empty,
            n: 0,
            out,
            last_t: None,
        })
    }

    fn call_init(&self, module: &PresetModule, params: &Table) -> Result<Value, PresetError> {
        let state = match &module.init {
            Some(init) => {
                let guard = self.watchdog.guard(CALL_TIME_LIMIT);
                let r = init.call::<Value>(params.clone());
                let to = guard.timed_out();
                drop(guard);
                r.map_err(|e| PresetError::from_lua(e, to))?
            }
            None => Value::Nil,
        };
        match state {
            Value::Nil => Ok(Value::Table(
                self.lua.create_table().map_err(|e| PresetError::from_lua(e, false))?,
            )),
            Value::Table(_) => Ok(state),
            other => Err(PresetError::schema(format!(
                "init(params) must return a table (or nothing), got {}",
                other.type_name()
            ))),
        }
    }

    fn params_table(&self, params: &ParamMap) -> mlua::Result<Table> {
        let t = self.lua.create_table_with_capacity(0, params.len())?;
        for (k, v) in params {
            match v {
                ParamValue::Number(n) => t.raw_set(k.as_str(), *n)?,
                ParamValue::Bool(b) => t.raw_set(k.as_str(), *b)?,
                ParamValue::Choice(s) => t.raw_set(k.as_str(), s.as_str())?,
                ParamValue::Color(c) => {
                    let ct = self.lua.create_table_with_capacity(0, 4)?;
                    ct.raw_set("r", c.r as f64 / 255.0)?;
                    ct.raw_set("g", c.g as f64 / 255.0)?;
                    ct.raw_set("b", c.b as f64 / 255.0)?;
                    ct.raw_set("hex", c.to_hex())?;
                    ct.set_readonly(true);
                    t.raw_set(k.as_str(), ct)?;
                }
            }
        }
        t.set_readonly(true);
        Ok(t)
    }

    fn guarded<R>(&self, f: impl FnOnce() -> mlua::Result<R>) -> Result<R, PresetError> {
        let guard = self.watchdog.guard(CALL_TIME_LIMIT);
        let r = f();
        let to = guard.timed_out();
        drop(guard);
        r.map_err(|e| PresetError::from_lua(e, to))
    }
}

/// A loaded, schema-validated preset file.
pub struct PresetModule {
    pub id: String,
    pub meta: PresetMeta,
    pub controls: Vec<Control>,
    render: Function,
    init: Option<Function>,
    update: Option<Function>,
    trigger: Option<Function>,
}

impl fmt::Debug for PresetModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresetModule").field("id", &self.id).field("meta", &self.meta).finish()
    }
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && s.len() <= 32
}

fn get_string(t: &Table, key: &str, ctx: &str, required: bool) -> Result<String, PresetError> {
    match t.raw_get::<Value>(key) {
        Ok(Value::String(s)) => Ok(s.to_str().map(|s| s.to_string()).unwrap_or_default()),
        Ok(Value::Nil) if !required => Ok(String::new()),
        Ok(Value::Nil) => Err(PresetError::schema(format!("{ctx}.{key} is required (string)"))),
        Ok(v) => Err(PresetError::schema(format!("{ctx}.{key} must be a string, got {}", v.type_name()))),
        Err(e) => Err(PresetError::schema(format!("{ctx}.{key}: {e}"))),
    }
}

fn get_number(t: &Table, key: &str, ctx: &str) -> Result<f64, PresetError> {
    match t.raw_get::<Value>(key) {
        Ok(Value::Number(n)) if n.is_finite() => Ok(n),
        Ok(Value::Integer(n)) => Ok(n as f64),
        Ok(Value::Nil) => Err(PresetError::schema(format!("{ctx}.{key} is required (number)"))),
        Ok(v) => Err(PresetError::schema(format!("{ctx}.{key} must be a finite number, got {}", v.type_name()))),
        Err(e) => Err(PresetError::schema(format!("{ctx}.{key}: {e}"))),
    }
}

fn get_fn(t: &Table, key: &str, required: bool) -> Result<Option<Function>, PresetError> {
    match t.raw_get::<Value>(key) {
        Ok(Value::Function(f)) => Ok(Some(f)),
        Ok(Value::Nil) if !required => Ok(None),
        Ok(Value::Nil) => Err(PresetError::schema(format!(
            "`{key}` function is required: {key} = function(x, y, t, params, state) return r, g, b end"
        ))),
        Ok(v) => Err(PresetError::schema(format!("`{key}` must be a function, got {}", v.type_name()))),
        Err(e) => Err(PresetError::schema(format!("{key}: {e}"))),
    }
}

impl PresetModule {
    fn from_table(id: &str, t: Table) -> Result<Rc<PresetModule>, PresetError> {
        // --- meta ---
        let meta_t: Table = match t.raw_get::<Value>("meta") {
            Ok(Value::Table(m)) => m,
            _ => return Err(PresetError::schema("`meta` table is required")),
        };
        let name = get_string(&meta_t, "name", "meta", true)?;
        if name.trim().is_empty() || name.chars().count() > 40 {
            return Err(PresetError::schema("meta.name must be 1-40 characters"));
        }
        let category = get_string(&meta_t, "category", "meta", true)?;
        if !CATEGORIES.contains(&category.as_str()) {
            return Err(PresetError::schema(format!(
                "meta.category must be one of {CATEGORIES:?}, got '{category}'"
            )));
        }
        let author = get_string(&meta_t, "author", "meta", true)?;
        let description = get_string(&meta_t, "description", "meta", false)?;
        let version = get_string(&meta_t, "version", "meta", false)?;
        let mut tags = Vec::new();
        match meta_t.raw_get::<Value>("tags") {
            Ok(Value::Table(tt)) => {
                for (i, v) in tt.sequence_values::<Value>().enumerate() {
                    match v {
                        Ok(Value::String(s)) => tags.push(s.to_str().map(|s| s.to_lowercase()).unwrap_or_default()),
                        _ => return Err(PresetError::schema(format!("meta.tags[{}] must be a string", i + 1))),
                    }
                }
            }
            Ok(Value::Nil) => return Err(PresetError::schema("meta.tags is required (array of strings)")),
            _ => return Err(PresetError::schema("meta.tags must be an array of strings")),
        }
        if tags.len() > 8 {
            return Err(PresetError::schema("meta.tags may contain at most 8 tags"));
        }
        let meta = PresetMeta { name, category, tags, author, description, version };

        // --- controls ---
        let mut controls: Vec<Control> = Vec::new();
        match t.raw_get::<Value>("controls") {
            Ok(Value::Nil) => {}
            Ok(Value::Table(ct)) => {
                for (i, v) in ct.sequence_values::<Value>().enumerate() {
                    let ctx = format!("controls[{}]", i + 1);
                    let c = match v {
                        Ok(Value::Table(c)) => c,
                        _ => return Err(PresetError::schema(format!("{ctx} must be a table"))),
                    };
                    controls.push(parse_control(&c, &ctx)?);
                }
            }
            _ => return Err(PresetError::schema("`controls` must be an array of control tables")),
        }
        if controls.len() > 16 {
            return Err(PresetError::schema("at most 16 controls are allowed"));
        }
        let mut seen = std::collections::HashSet::new();
        for c in &controls {
            if !seen.insert(c.id().to_string()) {
                return Err(PresetError::schema(format!("duplicate control id '{}'", c.id())));
            }
        }

        let render = get_fn(&t, "render", true)?.unwrap();
        let init = get_fn(&t, "init", false)?;
        let update = get_fn(&t, "update", false)?;
        let trigger = get_fn(&t, "trigger", false)?;
        Ok(Rc::new(PresetModule { id: id.to_string(), meta, controls, render, init, update, trigger }))
    }

    pub fn has_update(&self) -> bool {
        self.update.is_some()
    }
}

fn parse_control(c: &Table, ctx: &str) -> Result<Control, PresetError> {
    let ty = get_string(c, "type", ctx, true)?;
    let id = get_string(c, "id", ctx, true)?;
    if !is_ident(&id) {
        return Err(PresetError::schema(format!(
            "{ctx}.id '{id}' must be an identifier (letters, digits, _; max 32 chars)"
        )));
    }
    let mut label = get_string(c, "label", ctx, false)?;
    if label.is_empty() {
        label = id.clone();
    }
    let ctx = format!("{ctx} ('{id}')");
    Ok(match ty.as_str() {
        "slider" => {
            let min = get_number(c, "min", &ctx)?;
            let max = get_number(c, "max", &ctx)?;
            let default = get_number(c, "default", &ctx)?;
            let step = match c.raw_get::<Value>("step") {
                Ok(Value::Nil) => (max - min) / 100.0,
                _ => get_number(c, "step", &ctx)?,
            };
            if !(min < max) {
                return Err(PresetError::schema(format!("{ctx}: min must be < max")));
            }
            if !(step > 0.0) {
                return Err(PresetError::schema(format!("{ctx}: step must be > 0")));
            }
            if default < min || default > max {
                return Err(PresetError::schema(format!("{ctx}: default {default} is outside [{min}, {max}]")));
            }
            Control::Slider { id, label, min, max, step, default }
        }
        "color" => {
            let d = get_string(c, "default", &ctx, true)?;
            let default = Rgb::parse_hex(&d)
                .ok_or_else(|| PresetError::schema(format!("{ctx}: default must be a hex color like \"#00aaff\"")))?;
            Control::Color { id, label, default }
        }
        "toggle" => {
            let default = match c.raw_get::<Value>("default") {
                Ok(Value::Boolean(b)) => b,
                Ok(Value::Nil) => false,
                _ => return Err(PresetError::schema(format!("{ctx}: default must be a boolean"))),
            };
            Control::Toggle { id, label, default }
        }
        "dropdown" => {
            let mut options = Vec::new();
            match c.raw_get::<Value>("options") {
                Ok(Value::Table(o)) => {
                    for v in o.sequence_values::<Value>() {
                        match v {
                            Ok(Value::String(s)) => options.push(s.to_str().map(|s| s.to_string()).unwrap_or_default()),
                            _ => return Err(PresetError::schema(format!("{ctx}: options must be strings"))),
                        }
                    }
                }
                _ => return Err(PresetError::schema(format!("{ctx}: options (array of strings) is required"))),
            }
            if options.is_empty() {
                return Err(PresetError::schema(format!("{ctx}: options must not be empty")));
            }
            let default = match c.raw_get::<Value>("default") {
                Ok(Value::Nil) => options[0].clone(),
                _ => get_string(c, "default", &ctx, true)?,
            };
            if !options.contains(&default) {
                return Err(PresetError::schema(format!("{ctx}: default '{default}' is not in options")));
            }
            Control::Dropdown { id, label, options, default }
        }
        other => {
            return Err(PresetError::schema(format!(
                "{ctx}: unknown control type '{other}' (slider, color, toggle, dropdown)"
            )))
        }
    })
}

/// Statistics returned by a checked render (used by the validator).
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckStats {
    /// NaN or infinite channel values.
    pub non_finite: u64,
    /// Values outside 0..1 (clamped, but usually a bug).
    pub out_of_range: u64,
    pub first_non_finite: Option<usize>,
}

/// A running preset: module + resolved parameters + state + the LED positions it renders.
pub struct PresetInstance {
    module: Rc<PresetModule>,
    params: ParamMap,
    params_table: Table,
    state: Value,
    xs: Table,
    ys: Table,
    n: usize,
    out: Buffer,
    last_t: Option<f64>,
}

impl PresetInstance {
    pub fn module(&self) -> &Rc<PresetModule> {
        &self.module
    }

    pub fn params(&self) -> &ParamMap {
        &self.params
    }

    pub fn led_count(&self) -> usize {
        self.n
    }

    /// Sets normalized (0..1) LED positions. Index order defines the output byte order.
    pub fn set_positions(&mut self, rt: &PresetRuntime, pos: &[(f32, f32)]) -> Result<(), PresetError> {
        let w = |e| PresetError::from_lua(e, false);
        let xs = rt.lua.create_table_with_capacity(pos.len(), 0).map_err(w)?;
        let ys = rt.lua.create_table_with_capacity(pos.len(), 0).map_err(w)?;
        for (i, (x, y)) in pos.iter().enumerate() {
            xs.raw_seti(i + 1, *x as f64).map_err(w)?;
            ys.raw_seti(i + 1, *y as f64).map_err(w)?;
        }
        self.out = rt.lua.create_buffer_with_capacity(pos.len() * 3 + 1).map_err(w)?;
        self.xs = xs;
        self.ys = ys;
        self.n = pos.len();
        Ok(())
    }

    /// Updates parameters (merged over the current ones). Invalid values are rejected.
    pub fn set_params(&mut self, rt: &PresetRuntime, changes: &ParamMap) -> Result<(), String> {
        let mut next = self.params.clone();
        for (k, v) in changes {
            let c = self
                .module
                .controls
                .iter()
                .find(|c| c.id() == k)
                .ok_or_else(|| format!("unknown parameter '{k}'"))?;
            next.insert(k.clone(), c.coerce(v)?);
        }
        self.params_table = rt.params_table(&next).map_err(|e| e.to_string())?;
        self.params = next;
        Ok(())
    }

    /// Re-runs `init` (fresh state), e.g. after a hot reload or on user request.
    pub fn reset_state(&mut self, rt: &PresetRuntime) -> Result<(), PresetError> {
        self.state = rt.call_init(&self.module, &self.params_table)?;
        self.last_t = None;
        Ok(())
    }

    /// Calls the optional per-frame `update(t, dt, params, state)` hook. Call once per frame
    /// before any `render_range` calls for that frame.
    pub fn update(&mut self, rt: &PresetRuntime, t: f64) -> Result<(), PresetError> {
        let dt = self.last_t.map(|l| (t - l).clamp(0.0, 0.5)).unwrap_or(0.0);
        self.last_t = Some(t);
        if let Some(u) = &self.module.update {
            let (p, s) = (self.params_table.clone(), self.state.clone());
            rt.guarded(|| u.call::<()>((t, dt, p, s)))?;
        }
        Ok(())
    }

    /// Calls the optional `trigger(x, y, t, params, state)` hook (e.g. a click on the canvas).
    pub fn trigger(&mut self, rt: &PresetRuntime, x: f64, y: f64, t: f64) -> Result<(), PresetError> {
        if let Some(f) = &self.module.trigger {
            let (p, s) = (self.params_table.clone(), self.state.clone());
            rt.guarded(|| f.call::<()>((x, y, t, p, s)))?;
        }
        Ok(())
    }

    /// Renders LEDs `start..end` (0-based, end exclusive) into the internal buffer.
    pub fn render_range(&mut self, rt: &PresetRuntime, t: f64, start: usize, end: usize) -> Result<(), PresetError> {
        self.render_inner(rt, t, start, end, false).map(|_| ())
    }

    /// Like `render_range` but also counts non-finite / out-of-range channel values.
    pub fn render_checked(&mut self, rt: &PresetRuntime, t: f64) -> Result<CheckStats, PresetError> {
        self.render_inner(rt, t, 0, self.n, true)
    }

    fn render_inner(
        &mut self,
        rt: &PresetRuntime,
        t: f64,
        start: usize,
        end: usize,
        checked: bool,
    ) -> Result<CheckStats, PresetError> {
        let end = end.min(self.n);
        if start >= end {
            return Ok(CheckStats::default());
        }
        let args = (
            self.module.render.clone(),
            self.xs.clone(),
            self.ys.clone(),
            start + 1,
            end,
            t,
            self.params_table.clone(),
            self.state.clone(),
            self.out.clone(),
            checked,
        );
        let (bad, oob, first): (u64, u64, Option<usize>) = rt.guarded(|| rt.batch.call(args))?;
        Ok(CheckStats { non_finite: bad, out_of_range: oob, first_non_finite: first.map(|i| i - 1) })
    }

    /// Copies the rendered RGB bytes (3 per LED, all LEDs) into `dst`.
    pub fn read_rgb(&self, dst: &mut Vec<u8>) {
        dst.clear();
        let v = self.out.to_vec();
        dst.extend_from_slice(&v[..self.n * 3]);
    }
}
