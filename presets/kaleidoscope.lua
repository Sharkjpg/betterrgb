-- Kaleidoscope: mirrored wedges of color that keep folding into new shapes.
return {
  meta = {
    name = "Kaleidoscope",
    category = "Abstract",
    tags = { "kaleidoscope", "symmetry", "radial", "colorful", "rainbow" },
    author = "BetterRGB",
    description = "Mirrored wedges of color turn and fold into ever-changing patterns.",
  },
  controls = {
    { id = "segments", type = "slider", label = "Segments", min = 3, max = 12, step = 1, default = 6 },
    { id = "detail", type = "slider", label = "Detail", min = 1, max = 8, step = 0.1, default = 3.5 },
    { id = "hue", type = "slider", label = "Hue shift", min = 0, max = 1, step = 0.01, default = 0.55 },
    { id = "range", type = "slider", label = "Color range", min = 0, max = 1, step = 0.05, default = 0.6 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.6 },
  },
  init = function(p)
    return { ph = 0, rot = 0, wedge = 1 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
    s.rot = s.ph * 0.15
    s.wedge = math.pi / math.floor(p.segments + 0.5)
  end,
  render = function(x, y, t, p, s)
    local dx, dy = (x - 0.5) * 1.6, y - 0.5
    local d = math.sqrt(dx * dx + dy * dy)
    local w = s.wedge
    local a = math.abs((math.atan2(dy, dx) + s.rot) % (2 * w) - w)
    local u, v = math.cos(a) * d * p.detail, math.sin(a) * d * p.detail
    local ph = s.ph
    local n = math.sin(u * 3 - ph) + math.sin(v * 5 + ph * 0.7) + math.sin((u + v) * 2.5 + ph * 0.4)
    local l = 0.5 + 0.5 * math.sin(n * 2.2 + d * 4)
    return brgb.hsv(p.hue + n * 0.17 * p.range + d * 0.2 * p.range, 0.85 - 0.25 * l, 0.12 + 0.88 * l * l)
  end,
}
