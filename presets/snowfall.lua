-- Snowfall: three depths of snowflakes drifting down.
-- Brightness of one layer: each grid cell holds one flake at a pseudo-random spot.
local floor, sin = math.floor, math.sin
local function layer(x, y, cols, rows, fall, sway, seed, density)
  local v = y * rows - fall
  local row = floor(v)
  local u = x * cols + sway
  local col = floor(u)
  local h = sin(col * 127.1 + (row % 512) * 311.7 + seed * 74.7) * 43758.5453
  h = h - floor(h)
  if h > density then return 0 end
  h = h / density
  local dx = u - col - 0.3 - 0.4 * h
  local h2 = h * 7.3
  local dy = v - row - 0.3 - 0.4 * (h2 - floor(h2))
  return math.max(0, 1 - (dx * dx + dy * dy) * 11)
end

return {
  meta = {
    name = "Snowfall",
    category = "Nature",
    tags = { "snow", "winter", "white", "blue", "falling", "calm" },
    author = "BetterRGB",
    description = "Snowflakes drift down at three depths through a cold blue night.",
  },
  controls = {
    { id = "snow", type = "color", label = "Snow", default = "#eef6ff" },
    { id = "sky", type = "color", label = "Sky", default = "#0a1f45" },
    { id = "amount", type = "slider", label = "Amount", min = 0.1, max = 1, step = 0.05, default = 0.6 },
    { id = "wind", type = "slider", label = "Sway", min = 0, max = 1, step = 0.05, default = 0.4 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ph, n = s.ph, p.amount
    local w = p.wind * sin(y * 5 - ph * 0.8)
    local k = layer(x, y, 9, 5, ph * 1.1, w, 1, n)
      + layer(x, y, 15, 9, ph * 1.3, w, 2, n) * 0.6
      + layer(x, y, 24, 14, ph * 1.4, w, 3, n) * 0.35
    local a, c = p.sky, p.snow
    local f = 0.5 + y * 0.7
    return brgb.mix3(a.r * f, a.g * f, a.b * f, c.r, c.g, c.b, math.min(1, k))
  end,
}
