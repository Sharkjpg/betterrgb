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
    -- Three fixed octaves with the normalized weights of brgb.fbm.
    local u, v, w = x * 4, y * 3 + tt * 1.4, tt * 0.3
    local n = (4 * math.noise(u, v, w)
             + 2 * math.noise(u * 2, v * 2, w * 2)
             + math.noise(u * 4, v * 4, w * 4)) / 7
    local heat = (y - (1 - p.height)) / p.height + n * 0.55
    heat = math.clamp(heat, 0, 1)
    heat = heat * heat
    local r = math.clamp(heat * 2.2, 0, 1)
    local g = math.clamp(heat * 2.2 - 0.85, 0, 1) * 0.85
    local b = math.clamp(heat * 2.2 - 1.7, 0, 1) * 0.6
    if p.blue then return b * 0.6, g * 0.8, r end
    return r, g, b
  end,
}
