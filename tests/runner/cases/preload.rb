# sentinel: RUNNER: end preload
# The configuration's preloadScript entries run after every section has been
# decoded and before section 0 (runRMXPScripts: the decode loop, then
# conf.preloadScripts, then the section loop), in the order mkxp.json lists
# them, each as a plain eval of the file named there.
#
# Facts recorded here:
#   preload.file      __FILE__ is the path as configured, not resolved
#   preload.scripts   $RGSS_SCRIPTS is already set and complete there
#   preload.decoded   every section's [3] is filled in already: preloads see
#                     decoded sources though no section has run
#   preload.helpers   a method defined by section 0 does not exist yet
#   preload.ran       the order the preloads ran in, as the section sees it
CASE = {
  "mkxp" => %({ "preloadScript": ["scripts/one.rb", "scripts/two.rb"] }),
  "files" => {
    "scripts/one.rb" => <<~'RUBY',
      $ran = ["one"]
      System.puts("RUNNER: preload.file #{__FILE__}")
      System.puts("RUNNER: preload.scripts #{$RGSS_SCRIPTS.size}")
      System.puts("RUNNER: preload.decoded #{$RGSS_SCRIPTS.map { |s| s[3].class.to_s }.uniq.inspect}")
      System.puts("RUNNER: preload.helpers #{(defined?(show) || 'undefined').inspect}")
    RUBY
    "scripts/two.rb" => <<~'RUBY'
      $ran << "two"
      System.puts("RUNNER: preload.two #{__FILE__}")
    RUBY
  },
  "sections" => [
    [1, "After", <<~'RUBY']
      # After
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      show("preload.ran", $ran)
      show("preload.section_file", __FILE__)
      System.puts("RUNNER: end preload")
    RUBY
  ]
}
