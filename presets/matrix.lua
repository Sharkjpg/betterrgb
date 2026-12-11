-- Matrix: cascading green code with bright leading glyphs.
return {
  meta = {
    name = "Matrix",
    category = "Retro",
    tags = { "matrix", "code", "green", "hacker", "falling" },
    author = "BetterRGB",
    description = "Columns of green code rain down with white-hot heads and flickering trails.",
  },
  controls = {
    { id = "color", type = "color", label = "Code color", default = "#00ff46" },
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 3, step = 0.05, default = 1 },
    { id = "columns", type = "slider", label = "Columns", min = 6, max = 60, step = 1, default = 28 },
    { id = "trail", type = "slider", label = "Trail length", min = 0.1, max = 1, step = 0.05, default = 0.45 },
  },
  render = function(x, y, t, p, state)
    local col = math.floor(x * p.columns)
    local h = brgb.hash(col, 3.1)
    local speed = (0.25 + 0.75 * brgb.hash(col, 7.7)) * p.speed * 0.45
    local head = brgb.fract(t * speed + h) * (1 + p.trail) - p.trail * 0.2
    local d = head - y
    if d < 0 or d > p.trail then return 0, 0.012, 0.004 end
    local k = 1 - d / p.trail
    -- quantize into "glyph" cells that flicker
    local cell = math.floor(y * 24)
    local flick = 0.6 + 0.4 * brgb.hash(col, cell, math.floor(t * 8 * p.speed))
    k = k * k * flick
    if d < 0.035 then
      return 0.75 + p.color.r * 0.25, 0.75 + p.color.g * 0.25, 0.75 + p.color.b * 0.25
    end
    return p.color.r * k, p.color.g * k, p.color.b * k
  end,
}
