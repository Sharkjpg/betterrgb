-- Spotlight: a motionless round pool of one color that fades into a background color.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  meta = {
    name = "Spotlight",
    category = "Solid",
    tags = { "static", "spotlight", "radial", "calm" },
    author = "BetterRGB",
    description = "A still, soft-edged circle of light that you can place anywhere across your devices.",
  },
  controls = {
    { id = "color_foreground", type = "color", label = "Spotlight color", default = "#ffd166" },
    { id = "color_background", type = "color", label = "Background color", default = "#10123a" },
    { id = "center_x", type = "slider", label = "Center X", min = 0, max = 1, step = 0.01, default = 0.5 },
    { id = "center_y", type = "slider", label = "Center Y", min = 0, max = 1, step = 0.01, default = 0.5 },
    -- In canvas widths. The minimum is above zero because render divides by the radius.
    { id = "radius", type = "slider", label = "Radius", min = 0.05, max = 1.5, step = 0.01, default = 0.5 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Straight-line (Pythagorean) distance from the chosen center to this LED. y grows downward.
    local dx, dy = x - p.center_x, y - p.center_y
    local d = math.sqrt(dx * dx + dy * dy)
    -- Distance as a share of the radius: 0 at the center, 1 on the edge. Clamping holds every LED
    -- beyond the edge at 1, which is the pure background color.
    local u = brgb.clamp(d / p.radius)
    -- Smoothstep keeps 0, 0.5 and 1 in place but flattens both ends, so no hard ring shows.
    local k = u * u * (3 - 2 * u)
    return brgb.mix(p.color_foreground, p.color_background, k)
  end,
}
