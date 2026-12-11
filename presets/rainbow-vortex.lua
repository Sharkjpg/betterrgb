-- Rainbow Vortex: a spinning spiral of hue.
return {
  meta = {
    name = "Rainbow Vortex",
    category = "Abstract",
    tags = { "rainbow", "spiral", "vortex", "colorful" },
    author = "BetterRGB",
    description = "A full-spectrum spiral spinning around the center of the canvas.",
  },
  controls = {
    { id = "speed", type = "slider", label = "Spin speed", min = -3, max = 3, step = 0.05, default = 0.6 },
    { id = "twist", type = "slider", label = "Twist", min = 0, max = 8, step = 0.1, default = 3 },
    { id = "arms", type = "slider", label = "Arms", min = 1, max = 6, step = 1, default = 2 },
    { id = "saturation", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.05, default = 1 },
  },
  render = function(x, y, t, p, s)
    local dx, dy = (x - 0.5) * 1.6, y - 0.5
    local a = math.atan2(dy, dx) / brgb.TAU
    local rr = math.sqrt(dx * dx + dy * dy)
    local h = a * p.arms + rr * p.twist - t * p.speed * 0.3
    return brgb.hsv(h, p.saturation, 1)
  end,
}
