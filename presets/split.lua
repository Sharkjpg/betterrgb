-- Split assigns each LED one of two solid colors across an adjustable divider.
return {
  -- Group Split with other still effects in the preset library.
  meta = {
    name = "Split",
    category = "Solid",
    tags = { "static", "split", "two colors" },
    author = "BetterRGB",
    description = "Divide your lighting left and right or top and bottom with a sharp edge.",
  },
  -- The divider position measures the first color's share of the canvas.
  controls = {
    { id = "color_1", type = "color", label = "Color 1", default = "#ff6600" },
    { id = "color_2", type = "color", label = "Color 2", default = "#0066ff" },
    { id = "direction", type = "dropdown", label = "Divider orientation",
      options = { "Vertical", "Horizontal" }, default = "Vertical" },
    { id = "divider", type = "slider", label = "Divider position", min = 0, max = 1, step = 0.01, default = 0.5 },
  },
  -- Ignore time and omit update so the daemon can skip unchanged frames.
  render = function(x, y, t, p, s)
    -- Endpoint fills include LEDs sitting directly on either canvas boundary.
    if p.divider == 0 then return brgb.rgb(p.color_2) end
    if p.divider == 1 then return brgb.rgb(p.color_1) end
    -- Measure from the left for a vertical divider and from the top for a horizontal one.
    local position = p.direction == "Vertical" and x or y
    -- LED coordinates are single precision (0.7 arrives as 0.69999999), so round the divider the
    -- same way; a vector component is single precision. The comparison can then stay strict.
    local divider = vector.create(p.divider, 0, 0).x
    -- An LED exactly on an interior divider belongs to the second color.
    if position < divider then return brgb.rgb(p.color_1) end
    return brgb.rgb(p.color_2)
  end,
}
