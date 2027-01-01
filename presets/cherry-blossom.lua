-- Cherry Blossom: petals tumbling down on a light breeze.
local N = 14
return {
  meta = {
    name = "Cherry Blossom",
    category = "Nature",
    tags = { "blossom", "petals", "spring", "pink", "falling", "calm" },
    author = "BetterRGB",
    description = "Pale pink petals tumble and sway down through a spring dusk.",
  },
  controls = {
    { id = "petal", type = "color", label = "Petals", default = "#ffb3d1" },
    { id = "top", type = "color", label = "Sky top", default = "#3a1450" },
    { id = "bottom", type = "color", label = "Sky bottom", default = "#8a2a58" },
    { id = "count", type = "slider", label = "Petals", min = 1, max = N, step = 1, default = 11 },
    { id = "wind", type = "slider", label = "Breeze", min = -1, max = 1, step = 0.05, default = 0.35 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return {
      ph = 0, drift = 0,
      x = table.create(N, 0), y = table.create(N, 0), c = table.create(N, 1), s = table.create(N, 0), w = table.create(N, 1),
    }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
    s.drift = s.drift + dt * p.speed * p.wind * 0.16
    for i = 1, N do
      local fall = s.ph * (0.11 + 0.05 * brgb.hash(i, 1)) + brgb.hash(i, 2)
      local sway = math.sin(s.ph * (0.9 + 0.4 * brgb.hash(i, 3)) + i * 2)
      -- Petals wrap just outside the canvas, so none appears or disappears in view.
      s.x[i] = brgb.fract(brgb.hash(i, 4) + s.drift * (0.7 + 0.6 * brgb.hash(i, 5))) * 1.3 - 0.15 + sway * 0.05
      s.y[i] = brgb.fract(fall) * 1.4 - 0.2
      local a = s.ph * (0.5 + brgb.hash(i, 6)) + i
      s.c[i], s.s[i] = math.cos(a), math.sin(a)
      s.w[i] = 1.6 + 0.9 * sway -- tumbling: the petal looks narrower or wider
    end
  end,
  render = function(x, y, t, p, s)
    local xs, ys, cs, ss, ws = s.x, s.y, s.c, s.s, s.w
    local k = 0
    for i = 1, p.count do
      local dx, dy = (x - xs[i]) * 1.6, y - ys[i]
      if dx * dx + dy * dy < 0.03 then
        local u = (dx * cs[i] + dy * ss[i]) * 14
        local v = (dy * cs[i] - dx * ss[i]) * 14 * ws[i]
        k = math.max(k, math.exp(-u * u - v * v))
      end
    end
    local a, b, c = p.top, p.bottom, p.petal
    local r, g, bl = brgb.mix3(a.r, a.g, a.b, b.r, b.g, b.b, y)
    return brgb.mix3(r * 0.6, g * 0.6, bl * 0.6, c.r, c.g, c.b, math.min(1, k * 1.25))
  end,
}
