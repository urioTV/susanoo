#!/usr/bin/env bash
# Builds the shortcut probe game: an RGSS1 folder whose whole script is
# `probe.rb`. Same shape as `tests/game/make.sh`, without the assets.
#
#   tests/shortcuts/make.sh [/tmp/ShortcutProbe]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_ARG="${1:-tests/shortcuts/out/ShortcutProbe}"
if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$ROOT/$OUT_ARG"; fi

nix shell nixpkgs#ruby --option builders '' -c bash -euo pipefail -c '
  out="$1"; root="$2"
  rm -rf "$out"
  mkdir -p "$out/Data" "$out/Graphics"
  cat > "$out/Game.ini" <<EOF
[Game]
Library=RGSS104E.dll
Scripts=Data\\Scripts.rxdata
Title=Shortcut Probe
RTP1=
EOF
  ruby_bin="$root/runtime/ruby-host/install/bin/ruby"
  if [[ ! -x "$ruby_bin" ]]; then ruby_bin=ruby; fi
  "$ruby_bin" -e '\''require "zlib"; code = File.binread(ARGV[0]); File.binwrite(ARGV[1], Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]]))'\'' \
    "$root/tests/shortcuts/probe.rb" "$out/Data/Scripts.rxdata"
' _ "$OUT" "$ROOT"

echo "Generated game: $OUT"
