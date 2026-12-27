-- Corners: a motionless blend of four colors, one in each corner of the canvas.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  -- Group Corners with the other still effects in the preset library.
  meta = {
    name = "Corners",
    category = "Solid",
    tags = { "static", "gradient", "four color" },
    author = "BetterRGB",
    description = "A still blend of four colors, one from each corner, across every device.",
  },
  -- One color per canvas corner, with clearly different hues as defaults.
  controls = {
    { id = "color_top_left", type = "color", label = "Top left color", default = "#ff0040" },
    { id = "color_top_right", type = "color", label = "Top right color", default = "#ffd000" },
    { id = "color_bottom_left", type = "color", label = "Bottom left color", default = "#0066ff" },
    { id = "color_bottom_right", type = "color", label = "Bottom right color", default = "#00c853" },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Clamp both coordinates so an LED on or past an edge gets exactly the edge or corner color.
    local u, v = brgb.clamp(x), brgb.clamp(y)
    -- Bilinear interpolation, first pass: blend the top pair and the bottom pair from left to right.
    local r1, g1, b1 = brgb.mix(p.color_top_left, p.color_top_right, u)
    local r2, g2, b2 = brgb.mix(p.color_bottom_left, p.color_bottom_right, u)
    -- Second pass: blend those two results from top to bottom (y grows downward).
    return brgb.mix3(r1, g1, b1, r2, g2, b2, v)
  end,
}
