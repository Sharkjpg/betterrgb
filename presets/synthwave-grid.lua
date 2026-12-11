-- Synthwave Grid: a neon grid racing toward a striped sunset.
return {
  meta = {
    name = "Synthwave Grid",
    category = "Retro",
    tags = { "synthwave", "outrun", "80s", "neon", "grid" },
    author = "BetterRGB",
    description = "A magenta perspective grid scrolls toward a striped retro sun on the horizon.",
  },
  controls = {
    { id = "grid", type = "color", label = "Grid", default = "#ff2fd6" },
    { id = "sun_top", type = "color", label = "Sun top", default = "#ffd23f" },
    { id = "sun_bottom", type = "color", label = "Sun bottom", default = "#ff3d7f" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 1 },
    { id = "horizon", type = "slider", label = "Horizon", min = 0.25, max = 0.75, step = 0.01, default = 0.5 },
  },
  render = function(x, y, t, p, state)
    local hz = p.horizon
    if y < hz then
      -- sky + sun
      local dx, dy = (x - 0.5) * 1.6, (y - hz * 0.62) / hz
      local d = math.sqrt(dx * dx + dy * dy)
      local sy = brgb.clamp((y - (hz * 0.62 - 0.45 * hz)) / (0.9 * hz))
      local stripe = 1
      if sy > 0.55 and brgb.fract(sy * 9 - t * 0.3 * p.speed) < (sy - 0.55) * 1.6 then stripe = 0 end
      local sun = (1 - brgb.smoothstep(0.42, 0.46, d)) * stripe
      local r, g, b = brgb.mix(p.sun_top, p.sun_bottom, sy)
      local skyk = y / hz
      return r * sun + 0.08 * skyk, g * sun + 0.0, b * sun + 0.12 * skyk + 0.02
    end
    local depth = (y - hz) / (1 - hz) + 0.02
    local z = 1 / depth
    local lz = brgb.fract(z * 0.6 + t * p.speed)
    local lx = brgb.fract((x - 0.5) * z * 1.6 + 0.5)
    local line = math.max(1 - math.min(lz, 1 - lz) * 14 * depth, 1 - math.min(lx, 1 - lx) * 10)
    line = brgb.clamp(line) * brgb.clamp(depth * 2.5)
    local glow = 0.06 * (1 - depth)
    return p.grid.r * line + glow * 0.6, p.grid.g * line, p.grid.b * line + glow
  end,
}
