-- VU Meter: simulated equalizer bars with falling peak markers (no audio input).
local MAX = 24
return {
  meta = {
    name = "VU Meter",
    category = "Retro",
    tags = { "equalizer", "bars", "music", "green", "retro" },
    author = "BetterRGB",
    description = "Simulated hi-fi equalizer bars bounce with slowly falling peaks. It does not listen to audio.",
  },
  controls = {
    { id = "low", type = "color", label = "Low", default = "#00e04b" },
    { id = "mid", type = "color", label = "Middle", default = "#ffd000" },
    { id = "high", type = "color", label = "High", default = "#ff2200" },
    { id = "bars", type = "slider", label = "Bars", min = 4, max = MAX, step = 1, default = 12 },
    { id = "peaks", type = "toggle", label = "Peak markers", default = true },
    { id = "tempo", type = "slider", label = "Tempo (BPM)", min = 40, max = 180, step = 1, default = 100 },
  },
  init = function(p)
    return { ph = 0, v = table.create(MAX, 0.2), pk = table.create(MAX, 0.2) }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.tempo / 60
    local beat = 1 - brgb.fract(s.ph)
    for i = 1, MAX do
      -- Low bars follow the beat, high bars move faster and more randomly.
      local q = (i - 1) / (p.bars - 1)
      local n = 0.5 + 0.75 * math.noise(i * 3.7, s.ph * (1 + q * 1.5), 8)
      local goal = math.clamp(n * (0.85 - 0.2 * q) + beat * beat * 0.45 * (1 - q), 0.04, 1)
      local rate = goal > s.v[i] and 18 or 5
      s.v[i] = s.v[i] + (goal - s.v[i]) * math.min(1, dt * rate)
      s.pk[i] = math.max(s.v[i], s.pk[i] - dt * 0.3)
    end
  end,
  render = function(x, y, t, p, s)
    local u = math.clamp(x, 0, 0.9999) * p.bars
    local i = math.floor(u) + 1
    local h = 1 - y
    local lit = math.clamp((s.v[i] - h) * 25, 0.04, 1)
    if p.peaks then lit = math.max(lit, 1 - math.abs(h - s.pk[i]) * 28) end
    local gap = math.clamp((0.5 - math.abs(u - i + 0.5)) * 9, 0.1, 1)
    lit = lit * gap
    local a, b = p.low, p.mid
    local k = h * 2
    if k > 1 then a, b, k = p.mid, p.high, math.min(1, k - 1) end
    return (a.r + (b.r - a.r) * k) * lit, (a.g + (b.g - a.g) * k) * lit, (a.b + (b.b - a.b) * k) * lit
  end,
}
