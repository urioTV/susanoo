#!/usr/bin/env bash
# Builds the pause fixture games: RGSS1 folders whose whole script is
# `probe.rb` (the frame count, the audio position and the input a pause must
# stop) and `wait.rb` (the same around `Graphics.wait`).
#
#   tests/pause/make.sh [/tmp/PauseProbe [pause|wait]]
#
# The soundtrack is generated here as a plain 16-bit PCM WAV, so the fixture
# needs nothing but Ruby: no game's assets, no encoder, no saves.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/pause/out/PauseProbe}"
KIND="${2:-pause}"

case "$KIND" in
  pause) SCRIPT="$ROOT/tests/pause/probe.rb"; TITLE="Pause Probe";;
  wait) SCRIPT="$ROOT/tests/pause/wait.rb"; TITLE="Wait Probe";;
  *) echo "usage: $0 [out-dir [pause|wait]]" >&2; exit 2;;
esac

if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[[ -x "$RUBY" ]] || RUBY="$(command -v ruby || true)"
[[ -n "$RUBY" ]] || {
  echo "no Ruby: run runtime/ruby-host/build.sh all, or nix shell nixpkgs#ruby" >&2
  exit 2
}

"$RUBY" - "$OUT" "$SCRIPT" "$TITLE" <<'RUBY'
out, script, title = ARGV
require "zlib"
require "fileutils"

FileUtils.rm_rf(out)
FileUtils.mkdir_p(File.join(out, "Data"))
FileUtils.mkdir_p(File.join(out, "Audio", "BGM"))

File.write(File.join(out, "Game.ini"), <<~INI)
  [Game]
  Library=RGSS104E.dll
  Scripts=Data\\Scripts.rxdata
  Title=#{title}
  RTP1=
INI

code = File.binread(script)
File.binwrite(
  File.join(out, "Data", "Scripts.rxdata"),
  Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])
)

# A quiet 440 Hz tone, mono 16-bit PCM, 100 s at 8 kHz. It outlasts the probe
# (90 s), so `Audio.bgm_pos` never wraps during the check: a position that keeps
# running while the game is parked would be obvious, not a wrap away.
rate = 8_000
seconds = 100
samples = (rate * seconds).times.map do |i|
  (Math.sin(2 * Math::PI * 440 * i / rate) * 4000).to_i
end
pcm = samples.pack("s<*")
header = [
  "RIFF", 36 + pcm.bytesize, "WAVE",
  "fmt ", 16, 1, 1, rate, rate * 2, 2, 16,
  "data", pcm.bytesize
].pack("A4VA4A4VvvVVvvA4V")
File.binwrite(File.join(out, "Audio", "BGM", "pause.wav"), header + pcm)

puts "#{out}: #{title}, #{pcm.bytesize / 2} samples of BGM"
RUBY

echo "Generated game: $OUT"
