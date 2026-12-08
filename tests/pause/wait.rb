# RGSS1 probe for the pause inside `Graphics.wait` (`wait.rb`).
#
# `Graphics.wait(n)` is the other frame boundary a game can stop at: it draws n
# frames without running a script's own loop. A pause has to hold inside it too,
# or the wait would keep drawing the frozen picture while the frame counter ran.
#
#   WAIT: start fc=0
#   WAIT: wait 40 fc=40 bgm=1.000 uptime=1.000
#   WAIT: DONE 400 frames
#
# Nothing else runs in the loop, so a frame that moved while the menu was up is
# a frame `Graphics.wait` took when it should have been parked.

ROUNDS = 10
FRAMES = 40

def log(text)
  System.puts("WAIT: #{text}")
end

def fixed(value)
  format("%.3f", value)
end

begin
  Graphics.frame_rate = 40 if Graphics.respond_to?(:frame_rate=)
  log("start fc=#{Graphics.frame_count}")
  Audio.bgm_play("Audio/BGM/pause", 80, 100)

  sprite = Sprite.new
  sprite.bitmap = Bitmap.new(640, 480)
  sprite.bitmap.fill_rect(0, 0, 640, 480, Color.new(16, 18, 32))

  ROUNDS.times do |round|
    Graphics.wait(FRAMES)
    log(
      "wait #{(round + 1) * FRAMES} fc=#{Graphics.frame_count} " \
      "bgm=#{fixed(Audio.bgm_pos)} uptime=#{fixed(System.uptime)}"
    )
  end

  log("DONE #{ROUNDS * FRAMES} frames")
rescue Exception => error
  log("FAIL #{error.class}: #{error.message}")
end
