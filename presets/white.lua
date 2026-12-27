-- White: one still white, chosen by color temperature from warm to cool.
-- Holds the preset's library metadata, its two controls and the Kelvin-to-RGB conversion.
return {
  -- Group White with the other still effects in the preset library.
  meta = {
    name = "White",
    category = "Solid",
    tags = { "static", "white", "color temperature" },
    author = "BetterRGB",
    description = "A single natural white, set by color temperature from warm to cool.",
  },
  -- Temperature picks the tint; brightness dims this preset on top of the global brightness.
  controls = {
    { id = "temperature", type = "slider", label = "Temperature (K)", min = 2000, max = 9000, step = 100, default = 4000 },
    { id = "brightness", type = "slider", label = "Brightness", min = 0.05, max = 1, step = 0.05, default = 1 },
  },
  -- Position and time are unused and there is no `update` hook, so the daemon treats this as static.
  render = function(x, y, t, p, s)
    -- The blackbody curve fit below works in hundreds of Kelvin and yields 0..255 channels.
    local k = p.temperature / 100
    -- Up to 6600 K red is full and green rises logarithmically; above it both fall off as powers.
    local r, g = 255, 0
    if k <= 66 then
      g = 99.4708025861 * math.log(k) - 161.1195681661
    else
      r = 329.698727446 * (k - 60) ^ -0.1332047592
      g = 288.1221695283 * (k - 60) ^ -0.0755148492
    end
    -- Blue is full from 6600 K, absent at 1900 K and below, and logarithmic in between.
    local b = 255
    if k <= 19 then
      b = 0
    elseif k < 66 then
      b = 138.5177312231 * math.log(k - 10) - 305.0447927307
    end
    -- The fit overshoots its range near the ends, so clamp to 0..255 before dimming, then
    -- divide by 255 because the runtime expects 0..1.
    local scale = p.brightness / 255
    return brgb.clamp(r, 0, 255) * scale, brgb.clamp(g, 0, 255) * scale, brgb.clamp(b, 0, 255) * scale
  end,
}
