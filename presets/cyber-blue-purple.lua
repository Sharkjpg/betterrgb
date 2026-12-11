-- Cool Blue / Purple Cyber: diagonal neon bands with a scanning highlight.
return {
  meta = {
    name = "Cyber Blue/Purple",
    category = "Ambient",
    tags = { "cyber", "neon", "blue", "purple", "calm" },
    author = "BetterRGB",
    description = "Diagonal cyan and violet bands drift across the rig while a soft scan line sweeps through.",
  },
  controls = {
    { id = "color_a", type = "color", label = "Cyan", default = "#00d9ff" },
    { id = "color_b", type = "color", label = "Violet", default = "#7b2cff" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 2, step = 0.05, default = 0.35 },
    { id = "bands", type = "slider", label = "Band width", min = 0.3, max = 3, step = 0.1, default = 1.2 },
    { id = "scan", type = "toggle", label = "Scan line", default = true },
  },
  render = function(x, y, t, p, state)
    local k = brgb.wave((x * 0.7 + y * 0.45) / p.bands - t * p.speed * 0.2)
    k = brgb.smoothstep(0.1, 0.9, k)
    local r, g, b = brgb.mix(p.color_a, p.color_b, k)
    if p.scan then
      local d = math.abs(brgb.fract(x - t * p.speed * 0.12 - y * 0.25) - 0.5) * 2
      local s = math.max(0, 1 - d * 9) * 0.55
      r, g, b = r + s * 0.6, g + s * 0.8, b + s
    end
    return r, g, b
  end,
}
