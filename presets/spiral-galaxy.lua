-- Spiral Galaxy: star-filled arms turning slowly around a bright core.
return {
  meta = {
    name = "Spiral Galaxy",
    category = "Space",
    tags = { "galaxy", "space", "spiral", "stars", "blue", "purple" },
    author = "BetterRGB",
    description = "Star-filled arms turn slowly around a bright galactic core.",
  },
  controls = {
    { id = "core", type = "color", label = "Core", default = "#ffe2b0" },
    { id = "inner", type = "color", label = "Inner arms", default = "#b14cff" },
    { id = "outer", type = "color", label = "Outer arms", default = "#1f5dff" },
    { id = "arms", type = "slider", label = "Arms", min = 1, max = 6, step = 1, default = 2 },
    { id = "twist", type = "slider", label = "Twist", min = 1, max = 10, step = 0.1, default = 5 },
    { id = "stars", type = "slider", label = "Stars", min = 0, max = 1, step = 0.05, default = 0.5 },
    { id = "speed", type = "slider", label = "Speed", min = -2, max = 2, step = 0.05, default = 0.5 },
  },
  init = function(p)
    return { ph = 0, tw = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed * 0.5
    s.tw = s.tw + dt * 1.6
  end,
  render = function(x, y, t, p, s)
    local dx, dy = (x - 0.5) * 1.5, (y - 0.5) * 1.15
    local d = math.sqrt(dx * dx + dy * dy)
    local a = math.atan2(dy, dx)
    local arm = 0.5 + 0.5 * math.cos(p.arms * (a - s.ph) + math.log(d + 0.06) * p.twist)
    arm = arm * arm * math.exp(-d * d * 4.5) * 1.1
    local core = math.exp(-d * d * 70)
    local i, o, c = p.inner, p.outer, p.core
    local r, g, b = brgb.mix3(i.r, i.g, i.b, o.r, o.g, o.b, math.min(1, d * 2.2))
    -- Twinkling stars at fixed spots, more visible inside the arms.
    local h = brgb.hash(math.floor(x * 53), math.floor(y * 37))
    local st = 0
    if h < p.stars * 0.25 then
      st = (0.5 + 0.5 * math.sin(s.tw * (0.5 + h * 4) + h * 400)) * (0.2 + arm * 0.6)
    end
    return r * arm + c.r * core + st, g * arm + c.g * core + st, b * arm + c.b * core + st + 0.02
  end,
}
