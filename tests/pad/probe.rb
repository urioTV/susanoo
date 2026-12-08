# RGSS1 probe for the physical-pad regression (`tests/pad/check.sh`).
#
# Its whole job is to keep a real game running while the pad is driven from
# outside, and to make the game's own progress visible in the log:
#
#   PAD: start fc=0
#   PAD: tick fc=60 uptime=1.501 inputs=0
#   PAD: DONE 4800 frames inputs=3
#
# `inputs` counts the game's own button edges (the RGSS keys a pad's D-pad and
# buttons are bound to, `Input.trigger?`): what the game received, not what the
# pad sent. A pad press that the pause keeps from the game leaves it unchanged.
#
# The pad's buttons and stick are the engine's own (`pad_source.rs` logs
# `pad: button 11 down`, `pad: the left stick went past its deadzone ...`), so
# the game only has to be alive and ticking: a probe that read `Input` would
# pin the RGSS bindings as well, which is not what this check is about.

TICK = 30      # a tick every 30 frames: 0.75 s at 40 fps
FRAMES = 4800  # about two minutes at 40 fps, enough for every scenario

def log(text)
  System.puts("PAD: #{text}")
end

# The RGSS1 keys the pad's directions and buttons are bound to (the engine's
# defaults): the D-pad and A, B, C. Looked up by name so a missing one is skipped.
KEYS = %i[DOWN LEFT RIGHT UP A B C].filter_map do |name|
  Input.const_get(name) if Input.const_defined?(name)
end
inputs = 0

log("start fc=#{Graphics.frame_count}")

start = Graphics.frame_count
loop do
  Graphics.update
  Input.update
  KEYS.each { |key| inputs += 1 if Input.trigger?(key) }
  fc = Graphics.frame_count
  log(format("tick fc=%d uptime=%.3f inputs=%d", fc, System.uptime, inputs)) if (fc % TICK).zero?
  break if fc - start >= FRAMES
end

log("DONE #{Graphics.frame_count} frames inputs=#{inputs}")
