# sentinel: RUNNER: end names
# wasm-error: boom
# The same broken section with useScriptNames off: the backtrace's file is
# "Section003" and the box still shows the section's own name, because the
# runner's map is keyed by whatever fname it built, not by the name. The box
# does not block the run (see names_error).
load File.expand_path("names_off.rb", __dir__)
CASE["sections"] << [9, "解析: Broken", "# 解析: Broken\nraise \"boom\"\n"]
