-- Color Wheel: a motionless full circle of hues arranged around a chosen center.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  -- List Color Wheel with the other still effects in the preset library.
  meta = {
    name = "Color Wheel",
    category = "Solid",
    tags = { "static", "rainbow", "wheel", "radial" },
    author = "BetterRGB",
    description = "A still color wheel around any point across your devices.",
  },
  -- Wheel center, starting hue, the way the hues run around it and the look of the colors.
  controls = {
    { id = "center_x", type = "slider", label = "Center X", min = 0, max = 1, step = 0.01, default = 0.5 },
    { id = "center_y", type = "slider", label = "Center Y", min = 0, max = 1, step = 0.01, default = 0.5 },
    { id = "rotation", type = "slider", label = "Rotation", min = 0, max = 360, step = 1, default = 0 },
    { id = "direction", type = "dropdown", label = "Direction", options = { "Clockwise", "Counterclockwise" }, default = "Clockwise" },
    { id = "saturation", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.01, default = 1 },
    { id = "brightness", type = "slider", label = "Brightness", min = 0, max = 1, step = 0.01, default = 1 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Angle from the center in turns, -0.5..0.5, with 0 to the right. y grows downward, so it
    -- increases clockwise. At the exact center `atan2(0, 0)` is 0, which gives a valid hue.
    local turn = math.atan2(y - p.center_y, x - p.center_x) / brgb.TAU
    -- Mirroring the angle runs the same hues the other way around.
    if p.direction == "Counterclockwise" then turn = -turn end
    -- Add the rotation (degrees to turns). `hsv` wraps the hue to 0..1 by dropping whole turns; the
    -- extra turn keeps it positive, because a tiny negative hue would round up to 1 and miss red.
    return brgb.hsv(turn + p.rotation / 360 + 1, p.saturation, p.brightness)
  end,
}
