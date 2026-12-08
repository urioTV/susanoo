# sentinel: RUNNER: end reset
# A section raises Reset: the runner starts the whole list again from index 0
# (`while (true)` around the section loop), after processReset ran
# "Audio.__reset__; Graphics.__reset__;". Only the exact class Reset is caught
# (rb_obj_class(exc) != exc[Reset]), and the loop repeats for as long as $! is
# that Reset - a pass that raises nothing does not clear it, so the game keeps
# restarting. The case therefore ends with `exit`: a SystemExit is the one
# exception that leaves the loop.
#
# Facts recorded here:
#   reset.preload       the configured preload script runs once, before section
#                       0, and not again after the reset
#   reset.pass          the section really runs again, from index 0
#   reset.graphics      what the host's Graphics.reset() leaves behind, and the
#                       frame clock it does not touch
#   reset.same_scripts  $RGSS_SCRIPTS is the same array object across a reset:
#                       the sources are decoded once, not once per pass
#   reset.set           values written before the reset are forgotten by it
#   reset.errinfo       $! inside a pass: the Reset object from the pass before
#   reset.classes       Reset's superclass, and that RGSS1 has no RGSSReset
CASE = {
  "mkxp" => %({ "preloadScript": ["scripts/preload.rb"] }),
  "files" => {
    "scripts/preload.rb" => <<~'RUBY'
      $preloads = ($preloads || 0) + 1
      System.puts("RUNNER: reset.preload #{$preloads}")
    RUBY
  },
  "sections" => [
    [1, "Setup", <<~'RUBY'],
      # Setup
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      $pass = ($pass || 0) + 1
      $first ||= $RGSS_SCRIPTS
      show("reset.pass", $pass)
      show("reset.graphics", [Graphics.brightness, Graphics.frame_rate, Graphics.frame_count.class.to_s])
      show("reset.same_scripts", $first.equal?($RGSS_SCRIPTS))
      Graphics.brightness = 100
      Graphics.frame_rate = 60
      show("reset.set", [Graphics.brightness, Graphics.frame_rate])
    RUBY
    [2, "Raise", <<~'RUBY'],
      # Raise
      show("reset.tick", $pass)
      show("reset.errinfo", $!.class.to_s)
      raise Reset if $pass == 1
      show("reset.after", $pass)
    RUBY
    [3, "End", <<~'RUBY']
      # End
      show("reset.end", $pass)
      show("reset.classes", [Reset.superclass.to_s, defined?(RGSSReset).inspect])
      System.puts("RUNNER: end reset")
      exit if $pass >= 3
    RUBY
  ]
}
