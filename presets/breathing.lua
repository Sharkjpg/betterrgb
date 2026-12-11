-- Breathing: the whole rig gently fades in and out.
return {
  meta = {
    name = "Breathing",
    category = "Ambient",
    tags = { "breathing", "pulse", "calm", "single color" },
    author = "BetterRGB",
    description = "One color slowly brightens and dims like a sleeping laptop.",
  },
  controls = {
    { id = "color", type = "color", label = "Color", default = "#00a2ff" },
    { id = "speed", type = "slider", label = "Breaths per minute", min = 2, max = 60, step = 1, default = 12 },
    { id = "floor", type = "slider", label = "Minimum brightness", min = 0, max = 0.8, step = 0.05, default = 0.05 },
    { id = "ripple", type = "toggle", label = "Ripple from center", default = false },
  },
  render = function(x, y, t, p, state)
    local phase = t * p.speed / 60
    if p.ripple then phase = phase - brgb.dist(x, y, 0.5, 0.5) * 0.35 end
    local s = math.sin(phase * math.pi)
    local k = p.floor + (1 - p.floor) * s * s
    return p.color.r * k, p.color.g * k, p.color.b * k
  end,
}
