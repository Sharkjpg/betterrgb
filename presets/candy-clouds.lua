-- Candy Clouds: fluffy pastel clouds drifting over a soft sky.
return {
  meta = {
    name = "Candy Clouds",
    category = "Ambient",
    tags = { "clouds", "sky", "pastel", "pink", "soft", "calm" },
    author = "BetterRGB",
    description = "Fluffy cotton-candy clouds drift across a pastel sky.",
  },
  controls = {
    { id = "sky", type = "color", label = "Sky", default = "#3c8cff" },
    { id = "cloud", type = "color", label = "Cloud", default = "#ff8fc8" },
    { id = "light", type = "color", label = "Cloud tops", default = "#ffe6f0" },
    { id = "cover", type = "slider", label = "Cloud cover", min = 0, max = 1, step = 0.05, default = 0.5 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.6 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local u, v, w = x * 2.6 - s.ph * 0.22, y * 3, s.ph * 0.06
    local big = math.noise(u, v, w)
    local n = big + 0.45 * math.noise(u * 2.3, v * 2.3, w + 9)
    local k = brgb.smoothstep(-0.25, 0.25, n + (p.cover - 0.5) * 1.2)
    local a, b, c = p.sky, p.cloud, p.light
    local top = math.clamp(0.45 + n * 1.3 - y * 0.35, 0, 1)
    local r, g, bl = brgb.mix3(b.r, b.g, b.b, c.r, c.g, c.b, top)
    return brgb.mix3(a.r, a.g, a.b, r, g, bl, k)
  end,
}
