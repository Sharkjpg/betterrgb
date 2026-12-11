-- Starfield: twinkling stars over deep space, optional warp streaks.
return {
  meta = {
    name = "Starfield",
    category = "Space",
    tags = { "stars", "space", "twinkle", "night", "warp" },
    author = "BetterRGB",
    description = "Scattered stars twinkle against a deep blue sky; warp mode streaks them outward.",
  },
  controls = {
    { id = "sky", type = "color", label = "Sky", default = "#030616" },
    { id = "star", type = "color", label = "Star tint", default = "#cfe3ff" },
    { id = "density", type = "slider", label = "Star density", min = 0.05, max = 0.8, step = 0.01, default = 0.3 },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 1 },
    { id = "warp", type = "toggle", label = "Warp speed", default = false },
  },
  render = function(x, y, t, p, state)
    local r, g, b = brgb.rgb(p.sky)
    local k = 0
    if p.warp then
      local dx, dy = x - 0.5, y - 0.5
      local a = math.atan2(dy, dx)
      local lane = math.floor((a / brgb.TAU + 0.5) * 48)
      local rr = math.sqrt(dx * dx + dy * dy)
      local f = brgb.fract(rr * 1.6 - t * p.speed * 0.7 * (0.6 + brgb.hash(lane)) + brgb.hash(lane, 2))
      if brgb.hash(lane, 5) < p.density + 0.2 then k = brgb.smoothstep(0.75, 1, f) * brgb.clamp(rr * 3) end
    else
      local h = brgb.hash(math.floor(x * 97), math.floor(y * 61))
      if h < p.density then
        local tw = 0.5 + 0.5 * math.sin(t * p.speed * (1.5 + h * 9) + h * 60)
        k = tw ^ 3 * (0.4 + 0.6 * brgb.hash(h, 3))
      end
    end
    return r + p.star.r * k, g + p.star.g * k, b + p.star.b * k
  end,
}
