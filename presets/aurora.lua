-- Aurora: shimmering curtains of green, teal and violet.
return {
  meta = {
    name = "Aurora",
    category = "Nature",
    tags = { "aurora", "northern lights", "green", "purple", "calm" },
    author = "BetterRGB",
    description = "Slowly folding curtains of light, green at the base and violet at the top.",
  },
  controls = {
    { id = "low", type = "color", label = "Lower color", default = "#19ff8c" },
    { id = "high", type = "color", label = "Upper color", default = "#8a3dff" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 2, step = 0.05, default = 0.4 },
    { id = "intensity", type = "slider", label = "Intensity", min = 0.2, max = 1.5, step = 0.05, default = 1 },
  },
  render = function(x, y, t, p, state)
    local tt = t * p.speed
    local n = brgb.fbm(x * 2.2 + tt * 0.15, tt * 0.2, 1.3, 3)
    local center = 0.45 + n * 0.35
    local d = (y - center) * 4.5
    local curtain = math.exp(-d * d)
    local folds = 0.55 + 0.45 * math.sin(x * 23 + n * 6 + tt * 1.7)
    local k = curtain * folds * p.intensity
    local r, g, b = brgb.mix(p.high, p.low, brgb.clamp(y * 1.4 - 0.1 + n * 0.3))
    return r * k + 0.005, g * k + 0.01, b * k + 0.03
  end,
}
