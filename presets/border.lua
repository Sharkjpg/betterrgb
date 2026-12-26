-- Border paints a fixed rectangular frame around the shared canvas.
return {
  -- Group the preset with the other still, solid-color effects in the library.
  meta = {
    name = "Border",
    category = "Solid",
    tags = { "static", "border", "frame" },
    author = "BetterRGB",
    description = "Frame the canvas with one color and fill the interior with another.",
  },
  -- Thickness is a fraction of each axis, so opposite edges meet at 0.5.
  controls = {
    { id = "color_border", type = "color", label = "Border color", default = "#ffd166" },
    { id = "color_interior", type = "color", label = "Interior color", default = "#10123a" },
    { id = "thickness", type = "slider", label = "Border thickness", min = 0.01, max = 0.5, step = 0.01, default = 0.1 },
  },
  -- Render from position and controls alone so the daemon can sleep without an update hook.
  render = function(x, y, t, p, s)
    -- Measure from the left, right, top and bottom edges in normalized canvas coordinates.
    local distance = math.min(x, 1 - x, y, 1 - y)
    -- Include the inner boundary so maximum thickness covers even the center LED.
    local color = distance <= p.thickness and p.color_border or p.color_interior
    return color.r, color.g, color.b
  end,
}
