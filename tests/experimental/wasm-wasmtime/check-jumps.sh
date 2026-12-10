#!/usr/bin/env bash
# Regression: break/throw through a block must not leak the VM tag's jump
# buffer (crates/susanoo-guest/ruby-vm-tag-jmpbuf.patch). 600 frames of 60
# non-local exits each leaked ~880 MiB before the fix; the guest's linear
# memory must now stay within a few MiB of where it starts.
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cd "$ROOT"
if [ -z "${RUBY:-}" ]; then
  exec nix develop .#rust --option builders '' -c "$0" "$@"
fi

MODULE=${1:?usage: check-jumps.sh module.wasm ruby-usr}
RUBY_USR=${2:?usage: check-jumps.sh module.wasm ruby-usr}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/game/Data" "$TMP/data"
printf '[Game]\nTitle=WASM Jumps\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\n' > "$TMP/game/Game.ini"
"$RUBY" -rzlib -e '
  File.binwrite(ARGV[1], Marshal.dump([[1, "WASM Jumps", Zlib::Deflate.deflate(File.binread(ARGV[0]))]]))
' "$HERE/jumps.rb" "$TMP/game/Data/Scripts.rxdata"
export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
export SUSANOO_GUEST_PRELOAD="$HERE/jumps-preload.rb"
cargo build --locked -p susanoo-app --example run_guest --features wasm-compiler
"${CARGO_TARGET_DIR:-target}/debug/examples/run_guest" \
  "$MODULE" "$TMP/game" "$TMP/data" "$RUBY_USR" 601 "$TMP/frame.png" 2>&1 | tee "$TMP/run.log"
grep -q '^WASM_JUMPS ok frames=600' "$TMP/run.log"
grep -q '^WASM_JUMPS memory ok' "$TMP/run.log"
echo 'PASS jumps: 36000 non-local exits without heap growth'
