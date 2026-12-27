-- Rings: motionless concentric bands that alternate between two colors around a chosen center.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  -- List Rings with the other still effects in the preset library.
  meta = {
    name = "Rings",
    category = "Solid",
    tags = { "static", "rings", "radial" },
    author = "BetterRGB",
    description = "Still concentric bands of two colors around any point across your devices.",
  },
  -- Two alternating colors, the ring center and how many bands reach the farthest corner.
  controls = {
    { id = "color_1", type = "color", label = "Center color", default = "#ff0066" },
    { id = "color_2", type = "color", label = "Second color", default = "#00b7ff" },
    { id = "center_x", type = "slider", label = "Center X", min = 0, max = 1, step = 0.01, default = 0.5 },
    { id = "center_y", type = "slider", label = "Center Y", min = 0, max = 1, step = 0.01, default = 0.5 },
    { id = "count", type = "slider", label = "Rings", min = 1, max = 12, step = 1, default = 4 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Straight-line (Pythagorean) distance from the center. LEDs past an edge count as on the edge.
    local dx, dy = math.clamp(x, 0, 1) - p.center_x, math.clamp(y, 0, 1) - p.center_y
    local d = math.sqrt(dx * dx + dy * dy)
    -- Distance to the farthest canvas corner, so the bands always span the canvas. Never zero.
    local fx, fy = math.max(p.center_x, 1 - p.center_x), math.max(p.center_y, 1 - p.center_y)
    local reach = math.sqrt(fx * fx + fy * fy)
    -- The API does not apply `step`, so round to a whole number of bands.
    local n = math.round(p.count)
    -- Equal-width bands numbered from 0 at the center. The farthest corner would give `n`, so
    -- hold it in the last band.
    local band = math.min(math.floor(d / reach * n), n - 1)
    -- Even bands take the first color, odd bands the second. No blending keeps the edges hard.
    if band % 2 == 0 then return brgb.rgb(p.color_1) end
    return brgb.rgb(p.color_2)
  end,
}
