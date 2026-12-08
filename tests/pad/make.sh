#!/usr/bin/env bash
# Builds the pad fixture game: an RGSS1 folder whose whole script is
# `tests/pad/probe.rb` (a game that just keeps ticking, so the physical pad can
# be driven against a running engine).
#
#   tests/pad/make.sh [/tmp/PadProbe]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/pad/out/PadProbe}"

if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[[ -x "$RUBY" ]] || RUBY="$(command -v ruby || true)"
[[ -n "$RUBY" ]] || {
  echo "no Ruby: run runtime/ruby-host/build.sh all, or nix shell nixpkgs#ruby" >&2
  exit 2
}

"$RUBY" - "$OUT" "$ROOT/tests/pad/probe.rb" <<'RUBY'
out, script = ARGV
require "zlib"
require "fileutils"

FileUtils.rm_rf(out)
FileUtils.mkdir_p(File.join(out, "Data"))

File.write(File.join(out, "Game.ini"), <<~INI)
  [Game]
  Library=RGSS104E.dll
  Scripts=Data\\Scripts.rxdata
  Title=Pad Probe
  RTP1=
INI

code = File.binread(script)
File.binwrite(
  File.join(out, "Data", "Scripts.rxdata"),
  Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])
)
RUBY

echo "Generated game: $OUT"
