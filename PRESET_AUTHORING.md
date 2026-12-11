# Writing BetterRGB presets

A preset is one `.lua` file in the presets folder. BetterRGB watches that folder and
hot-reloads a file within about half a second of saving it. If the new version has an
error, the last working version keeps running and the error shows in the gallery and in
Preset Studio.

- Presets folder: shown in the app (Presets folder button). Defaults: Windows
  `%APPDATA%\BetterRGB\presets`, Linux `~/.config/betterrgb/presets`. Running from a source
  checkout uses the repo's `presets/` folder.
- The file name is the preset id: lowercase letters, digits, `-` and `_`, up to 48
  characters (`ocean-wave.lua` has the id `ocean-wave`).
- Start from a template: `betterrgb-cli new-preset my-effect`, or **New** in Preset Studio.
- Check it: `betterrgb-cli validate-preset presets/my-effect.lua`.

## The file

A preset returns one table:

```lua
return {
  meta = {
    name = "Ocean Wave",              -- 1-40 characters, shown in the gallery
    category = "Nature",              -- one of the categories below
    tags = { "water", "blue", "calm" }, -- up to 8 words, used for search and filters
    author = "you",                   -- required
    description = "Rolling swells of teal and deep blue.", -- optional, one sentence
  },

  controls = { ... },                 -- optional, up to 16 typed controls

  init = function(params) return {} end,                -- optional
  update = function(t, dt, params, state) end,          -- optional
  trigger = function(x, y, t, params, state) end,       -- optional
  render = function(x, y, t, params, state)             -- required
    return r, g, b
  end,
}
```

Categories: `Ambient`, `Nature`, `Abstract`, `Retro`, `Space`, `Reactive`, `Solid`, `Utility`.

## Coordinates and time

- `x`, `y`: the LED's position on the shared 2D canvas, normalized to `0..1`.
  `(0, 0)` is the top-left corner, `(1, 1)` the bottom-right. Devices are placed on this
  canvas in the Layout view, so a wave that moves along `x` sweeps across the whole PC.
- `t`: seconds since the preset was activated (a float that keeps growing; it can reach
  days). Use it for motion, and keep the effect smooth for very large `t`
  (prefer `math.sin(t * speed)` over `math.sin(t) ^ 1000`).
- `dt` (in `update` only): seconds since the previous frame.

## Functions

### `render(x, y, t, params, state) -> r, g, b` (required)

Called for every LED on every frame. Return three numbers in `0..1`. Values outside that
range are clamped; returning anything other than three numbers, or `NaN`/`inf`, is an
error.

`render` must be a pure function of its arguments: no globals you change, no
`print`, no table creation. Put anything you want to compute once per frame in `update`
and read it from `state`.

### `init(params) -> state` (optional)

Called once when the preset starts (and again after a hot reload). Return a table; that
table is passed as `state` to the other functions. Preallocate arrays here.

### `update(t, dt, params, state)` (optional)

Called once per frame before the LEDs are rendered. Use it for simulation: particles,
timers, random events, precomputed colors. It may modify `state`.

### `trigger(x, y, t, params, state)` (optional)

Called when the user double-clicks the canvas in the Layout view (`x`, `y` are where they
clicked). Reactive presets use it to start a ripple or a flash.

## Controls

Controls become the settings in the right-hand panel. Their values arrive in `params`,
keyed by `id`. `id` is an identifier (letters, digits, `_`, up to 32 characters).

| type       | fields                                            | value in `params`                      |
|------------|---------------------------------------------------|----------------------------------------|
| `color`    | `default = "#00e5ff"`                             | table `{ r, g, b, hex }`, `r/g/b` 0..1 |
| `slider`   | `min`, `max`, `step` (optional), `default`        | number                                 |
| `toggle`   | `default = true/false`                            | boolean                                |
| `dropdown` | `options = { "Up", "Down" }`, `default = "Up"`    | the selected string                    |

```lua
controls = {
  { id = "tint",  type = "color",    label = "Tint",  default = "#ff3d81" },
  { id = "speed", type = "slider",   label = "Speed", min = 0, max = 4, step = 0.05, default = 1 },
  { id = "mirror", type = "toggle",  label = "Mirror", default = false },
  { id = "dir",   type = "dropdown", label = "Direction", options = { "Left", "Right" }, default = "Right" },
},
```

`params` and color tables are read-only.

## The `brgb` helper library

All helpers are plain Lua and fast enough to call per LED.

