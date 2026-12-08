# Builds the fixture game for one runner case.
#
#   ruby tests/runner/make.rb cases/order.rb /path/to/game
#
# The case file assigns CASE before this file is loaded:
#   "sections" => [[id, name, code], ...]  -> [id, name, deflate(code)]
#   "entries"  => [[...], ...]             marshalled verbatim after them,
#                                             for shapes the sections list
#                                             cannot express
#   "files"    => {"relative/path" => body} written inside the game folder
#                                             (preload/custom scripts)
#   "mkxp"     => the game's own mkxp.json, verbatim (preloadScript,
#                                             useScriptNames, customScript)
#
# Scripts.rxdata is what RGSS1 (RPG Maker XP) reads. The game folder itself and
# Game.ini are built by run.sh, which owns the temporary directory.
#
# The strings are written as binary (`b`): an RMXP Scripts.rxdata comes from
# Ruby 1.8, where a string was bytes. The engine's Marshal.load is mkxp's own
# and tags every loaded string UTF-8 anyway (`force_utf8`), so the binary form
# is what makes that override observable in the dump.
require "zlib"
require "fileutils"

abort "usage: make.rb <case.rb> <game folder>" unless ARGV.size == 2
load File.expand_path(ARGV[0])
game = ARGV[1]

sections = CASE["sections"] || []
entries = sections.map { |id, name, code| [id, name.b, Zlib::Deflate.deflate(code).b] }
entries += CASE["entries"] || []
full = File.join(game, "Data/Scripts.rxdata")
FileUtils.mkdir_p(File.dirname(full))
File.binwrite(full, Marshal.dump(entries))

(CASE["files"] || {}).each do |path, body|
  target = File.join(game, path)
  FileUtils.mkdir_p(File.dirname(target))
  File.binwrite(target, body)
end
File.binwrite(File.join(game, "mkxp.json"), CASE["mkxp"]) if CASE["mkxp"]
