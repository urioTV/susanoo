# sentinel: RUNNER: end custom
# customScript replaces the runner entirely: when it is set, runRMXPScripts is
# never called, so no section runs, no preload script runs and $RGSS_SCRIPTS is
# never set (rb_gv_set lives in runRMXPScripts). The file is evaluated as a
# plain eval of the configured path, with the same topSelf as a section.
#
# Facts recorded here:
#   custom.file       __FILE__ is the configured path, unresolved
#   custom.self       the receiver (rgss1: nil, as in the sections)
#   custom.scripts    $RGSS_SCRIPTS is undefined, not an empty array
#   custom.helpers    no section ran, so no helper it would define exists
#   custom.kernel     RGSS1's Kernel methods: print and p, no rgss_main (that is
#                     RGSS3), so postloadScript has no caller here at all
#   custom.reset      Reset exists (the runner's own class)
#   custom.section    must never appear: the sections are never run
#   custom.preload    must never appear: preloads belong to runRMXPScripts
#   custom.postload   must never appear: postloads belong to rgss_main (RGSS3)
CASE = {
  "mkxp" => %({ "customScript": "scripts/custom.rb",
                "preloadScript": ["scripts/preload.rb"],
                "postloadScript": ["scripts/postload.rb"] }),
  "files" => {
    "scripts/preload.rb" => %(System.puts("RUNNER: custom.preload")\n),
    "scripts/postload.rb" => %($postloads = ($postloads || 0) + 1\nSystem.puts("RUNNER: custom.postload #{$postloads}")\n),
    "scripts/custom.rb" => <<~'RUBY'
      System.puts("RUNNER: custom.file #{__FILE__}")
      System.puts("RUNNER: custom.self #{self.inspect}")
      System.puts("RUNNER: custom.scripts #{(defined?($RGSS_SCRIPTS) || 'undefined').inspect}")
      System.puts("RUNNER: custom.helpers #{(defined?(show) || 'undefined').inspect}")
      System.puts("RUNNER: custom.kernel #{[defined?(rgss_main), defined?(rgss_stop), defined?(print), defined?(p)].inspect}")
      System.puts("RUNNER: custom.reset #{(defined?(Reset) || 'undefined').inspect}")
      System.puts("RUNNER: end custom")
    RUBY
  },
  "sections" => [
    [1, "Never", "# Never\nSystem.puts(\"RUNNER: custom.section\")\n"]
  ]
}
