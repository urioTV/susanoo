#!/usr/bin/env bash
# Fresh-process state restore through the full engine with a real renderer.
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cd "$ROOT"
if [ -z "${RUBY:-}" ]; then
  exec nix develop .#rust --option builders '' -c "$0" "$@"
fi

MODULE=${1:?usage: check-state.sh module.cwasm ruby-usr}
RUBY_USR=${2:?usage: check-state.sh module.cwasm ruby-usr}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"

cargo build --locked -p susanoo-app --example run_guest --features wasm-compiler
GAME="$TMP/game"
DATA="$TMP/data"
mkdir -p "$GAME/Data" "$GAME/Audio/BGM" "$DATA"
"$RUBY" -e '
  pcm = Array.new(48000) { |i| ((i * 13) % 4000) - 2000 }.pack("s<*")
  header = ["RIFF", 36 + pcm.bytesize, "WAVEfmt ", 16, 1, 1, 48000, 96000, 2, 16, "data", pcm.bytesize]
  File.binwrite(ARGV[0], header.pack("a4Va8VvvVVvva4V") + pcm)
' "$GAME/Audio/BGM/track.wav"
printf '[Game]\nTitle=WASM State Fixture\nScripts=Data\\Scripts.rxdata\n' > "$GAME/Game.ini"
"$RUBY" -rzlib -e '
  File.binwrite(ARGV[0], Marshal.dump([[1, "WASM State Fixture", Zlib::Deflate.deflate(STDIN.read)]]))
' "$GAME/Data/Scripts.rxdata" <<'RUBY'
s = Sprite.new
s.bitmap = Bitmap.new(24, 24)
s.bitmap.fill_rect(0, 0, 24, 24, Color.new(220, 20, 10))
Audio.bgm_play('Audio/BGM/track')
file = File.open('Game.ini', 'r')
Graphics.update # this frame genuinely holds an open WASI descriptor
file.close
Fiber.new do
  12.times do |i|
    s.x = 16 + i * 4
    Graphics.update
  end
end.resume
RUBY

run() {
  "${CARGO_TARGET_DIR:-target}/debug/examples/run_guest" "$MODULE" "$GAME" "$DATA" "$@"
}
if SUSANOO_GUEST_SAVE_STATE="$TMP/open.state" run "$RUBY_USR" 1 "$TMP/open.png" > "$TMP/open.log" 2>&1; then
  echo 'state unexpectedly accepted a live file descriptor' >&2
  exit 1
fi
grep -q 'not a saveable WASM frame' "$TMP/open.log"
SUSANOO_GUEST_AUDIO_DUMP="$TMP/control.audio" run "$RUBY_USR" 13 "$TMP/control.png"
SUSANOO_GUEST_AUDIO_DUMP="$TMP/first.audio" SUSANOO_GUEST_SAVE_STATE="$TMP/first.state" run "$RUBY_USR" 5 "$TMP/first.png"
SUSANOO_GUEST_AUDIO_DUMP="$TMP/middle.audio" SUSANOO_GUEST_LOAD_STATE="$TMP/first.state" SUSANOO_GUEST_SAVE_STATE="$TMP/second.state" run "$RUBY_USR" 3 "$TMP/middle.png"
SUSANOO_GUEST_AUDIO_DUMP="$TMP/last.audio" SUSANOO_GUEST_LOAD_STATE="$TMP/second.state" run "$RUBY_USR" 5 "$TMP/restored.png"
cmp "$TMP/control.png" "$TMP/restored.png"
cmp "$TMP/control.audio" <(cat "$TMP/first.audio" "$TMP/middle.audio" "$TMP/last.audio")
printf 'PASS fresh-process restore: identical frame and audio (%s-byte state)\n' "$(stat -c %s "$TMP/second.state")"
