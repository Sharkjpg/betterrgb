-- Radar: a sweeping beam that lights up contacts as it passes.
return {
  meta = {
    name = "Radar",
    category = "Abstract",
    tags = { "radar", "sweep", "green", "sci-fi" },
    author = "BetterRGB",
    description = "A beam sweeps around the canvas center, leaving a fading trail and blips.",
  },
  controls = {
    { id = "color", type = "color", label = "Beam color", default = "#2bff88" },
    { id = "rpm", type = "slider", label = "Sweeps per minute", min = 5, max = 120, step = 1, default = 30 },
    { id = "trail", type = "slider", label = "Trail", min = 0.05, max = 0.9, step = 0.05, default = 0.35 },
    { id = "rings", type = "toggle", label = "Range rings", default = true },
  },
  render = function(x, y, t, p, s)
    local dx, dy = (x - 0.5) * 1.6, y - 0.5
    local a = (math.atan2(dy, dx) / brgb.TAU + 0.5)
    local beam = brgb.fract(t * p.rpm / 60)
    local behind = brgb.fract(beam - a)
    local k = 0
    if behind < p.trail then k = (1 - behind / p.trail) ^ 2 end
    local rr = math.sqrt(dx * dx + dy * dy)
    if p.rings and math.abs(brgb.fract(rr * 5) - 0.5) > 0.45 then k = math.max(k, 0.12) end
    -- contacts: fixed pseudo-random spots that glow after the beam passes
    local cell = brgb.hash(math.floor(x * 9), math.floor(y * 6))
    if cell > 0.86 then k = math.max(k, (1 - behind) ^ 6) end
    return p.color.r * k, p.color.g * k, p.color.b * k
  end,
}
