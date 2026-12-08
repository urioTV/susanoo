# sentinel: RUNNER: end names
# The filename a section runs under: "%03ld:%s" % [index, name] when
# useScriptNames is on, which is the default (config_host.rs), so __FILE__,
# backtrace lines and the runner's error message all carry the section's name.
# A name with a colon and non-ASCII text is the interesting one: the runner
# builds the message box's name from the same buffer it inserts into the
# backtrace map, so the lookup has to survive both.
#
# Facts recorded here:
#   names.file        "000:Ops", "001:Personal Folders", "002:解析: 第四節"
#   names.encoding    __FILE__ is UTF-8 (newStringUTF8)
#   names.caller      what Kernel#caller answers inside a section
#   names.backtrace   "000:Ops:<line>:in `<main>'" - the section's own line
#   names.error       the exception a section's raise produces
CASE = {
  "sections" => [
    [1, "Ops", <<~'RUBY'],
      # Ops
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      show("names.file", __FILE__)
      show("names.encoding", __FILE__.encoding.to_s)
      show("names.caller", (caller(0) || []).first)
      begin
        raise "boom"
      rescue => error
        show("names.backtrace", error.backtrace.first)
        show("names.error", [error.class.to_s, error.message])
      end
    RUBY
    [2, "Personal Folders", <<~'RUBY'],
      # Personal Folders
      show("names.second", __FILE__)
    RUBY
    [3, "解析: 第四節", <<~'RUBY']
      # 解析: 第四節
      show("names.third", __FILE__)
      System.puts("RUNNER: end names")
    RUBY
  ]
}