| helper | returns |
|---|---|
| `brgb.mix(c1, c2, k)` | `r, g, b` blended between two color params |
| `brgb.mix3(r1, g1, b1, r2, g2, b2, k)` | `r, g, b` blended between two colors given as numbers |
| `brgb.rgb(c)` | `c.r, c.g, c.b` |
| `brgb.scale(r, g, b, k)` | the color multiplied by `k` |
| `brgb.hsv(h, s, v)` | `r, g, b` from hue/saturation/value in 0..1 (hue wraps) |
| `brgb.palette(t, a, b, c, d)` | cosine palette `a + b*cos(2π(c*t + d))`, each argument `{r, g, b}` |
| `brgb.wave(x)` | `0.5 + 0.5*sin(2πx)` |
| `brgb.tri(x)` | triangle wave 0..1..0 with period 1 |
| `brgb.fract(x)` | fractional part |
| `brgb.clamp(x, lo, hi)` | `x` clamped (default 0..1) |
| `brgb.lerp(a, b, k)` | linear interpolation |
| `brgb.smoothstep(e0, e1, x)` | smooth 0..1 ramp |
| `brgb.dist(x1, y1, x2, y2)` | distance between two points |
| `brgb.rotate(x, y, angle, cx, cy)` | the point rotated around `(cx, cy)` (default center) |
| `brgb.noise(x, y, z)` | smooth gradient noise, about -1..1 |
| `brgb.fbm(x, y, z, octaves)` | fractal noise (default 4 octaves), about -1..1 |
| `brgb.hash(x, y, z)` | deterministic pseudo-random 0..1 |
| `brgb.PI`, `brgb.TAU` | constants |

The standard `math`, `string`, `table`, `bit32`, `buffer`, `vector` and `utf8`
libraries are available (Luau dialect: `math.clamp`, `math.noise`, `//` floor division,
compound assignment like `x += 1`). `math.random` is fine in `init`/`update`.

## Sandbox

Presets run in a locked-down Luau VM with no access to files, the network, processes or
the OS. There is no `io`, `os`, `require`, `load`, `debug` or `getfenv`. Shared libraries
are frozen, so presets cannot change each other.

Limits (exceeding one stops the preset with an error, and the last good version or a dark
frame is shown):

- Memory: 24 MB for all presets together.
- A single call to `init`, `update`, `trigger` or one render pass: 250 ms; loading the
  file: 1 s.
- `print(...)` writes to the Preset Studio log (last 200 lines). Use it in `init`/`update`
  only.

## Performance budget

All rendering happens on the CPU and shares a tiny background budget with the rest of
the daemon (under 1% CPU and 20 MB RAM). The rule: **500 LEDs must render in under
0.5 ms per frame** (1 µs per LED) on a typical desktop CPU. `validate-preset` measures this.

What keeps `render` fast:

- Do not create tables, closures or strings in `render`. Return three numbers.
- Precompute per-frame values in `update` (sine of `t`, a palette, particle positions) and
  store them in `state`.
- Use arrays with fixed sizes allocated in `init` (`state.px = table.create(8, 0)`),
  not string keys built at runtime (`state["p" .. i]`).
- Prefer `brgb.noise` over many octaves of `brgb.fbm`; two or three octaves look the same
  on LEDs.
- Loops over particles in `render` should stay small (8-16 items).

Static presets (the same color every frame) cost almost nothing: BetterRGB skips sending
frames that did not change and drops idle devices to a slow refresh.

## Validating

```
betterrgb-cli validate-preset presets/my-effect.lua
betterrgb-cli validate-preset --all presets          # every preset in a folder
betterrgb-cli validate-preset --json my-effect.lua   # machine-readable report
betterrgb-cli preview presets/my-effect.lua          # animated preview in the terminal
```

The validator:

1. Loads the file in the sandbox and checks the schema (`meta`, category, tags, controls).
2. Renders at several times (including `t` = 1 hour and 1 day) with the default
   settings and with fuzzed settings (every control's min, max and options).
3. Fails on errors, timeouts, wrong return values and `NaN`/`inf`. Warns when many LEDs
   return values outside 0..1, or when description or tags are missing.
4. Benchmarks 500 LEDs for 400 frames and fails if the mean frame time is over 0.5 ms (and warns if the slowest 1% of frames take over 1 ms, usually a sign of allocating in `render`).

Preset Studio runs the same checks with the **Validate** button.

## Example: a reactive ripple

```lua
return {
  meta = { name = "Ripple", category = "Reactive", tags = { "ripple", "click" }, author = "you",
           description = "Double-click the canvas to send out a ring of light." },
  controls = {
    { id = "color", type = "color", label = "Ring", default = "#3ee6ff" },
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 2, default = 0.6 },
  },
  init = function(p)
    return { x = 0.5, y = 0.5, t0 = -10 }
  end,
  trigger = function(x, y, t, p, s)
    s.x, s.y, s.t0 = x, y, t
  end,
  render = function(x, y, t, p, s)
    local age = t - s.t0
    local d = brgb.dist(x, y, s.x, s.y) - age * p.speed
    local k = math.exp(-d * d * 400) * math.max(0, 1 - age / 3)
    return p.color.r * k, p.color.g * k, p.color.b * k
  end,
}
```

## Writing presets with an AI assistant

Preset Studio's **Copy AI Prompt Template** button copies this document, the starter
template and a short brief to the clipboard. Paste it into any chat assistant, describe
the effect you want, save the reply as a `.lua` file in the presets folder, and run
`validate-preset` on it. Read generated code before you use it; the sandbox keeps presets
away from your files and network, but a slow preset can still use CPU until the validator
or the time limits catch it.
