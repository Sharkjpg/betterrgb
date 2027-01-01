-- Paint Splash: drops of paint that spread over the canvas and slowly dry out.
local MAX = 8

-- Adds a drop on top of the others, replacing the oldest one.
local function drop(s, x, y, hue)
  local i = s.n % MAX + 1
  s.n = i
  s.x[i], s.y[i], s.t[i] = x * 1.6, y, s.clock
  s.r[i], s.g[i], s.b[i] = brgb.hsv(hue, 0.85, 1)
end

return {
  meta = {
    name = "Paint Splash",
    category = "Reactive",
    tags = { "paint", "blobs", "click", "interactive", "reactive", "colorful" },
    author = "BetterRGB",
    description = "Double-click the canvas to drop paint that spreads, overlaps and slowly fades.",
  },
  controls = {
    { id = "base", type = "color", label = "Canvas", default = "#0c0c14" },
    { id = "auto", type = "toggle", label = "Automatic drops", default = true },
    { id = "rate", type = "slider", label = "Drops per minute", min = 5, max = 60, step = 1, default = 25 },
    { id = "size", type = "slider", label = "Drop size", min = 0.1, max = 0.8, step = 0.05, default = 0.4 },
    { id = "dry", type = "slider", label = "Fade time (s)", min = 3, max = 20, step = 0.5, default = 12 },
  },
  init = function(p)
    return {
      n = 0, clock = 0, next = 0, hue = math.random(),
      x = table.create(MAX, 0), y = table.create(MAX, 0), t = table.create(MAX, -1000),
      r = table.create(MAX, 0), g = table.create(MAX, 0), b = table.create(MAX, 0),
      rad = table.create(MAX, 0), k = table.create(MAX, 0),
    }
  end,
  update = function(t, dt, p, s)
    s.clock = s.clock + dt
    if p.auto and s.clock >= s.next then
      s.hue = brgb.fract(s.hue + 0.27 + 0.15 * math.random())
      drop(s, math.random(), math.random(), s.hue)
      s.next = s.clock + 60 / p.rate * (0.6 + 0.8 * math.random())
    end
    -- Fade completely before the slot is used again, so drops never vanish suddenly.
    local life = p.auto and math.min(p.dry, 60 / p.rate * MAX * 0.6) or p.dry
    for i = 1, MAX do
      local age = s.clock - s.t[i]
      s.rad[i] = p.size * (1 - math.exp(-age * 2.5)) + 0.001
      s.k[i] = math.clamp((1 - age / life) * 2, 0, 1)
    end
  end,
  trigger = function(x, y, t, p, s)
    s.hue = brgb.fract(s.hue + 0.27)
    drop(s, x, y, s.hue)
  end,
  render = function(x, y, t, p, s)
    local r, g, b = p.base.r, p.base.g, p.base.b
    local xs, ys, rads, ks = s.x, s.y, s.rad, s.k
    x = x * 1.6
    local wob = 1 + 0.35 * math.noise(x * 4, y * 4, 3)
    -- Oldest to newest, so fresh paint covers what is already there.
    for j = 1, MAX do
      local i = (s.n + j - 1) % MAX + 1
      local k = ks[i]
      if k > 0 then
        local dx, dy, rad = x - xs[i], y - ys[i], rads[i] * wob
        local d = (dx * dx + dy * dy) / (rad * rad)
        if d < 1 then
          k = k * math.min(1, (1 - d) * 4)
          r, g, b = r + (s.r[i] - r) * k, g + (s.g[i] - g) * k, b + (s.b[i] - b) * k
        end
      end
    end
    return r, g, b
  end,
}
