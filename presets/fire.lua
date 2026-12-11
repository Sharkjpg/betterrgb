-- Fire: turbulent flames rising from the bottom of the canvas.
return {
  meta = {
    name = "Fire",
    category = "Nature",
    tags = { "fire", "flames", "warm", "orange", "red" },
    author = "BetterRGB",
    description = "Noise-driven flames that rise and flicker, hottest at the bottom.",
  },
  controls = {
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 3, step = 0.05, default = 1 },
    { id = "height", type = "slider", label = "Flame height", min = 0.2, max = 1.5, step = 0.05, default = 0.8 },
    { id = "blue", type = "toggle", label = "Blue gas flame", default = false },
  },
  render = function(x, y, t, p, state)
    local tt = t * p.speed
    local n = brgb.fbm(x * 4, y * 3 + tt * 1.4, tt * 0.3, 3)
    local heat = (y - (1 - p.height)) / p.height + n * 0.55
    heat = brgb.clamp(heat)
    heat = heat * heat
    local r = brgb.clamp(heat * 2.2)
    local g = brgb.clamp(heat * 2.2 - 0.85) * 0.85
    local b = brgb.clamp(heat * 2.2 - 1.7) * 0.6
    if p.blue then return b * 0.6, g * 0.8, r end
    return r, g, b
  end,
}
