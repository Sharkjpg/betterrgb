-- Black Hole: a dark core inside a swirling, glowing accretion disk.
return {
  meta = {
    name = "Black Hole",
    category = "Space",
    tags = { "black hole", "space", "vortex", "orange", "radial", "dark" },
    author = "BetterRGB",
    description = "Glowing gas spirals around a pitch-black core ringed with bent light.",
  },
  controls = {
    { id = "hot", type = "color", label = "Inner disk", default = "#fff0c8" },
    { id = "disk", type = "color", label = "Outer disk", default = "#ff5a0a" },
    { id = "space", type = "color", label = "Space", default = "#04020c" },
    { id = "size", type = "slider", label = "Core size", min = 0.05, max = 0.35, step = 0.01, default = 0.15 },
    { id = "glow", type = "slider", label = "Disk size", min = 0.1, max = 0.8, step = 0.05, default = 0.4 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local dx, dy = (x - 0.5) * 1.6, y - 0.5
    local d = math.sqrt(dx * dx + dy * dy)
    local sp, q = p.space, d - p.size
    if q < -0.03 then return 0, 0, 0 end
    local a = math.atan2(dy, dx)
    local o = math.max(0, q) / p.glow
    -- Two spiral waves; the side of the disk turning toward the viewer is brighter.
    local swirl = 0.6 + 0.25 * math.sin(a * 2 + o * 9 - s.ph * 2.4) + 0.15 * math.sin(a * 3 + o * 15 - s.ph * 3.3)
    local k = math.exp(-o * o * 2.2) * swirl * (1 + 0.45 * math.sin(a + 0.6))
    local ring = math.exp(-q * q * 2500)
    k = k * brgb.smoothstep(-0.03, 0.02, q)
    local c, h = p.disk, p.hot
    local r, g, b = brgb.mix3(c.r, c.g, c.b, h.r, h.g, h.b, math.exp(-o * 4) * 0.8)
    ring = ring * 0.5
    return math.min(1, sp.r + r * k + h.r * ring), math.min(1, sp.g + g * k + h.g * ring), math.min(1, sp.b + b * k + h.b * ring)
  end,
}
