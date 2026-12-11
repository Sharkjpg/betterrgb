-- Sunset: a warm vertical gradient that slowly shifts, like evening light.
return {
  meta = {
    name = "Sunset",
    category = "Ambient",
    tags = { "sunset", "warm", "gradient", "orange", "evening" },
    author = "BetterRGB",
    description = "Deep purple sky fading to glowing orange, with gentle shifting haze.",
  },
  controls = {
    { id = "sky", type = "color", label = "Sky", default = "#3a0ca3" },
    { id = "mid", type = "color", label = "Glow", default = "#f72585" },
    { id = "sun", type = "color", label = "Horizon", default = "#ff9e00" },
    { id = "speed", type = "slider", label = "Haze speed", min = 0, max = 1, step = 0.01, default = 0.15 },
  },
  render = function(x, y, t, p, s)
    local n = brgb.noise(x * 2 + t * p.speed, y * 3, t * p.speed * 0.5) * 0.12
    local k = brgb.clamp(y + n)
    if k < 0.5 then return brgb.mix(p.sky, p.mid, k * 2) end
    return brgb.mix(p.mid, p.sun, (k - 0.5) * 2)
  end,
}
