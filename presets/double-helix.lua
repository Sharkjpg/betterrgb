-- Double Helix: two strands twisting around each other, joined by rungs.
return {
  meta = {
    name = "Double Helix",
    category = "Abstract",
    tags = { "dna", "helix", "sci-fi", "neon", "waves" },
    author = "BetterRGB",
    description = "Two glowing strands of DNA twist around each other, joined by faint rungs.",
  },
  controls = {
    { id = "a", type = "color", label = "Strand A", default = "#00e5ff" },
    { id = "b", type = "color", label = "Strand B", default = "#ff2d95" },
    { id = "twists", type = "slider", label = "Twists", min = 0.5, max = 5, step = 0.1, default = 1.8 },
    { id = "width", type = "slider", label = "Strand width", min = 0.03, max = 0.2, step = 0.01, default = 0.08 },
    { id = "rungs", type = "toggle", label = "Rungs", default = true },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
  },
  init = function(p)
    return { ph = 0 }
  end,
  update = function(t, dt, p, s)
    s.ph = s.ph + dt * p.speed
  end,
  render = function(x, y, t, p, s)
    local ang = x * p.twists * brgb.TAU - s.ph * 1.5
    local off, depth = math.sin(ang) * 0.34, math.cos(ang)
    local v, w = y - 0.5, 1 / p.width
    local da, db = (v - off) * w, (v + off) * w
    -- The strand in front is brighter than the one behind it.
    local ka = math.exp(-da * da) * (0.65 + 0.35 * depth)
    local kb = math.exp(-db * db) * (0.65 - 0.35 * depth)
    local a, b = p.a, p.b
    local r, g, bl = a.r * ka + b.r * kb, a.g * ka + b.g * kb, a.b * ka + b.b * kb
    if p.rungs and math.abs(v) < math.abs(off) then
      local m = brgb.tri(x * p.twists * 7 - s.ph * 1.5 * 7 / brgb.TAU)
      local k = m * m * m * 0.3
      local q = math.clamp(0.5 + 0.5 * v / off, 0, 1)
      r, g, bl = r + brgb.lerp(b.r, a.r, q) * k, g + brgb.lerp(b.g, a.g, q) * k, bl + brgb.lerp(b.b, a.b, q) * k
    end
    return r, g, bl + 0.02
  end,
}
