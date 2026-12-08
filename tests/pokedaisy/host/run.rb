# Runs the fixture's Ruby on the host, against rgss_mock.rb: the stubs, then the scene, with a fixed key timeline (the
# same keys LEAD_VERIFY.md presses by hand). With a PokeDaisy companion preload, the preload runs first, as the core
# runs its preloads, and every snapshot it publishes is written out (one JSON line each, from the mailbox).
#
#   ruby run.rb GAME_DIR DATA_DIR SNAPSHOTS.ndjson [PRELOAD.rb]
#
# Prints the PKFIX markers on stdout. Exit 0 when the game ran to its own exit.
require "json"
require "zlib"
require_relative "rgss_mock"

game_dir, data_dir, snapshots_path, preload = ARGV
abort "usage: run.rb GAME_DIR DATA_DIR SNAPSHOTS.ndjson [PRELOAD.rb]" unless game_dir && data_dir && snapshots_path

Bitmap.game_dir = File.expand_path(game_dir)
Audio.game_dir = File.expand_path(game_dir)
System.data_directory = File.expand_path(data_dir)
Dir.mkdir(System.data_directory) unless File.directory?(System.data_directory)

# The key timeline, by frame. Keys are held for the frames listed; a key pressed for one frame is a trigger.
#   330..359  RIGHT (the block moves 120 px)      400 X (menu)     460 B (menu closes)
#   500 C (battle starts)   520 C (FIGHT)   540 DOWN (second move)   550 C (the move)
#   700 A (save, then reload)
TIMELINE = {}
(330..359).each { |f| TIMELINE[f] = [Input::RIGHT] }
TIMELINE[400] = [Input::X]
TIMELINE[460] = [Input::B]
TIMELINE[500] = [Input::C]
TIMELINE[520] = [Input::C]
TIMELINE[540] = [Input::DOWN]
TIMELINE[550] = [Input::C]
TIMELINE[700] = [Input::A]
Graphics.script = ->(frame) { TIMELINE.fetch(frame, []) }

captured = []
last_seq = nil
Graphics.hooks << lambda do
  next unless defined?(PokeDaisyCompanion) && PokeDaisyCompanion.respond_to?(:buffer)
  buf = PokeDaisyCompanion.buffer
  seq = buf.byteslice(16, 4).unpack1("V")
  next if seq == last_seq || seq.odd? || seq.zero?
  len = buf.byteslice(20, 4).unpack1("V")
  last_seq = seq
  captured << { "frame" => Graphics.frame_count, "seq" => seq, "json" => buf.byteslice(24, len) }
end

begin
  if preload && !preload.empty?
    load File.expand_path(preload)
    System.puts("HOST: preload #{File.basename(preload)} loaded")
  end
  scripts = Marshal.load(File.binread(File.join(game_dir, "Data", "Scripts.rxdata")))
  scripts.each do |_id, name, zcode|
    TOPLEVEL_BINDING.eval(Zlib::Inflate.inflate(zcode), name, 1)
  end
  System.puts("HOST: scripts done without exit")
rescue SystemExit
  System.puts("HOST: exit after frame #{Graphics.frame_count}")
ensure
  File.open(snapshots_path, "w") do |f|
    captured.each { |s| f.puts(JSON.generate(s)) }
  end
  System.puts("HOST: snapshots #{captured.length}")
end
