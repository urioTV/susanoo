#!/usr/bin/env bash
# Builds the fast-forward fixture game: an RGSS1 folder whose whole script is
# `probe.rb` (the walk Infinite Fusion's `Game_Character#update_move` takes, a
# frame at a time, plus the two ways a game reads `Graphics.delta`).
#
#   tests/speed/make.sh [/tmp/SpeedProbe]
#
# It needs Ruby only: no assets, no audio, no saves.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/speed/out/SpeedProbe}"

if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[[ -x "$RUBY" ]] || RUBY="$(command -v ruby || true)"
[[ -n "$RUBY" ]] || {
  echo "no Ruby: run runtime/ruby-host/build.sh all, or nix shell nixpkgs#ruby" >&2
  exit 2
}

"$RUBY" - "$OUT" "$ROOT/tests/speed/probe.rb" "Speed Probe" <<'RUBY'
out, script, title = ARGV
require "zlib"
require "fileutils"

FileUtils.rm_rf(out)
FileUtils.mkdir_p(File.join(out, "Data"))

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
puts "#{out}: #{title}"
RUBY

echo "Generated game: $OUT"
