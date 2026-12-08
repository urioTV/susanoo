#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/game/out/SusanooTest}"
if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

nix shell nixpkgs#ffmpeg nixpkgs#sox nixpkgs#ruby --option builders '' -c bash -euo pipefail -c '
  out="$1"; root="$2"
  rm -rf "$out"
  mkdir -p "$out/Data" "$out/Audio/BGM" "$out/Audio/BGS" "$out/Audio/ME" "$out/Audio/SE" "$out/Movies" "$out/Graphics/Pictures" "$out/Graphics/Transitions" "$out/Graphics/Tilesets"
  cat > "$out/Game.ini" <<EOF
[Game]
Library=RGSS104E.dll
Scripts=Data\\Scripts.rxdata
Title=Susanoo Test
RTP1=
EOF
  ruby_bin="$root/runtime/ruby-host/install/bin/ruby"
  if [[ ! -x "$ruby_bin" ]] || ! "$ruby_bin" -e "require \"zlib\"" >/dev/null 2>&1; then ruby_bin=ruby; fi
  "$ruby_bin" -e '\''require "zlib"; code=File.binread(ARGV[0]); File.binwrite(ARGV[1], Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]]))'\'' "$root/tests/game/main.rb" "$out/Data/Scripts.rxdata"

  ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=4" -ac 2 -c:a libvorbis -metadata LOOPSTART=44100 -metadata LOOPLENGTH=132300 -y "$out/Audio/BGM/loop.ogg"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=660:sample_rate=22050:duration=3" -ac 1 -c:a libmp3lame -b:a 48k -y "$out/Audio/BGM/plain.mp3"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "anoisesrc=color=pink:sample_rate=22050:duration=3" -c:a libvorbis -y "$out/Audio/BGS/rain.ogg"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=880:sample_rate=44100:duration=1" -ac 1 -c:a pcm_s16le -y "$out/Audio/ME/jingle.wav"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=990:sample_rate=44100:duration=0.2" -ac 1 -c:a pcm_s16le -y "$out/Audio/SE/beep.wav"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "testsrc=size=160x120:rate=10:duration=3" -f lavfi -i "sine=frequency=330:sample_rate=44100:duration=3" -pix_fmt yuv420p -c:v libtheora -q:v 3 -c:a libvorbis -q:a 2 -y "$out/Movies/clip.ogv"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "testsrc=size=160x120:rate=10:duration=3" -f lavfi -i "sine=frequency=330:sample_rate=44100:duration=3" -pix_fmt yuv444p -c:v libtheora -q:v 3 -c:a libvorbis -q:a 2 -y "$out/Movies/clip444.ogv"
  "$ruby_bin" -e '\''
    def vlq(n)
      bytes = [n & 0x7f]; n >>= 7
      while n > 0; bytes.unshift((n & 0x7f) | 0x80); n >>= 7; end
      bytes.pack("C*")
    end
    track = "".b
    track << vlq(0) + [0x90,60,90].pack("C*")
    track << vlq(480) + [0x80,60,0].pack("C*")
    track << vlq(0) + [0xB0,111,0].pack("C*")
    track << vlq(0) + [0x90,64,90].pack("C*")
    track << vlq(480) + [0x80,64,0].pack("C*")
    track << vlq(0) + [0xFF,0x2F,0].pack("C*")
    File.binwrite(ARGV[0], "MThd" + [6,0,1,480].pack("Nnnn") + "MTrk" + [track.bytesize].pack("N") + track)
  '\'' "$out/Audio/BGM/song.mid"

  # Pictures with known pixels: a 2x2 RGBA PNG (one half-transparent and one
  # fully transparent pixel), solid colours as JPEG, BMP and GIF.
  "$ruby_bin" -e '\''
    require "zlib"
    def chunk(type, data)
      [data.bytesize].pack("N") + type + data + [Zlib.crc32(type + data)].pack("N")
    end
    rows = [[255,0,0,255, 0,255,0,128], [0,0,255,0, 10,20,30,255]]
    raw = rows.map { |r| "\x00".b + r.pack("C*") }.join
    png = "\x89PNG\r\n\x1a\n".b + chunk("IHDR", [2,2,8,6,0,0,0].pack("NNCCCCC")) +
          chunk("IDAT", Zlib::Deflate.deflate(raw)) + chunk("IEND", "")
    File.binwrite(ARGV[0], png)

    # 1x1 opaque PNGs: shadow.png in the archive is red, in the folder blue.
    # The archive is mounted before the folder, so red must win.
    def png1(r, g, b)
      raw = "\x00".b + [r, g, b, 255].pack("C*")
      "\x89PNG\r\n\x1a\n".b + chunk("IHDR", [1,1,8,6,0,0,0].pack("NNCCCCC")) +
        chunk("IDAT", Zlib::Deflate.deflate(raw)) + chunk("IEND", "")
    end
    File.binwrite(File.join(File.dirname(ARGV[0]), "shadow.png"), png1(0, 0, 255))
    # A transition map: a horizontal ramp, dark on the left (revealed first).
    ramp = (0...48).map { "\x00".b + (0...64).map { |x| [x * 4, x * 4, x * 4, 255].pack("C*") }.join }.join
    File.binwrite(File.join(File.dirname(ARGV[0]), "..", "Transitions", "ramp.png"),
      "\x89PNG\r\n\x1a\n".b + chunk("IHDR", [64,48,8,6,0,0,0].pack("NNCCCCC")) +
      chunk("IDAT", Zlib::Deflate.deflate(ramp)) + chunk("IEND", ""))

    # Game.rgssad (RGSSAD v1), the layout crates/rgss reads.
    files = [["Graphics\\Pictures\\packed.png", png],
             ["Graphics\\Pictures\\shadow.png", png1(255, 0, 0)]]
    key = 0xDEADCAFE
    step = ->(k) { (k * 7 + 3) & 0xFFFFFFFF }
    out = "RGSSAD\0".b + [1].pack("C")
    files.each do |name, data|
      out << [name.bytesize ^ key].pack("V"); key = step.(key)
      name.bytes.each { |b| out << [b ^ (key & 0xFF)].pack("C"); key = step.(key) }
      out << [data.bytesize ^ key].pack("V"); key = step.(key)
      k = key
      enc = data.bytes.each_slice(4).flat_map do |slice|
        mask = [k].pack("V").bytes
        k = step.(k)
        slice.each_with_index.map { |b, i| b ^ mask[i] }
      end
      out << enc.pack("C*")
    end
    File.binwrite(File.join(File.dirname(ARGV[0]), "..", "..", "Game.rgssad"), out)
  '\'' "$out/Graphics/Pictures/rgba.png"
  # A tileset taller than any texture (20000 pixel rows): every 32x32 tile a
  # flat colour of its own with a white 8x8 mark in its top-left corner, so the
  # colour says which tile a pixel came from and the mark whether the tile was
  # shifted inside itself. Infinite Fusion does not use RGSS Tilemap: its own
  # renderer wraps such a tileset into a bitmap of 256 * columns by
  # Bitmap.max_size with one Bitmap#blt per column (Data/Scripts/006_Map
  # renderer/002_TilesetWrapper.rb); the if_wrapped_tileset scene reads the
  # tiles back out of it.
  "$ruby_bin" -e '\''
    require "zlib"
    def chunk(type, data)
      [data.bytesize].pack("N") + type + data + [Zlib.crc32(type + data)].pack("N")
    end
    height = Integer(ARGV[1])
    tile_rows = height / 32
    white = [255, 255, 255, 255].pack("C*")
    deflate = Zlib::Deflate.new
    idat = "".b
    tile_rows.times do |row|
      colours = (0...8).map do |column|
        [row & 0xFF, column * 30 + 5, ((row >> 8) & 0xFF) | 1, 255].pack("C*")
      end
      32.times do |y|
        line = "".b
        8.times do |column|
          line << (y < 8 ? white * 8 : colours[column] * 8)
          line << colours[column] * 24
        end
        idat << deflate.deflate("\x00".b + line)
      end
    end
    idat << deflate.finish
    png = "\x89PNG\r\n\x1a\n".b + chunk("IHDR", [256, tile_rows * 32, 8, 6, 0, 0, 0].pack("NNCCCCC")) +
          chunk("IDAT", idat) + chunk("IEND", "")
    File.binwrite(ARGV[0], png)
  '\'' "$out/Graphics/Tilesets/WrapProbe.png" 20000
  ffmpeg -hide_banner -loglevel error -f lavfi -i "color=c=0x336699:s=16x16" -frames:v 1 -q:v 2 -y "$out/Graphics/Pictures/solid.jpg"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "color=c=0x336699:s=16x16" -frames:v 1 -pix_fmt bgr24 -y "$out/Graphics/Pictures/solid.bmp"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "color=c=0x336699:s=16x16" -frames:v 1 -y "$out/Graphics/Pictures/solid.gif"
  ffmpeg -hide_banner -loglevel error -f lavfi -i "color=red:s=16x16:r=1:d=1" -f lavfi -i "color=blue:s=16x16:r=1:d=1" -filter_complex "[0:v][1:v]concat=n=2:v=1:a=0" -frames:v 2 -loop 0 -y "$out/Graphics/Pictures/animated.gif"
  # A file the name finds, which is no picture: found, and cannot be decoded.
  printf "this is not a picture\n" > "$out/Graphics/Pictures/broken.png"
' _ "$OUT" "$ROOT"

echo "Generated game: $OUT"
