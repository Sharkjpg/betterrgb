-- Fireflies: a few warm lights wandering and blinking over a dark meadow.
local N = 12
return {
  meta = {
    name = "Fireflies",
    category = "Nature",
    tags = { "fireflies", "night", "green", "calm", "twinkle", "dark" },
    author = "BetterRGB",
    description = "Glowing fireflies wander and blink over a dark summer meadow.",
  },
  controls = {
    { id = "fly", type = "color", label = "Firefly", default = "#d8ff4a" },
    { id = "night", type = "color", label = "Night", default = "#03140c" },
    { id = "count", type = "slider", label = "Fireflies", min = 1, max = N, step = 1, default = 9 },
    { id = "size", type = "slider", label = "Glow size", min = 0.04, max = 0.25, step = 0.01, default = 0.11 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 1 },
  },
  init = function(p)
    return { ph = 0, x = table.create(N, 0), y = table.create(N, 0), k = table.create(N, 0), f = 1 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
    local ph = s.ph
    for i = 1, N do
      s.x[i] = 0.5 + 0.34 * math.sin(ph * (0.13 + i * 0.011) + i * 2.4) + 0.16 * math.sin(ph * 0.41 + i * 5.1)
      s.y[i] = 0.5 + 0.32 * math.sin(ph * (0.17 + i * 0.007) + i * 4.3) + 0.16 * math.cos(ph * 0.37 + i * 1.7)
      local blink = 0.5 + 0.5 * math.sin(ph * (0.9 + 0.07 * i) + i * 1.9)
      s.k[i] = 0.08 + 0.92 * blink * blink * blink
    end
    s.f = 1 / (p.size * p.size)
  end,
  render = function(x, y, t, p, s)
    local xs, ys, ks, f = s.x, s.y, s.k, s.f
    local k = 0
    for i = 1, p.count do
      local dx, dy = (x - xs[i]) * 1.6, y - ys[i]
      local d = (dx * dx + dy * dy) * f
      if d < 5 then k = k + math.exp(-d) * ks[i] end
    end
    local a, c = p.night, p.fly
    local g = 0.6 + y * 0.8
    return a.r * g + c.r * k, a.g * g + c.g * k, a.b * g + c.b * k
  end,
}
