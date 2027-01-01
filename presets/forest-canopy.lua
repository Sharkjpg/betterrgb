-- Forest Canopy: sunlight flickering through moving leaves.
return {
  meta = {
    name = "Forest Canopy",
    category = "Nature",
    tags = { "forest", "leaves", "sunlight", "green", "calm", "focus" },
    author = "BetterRGB",
    description = "Sunbeams flicker through layers of leaves moving in the wind.",
  },
  controls = {
    { id = "shade", type = "color", label = "Shade", default = "#03260f" },
    { id = "leaf", type = "color", label = "Leaves", default = "#2f9e2f" },
    { id = "sun", type = "color", label = "Sunlight", default = "#ffe98a" },
    { id = "light", type = "slider", label = "Sunlight amount", min = 0, max = 1, step = 0.05, default = 0.5 },
    { id = "speed", type = "slider", label = "Wind", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph = s.ph
    local gust = 0.12 * math.sin(ph * 0.6 + x * 3)
    local leaves = math.noise(x * 8 + gust * 3, y * 6 + gust, ph * 0.25)
    local upper = math.noise(x * 3.5 - gust * 2, y * 3, ph * 0.15 + 20)
    local a, b, c = p.shade, p.leaf, p.sun
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, math.clamp(0.5 + leaves * 1.1, 0, 1))
    local beam = math.clamp((leaves * 0.6 + upper + p.light * 0.7 - 0.42) * 2.6 - y * 0.25, 0, 0.9)
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, beam)
  end,
}
