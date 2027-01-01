-- Meteor Shower: bright streaks falling diagonally across a starry night.
local N = 8
return {
  meta = {
    name = "Meteor Shower",
    category = "Space",
    tags = { "meteors", "space", "stars", "night", "tail", "falling" },
    author = "BetterRGB",
    description = "Meteors streak diagonally across a quiet night sky and burn out.",
  },
  controls = {
    { id = "head", type = "color", label = "Meteor", default = "#ffffff" },
    { id = "tail_color", type = "color", label = "Tail", default = "#4aa8ff" },
    { id = "sky", type = "color", label = "Sky", default = "#050a24" },
    { id = "count", type = "slider", label = "Meteors", min = 1, max = N, step = 1, default = 7 },
    { id = "tail", type = "slider", label = "Tail length", min = 0.1, max = 1, step = 0.05, default = 0.5 },
    { id = "left", type = "toggle", label = "Fall to the left", default = true },
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0, tw = 0, dir = -1, x = table.create(N, 0), y = table.create(N, 0), k = table.create(N, 0) }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
    s.tw = s.tw + dt
    s.dir = p.left and -1 or 1
    for i = 1, N do
      local c = s.ph * (0.16 + 0.03 * brgb.hash(i, 1)) + i * 0.618
      local n = math.floor(c)
      -- Each meteor flies for 70% of its cycle, then waits out of sight.
      local f = (c - n) / 0.7
      local len = f * 2.2
      local start = brgb.hash(i, n % 1024, 2) * 2.2 - 0.9
      if p.left then start = 1.6 - start end
      s.x[i] = start + s.dir * len * 0.8
      s.y[i] = -0.15 + len * 0.6
      s.k[i] = f < 1 and math.min(1, (1 - f) * 2.5) or 0
    end
  end,
  render = function(x, y, t, p, s)
    local sky, h, c = p.sky, p.head, p.tail_color
    local f = 0.5 + y * 0.5
    local r, g, b = sky.r * f, sky.g * f, sky.b * f
    local q = brgb.hash(math.floor(x * 47), math.floor(y * 29))
    if q < 0.07 then
      local st = 0.15 + 0.15 * math.sin(s.tw * (0.8 + q * 9) + q * 900)
      r, g, b = r + st, g + st, b + st
    end
    x = x * 1.6
    for i = 1, p.count do
      local k = s.k[i]
      if k > 0 then
        local dx, dy = x - s.x[i], y - s.y[i]
        -- Distance behind the head, and sideways from the flight path.
        local back = -(dx * s.dir * 0.8 + dy * 0.6)
        local side = (dx * 0.6 - dy * s.dir * 0.8) * 26
        if back > -0.06 and back < p.tail and side * side < 6 then
          local e = math.exp(-side * side) * k
          local w = back > 0 and (1 - back / p.tail) or (1 + back / 0.06)
          local hot = math.max(0, 1 - math.abs(back) * 12) * e
          w = w * w * e
          r, g, b = r + c.r * w + h.r * hot, g + c.g * w + h.g * hot, b + c.b * w + h.b * hot
        end
      end
    end
    return math.min(1, r), math.min(1, g), math.min(1, b)
  end,
}
