-- Solid Color: one static color everywhere. Uses almost no CPU (frames are skipped when unchanged).
return {
  meta = {
    name = "Solid Color",
    category = "Solid",
    tags = { "static", "solid", "single color", "minimal" },
    author = "BetterRGB",
    description = "A single static color across every device.",
  },
  controls = {
    { id = "color", type = "color", label = "Color", default = "#ffffff" },
  },
  render = function(x, y, t, p, s)
    return p.color.r, p.color.g, p.color.b
  end,
}
