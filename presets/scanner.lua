-- Scanner: a bright eye sweeping back and forth with a fading trail.
return {
  meta = {
    name = "Scanner",
    category = "Retro",
    tags = { "scanner", "sweep", "chase", "tail", "red", "80s" },
    author = "BetterRGB",
    description = "An 80s scanner light sweeps back and forth and leaves a fading trail.",
  },
  controls = {
    { id = "color", type = "color", label = "Light", default = "#ff1200" },
    { id = "background", type = "color", label = "Background", default = "#080000" },
    { id = "axis", type = "dropdown", label = "Direction", options = { "Horizontal", "Vertical" }, default = "Horizontal" },
    { id = "width", type = "slider", label = "Light width", min = 0.02, max = 0.3, step = 0.01, default = 0.08 },
    { id = "trail", type = "slider", label = "Trail", min = 0.05, max = 1, step = 0.05, default = 0.4 },
    { id = "speed", type = "slider", label = "Sweeps per second", min = 0.05, max = 1.5, step = 0.05, default = 0.4 },
  },
  init = function(p)
    return { ph = 0, head = 0, vertical = false }
  end,
  update = function(t, dt, p, s)
    s.ph = (s.ph + dt * p.speed) % 1
    s.head = brgb.tri(s.ph)
    s.vertical = p.axis == "Vertical"
  end,
  render = function(x, y, t, p, s)
    local u = math.clamp(s.vertical and y or x, 0, 1)
    -- Time since the light last passed this spot, on the way out or on the way back.
    local age = math.min((s.ph - u * 0.5) % 1, (s.ph + u * 0.5) % 1)
    local k = math.max(0, 1 - age / (p.trail * 0.5))
    k = k * k * 0.8
    local d = (u - s.head) / p.width
    local core = math.exp(-d * d)
    k = math.max(k, core)
    local a, c = p.background, p.color
    local hot = core * core * 0.35
    local r, g, b = brgb.mix3(a.r, a.g, a.b, c.r, c.g, c.b, k)
    return brgb.mix3(r, g, b, 1, 1, 1, hot)
  end,
}
