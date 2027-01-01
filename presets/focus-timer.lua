-- Focus Timer: a progress bar for work sessions and breaks.
return {
  meta = {
    name = "Focus Timer",
    category = "Utility",
    tags = { "timer", "focus", "productivity", "utility", "minimal" },
    author = "BetterRGB",
    description = "The lights fill up during a work session and drain during the break. Double-click to restart.",
  },
  controls = {
    { id = "work", type = "slider", label = "Work (minutes)", min = 1, max = 90, step = 1, default = 25 },
    { id = "rest", type = "slider", label = "Break (minutes)", min = 1, max = 30, step = 1, default = 5 },
    { id = "work_color", type = "color", label = "Work color", default = "#ff5a36" },
    { id = "rest_color", type = "color", label = "Break color", default = "#25d695" },
    { id = "idle", type = "slider", label = "Unfilled brightness", min = 0, max = 0.5, step = 0.01, default = 0.08 },
    { id = "axis", type = "dropdown", label = "Fill direction", options = { "Left to right", "Bottom to top" }, default = "Left to right" },
  },
  init = function(p)
    return { t0 = 0, level = 0, r = 0, g = 0, b = 0, up = false, glow = 0 }
  end,
  trigger = function(x, y, t, p, s)
    s.t0 = t
  end,
  update = function(t, dt, p, s)
    local work, rest = p.work * 60, p.rest * 60
    local at = (t - s.t0) % (work + rest)
    local c = p.work_color
    if at < work then
      s.level = at / work
    else
      c = p.rest_color
      s.level = 1 - (at - work) / rest
    end
    s.r, s.g, s.b = c.r, c.g, c.b
    s.up = p.axis == "Bottom to top"
    s.glow = 0.12 + 0.12 * math.sin(t * 2)
  end,
  render = function(x, y, t, p, s)
    local u = s.up and 1 - y or x
    local k = math.max(p.idle, math.clamp((s.level - u) * 30 + 0.5, 0, 1) * 0.8)
    -- A softly breathing edge shows where the bar is now.
    local d = (u - s.level) * 18
    k = k + s.glow * math.exp(-d * d)
    return s.r * k, s.g * k, s.b * k
  end,
}
