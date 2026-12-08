# Checks that the game's Data/Scripts.rxdata holds exactly the sources in scripts/, in order, and that each one compiles.
#   ruby check_scripts.rb TESTS_POKEDAISY_DIR GAME_DIR
require "zlib"

here, game = ARGV
abort "usage: check_scripts.rb TESTS_DIR GAME_DIR" unless here && game

entries = Marshal.load(File.binread(File.join(game, "Data", "Scripts.rxdata")))
expected = [[1, "scripts/essentials_stubs.rb"], [2, "scripts/field_actions.rb"], [3, "scripts/battle_picks.rb"],
            [4, "scripts/main.rb"]]
failed = false
check = lambda do |name, ok, detail = ""|
  puts "#{ok ? 'ok  ' : 'FAIL'} #{name} #{detail}".rstrip
  failed ||= !ok
end

check.call("scripts: count and order", entries.map(&:first) == expected.map(&:first), entries.map { |e| e[1] }.inspect)
expected.each do |id, rel|
  entry = entries.find { |e| e[0] == id }
  src = entry ? Zlib::Inflate.inflate(entry[2]) : nil
  path = File.join(here, rel)
  check.call("scripts: #{rel} packaged unchanged", src == File.binread(path), "#{src&.bytesize} bytes")
  begin
    RubyVM::InstructionSequence.compile(src, rel)
    check.call("scripts: #{rel} compiles", true)
  rescue SyntaxError => e
    check.call("scripts: #{rel} compiles", false, e.message.lines.first.to_s.strip)
  end
end

exit(failed ? 1 : 0)
