-- Ice Crystals: cold blue light with frost glinting here and there.
return {
  meta = {
    name = "Ice Crystals",
    category = "Nature",
    tags = { "ice", "frost", "sparkle", "blue", "white", "winter" },
    author = "BetterRGB",
    description = "Icy blue tones with crisp white glints that sparkle at random.",
  },
  controls = {
    { id = "ice", type = "color", label = "Ice", default = "#0a4bd6" },
    { id = "frost", type = "color", label = "Frost", default = "#bff4ff" },
    { id = "sparkle", type = "slider", label = "Sparkle rate", min = 0.1, max = 5, step = 0.1, default = 1.5 },
    { id = "amount", type = "slider", label = "Sparkle amount", min = 0, max = 1, step = 0.05, default = 0.5 },
  },
  render = function(x, y, t, p, s)
    local n = 0.6 + 0.4 * brgb.noise(x * 3, y * 3, t * 0.1)
    local r, g, b = brgb.mix(p.ice, p.frost, n * 0.35)
    local h = brgb.hash(x * 1000, y * 1000)
    local sp = math.sin(t * p.sparkle * (0.7 + h) + h * 97)
    local k = 0
    if sp > 0 then k = sp ^ 24 * p.amount * 1.5 end
    return r * n + p.frost.r * k, g * n + p.frost.g * k, b * n + p.frost.b * k
  end,
}
