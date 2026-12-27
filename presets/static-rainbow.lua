-- Static Rainbow: a motionless sweep of the full color wheel across the canvas at a chosen angle.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  -- List Static Rainbow with the other still effects in the preset library.
  meta = {
    name = "Static Rainbow",
    category = "Solid",
    tags = { "static", "rainbow", "gradient" },
    author = "BetterRGB",
    description = "A still rainbow across every device, at any angle.",
  },
  -- Direction, number of color wheels, starting color and the look of the colors.
  controls = {
    { id = "angle", type = "slider", label = "Angle", min = 0, max = 360, step = 1, default = 0 },
    { id = "repeats", type = "slider", label = "Repeats", min = 0.25, max = 4, step = 0.25, default = 1 },
    { id = "hue_offset", type = "slider", label = "Hue offset", min = 0, max = 360, step = 1, default = 0 },
    { id = "saturation", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.01, default = 1 },
    { id = "brightness", type = "slider", label = "Brightness", min = 0, max = 1, step = 0.01, default = 1 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Unit vector of the rainbow. y grows downward, so 90 degrees runs top to bottom.
    local a = math.rad(p.angle)
    local dx, dy = math.cos(a), math.sin(a)
    -- Length of the canvas square projected on that vector. It is at least 1, so never divides by zero.
    local span = math.abs(dx) + math.abs(dy)
    -- LEDs on or past an edge take the edge color. `math.clamp` is used directly because the
    -- extra helper calls put this render over the validator's frame-time budget.
    local cx, cy = math.clamp(x, 0, 1), math.clamp(y, 0, 1)
    -- Position along the angle, 0..1 between the outermost corners. The clamp removes rounding
    -- error below 0, which would otherwise reach the hue wrap.
    local u = math.clamp(((cx - 0.5) * dx + (cy - 0.5) * dy) / span + 0.5, 0, 1)
    -- Scale by the repeat count and shift by the offset (degrees to turns). `hsv` wraps to one turn.
    return brgb.hsv(u * p.repeats + p.hue_offset / 360, p.saturation, p.brightness)
  end,
}
