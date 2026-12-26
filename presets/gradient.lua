-- Gradient: a motionless blend of two colors across the canvas at a chosen angle.
-- The preset definition the daemon loads: library metadata, user-adjustable controls and the per-pixel render.
return {
  meta = {
    name = "Gradient",
    category = "Solid",
    tags = { "static", "gradient", "two color", "calm" },
    author = "BetterRGB",
    description = "A still two-color gradient across every device, at any angle.",
  },
  controls = {
    { id = "color_start", type = "color", label = "Start color", default = "#00a86b" },
    { id = "color_end", type = "color", label = "End color", default = "#ffd166" },
    { id = "angle", type = "slider", label = "Angle", min = 0, max = 360, step = 1, default = 0 },
    { id = "softness", type = "slider", label = "Blend softness", min = 0, max = 1, step = 0.01, default = 1 },
  },
  -- No `update` hook and no use of `t`: every frame is identical, so the daemon can stop rendering.
  render = function(x, y, t, p, s)
    -- Unit vector of the gradient. y grows downward, so 90 degrees runs top to bottom.
    local a = math.rad(p.angle)
    local dx, dy = math.cos(a), math.sin(a)
    -- Length of the canvas square projected on that vector. It is at least 1, so never divides by zero.
    local span = math.abs(dx) + math.abs(dy)
    -- Position along the gradient: 0 and 1 land on the outermost corners at every angle.
    local u = ((x - 0.5) * dx + (y - 0.5) * dy) / span + 0.5
    -- Softness is the share of the span used for blending. The floor keeps 0 a near-hard split.
    local width = math.max(p.softness, 0.01)
    -- Stretch the blend zone around the middle; clamping leaves pure color outside it.
    local k = brgb.clamp((u - 0.5) / width + 0.5)
    return brgb.mix(p.color_start, p.color_end, k)
  end,
}
