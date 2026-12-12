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
    -- Fixed 3- and 2-octave fbm, with the same weights as brgb.fbm.
    -- Avoid the per-LED loop and normalization bookkeeping.
    local ax, ay, az = x * 2 + tt * 0.3, y * 2, tt * 0.2
    local bx, by, bz = x * 3 - tt * 0.2, y * 3 + 5, tt * 0.15 + 3
    local n1 = (4 * math.noise(ax, ay, az)
              + 2 * math.noise(ax * 2, ay * 2, az * 2)
              + math.noise(ax * 4, ay * 4, az * 4)) / 7
    local n2 = (2 * math.noise(bx, by, bz)
              + math.noise(bx * 2, by * 2, bz * 2)) / 3
    local dens = math.clamp(n1 * 0.9 + 0.45, 0, 1)
    local blend = math.clamp(n2 + 0.5, 0, 1)
    local a, b = p.gas_a, p.gas_b
    local brightness = dens * dens
    local star = 0
    if p.stars then
      -- Inline the 2D brgb.hash so Luau can use math fastcalls.
      local h = math.sin(math.floor(x * 83) * 127.1 + math.floor(y * 47) * 311.7) * 43758.5453123
      h = h - math.floor(h)
      if h > 0.93 then
        star = 0.6 + 0.4 * math.sin(t * 3 + h * 40)
      end
    end
    return (b.r + (a.r - b.r) * blend) * brightness + star,
           (b.g + (a.g - b.g) * blend) * brightness + star,
           (b.b + (a.b - b.b) * blend) * brightness + star
  end,
}
