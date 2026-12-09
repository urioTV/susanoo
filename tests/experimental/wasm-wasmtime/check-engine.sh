#!/usr/bin/env bash
# Runs the full engine with a read-only game mount and real Vulkan/GLES output.
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cd "$ROOT"
if [ -z "${RUBY:-}" ]; then
  exec nix develop .#rust --option builders '' -c "$0" "$@"
fi

MODULE=${1:?usage: check-engine.sh module.cwasm ruby-usr}
RUBY_USR=${2:?usage: check-engine.sh module.cwasm ruby-usr}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
export SUSANOO_GUEST_SMOKE=1

cargo build --locked -p susanoo-app --example run_guest --features wasm-compiler
for ext in rxdata rvdata rvdata2; do
  case $ext in
    rxdata) library=RGSS104E.dll ;;
    rvdata) library=RGSS202E.dll ;;
    rvdata2) library=System\\RGSS301.dll ;;
  esac
  GAME="$TMP/$ext/game"
  DATA="$TMP/$ext/data"
  mkdir -p "$GAME/Data" "$GAME/Audio/SE" "$DATA"
  "$RUBY" -e '
    pcm = ([2000, -2000] * 2400).pack("s<*")
    header = ["RIFF", 36 + pcm.bytesize, "WAVEfmt ", 16, 1, 1, 48000, 96000, 2, 16, "data", pcm.bytesize]
    File.binwrite(ARGV[0], header.pack("a4Va8VvvVVvva4V") + pcm)
  ' "$GAME/Audio/SE/smoke.wav"
  printf '[Game]\nTitle=WASM Runtime Test\nLibrary=%s\nScripts=Data\\Scripts.%s\n' \
    "$library" "$ext" > "$GAME/Game.ini"
  "$RUBY" -rzlib -e '
    File.binwrite(ARGV[1], Marshal.dump([[1, "WASM Runtime Test", Zlib::Deflate.deflate(File.binread(ARGV[0]))]]))
  ' "$HERE/game.rb" "$GAME/Data/Scripts.$ext"
  "${CARGO_TARGET_DIR:-target}/debug/examples/run_guest" \
    "$MODULE" "$GAME" "$DATA" "$RUBY_USR" 14 "$TMP/$ext/frame.png"
  test ! -e "$GAME/Save1.$ext"
  "$RUBY" -e '
    abort "no single save file" unless ARGV.size == 1 && File.file?(ARGV[0])
    abort "wrong save contents" unless Marshal.load(File.binread(ARGV[0])) == (0...12).map { |i| i * 4 }
  ' "$DATA"/*/Save1."$ext"
  echo "PASS $ext: frame pixels, input, audio and ordinary save"
done
