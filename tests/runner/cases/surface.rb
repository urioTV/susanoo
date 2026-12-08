# sentinel: RUNNER: end surface
# The shape of $RGSS_SCRIPTS as a script sees it: one entry per section, and the
# runner writes the decoded source into element [3] of the very entry
# Marshal.load returned (rb_ary_store), leaving [0], [1], [2] and any tail alone.
#
# Facts recorded here:
#   surface.classes     every entry is an Array; the last one has five elements
#                       (its tail survived the runner)
#   surface.ids/names   [0] and [1] untouched (42, 1, 5, 9 / Alpha, Beta, ...)
#   surface.encodings   every string the runner did not write is UTF-8, because
#                       the engine's Marshal.load is mkxp's own: it associates
#                       ASCII-8BIT strings with UTF-8 while loading (force_utf8,
#                       filesystem.rs). The fixture writes them binary, so this
#                       line proves the override ran; [3] is UTF-8 because the
#                       runner builds it with rb_utf8_str_new_cstr.
#   surface.decoded     [3] is the decoded source, first line: "# Alpha" ...
#   surface.inflate     [2] inflates to exactly [3]
#   surface.frozen      the array and its entries are not frozen (a frozen one
#                       would make rb_ary_store raise through the C++ frame)
#   surface.tail        the fifth element survived; [3] did not stay "stale"
CASE = {
  "sections" => [
    [42, "Alpha", <<~'RUBY'],
      # Alpha
      require "zlib"
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      show("surface.classes", $RGSS_SCRIPTS.map { |s| [s.class.to_s, s.size] })
      show("surface.ids", $RGSS_SCRIPTS.map { |s| s[0] })
      show("surface.names", $RGSS_SCRIPTS.map { |s| s[1] })
      show("surface.encodings", $RGSS_SCRIPTS.map { |s| [s[1].encoding.to_s, s[2].encoding.to_s, s[3].encoding.to_s] })
      show("surface.decoded", $RGSS_SCRIPTS.map { |s| s[3].lines.first.chomp })
      show("surface.inflate", $RGSS_SCRIPTS.map { |s| Zlib::Inflate.inflate(s[2]) == s[3] })
      show("surface.frozen", [$RGSS_SCRIPTS.frozen?, $RGSS_SCRIPTS.map { |s| [s.frozen?, s[2].frozen?, s[3].frozen?] }])
      show("surface.tail", [$RGSS_SCRIPTS.last[4], $RGSS_SCRIPTS.last[3].lines.first.chomp])
      System.puts("RUNNER: end surface")
    RUBY
    [1, "Beta", "# Beta\n"],
    [5, "Gamma", "# Gamma\n"]
  ],
  # A five-element entry, as some games ship: [3] is a stale placeholder and [4]
  # is the section's own extra field. The runner overwrites [3] and keeps [4].
  "entries" => [[9, "Delta", Zlib::Deflate.deflate("# Delta\n"), "stale", "extra"]]
}
