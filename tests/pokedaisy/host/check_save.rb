# Checks the fixture's own save routine (`Game.save`, the one an Essentials v20+ companion SAVE NOW request calls)
# without the engine and without the preload: loaded stubs, a stand-in Scene_Map, two calls.
#
#   ruby check_save.rb TESTS_POKEDAISY_DIR DATA_DIR
#
# Proves the three things the request path depends on: it refuses (false) with no field scene, it writes the fixture's
# save file with the state the scene reports and returns true, and both outcomes are logged as PKFIX markers. Exit 0 when
# every check passes.
require "fileutils"
require_relative "rgss_mock"

here, data_dir = ARGV
abort "usage: check_save.rb TESTS_DIR DATA_DIR" unless here && data_dir

FileUtils.rm_rf(data_dir)
FileUtils.mkdir_p(data_dir)
System.data_directory = File.expand_path(data_dir)

# The game's markers, kept instead of printed (the checks read them back).
$captured = []
System.singleton_class.class_eval do
  alias_method :__rgss_puts, :puts
  define_method(:puts) { |text| $captured << text }
end

failed = false
check = lambda do |name, ok, detail = ""|
  puts "#{ok ? 'ok  ' : 'FAIL'} #{name} #{detail}".rstrip
  failed ||= !ok
end

# The stubs: Game, FixtureSave, $Trainer, $PokemonBag, and the scene class they save from is the game's own (loaded after
# them), so the stand-in is defined here, as the game's scripts would.
load File.join(here, "scripts", "essentials_stubs.rb")
class Scene_Map
  def state
    { "format" => 1, "x" => 111, "y" => 222, "frames" => 33, "money" => 1234, "party" => %w[Pip Moss], "bag" => [] }
  end
end

check.call("save: Game.save exists (Essentials v20+ names it so)", Game.respond_to?(:save))

$scene = nil
off = Game.save
check.call("save: no field scene: false", off == false, off.inspect)
check.call("save: no field scene: nothing written", Dir.glob(File.join(data_dir, "**", "*")).none? { |p| File.file?(p) })
check.call("save: no field scene: logged", $captured.include?("PKFIX: SAVE request failed: not on the field"),
           $captured.last.to_s)

$scene = Scene_Map.new
on = Game.save
check.call("save: on the field: true", on == true, on.inspect)
path = File.join(data_dir, "pkfix", "save.rxdata")
bytes = File.file?(path) ? File.binread(path) : nil
check.call("save: on the field: the fixture's own file, under System.data_directory", !bytes.nil?,
           "pkfix/save.rxdata #{bytes ? "#{bytes.bytesize} bytes" : "missing"}")
back = bytes ? Marshal.load(bytes) : nil
check.call("save: on the field: the scene's state, as the A key saves it",
           back.is_a?(Hash) && back == $scene.state, back.inspect)
check.call("save: on the field: logged with the bytes written",
           bytes && $captured.include?("PKFIX: SAVE request ok bytes=#{bytes.bytesize}"), "#{bytes&.bytesize}")

exit(failed ? 1 : 0)
