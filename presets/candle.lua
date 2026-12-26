-- Candle: soft amber candlelight with a slow, uneven flicker and an occasional gentle dip.
-- The preset table the runtime loads: gallery metadata, user controls and the per-frame callbacks.
return {
  meta = {
    name = "Candle",
    category = "Ambient",
    tags = { "candle", "warm", "calm", "flicker", "evening" },
    author = "BetterRGB",
    description = "Calm amber candlelight that wavers softly and now and then dips.",
  },
  controls = {
    { id = "color", type = "color", label = "Color", default = "#ff8a24" },
    { id = "strength", type = "slider", label = "Flicker strength", min = 0, max = 1, step = 0.05, default = 0.5 },
    { id = "speed", type = "slider", label = "Speed", min = 0.1, max = 2, step = 0.05, default = 0.6 },
    { id = "floor", type = "slider", label = "Minimum brightness", min = 0.05, max = 0.9, step = 0.05, default = 0.3 },
  },
  -- phase is the flicker clock in noise units; dip (0..1) is the current depth of the shared dip.
  init = function(p) return { phase = 0, dip = 0 } end,
  -- Advances the flicker clock and computes the dip once per frame for all LEDs.
  update = function(t, dt, p, s)
    -- Adding up dt keeps the light from jumping when the speed changes. math.noise repeats every
    -- 256 units, so wrapping at 1024 is seamless for the 0.25x, 1x and 2x rates used below and
    -- keeps the phase precise after days of running.
    s.phase = (s.phase + dt * p.speed) % 1024
    -- Only the peaks of a slow noise curve pass the threshold, which makes dips rare and soft.
    s.dip = brgb.smoothstep(0.15, 0.6, math.noise(7.3, 2.6, s.phase * 0.25))
  end,
  -- Dims the base color by position-dependent noise plus the shared dip.
  render = function(x, y, t, p, s)
    -- x and y offset the noise, so neighbors waver slightly apart instead of pulsing as one block.
    local n = 0.7 * math.noise(x * 2.5, y * 2.5, s.phase) + 0.3 * math.noise(x * 5, y * 5, s.phase * 2)
    -- drop stays in 0..1: strength 0 gives the steady color, and k never goes below p.floor.
    local drop = p.strength * (0.6 * math.clamp(0.5 + 0.7 * n, 0, 1) + 0.4 * s.dip)
    local k = 1 - (1 - p.floor) * drop
    return p.color.r * k, p.color.g * k, p.color.b * k
  end,
}
