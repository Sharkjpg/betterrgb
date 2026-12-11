-- Classic demoscene plasma: overlapping sine fields mapped through a color palette.
local PALETTES = {
  Neon = { { 0.5, 0.5, 0.5 }, { 0.5, 0.5, 0.5 }, { 1, 1, 1 }, { 0.0, 0.33, 0.67 } },
  Toxic = { { 0.4, 0.6, 0.3 }, { 0.5, 0.4, 0.4 }, { 1, 1, 0.5 }, { 0.6, 0.2, 0.25 } },
  Candy = { { 0.75, 0.4, 0.75 }, { 0.25, 0.4, 0.25 }, { 1, 1, 1 }, { 0.0, 0.25, 0.5 } },
  Ice = { { 0.3, 0.6, 0.85 }, { 0.3, 0.35, 0.2 }, { 1, 1, 1 }, { 0.5, 0.55, 0.6 } },
}
return {
  meta = {
    name = "Plasma",
    category = "Abstract",
    tags = { "plasma", "colorful", "retro", "demoscene" },
    author = "BetterRGB",
    description = "Flowing interference of sine waves, mapped through a selectable palette.",
  },
  controls = {
    { id = "palette", type = "dropdown", label = "Palette", options = { "Neon", "Toxic", "Candy", "Ice" }, default = "Neon" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.8 },
    { id = "scale", type = "slider", label = "Scale", min = 0.5, max = 6, step = 0.1, default = 2.5 },
  },
  render = function(x, y, t, p, state)
    local s, tt = p.scale, t * p.speed
    local v = math.sin(x * s * 4 + tt)
      + math.sin((y * s * 3 + tt) * 0.9)
      + math.sin((x * s * 2 + y * s * 3 + tt * 1.3) * 0.7)
    local cx, cy = x - 0.5 + 0.3 * math.sin(tt * 0.4), y - 0.5 + 0.3 * math.cos(tt * 0.3)
    v = v + math.sin(math.sqrt(cx * cx + cy * cy) * s * 6 - tt)
    local pal = PALETTES[p.palette] or PALETTES.Neon
    return brgb.palette(v * 0.125 + 0.5, pal[1], pal[2], pal[3], pal[4])
  end,
}
