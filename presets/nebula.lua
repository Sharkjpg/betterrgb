-- Nebula: slow cosmic clouds of magenta and blue with scattered stars.
return {
  meta = {
    name = "Nebula",
    category = "Space",
    tags = { "nebula", "space", "clouds", "purple", "blue" },
    author = "BetterRGB",
    description = "Billowing gas clouds in magenta and blue with a sprinkle of stars.",
  },
  controls = {
    { id = "gas_a", type = "color", label = "Gas A", default = "#ff2bb3" },
    { id = "gas_b", type = "color", label = "Gas B", default = "#1f4dff" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 1, step = 0.01, default = 0.2 },
    { id = "stars", type = "toggle", label = "Stars", default = true },
  },
  render = function(x, y, t, p, s)
    local tt = t * p.speed
    local n1 = brgb.fbm(x * 2 + tt * 0.3, y * 2, tt * 0.2, 3)
    local n2 = brgb.fbm(x * 3 - tt * 0.2, y * 3 + 5, tt * 0.15 + 3, 2)
    local dens = brgb.clamp(n1 * 0.9 + 0.45)
    local r, g, b = brgb.mix(p.gas_b, p.gas_a, brgb.clamp(n2 + 0.5))
    r, g, b = r * dens * dens, g * dens * dens, b * dens * dens
    if p.stars then
      local h = brgb.hash(math.floor(x * 83), math.floor(y * 47))
      if h > 0.93 then
        local k = 0.6 + 0.4 * math.sin(t * 3 + h * 40)
        r, g, b = r + k, g + k, b + k
      end
    end
    return r, g, b
  end,
}
