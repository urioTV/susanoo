#!/usr/bin/env bash
# The VX Ace render test game (tests/game/vx.rb): a Game.ini and the script,
# nothing else; every bitmap is made at run time.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/game/out/SusanooTestVX}"
if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

rm -rf "$OUT"
mkdir -p "$OUT/Data"
cat > "$OUT/Game.ini" <<INI
[Game]
Library=System\\RGSS301.dll
Scripts=Data\\Scripts.rvdata2
Title=Susanoo Test VX
RTP=
INI
nix shell nixpkgs#ruby --option builders '' -c ruby -e '
  require "zlib"
  code = File.binread(ARGV[0])
  File.binwrite(ARGV[1], Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]]))
' "$ROOT/tests/game/vx.rb" "$OUT/Data/Scripts.rvdata2"
echo "Generated game: $OUT"
