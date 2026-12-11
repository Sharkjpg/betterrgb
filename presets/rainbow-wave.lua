-- Rainbow Wave: the classic scrolling spectrum.
return {
  meta = {
    name = "Rainbow Wave",
    category = "Abstract",
    tags = { "rainbow", "wave", "spectrum", "classic" },
    author = "BetterRGB",
    description = "A full rainbow scrolling across the canvas in the direction you choose.",
  },
  controls = {
    { id = "direction", type = "dropdown", label = "Direction", options = { "Left to right", "Right to left", "Top to bottom", "Bottom to top", "Diagonal" }, default = "Left to right" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.5 },
    { id = "width", type = "slider", label = "Rainbow width", min = 0.2, max = 4, step = 0.1, default = 1 },
  },
  render = function(x, y, t, p, s)
    local d = p.direction
    local u
    if d == "Right to left" then u = 1 - x
    elseif d == "Top to bottom" then u = y
    elseif d == "Bottom to top" then u = 1 - y
    elseif d == "Diagonal" then u = (x + y) * 0.5
    else u = x end
    return brgb.hsv(u / p.width - t * p.speed * 0.25, 1, 1)
  end,
}
