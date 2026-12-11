-- Comet: glowing heads with long fading tails weaving across the canvas.
return {
  meta = {
    name = "Comet",
    category = "Space",
    tags = { "comet", "tail", "chase", "space" },
    author = "BetterRGB",
    description = "Bright comets fly across the rig on wavy paths, trailing long tails.",
  },
  controls = {
    { id = "color", type = "color", label = "Comet color", default = "#9ff5ff" },
    { id = "count", type = "slider", label = "Comets", min = 1, max = 5, step = 1, default = 3 },
    { id = "speed", type = "slider", label = "Speed", min = 0.05, max = 2, step = 0.05, default = 0.5 },
    { id = "tail", type = "slider", label = "Tail length", min = 0.05, max = 1, step = 0.05, default = 0.4 },
    { id = "rainbow", type = "toggle", label = "Rainbow comets", default = false },
  },
  render = function(x, y, t, p, s)
    local r, g, b = 0.0, 0.0, 0.015
    for i = 1, p.count do
      local head = brgb.fract(t * p.speed * (0.25 + 0.08 * i) + i * 0.37) * 1.4 - 0.2
      local dx = head - x
      if dx > -0.02 and dx < p.tail then
        local path = 0.5 + 0.32 * math.sin(x * brgb.TAU * (0.6 + 0.2 * i) + i * 2.1)
        local dy = (y - path) * 9
        local k = math.exp(-dy * dy)
        if dx > 0 then k = k * (1 - dx / p.tail) ^ 2 else k = k * (1 + dx * 50) end
        local cr, cg, cb = p.color.r, p.color.g, p.color.b
        if p.rainbow then cr, cg, cb = brgb.hsv(i * 0.21, 0.8, 1) end
        r, g, b = r + cr * k, g + cg * k, b + cb * k
      end
    end
    return r, g, b
  end,
}
