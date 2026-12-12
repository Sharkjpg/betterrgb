-- Test Pattern: helps you check device placement in the Canvas Layout editor.
return {
  meta = {
    name = "Test Pattern",
    category = "Utility",
    tags = { "test", "layout", "calibration", "utility" },
    author = "BetterRGB",
    description = "Select to run red, green, blue, then a layout gradient (red increases right, green down). Reselect to replay the RGB check.",
  },
  controls = {
    { id = "mode", type = "dropdown", label = "Pattern", options = { "RGB check + XY", "XY gradient", "Horizontal sweep", "Vertical sweep", "Checkerboard", "White" }, default = "RGB check + XY" },
    { id = "speed", type = "slider", label = "Sweep speed", min = 0.05, max = 1, step = 0.05, default = 0.25 },
  },
  render = function(x, y, t, p, s)
    local m = p.mode
    if m == "RGB check + XY" then
      -- One pass, then a static gradient so unchanged frames can idle.
      if t < 1 then return 1, 0, 0 end
      if t < 2 then return 0, 1, 0 end
      if t < 3 then return 0, 0, 1 end
    elseif m == "Horizontal sweep" then
      local d = math.abs(x - brgb.fract(t * p.speed))
      local k = math.max(0, 1 - d * 25)
      return k, k, k
    elseif m == "Vertical sweep" then
      local d = math.abs(y - brgb.fract(t * p.speed))
      local k = math.max(0, 1 - d * 25)
      return k, k, k
    elseif m == "Checkerboard" then
      local c = (math.floor(x * 8) + math.floor(y * 5)) % 2
      return c, c, c
    elseif m == "White" then
      return 1, 1, 1
    end
    -- red grows to the right, green grows downward
    return x, y, 0.15
  end,
}
