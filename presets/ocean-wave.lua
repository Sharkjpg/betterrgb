-- Ocean Wave: layered swells with foam on the crests.
return {
  meta = {
    name = "Ocean Wave",
    category = "Nature",
    tags = { "ocean", "water", "waves", "blue", "teal" },
    author = "BetterRGB",
    description = "Deep blue water with rolling teal swells and white foam on the crests.",
  },
  controls = {
    { id = "deep", type = "color", label = "Deep water", default = "#001a5e" },
    { id = "shallow", type = "color", label = "Shallow water", default = "#00c2c7" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
    { id = "foam", type = "slider", label = "Foam", min = 0, max = 1, step = 0.05, default = 0.5 },
  },
  render = function(x, y, t, p, state)
    local tt = t * p.speed
    local w = 0.5 * math.sin(x * 7 + tt * 1.3)
      + 0.3 * math.sin(x * 13 - tt * 0.9 + 1.7)
      + 0.2 * math.sin(x * 3 + y * 4 + tt * 0.5)
    local surface = 0.45 + w * 0.12
    local depth = brgb.clamp((y - surface) * 2 + 0.5)
    local r, g, b = brgb.mix(p.shallow, p.deep, depth)
    local crest = math.max(0, 1 - math.abs(y - surface) * 18)
    local foam = crest * p.foam * (0.6 + 0.4 * brgb.noise(x * 20, tt))
    return r + foam, g + foam, b + foam
  end,
}
