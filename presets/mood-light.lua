-- Mood Light: one color at a time over the whole setup, with long soft fades between them.
return {
  meta = {
    name = "Mood Light",
    category = "Solid",
    tags = { "single color", "fade", "calm", "soft", "minimal" },
    author = "BetterRGB",
    description = "The whole setup rests on one color, then fades softly to the next of your four.",
  },
  controls = {
    { id = "c1", type = "color", label = "Color 1", default = "#ff6a3d" },
    { id = "c2", type = "color", label = "Color 2", default = "#d4267d" },
    { id = "c3", type = "color", label = "Color 3", default = "#4b2fe0" },
    { id = "c4", type = "color", label = "Color 4", default = "#0096b8" },
    { id = "count", type = "slider", label = "Colors used", min = 1, max = 4, step = 1, default = 4 },
    { id = "hold", type = "slider", label = "Hold (s)", min = 0, max = 120, step = 1, default = 8 },
    { id = "fade", type = "slider", label = "Fade (s)", min = 0.5, max = 30, step = 0.5, default = 6 },
  },
  init = function(p)
    return { i = 0, at = 0, r = 0, g = 0, b = 0 }
  end,
  update = function(t, dt, p, s)
    local n = p.count
    s.at = s.at + dt
    if s.at >= p.hold + p.fade then
      s.at = 0
      s.i = s.i + 1
    end
    local i = s.i % n
    local j = (i + 1) % n
    local a = i == 0 and p.c1 or i == 1 and p.c2 or i == 2 and p.c3 or p.c4
    local b = j == 0 and p.c1 or j == 1 and p.c2 or j == 2 and p.c3 or p.c4
    s.r, s.g, s.b = brgb.mix(a, b, brgb.smoothstep(p.hold, p.hold + p.fade, s.at))
  end,
  render = function(x, y, t, p, s)
    return s.r, s.g, s.b
  end,
}
