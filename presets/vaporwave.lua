-- Vaporwave: pastel pink and teal with a slow VHS shimmer.
return {
  meta = {
    name = "Vaporwave",
    category = "Retro",
    tags = { "vaporwave", "pastel", "pink", "teal", "aesthetic" },
    author = "BetterRGB",
    description = "A dreamy pink-to-teal gradient with drifting scan lines.",
  },
  controls = {
    { id = "pink", type = "color", label = "Pink", default = "#ff71ce" },
    { id = "teal", type = "color", label = "Teal", default = "#01cdfe" },
    { id = "lilac", type = "color", label = "Lilac", default = "#b967ff" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 2, step = 0.05, default = 0.3 },
  },
  render = function(x, y, t, p, s)
    local k = brgb.fract(x * 0.6 - y * 0.4 + t * p.speed * 0.1)
    local r, g, b
    if k < 0.33 then
      r, g, b = brgb.mix(p.pink, p.lilac, k * 3)
    elseif k < 0.66 then
      r, g, b = brgb.mix(p.lilac, p.teal, (k - 0.33) * 3)
    else
      r, g, b = brgb.mix(p.teal, p.pink, (k - 0.66) * 2.94)
    end
    local scan = 0.85 + 0.15 * math.sin(y * 60 - t * p.speed * 6)
    return r * scan, g * scan, b * scan
  end,
}
