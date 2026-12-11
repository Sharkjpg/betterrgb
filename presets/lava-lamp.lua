-- Lava Lamp: soft blobs that merge and separate.
return {
  meta = {
    name = "Lava Lamp",
    category = "Ambient",
    tags = { "lava", "blobs", "warm", "retro", "calm" },
    author = "BetterRGB",
    description = "Metaball blobs drift up and down, melting into each other.",
  },
  controls = {
    { id = "blob", type = "color", label = "Wax", default = "#ff4d1a" },
    { id = "liquid", type = "color", label = "Liquid", default = "#2b0a3d" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 2, step = 0.05, default = 0.4 },
    { id = "size", type = "slider", label = "Blob size", min = 0.5, max = 2, step = 0.05, default = 1 },
  },
  update = function(t, dt, p, s)
    local tt = t * p.speed
    for i = 1, 5 do
      s[i * 2 - 1] = 0.5 + 0.38 * math.sin(tt * (0.3 + i * 0.07) + i * 1.9)
      s[i * 2] = 0.5 + 0.45 * math.sin(tt * (0.21 + i * 0.05) + i * 2.7)
    end
  end,
  render = function(x, y, t, p, s)
    if not s[10] then return brgb.rgb(p.liquid) end
    local f = 0
    local r2 = 0.012 * p.size * p.size
    for i = 1, 5 do
      local dx, dy = (x - s[i * 2 - 1]) * 1.6, y - s[i * 2]
      f = f + r2 / (dx * dx + dy * dy + 0.0005)
    end
    local k = brgb.smoothstep(0.8, 1.3, f)
    local rim = brgb.smoothstep(0.5, 0.9, f) - k
    local r, g, b = brgb.mix(p.liquid, p.blob, k)
    return r + rim * 0.25, g + rim * 0.08, b
  end,
}
