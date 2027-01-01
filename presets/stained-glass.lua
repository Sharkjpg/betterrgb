-- Stained Glass: jewel-colored panes that slowly shift between dark lead lines.
local N = 11
return {
  meta = {
    name = "Stained Glass",
    category = "Abstract",
    tags = { "glass", "mosaic", "cells", "colorful", "calm" },
    author = "BetterRGB",
    description = "Jewel-colored panes drift slowly between dark lead lines.",
  },
  controls = {
    { id = "hue", type = "slider", label = "Hue shift", min = 0, max = 1, step = 0.01, default = 0 },
    { id = "range", type = "slider", label = "Color range", min = 0.05, max = 1, step = 0.05, default = 1 },
    { id = "lead", type = "slider", label = "Lead width", min = 0, max = 0.1, step = 0.005, default = 0.03 },
    { id = "sat", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.05, default = 0.9 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.5 },
  },
  init = function(p)
    return {
      ph = 0,
      x = table.create(N, 0), y = table.create(N, 0),
      r = table.create(N, 0), g = table.create(N, 0), b = table.create(N, 0),
    }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
    for i = 1, N do
      -- A jittered 4x3 layout keeps the panes evenly spread.
      local col, row = (i - 1) % 4, (i - 1) // 4
      s.x[i] = ((col + 0.5) / 4 + 0.1 * math.sin(s.ph * 0.5 + i * 2.3)) * 1.6
      s.y[i] = (row + 0.5) / 3 + 0.13 * math.sin(s.ph * 0.4 + i * 4.1)
      local glow = 0.75 + 0.25 * math.sin(s.ph * 0.9 + i * 1.7)
      s.r[i], s.g[i], s.b[i] = brgb.hsv(p.hue + brgb.fract(i * 0.618) * p.range, p.sat, glow)
    end
  end,
  render = function(x, y, t, p, s)
    local xs, ys = s.x, s.y
    local d1, d2, n = 99, 99, 1
    x = x * 1.6
    for i = 1, N do
      local dx, dy = x - xs[i], y - ys[i]
      local d = dx * dx + dy * dy
      if d < d1 then
        d1, d2, n = d, d1, i
      elseif d < d2 then
        d2 = d
      end
    end
    d1 = math.sqrt(d1)
    local k = math.clamp((math.sqrt(d2) - d1 - p.lead) * 40, 0.03, 1) * (1 - d1 * 0.9)
    return s.r[n] * k, s.g[n] * k, s.b[n] * k
  end,
}
