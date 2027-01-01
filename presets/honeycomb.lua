-- Honeycomb: hexagonal cells lighting up as pulses pass through the grid.
return {
  meta = {
    name = "Honeycomb",
    category = "Abstract",
    tags = { "hexagons", "cells", "grid", "pulse", "sci-fi", "blue" },
    author = "BetterRGB",
    description = "Hexagonal cells light up one by one as pulses roll through the grid.",
  },
  controls = {
    { id = "low", type = "color", label = "Idle cell", default = "#04122e" },
    { id = "high", type = "color", label = "Lit cell", default = "#1fb6ff" },
    { id = "peak", type = "color", label = "Peak", default = "#e6fbff" },
    { id = "size", type = "slider", label = "Cells across", min = 4, max = 20, step = 1, default = 9 },
    { id = "edges", type = "toggle", label = "Dark edges", default = true },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.7 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    -- Nearest center of two interleaved rectangular grids = hexagon cell.
    local u, v = x * p.size, y * p.size * 0.6
    local H = 1.7320508
    local ax, ay = math.floor(u) + 0.5, (math.floor(v / H) + 0.5) * H
    local bx, by = math.floor(u + 0.5), math.floor(v / H + 0.5) * H
    local dax, day, dbx, dby = u - ax, v - ay, u - bx, v - by
    if dbx * dbx + dby * dby < dax * dax + day * day then
      ax, ay, dax, day = bx, by, dbx, dby
    end
    local ph = s.ph
    local h = brgb.hash(ax, ay)
    local k = 0.5 + 0.5 * math.sin(h * 6.28 + ph * (0.6 + h * 0.5))
    k = k * k * 0.55 + 0.6 * math.max(0, math.sin(ax * 0.7 + ay * 0.5 - ph * 1.6)) ^ 4
    if p.edges then
      dax, day = math.abs(dax), math.abs(day)
      local edge = 0.5 - math.max(dax, dax * 0.5 + day * 0.8660254)
      k = k * math.clamp(edge * 9, 0.15, 1)
    end
    local a, b, c = p.low, p.high, p.peak
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, math.min(1, k * 1.3))
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, math.clamp(k * 2 - 1.2, 0, 1))
  end,
}
