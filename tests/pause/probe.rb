# RGSS1 probe for the pause (`docs/android.md`, "Pause menu").
#
# Its whole job is to make the game's own progress visible from the emulator's
# log, so a pause can be judged from outside:
#
#   PAUSE: start fc=0
#   PAUSE: tick fc=120 bgm=1.234 uptime=3.001 taps=0
#   PAUSE: DONE 3600 frames taps=1
#
# `Graphics.frame_count`, `Audio.bgm_pos` and `System.uptime` are the three
# things the pause promises to stop, and `taps` is the input promise: a key
# pressed while the menu is up must not become a game input, now or later.
# The key it counts is Shift (`Input::A`), the one the check presses: the pause
# menu answers no row with it, so a press that reached the game would show.
#
# The loop has no `Graphics.wait` in it on purpose: `Graphics.update` is the
# boundary the pause has to stop at, and a probe that ran its own clock could
# hide a frame that was taken anyway. `Graphics.wait` has a probe of its own
# (`wait.rb`, which `make.sh` builds into a second game).

TICK = 15      # a tick every 15 frames: 0.375 s at 40 fps
FRAMES = 3600  # about 90 s at 40 fps, so a scenario has time to act

def log(text)
  System.puts("PAUSE: #{text}")
end

def fixed(value)
  format("%.3f", value)
end

begin
  Graphics.frame_rate = 40 if Graphics.respond_to?(:frame_rate=)
  log("start fc=#{Graphics.frame_count}")
  Audio.bgm_play("Audio/BGM/pause", 80, 100)

  # A picture, so the frames the pause re-presents are the game's own: a plain
  # white field with the counter on it, redrawn only when the count moves.
  sprite = Sprite.new
  sprite.bitmap = Bitmap.new(640, 480)
  sprite.bitmap.fill_rect(0, 0, 640, 480, Color.new(16, 18, 32))
  sprite.bitmap.font.size = 48
  sprite.bitmap.font.color = Color.new(232, 230, 217)
  drawn = -1

  taps = 0
  last_pos = 0.0

  FRAMES.times do |frame|
    Graphics.update
    Input.update

    # `Input::A` (Shift), not `:A`: a Symbol is looked up in the button hash
    # only from RGSS3 on (`button_of`), so an RGSS1 probe must use the constant.
    taps += 1 if Input.trigger?(Input::A)
    pos = Audio.bgm_pos
    moved = (pos - last_pos).abs > 1e-6
    last_pos = pos

    if frame % TICK == 0
      log(
        "tick fc=#{Graphics.frame_count} bgm=#{fixed(pos)} " \
        "uptime=#{fixed(System.uptime)} taps=#{taps} " \
        "bgm_moved=#{moved ? 1 : 0}"
      )
    end

    if drawn != Graphics.frame_count
      drawn = Graphics.frame_count
      sprite.bitmap.fill_rect(0, 0, 640, 480, Color.new(16, 18, 32))
      sprite.bitmap.draw_text(20, 20, 600, 60, "fc #{drawn}")
      sprite.bitmap.draw_text(20, 90, 600, 60, "bgm #{fixed(pos)}")
    end
  end

  log("DONE #{FRAMES} frames taps=#{taps}")
rescue Exception => error
  log("FAIL #{error.class}: #{error.message}")
end
