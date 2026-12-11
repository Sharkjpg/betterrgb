-- Rain: drops of light falling down narrow columns.
return {
  meta = {
    name = "Rain",
    category = "Nature",
    tags = { "rain", "water", "blue", "calm", "falling" },
    author = "BetterRGB",
    description = "Raindrops streak down the canvas in columns, each at its own pace.",
  },
  controls = {
    { id = "color", type = "color", label = "Drop color", default = "#4fb4ff" },
    { id = "background", type = "color", label = "Background", default = "#02060f" },
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 3, step = 0.05, default = 1 },
    { id = "density", type = "slider", label = "Columns", min = 8, max = 80, step = 1, default = 36 },
    { id = "trail", type = "slider", label = "Trail length", min = 0.05, max = 0.6, step = 0.01, default = 0.22 },
  },
  render = function(x, y, t, p, state)
    local col = math.floor(x * p.density)
    local h1, h2 = brgb.hash(col, 1.7), brgb.hash(col, 9.2)
    local head = brgb.fract(t * p.speed * (0.35 + 0.65 * h1) * 0.6 + h2)
    local d = (head * 1.3 - 0.15) - y -- distance behind the head (drop falls toward y = 1)
    local k = 0
    if d >= 0 and d < p.trail then
      k = 1 - d / p.trail
      k = k * k
    end
    local r, g, b = brgb.mix(p.background, p.color, k)
    if d >= 0 and d < 0.02 then r, g, b = r + 0.4, g + 0.4, b + 0.4 end
    return r, g, b
  end,
}
