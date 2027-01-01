-- Disco Floor: light-up dance floor tiles that change color on the beat.
local MAX = 16 * 10 -- most tiles the controls allow

return {
  meta = {
    name = "Disco Floor",
    category = "Retro",
    tags = { "disco", "party", "grid", "colorful", "70s", "retro" },
    author = "BetterRGB",
    description = "Dance floor tiles fade to new colors on every beat.",
  },
  controls = {
    { id = "tiles", type = "slider", label = "Tiles across", min = 3, max = 16, step = 1, default = 8 },
    { id = "bpm", type = "slider", label = "Beats per minute", min = 10, max = 120, step = 1, default = 50 },
    { id = "fade", type = "slider", label = "Fade", min = 0.1, max = 1, step = 0.05, default = 0.5 },
    { id = "lit", type = "slider", label = "Lit tiles", min = 0.1, max = 1, step = 0.05, default = 0.65 },
    { id = "sat", type = "slider", label = "Saturation", min = 0, max = 1, step = 0.05, default = 0.9 },
  },
  init = function(p)
    local s = { ph = 0, beat = -1, tiles = 0, rows = 1, from = {}, to = {}, now = {} }
    -- Three numbers (r, g, b) per tile: last beat, this beat and the blend of both.
    for i = 1, MAX * 3 do s.from[i], s.to[i], s.now[i] = 0, 0, 0 end
    return s
  end,
  update = function(t, dt, p, s)
    s.ph = (s.ph + dt * p.bpm / 60) % 4096
    s.tiles = p.tiles
    s.rows = math.max(2, math.floor(p.tiles * 0.6 + 0.5))
    local from, to, now = s.from, s.to, s.now
    local beat = math.floor(s.ph)
    if beat ~= s.beat then
      s.beat = beat
      for i = 1, MAX * 3, 3 do
        from[i], from[i + 1], from[i + 2] = to[i], to[i + 1], to[i + 2]
        local v = math.random() < p.lit and 1 or 0.07
        to[i], to[i + 1], to[i + 2] = brgb.hsv(math.random(0, 6) / 7, p.sat, v)
      end
    end
    local k = brgb.smoothstep(0, p.fade, s.ph - beat)
    for i = 1, math.ceil(s.tiles) * s.rows * 3 do
      now[i] = from[i] + (to[i] - from[i]) * k
    end
  end,
  render = function(x, y, t, p, s)
    local cols, rows = s.tiles, s.rows
    local u, v = math.clamp(x, 0, 0.9999) * cols, math.clamp(y, 0, 0.9999) * rows
    local cx, cy = math.floor(u), math.floor(v)
    local i = (cx + cy * math.ceil(cols)) * 3
    -- Dark joints between tiles and a slightly brighter middle.
    local dx, dy = math.abs(u - cx - 0.5), math.abs(v - cy - 0.5)
    local e = math.clamp((0.5 - math.max(dx, dy)) * 12, 0.1, 1) * (1 - (dx * dx + dy * dy) * 0.7)
    local now = s.now
    return now[i + 1] * e, now[i + 2] * e, now[i + 3] * e
  end,
}
