-- Pool Caustics: the bright net of light on the floor of a sunny pool.
return {
  meta = {
    name = "Pool Caustics",
    category = "Nature",
    tags = { "pool", "water", "waves", "teal", "blue", "summer" },
    author = "BetterRGB",
    description = "A shimmering net of sunlight dances across the floor of a pool.",
  },
  controls = {
    { id = "water", type = "color", label = "Water", default = "#0077a8" },
    { id = "light", type = "color", label = "Light", default = "#c8fff4" },
    { id = "scale", type = "slider", label = "Scale", min = 1, max = 6, step = 0.1, default = 2.6 },
    { id = "strength", type = "slider", label = "Light strength", min = 0.2, max = 1, step = 0.05, default = 0.8 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph, u, v = s.ph, x * p.scale * 2.6, y * p.scale * 1.6
    -- Bend the coordinates twice, then light the thin lines where the waves cross zero.
    u, v = u + 0.7 * math.sin(v * 1.3 + ph), v + 0.7 * math.sin(u * 1.1 - ph * 0.8)
    u, v = u + 0.5 * math.sin(v * 1.9 - ph * 0.6), v + 0.5 * math.sin(u * 1.7 + ph * 0.9)
    local a = 1 - math.abs(math.sin(u))
    local b = 1 - math.abs(math.sin(v))
    local k = math.max(a * a * a, b * b * b) + 0.35 * a * b
    local c, l = p.water, p.light
    local f = 0.65 + 0.35 * a
    return brgb.mix3(c.r * f, c.g * f, c.b * f, l.r, l.g, l.b, math.min(1, k * p.strength))
  end,
}
