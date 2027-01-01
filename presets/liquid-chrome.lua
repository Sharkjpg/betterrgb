-- Liquid Chrome: polished metal reflections rolling over a fluid surface.
return {
  meta = {
    name = "Liquid Chrome",
    category = "Abstract",
    tags = { "chrome", "metal", "white", "flowing", "minimal" },
    author = "BetterRGB",
    description = "Polished metal reflections roll across a slow liquid surface.",
  },
  controls = {
    { id = "dark", type = "color", label = "Shadow", default = "#0a0d14" },
    { id = "metal", type = "color", label = "Metal", default = "#8c9bb5" },
    { id = "shine", type = "color", label = "Highlight", default = "#ffffff" },
    { id = "bands", type = "slider", label = "Reflections", min = 1, max = 6, step = 0.1, default = 1.5 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.5 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph = s.ph
    local n = math.noise(x * 2.4, y * 1.8 + ph * 0.15, ph * 0.2)
    local m = math.noise(x * 2 + n * 1.6, y * 2 - n * 1.6, ph * 0.15 + 12)
    local f = 0.5 + 0.5 * math.sin((n + m * 1.4) * p.bands * 4 + y * 3 + ph * 0.6)
    local a, b, c = p.dark, p.metal, p.shine
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, brgb.smoothstep(0.1, 0.75, f))
    return brgb.mix3(r, g, bl, c.r, c.g, c.b, brgb.smoothstep(0.8, 0.98, f))
  end,
}
