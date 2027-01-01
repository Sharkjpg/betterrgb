-- Silk Ribbons: soft folds of fabric catching the light as they slide past.
return {
  meta = {
    name = "Silk Ribbons",
    category = "Ambient",
    tags = { "silk", "flowing", "soft", "calm", "purple", "pink" },
    author = "BetterRGB",
    description = "Soft folds of satin slide past each other and catch the light.",
  },
  controls = {
    { id = "shade", type = "color", label = "Shadow", default = "#1a0533" },
    { id = "fabric", type = "color", label = "Fabric", default = "#a0268f" },
    { id = "sheen", type = "color", label = "Sheen", default = "#ffc2e2" },
    { id = "folds", type = "slider", label = "Folds", min = 1, max = 6, step = 0.1, default = 2.5 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.6 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph = s.ph
    local bend = math.sin(x * 4.2 + ph * 0.7) * 1.1 + math.sin(x * 2.3 - ph * 0.45 + y * 2) * 0.8
    local k = 0.5 + 0.5 * math.sin(y * p.folds * 3.2 + x * 1.5 + bend + ph * 0.5)
    local a, b, c = p.shade, p.fabric, p.sheen
    local hi = k * k * k * k * k * 0.75
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, k)
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, hi)
  end,
}
