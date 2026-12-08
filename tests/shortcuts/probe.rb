# RGSS1 probe for the per-game keyboard shortcuts (`docs/shortcuts.md`).
#
# It reads one keyboard key the RGSS bindings do not use — D (USB HID scancode
# 7) — through both public paths (`Input.raw_key_states` and
# `Input.pressex?(:D)`), and the pad's own A button, which a shortcut may take
# over. Every edge is one line, so a test can tell a press, a hold and a
# release apart from the emulator's log:
#
#   SHORTCUT: D raw=down pressex=down
#   SHORTCUT: D held 10 frames
#   SHORTCUT: pad_a down
#   SHORTCUT: tick 200 D=down
#   SHORTCUT: DONE 1600 frames
#
# It never guesses what a game would do with D: it reports the key the engine
# delivers, which is the whole of what a shortcut promises.

D_SCANCODE = 7 # the keyboard's D, a USB HID usage id
PAD_A = 0     # the engine's controller numbering: A
FRAMES = 1600 # about 40 s at the RGSS1 frame rate

def edge(kind, value)
  System.puts("SHORTCUT: #{kind} #{value ? 'down' : 'up'}")
end

begin
  Graphics.frame_rate = 40 if Graphics.respond_to?(:frame_rate=)
  System.puts("SHORTCUT: probe started")

  # No edge before the first sample: `nil != false` would log a spurious
  # "raw=up" (and `pad_a up`) on the probe's first frame, which a count of one
  # press would then see twice.
  last_raw = false
  last_ex = false
  last_pad = false
  held = 0
  frames = 0

  FRAMES.times do
    Graphics.update
    Input.update

    raw = Input.raw_key_states[D_SCANCODE] ? true : false
    ex = Input.pressex?(:D) ? true : false
    if raw != last_raw || ex != last_ex
      System.puts(
        "SHORTCUT: D raw=#{raw ? 'down' : 'up'} pressex=#{ex ? 'down' : 'up'}"
      )
      last_raw = raw
      last_ex = ex
    end

    held = raw ? held + 1 : 0
    System.puts("SHORTCUT: D held #{held} frames") if held == 10

    pad = Input::Controller.pressex?(PAD_A) ? true : false
    if pad != last_pad
      edge('pad_a', pad)
      last_pad = pad
    end

    frames += 1
    System.puts("SHORTCUT: tick #{frames} D=#{raw ? 'down' : 'up'}") if (frames % 200).zero?
  end

  System.puts("SHORTCUT: DONE #{frames} frames")
rescue Exception => error
  System.puts("SHORTCUT: FAIL #{error.class}: #{error.message}")
end
