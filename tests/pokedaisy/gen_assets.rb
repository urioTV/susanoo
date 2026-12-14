# Writes the PokeDaisy fixture game folder: Game.ini, Data/Scripts.rxdata, and the synthetic pictures, sounds and
# song. Called by make.sh (ruby gen_assets.rb OUT SCRIPTS_DIR MAIN). Everything is computed here, nothing is copied from
# anywhere, so the bytes are the same on every run. RGSS1 (RGSS104E.dll), like tests/game/make.sh.
require "zlib"
require "fileutils"

out, scripts_dir, main_path = ARGV
abort "usage: gen_assets.rb OUT SCRIPTS_DIR MAIN" unless out && scripts_dir && main_path

FileUtils.rm_rf(out)
%w[Data Graphics/Pictures Graphics/Icons Audio/BGM Audio/SE].each { |d| FileUtils.mkdir_p(File.join(out, d)) }

def write(out, rel, bytes)
  File.binwrite(File.join(out, rel), bytes)
end

# ---- Game.ini -------------------------------------------------------------------------------------------------------
write(out, "Game.ini", <<~INI)
  [Game]
  Library=RGSS104E.dll
  Scripts=Data\\Scripts.rxdata
  Title=PokeDaisy Fixture
  RTP1=
INI

# ---- Data/Scripts.rxdata: [id, name, zlib-deflated source] as RGSS1 reads it ------------------------------------------
# The stubs, the game's field routines, the companion's battle picks, then the scene (which uses them all).
scripts = [
  [1, "PokeDaisy fixture: Essentials-shaped stubs", File.join(scripts_dir, "essentials_stubs.rb")],
  [2, "PokeDaisy fixture: the field actions' routines", File.join(scripts_dir, "field_actions.rb")],
  [3, "PokeDaisy fixture: the companion's battle picks", File.join(scripts_dir, "battle_picks.rb")],
  [4, "PokeDaisy fixture: scene", main_path],
].map { |id, name, path| [id, name, Zlib::Deflate.deflate(File.binread(path), 9)] }
if ENV["FONT_COLOR_GC"] == "1"
  probe = File.binread(File.join(__dir__, "font_color_gc.rb"))
  scripts.insert(-2, [5, "PokeDaisy fixture: font color ownership", Zlib::Deflate.deflate(probe, 9)])
end
write(out, "Data/Scripts.rxdata", Marshal.dump(scripts))

# ---- PNG (8-bit RGBA, filter 0) -------------------------------------------------------------------------------------
def chunk(type, data)
  [data.bytesize].pack("N") + type + data + [Zlib.crc32(type + data)].pack("N")
end

def png(width, height, pixel)
  raw = +"".b
  height.times do |y|
    raw << "\x00".b
    width.times { |x| raw << pixel.call(x, y).pack("C4") }
  end
  "\x89PNG\r\n\x1a\n".b + chunk("IHDR", [width, height, 8, 6, 0, 0, 0].pack("NNCCCCC")) +
    chunk("IDAT", Zlib::Deflate.deflate(raw, 9)) + chunk("IEND", "")
end

# The block the field moves: solid red, 32 x 32.
write(out, "Graphics/Pictures/pkfix_block.png", png(32, 32, ->(_x, _y) { [255, 0, 0, 255] }))
# The party icon: a 128 x 64 sheet of two frames, green for the normal one, magenta for the shiny one (the companion's
# layout). The frames' colours are what the check reads back.
write(out, "Graphics/Icons/pkfix_mon.png", png(128, 64, ->(x, _y) { x < 64 ? [0, 200, 0, 255] : [200, 0, 200, 255] }))

# ---- WAV: a 0.15 s 880 Hz blip, 16-bit mono 22050 Hz, faded at both ends ----------------------------------------------
def wav(seconds, rate, freq)
  n = (seconds * rate).round
  samples = (0...n).map do |i|
    env = [i, n - i, 441].min / 441.0
    (Math.sin(2 * Math::PI * freq * i / rate) * env * 12_000).round
  end
  data = samples.pack("s<*")
  "RIFF".b + [36 + data.bytesize].pack("V") + "WAVE".b + "fmt ".b + [16, 1, 1, rate, rate * 2, 2, 16].pack("VvvVVvv") +
    "data".b + [data.bytesize].pack("V") + data
end
write(out, "Audio/SE/pkfix_blip.wav", wav(0.15, 22_050, 880))

# ---- MIDI: format 0, one track, 480 ticks a quarter, 120 BPM. Two bars of eight quarter notes (a C major run), a
# CC#111 loop marker at the start (Susanoo's convention, tests/game/make.sh) and an end of track. ----------------------
def vlq(n)
  bytes = [n & 0x7f]
  n >>= 7
  while n.positive?
    bytes.unshift((n & 0x7f) | 0x80)
    n >>= 7
  end
  bytes.pack("C*")
end

track = "".b
track << vlq(0) << [0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20].pack("C*")          # tempo: 500000 us per quarter
track << vlq(0) << [0xB0, 111, 0].pack("C*")                                 # loop start (CC#111 = 0)
[60, 64, 67, 72, 71, 67, 64, 60].each do |note|
  track << vlq(0) << [0x90, note, 90].pack("C*")
  track << vlq(480) << [0x80, note, 0].pack("C*")
end
track << vlq(0) << [0xFF, 0x2F, 0].pack("C*")
midi = "MThd".b + [6].pack("N") + [0, 1, 480].pack("nnn") + "MTrk".b + [track.bytesize].pack("N") + track
write(out, "Audio/BGM/pkfix_theme.mid", midi)

puts "generated #{out}"
