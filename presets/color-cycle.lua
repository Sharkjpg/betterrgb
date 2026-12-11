-- Color Cycle: the whole rig steps smoothly through the color wheel.
return {
  meta = {
    name = "Color Cycle",
    category = "Solid",
    tags = { "cycle", "rainbow", "spectrum", "single color" },
    author = "BetterRGB",
    description = "Every LED shows the same color, cycling slowly through the spectrum.",
  },
  controls = {
    { id = "speed", type = "slider", label = "Cycles per minute", min = 0.5, max = 60, step = 0.5, default = 6 },
    { id = "saturation", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.05, default = 1 },
    { id = "offset", type = "slider", label = "Spread across rig", min = 0, max = 1, step = 0.05, default = 0 },
  },
  render = function(x, y, t, p, s)
    return brgb.hsv(t * p.speed / 60 + x * p.offset, p.saturation, 1)
  end,
}
