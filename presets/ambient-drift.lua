-- Ambient Drift: barely-moving clouds of nearby hues. Easy on the eyes for long sessions.
return {
  meta = {
    name = "Ambient Drift",
    category = "Ambient",
    tags = { "ambient", "calm", "slow", "soft", "focus" },
    author = "BetterRGB",
    description = "Soft clouds of neighbouring hues drift very slowly across the rig.",
  },
  controls = {
    { id = "hue", type = "slider", label = "Base hue", min = 0, max = 360, step = 1, default = 220 },
    { id = "spread", type = "slider", label = "Hue spread", min = 0, max = 180, step = 1, default = 50 },
    { id = "saturation", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.05, default = 0.75 },
    { id = "speed", type = "slider", label = "Drift speed", min = 0, max = 1, step = 0.01, default = 0.15 },
  },
  render = function(x, y, t, p, s)
    local n = brgb.fbm(x * 1.5 + t * p.speed * 0.2, y * 1.5, t * p.speed * 0.1, 3)
    local h = (p.hue + n * p.spread) / 360
    local v = 0.75 + 0.25 * n
    return brgb.hsv(h, p.saturation, v)
  end,
}
