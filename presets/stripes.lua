-- Stripes: motionless hard-edged bands of two to four colors, for flags and team colors.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  meta = {
    name = "Stripes",
    category = "Solid",
    tags = { "static", "stripes", "flag", "team colors" },
    author = "BetterRGB",
    description = "Still, hard-edged color bands across every device, for flags and team colors.",
  },
  controls = {
    { id = "color_1", type = "color", label = "Color 1", default = "#e10600" },
    { id = "color_2", type = "color", label = "Color 2", default = "#ffffff" },
    { id = "color_3", type = "color", label = "Color 3", default = "#0033a0" },
    { id = "color_4", type = "color", label = "Color 4", default = "#ffc72c" },
    { id = "count", type = "slider", label = "Stripe colors", min = 2, max = 4, step = 1, default = 3 },
    { id = "repeats", type = "slider", label = "Repeat", min = 1, max = 8, step = 1, default = 1 },
    { id = "angle", type = "slider", label = "Angle", min = 0, max = 360, step = 1, default = 0 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Unit vector across the stripes. y grows downward, so 90 degrees stacks them top to bottom.
    local a = math.rad(p.angle)
    local dx, dy = math.cos(a), math.sin(a)
    -- Position along that vector, 0..1 between the outermost corners (same math as Gradient).
    local u = ((x - 0.5) * dx + (y - 0.5) * dy) / (math.abs(dx) + math.abs(dy)) + 0.5
    -- The API clamps sliders but does not apply `step`, so round to whole colors and repeats.
    local n = math.round(p.count)
    local bands = n * math.round(p.repeats)
    -- Equal bands numbered from 0. The far edge (u = 1) would give `bands` and wrap to color 1,
    -- so clamp it into the last band; the lower clamp absorbs rounding just below 0.
    local band = math.clamp(math.floor(u * bands), 0, bands - 1)
    -- The remainder repeats the first n colors in order. No blending keeps the edges hard.
    local i = band % n
    if i == 0 then return brgb.rgb(p.color_1) end
    if i == 1 then return brgb.rgb(p.color_2) end
    if i == 2 then return brgb.rgb(p.color_3) end
    return brgb.rgb(p.color_4)
  end,
}
