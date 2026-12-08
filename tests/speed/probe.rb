# RGSS1 probe for fast-forward's pace (`docs/gamepad.md`, "Fast-forward").
#
# It walks, forever, the way Infinite Fusion's `Game_Character#update_move`
# walks: a fixed number of quarter-pixels per *frame* (`move_speed_real` is
# 12.8 at `Graphics.frame_rate` 40, and a tile is 128 quarter-pixels). Nothing
# in the loop is paced by the probe itself — the only clock in it is
# `Graphics.update` — so what the log shows is the engine's tick, not a timer
# the probe brought with it.
#
# Two more counters move by `Graphics.delta`, one per unit convention, because
# the two cannot both be right and the log says which one the engine answers:
#
#   * `mu`  — the game's own `delta_s` (`Graphics.delta / 1_000_000`, the
#            microseconds `mkxp-z`'s `Graphics::getDelta` answers),
#   * `sec` — the same value read as seconds.
#
# Three clocks appear in a line, and the differences between them are the point:
#
#   * `now` — `Time.now`, Ruby's own: the *host's* real clock, which
#            fast-forward must not touch (saves, network, logs, the RTC),
#   * `up`  — `System.uptime`, the game's clock: seconds of game, so at 3x it
#            runs three times faster than `now`,
#   * `d`   — `Graphics.delta`, the same clock in microseconds: one frame.
#
# `fps` is `Graphics.average_frame_rate`, which samples *presented* frames, so
# `fc` against `fps` apart tells a skipped presentation from a skipped step of
# the game.
#
#   SPEED: start rate=40 fc=0 now=1795000000.000 up=0.000
#   SPEED: tick fc=100 now=1795000002.500 up=2.500 step=1280.0 tiles=10.000 mu=0.002500 sec=2500.000 fps=40.0 d=25000.000000 taps=0
#   SPEED: FAIL <class>: <message>

LOG_EVERY = 25                 # a line every 25 frames: 0.625 s at 40 fps
STEP = 12.8                    # Infinite Fusion's move_speed_real at 40 fps
QUARTER_PIXELS_PER_TILE = 128.0

def log(text)
  System.puts("SPEED: #{text}")
end

def fixed(value, digits = 3)
  format("%.#{digits}f", value)
end

begin
  Graphics.frame_rate = 40 if Graphics.respond_to?(:frame_rate=)

  log("start rate=#{Graphics.frame_rate} fc=#{Graphics.frame_count} " \
      "now=#{fixed(Time.now.to_f)} up=#{fixed(System.uptime)}")

  step = 0.0
  mu = 0.0
  sec = 0.0
  taps = 0
  frames = 0

  loop do
    Graphics.update
    Input.update

    # One frame of the walk, held right for the whole run: the fixture is the
    # direction, so a frame rate that rises without the game advancing shows
    # up as a flat `step`.
    frames += 1
    step += STEP
    taps += 1 if Input.trigger?(Input::RIGHT)

    delta = Graphics.delta.to_f
    mu += 60.0 * (delta / 1_000_000.0)
    sec += 60.0 * delta

    next if frames % LOG_EVERY != 0

    log("tick fc=#{Graphics.frame_count} now=#{fixed(Time.now.to_f)} " \
        "up=#{fixed(System.uptime)} step=#{fixed(step)} " \
        "tiles=#{fixed(step / QUARTER_PIXELS_PER_TILE)} " \
        "mu=#{fixed(mu, 6)} sec=#{fixed(sec, 3)} " \
        "fps=#{fixed(Graphics.average_frame_rate)} d=#{fixed(delta, 6)} " \
        "taps=#{taps}")
  end
rescue Exception => error
  # The engine's reset is not a `StandardError` (it descends from `Exception`
  # so a script's `rescue` cannot eat it by accident): swallowing it would end
  # the game where the engine means to restart the scripts. `RGSS3` renamed the
  # class, hence the two names.
  raise if %w[Reset RGSSReset].include?(error.class.to_s)

  log("FAIL #{error.class}: #{error.message}")
end
