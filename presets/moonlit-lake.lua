-- Moonlit Lake: a full moon above dark water, with a broken, glittering reflection.
return {
  meta = {
    name = "Moonlit Lake",
    category = "Nature",
    tags = { "moon", "night", "water", "blue", "calm", "dark" },
    author = "BetterRGB",
    description = "A full moon hangs over dark water and its reflection glitters on the ripples.",
  },
  controls = {
    { id = "moon", type = "color", label = "Moon", default = "#fff1cf" },
    { id = "sky", type = "color", label = "Sky", default = "#0a1640" },
    { id = "water", type = "color", label = "Water", default = "#04283f" },
    { id = "pos", type = "slider", label = "Moon position", min = 0, max = 1, step = 0.01, default = 0.65 },
    { id = "ripples", type = "slider", label = "Ripples", min = 0, max = 1, step = 0.05, default = 0.6 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local m, dx = p.moon, (x - p.pos) * 1.6
    if y < 0.58 then
      local dy = y - 0.24
      local d = math.sqrt(dx * dx + dy * dy)
      local k = brgb.smoothstep(0.15, 0.11, d) + 0.35 * math.exp(-d * 5)
      local c, f = p.sky, 0.5 + y
      return c.r * f + m.r * k, c.g * f + m.g * k, c.b * f + m.b * k
    end
    -- The glitter path widens toward the viewer and is broken up by moving ripples.
    local depth = (y - 0.58) / 0.42
    local wob = math.sin(y * 42 - s.ph * 2.2) * 0.05 * p.ripples
    local w = (dx + wob) / (0.1 + depth * 0.16)
    local glint = 1 - p.ripples * (0.5 + 0.9 * math.noise(x * 7, y * 26 - s.ph * 1.1, s.ph * 0.5))
    local k = math.exp(-w * w) * math.clamp(glint, 0, 1) * (0.95 - depth * 0.3)
    local c, f = p.water, 0.7 + 0.5 * math.noise(x * 3, y * 12 - s.ph * 0.5, 5)
    return c.r * f + m.r * k, c.g * f + m.g * k, c.b * f + m.b * k
  end,
}
