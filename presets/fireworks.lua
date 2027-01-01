-- Fireworks: bursts of sparks, launched by clicks or on their own.
local MAX = 6
local LIFE = 2.2

-- Starts a burst in the next free slot of the ring buffer.
local function launch(s, x, y)
  local i = s.n % MAX + 1
  s.n = i
  s.x[i], s.y[i], s.t[i] = x * 1.6, y, s.clock
  s.spokes[i], s.rot[i] = math.random(7, 12), math.random() * 6.28
  s.r[i], s.g[i], s.b[i] = brgb.hsv(math.random(), 0.8, 1)
end

return {
  meta = {
    name = "Fireworks",
    category = "Reactive",
    tags = { "fireworks", "party", "click", "interactive", "reactive", "colorful" },
    author = "BetterRGB",
    description = "Double-click the canvas to set off a firework, or let the show run by itself.",
  },
  controls = {
    { id = "sky", type = "color", label = "Sky", default = "#02030f" },
    { id = "auto", type = "toggle", label = "Automatic show", default = true },
    { id = "rate", type = "slider", label = "Bursts per minute", min = 5, max = 90, step = 1, default = 50 },
    { id = "size", type = "slider", label = "Burst size", min = 0.1, max = 0.8, step = 0.05, default = 0.4 },
    { id = "one", type = "toggle", label = "Use one color", default = false },
    { id = "color", type = "color", label = "Color", default = "#ffc247" },
  },
  init = function(p)
    return {
      n = 0, clock = 0, next = 0.2,
      x = table.create(MAX, 0), y = table.create(MAX, 0), t = table.create(MAX, -100),
      spokes = table.create(MAX, 8), rot = table.create(MAX, 0),
      r = table.create(MAX, 0), g = table.create(MAX, 0), b = table.create(MAX, 0),
      rad = table.create(MAX, 0), k = table.create(MAX, 0),
    }
  end,
  update = function(t, dt, p, s)
    s.clock = s.clock + dt
    if p.auto and s.clock >= s.next then
      launch(s, 0.12 + 0.76 * math.random(), 0.15 + 0.5 * math.random())
      s.next = s.clock + 60 / p.rate * (0.5 + math.random())
    end
    for i = 1, MAX do
      local f = (s.clock - s.t[i]) / LIFE
      if f < 1 then
        -- Sparks shoot out fast, slow down, sink a little and fade.
        s.rad[i] = p.size * (1 - (1 - f) ^ 3) + 0.01
        s.k[i] = 1 - f * f
      else
        s.k[i] = 0
      end
    end
  end,
  trigger = function(x, y, t, p, s)
    launch(s, x, y)
  end,
  render = function(x, y, t, p, s)
    local r, g, b = p.sky.r, p.sky.g, p.sky.b
    local ks, one, c = s.k, p.one, p.color
    x = x * 1.6
    for i = 1, MAX do
      local k = ks[i]
      if k > 0 then
        local rad = s.rad[i]
        local dx, dy = x - s.x[i], y - s.y[i] - (1 - k) * 0.06
        local d = math.sqrt(dx * dx + dy * dy)
        if d < rad * 1.2 then
          local q = d / rad
          local ray = 0.5 + 0.5 * math.cos(math.atan2(dy, dx) * s.spokes[i] + s.rot[i])
          local e = (q - 0.85) * 4.5
          -- Spark tips, their trails and a short flash in the middle.
          local w = (math.exp(-e * e) + 0.5 * q * (q < 1 and 1 or 0)) * (0.2 + 1.1 * ray * ray) * k
          local flash = math.max(0, k * 12 - 11) * math.max(0, 1 - q) * 0.6
          if one then
            r, g, b = r + c.r * w + flash, g + c.g * w + flash, b + c.b * w + flash
          else
            r, g, b = r + s.r[i] * w + flash, g + s.g[i] * w + flash, b + s.b[i] * w + flash
          end
        end
      end
    end
    return r, g, b
  end,
}
