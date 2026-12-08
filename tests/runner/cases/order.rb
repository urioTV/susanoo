# sentinel: RUNNER: end order
# Many sections, ids out of order, arbitrary names: the runner walks the array
# in array order (`for i in 0..scriptCount`, rb_ary_entry(scriptArray, i)), not
# in id order, and each runs as "<index>:<name>", the index in the array.
#
# Facts recorded here, all read back from a script:
#   order.self     what `self` is inside a section (rgss1: topSelf = Qnil)
#   order.file     __FILE__ = "%03ld:%s" % [index, name] (useScriptNames, the
#                  default), so the array index, not the section's own id
#   order.line     __LINE__: line numbers count inside the section's own source
#   order.scripts  $RGSS_SCRIPTS: the same array Marshal.load returned, its size
#   order.sizes    every entry has its [3] filled in by then
#   order.ids      [0] untouched: the ids are still 7, 3, 1, 5
#   order.firsts   [3] is exactly the section's source text
#   order.methods  a method defined by an earlier section is visible in a later
#                  one (RPG Maker XP games are written against that)
CASE = {
  "sections" => [
    [7, "First", <<~'RUBY'],
      # First
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      def same(label, got, want)
        show(label, got)
        System.puts("RUNNER: FAIL #{label} want #{want.inspect}") unless got == want
      end
      show("order.self", self)
      show("order.self_class", self.class.to_s)
      show("order.file", __FILE__)
      show("order.line", __LINE__)
      show("order.scripts", [$RGSS_SCRIPTS.class.to_s, $RGSS_SCRIPTS.size])
      show("order.sizes", $RGSS_SCRIPTS.map { |s| s.size })
      show("order.ids", $RGSS_SCRIPTS.map { |s| s[0] })
      show("order.names", $RGSS_SCRIPTS.map { |s| s[1] })
      show("order.firsts", $RGSS_SCRIPTS.map { |s| s[3].lines.first.chomp })
      same("order.method_seen_later", defined?(show).to_s, "method")
    RUBY
    [3, "Second", <<~'RUBY'],
      # Second
      show("order.second", [__FILE__, __LINE__])
    RUBY
    [1, "Third Name", <<~'RUBY'],
      # Third Name
      show("order.third", [__FILE__, __LINE__])
    RUBY
    [5, "Fourth", <<~'RUBY']
      # Fourth
      show("order.fourth", [__FILE__, __LINE__])
      show("order.end_scripts", $RGSS_SCRIPTS.map { |s| s[0] })
      System.puts("RUNNER: end order")
    RUBY
  ]
}
