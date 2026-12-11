-- Reactive Wave: ripples spread from wherever something happens.
-- Click the canvas preview (or let it fire on its own) to drop a ripple.
local MAX = 8
return {
  meta = {
    name = "Reactive Wave",
    category = "Reactive",
    tags = { "ripple", "reactive", "interactive", "waves" },
    author = "BetterRGB",
    description = "Expanding rings of light from clicks on the canvas, plus optional random impulses.",
  },
  controls = {
    { id = "color", type = "color", label = "Wave color", default = "#00f0ff" },
    { id = "background", type = "color", label = "Background", default = "#06001a" },
    { id = "auto", type = "toggle", label = "Random impulses", default = true },
    { id = "rate", type = "slider", label = "Impulses per minute", min = 5, max = 120, step = 1, default = 30 },
    { id = "speed", type = "slider", label = "Wave speed", min = 0.1, max = 2, step = 0.05, default = 0.6 },
    { id = "rainbow", type = "toggle", label = "Rainbow rings", default = false },
  },
  init = function(p)
    -- Preallocated ring buffer of ripples: no table allocation in render().
    local s = { n = 0, next = 0.3, x = {}, y = {}, t = {}, h = {} }
    for i = 1, MAX do s.x[i], s.y[i], s.t[i], s.h[i] = 0, 0, -1000, 0 end
    return s
  end,
  update = function(t, dt, p, s)
    if p.auto and t >= s.next then
      s.n = s.n % MAX + 1
      s.x[s.n], s.y[s.n], s.t[s.n], s.h[s.n] = math.random(), math.random(), t, math.random()
      s.next = t + (60 / p.rate) * (0.4 + math.random() * 1.2)
    end
  end,
  trigger = function(x, y, t, p, s)
    s.n = s.n % MAX + 1
    s.x[s.n], s.y[s.n], s.t[s.n], s.h[s.n] = x, y, t, math.random()
  end,
  render = function(x, y, t, p, s)
    local r, g, b = brgb.rgb(p.background)
    local life = 3 / p.speed
    local xs, ys, ts, hs = s.x, s.y, s.t, s.h
    for i = 1, MAX do
      local age = t - ts[i]
      if age >= 0 and age < life then
        local dx, dy = (x - xs[i]) * 1.6, y - ys[i]
        local ring = math.abs(math.sqrt(dx * dx + dy * dy) - age * p.speed)
        local k = math.max(0, 1 - ring * 14) * (1 - age / life)
        if k > 0 then
          local cr, cg, cb = p.color.r, p.color.g, p.color.b
          if p.rainbow then cr, cg, cb = brgb.hsv(hs[i], 0.9, 1) end
          r, g, b = r + cr * k, g + cg * k, b + cb * k
        end
      end
    end
    return r, g, b
  end,
}
