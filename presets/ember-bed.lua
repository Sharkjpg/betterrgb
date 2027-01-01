-- Ember Bed: glowing coals that brighten and dim as air moves over them.
return {
  meta = {
    name = "Ember Bed",
    category = "Ambient",
    tags = { "embers", "fire", "warm", "orange", "calm", "evening" },
    author = "BetterRGB",
    description = "A bed of glowing coals slowly brightens and dims, as if air moved over it.",
  },
  controls = {
    { id = "coal", type = "color", label = "Coal", default = "#1c0300" },
    { id = "glow", type = "color", label = "Glow", default = "#ff3c00" },
    { id = "hot", type = "color", label = "Hot spots", default = "#ffb347" },
    { id = "heat", type = "slider", label = "Heat", min = 0, max = 1, step = 0.05, default = 0.5 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph = s.ph
    local coals = math.noise(x * 11, y * 7, ph * 0.12)
    local air = math.noise(x * 2.2 - ph * 0.25, y * 1.8, ph * 0.3 + 40)
    local k = math.clamp(p.heat * 0.9 + coals * 0.7 + air * 0.9, 0, 1)
    local a, b, c = p.coal, p.glow, p.hot
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, k)
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, math.clamp(k * 2.4 - 1.4, 0, 1))
  end,
}
