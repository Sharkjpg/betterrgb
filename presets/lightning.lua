-- Lightning: a brooding storm with random strikes.
return {
  meta = {
    name = "Lightning",
    category = "Nature",
    tags = { "storm", "lightning", "flash", "dark", "purple" },
    author = "BetterRGB",
    description = "Dark rolling clouds lit by random lightning strikes that flash and fade.",
  },
  controls = {
    { id = "cloud", type = "color", label = "Cloud color", default = "#1a0f3a" },
    { id = "bolt", type = "color", label = "Bolt color", default = "#d8e4ff" },
    { id = "frequency", type = "slider", label = "Strikes per minute", min = 2, max = 60, step = 1, default = 14 },
    { id = "spread", type = "slider", label = "Flash spread", min = 0.1, max = 1, step = 0.05, default = 0.35 },
  },
  init = function(p)
    return { flash = 0, x = 0.5, next = 1.5, double = false }
  end,
  update = function(t, dt, p, s)
    s.flash = s.flash * math.exp(-dt * 7)
    if t >= s.next then
      s.flash = 1
      s.x = math.random()
      s.double = math.random() < 0.35
      s.next = t + (60 / p.frequency) * (0.3 + math.random() * 1.4)
    elseif s.double and s.flash < 0.25 then
      s.flash, s.double = 0.8, false
    end
  end,
  trigger = function(x, y, t, p, s)
    s.flash, s.x = 1, x
  end,
  render = function(x, y, t, p, s)
    local n = 0.5 + 0.5 * brgb.fbm(x * 3 + t * 0.05, y * 2, t * 0.1, 2)
    local r, g, b = p.cloud.r * n, p.cloud.g * n, p.cloud.b * n
    local d = math.abs(x - s.x) / p.spread
    local k = s.flash * math.exp(-d * d) * (0.7 + 0.3 * n)
    return r + p.bolt.r * k, g + p.bolt.g * k, b + p.bolt.b * k
  end,
}
