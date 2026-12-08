#!/usr/bin/env bash
# Builds the companion probe game: an Essentials-shaped script in an RGSS
# project, so the companion channel can be checked on a device without one.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT="${1:-/tmp/SusanooCompanion}"

rm -rf "$OUT"
mkdir -p "$OUT/Data"
cat > "$OUT/Game.ini" <<INI
[Game]
Library=RGSS104E.dll
Scripts=Data\\Scripts.rxdata
Title=Susanoo Companion Probe
RTP1=
INI

RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[ -x "$RUBY" ] || RUBY=ruby
"$RUBY" -e 'require "zlib"; code = File.binread(ARGV[0]); File.binwrite(ARGV[1], Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]]))' \
  "$ROOT/tests/companion/probe.rb" "$OUT/Data/Scripts.rxdata"
echo "==> $OUT"
