# sentinel: RUNNER: end names
# wasm-error: boom
# A section raises and nothing rescues it: the runner prints the backtrace line
# and then asks for a message box. The box is the host application's now (the
# engine has no dialog of its own), so on this headless host the engine logs
# its text once and ends cleanly - there is nothing left to wait for. The lines
# it produces are the whole result:
#
#   <fname>:<line>:in `<main>': boom (RuntimeError)    Debug(), the raw fname
#   susanoo: <title>: Script '<name>' line <line> ...  showMsg(), the name from
#                                                      Scripts.rxdata, looked up
#                                                      in btData by the fname
#
# The name has a colon in it on purpose: showExc finds the line number and the
# file by walking to the last two colons, and looks the file up in the map the
# runner keyed with the same snprintf'd fname.
#
# The box text is cut at 31 bytes (MkxpzEvent::text is char[32]), so only the
# beginning of "Script '<name>' line N: <Class> occurred." is observable; the
# name has to be short enough to survive that cut.
load File.expand_path("names.rb", __dir__)
CASE["sections"] << [9, "解析: Broken", "# 解析: Broken\nraise \"boom\"\n"]
