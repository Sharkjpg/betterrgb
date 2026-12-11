-- New BetterRGB preset. See PRESET_AUTHORING.md for the full specification.
return {
  meta = {
    name = "My Preset",
    category = "Abstract", -- Ambient | Nature | Abstract | Retro | Space | Reactive | Solid | Utility
    tags = { "gradient" },
    author = "you",
    description = "A smooth two-color gradient that drifts across the canvas.",
  },

  controls = {
    { id = "color_a", type = "color", label = "Color A", default = "#00e5ff" },
    { id = "color_b", type = "color", label = "Color B", default = "#7c3aed" },
    { id = "speed", type = "slider", label = "Speed", min = 0, max = 3, step = 0.05, default = 0.5 },
  },

  -- x, y: LED position on the canvas, normalized 0..1 (0,0 = top-left)
  -- t: seconds since the preset started
  -- returns r, g, b in 0..1
  render = function(x, y, t, params, state)
    local k = brgb.wave(x * 0.8 + y * 0.3 - t * params.speed * 0.25)
    return brgb.mix(params.color_a, params.color_b, k)
  end,
}
