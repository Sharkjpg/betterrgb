-- Magma Cracks: dark rock split by glowing, slowly shifting seams of lava.
return {
  meta = {
    name = "Magma Cracks",
    category = "Nature",
    tags = { "lava", "volcano", "warm", "red", "orange", "dark" },
    author = "BetterRGB",
    description = "Molten rock glows through shifting cracks in a dark crust.",
  },
  controls = {
    { id = "rock", type = "color", label = "Rock", default = "#120406" },
    { id = "lava", type = "color", label = "Lava", default = "#ff3300" },
    { id = "core", type = "color", label = "Crack core", default = "#ffd25a" },
    { id = "width", type = "slider", label = "Crack width", min = 0.05, max = 0.6, step = 0.01, default = 0.25 },
    { id = "scale", type = "slider", label = "Crack scale", min = 1, max = 8, step = 0.1, default = 3.2 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.6 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph, u, v = s.ph, x * p.scale * 1.6, y * p.scale
    local warp = math.noise(u * 1.7, v * 1.7, 30 + ph * 0.05) * 0.5
    -- Cracks run where the noise crosses zero.
    local d = math.abs(math.noise(u + warp, v - warp, ph * 0.1)) / p.width
    local heat = math.max(0, 1 - d)
    heat = heat * (0.75 + 0.5 * math.noise(x * 2, y * 2, ph * 0.5 + 60))
    local a, b, c = p.rock, p.lava, p.core
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, math.min(1, heat * 1.6))
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, math.clamp(heat * 2.2 - 1.1, 0, 1))
  end,
}
