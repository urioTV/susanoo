#!/usr/bin/env bash
# Regression: a host preload must not consume CRuby/WASI machine stack per frame.
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cd "$ROOT"
if [ -z "${RUBY:-}" ]; then
  exec nix develop .#rust --option builders '' -c "$0" "$@"
fi

MODULE=${1:?usage: check-longrun.sh module.cwasm ruby-usr}
RUBY_USR=${2:?usage: check-longrun.sh module.cwasm ruby-usr}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/game/Data" "$TMP/data"
printf '[Game]\nTitle=WASM Long Run\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\n' > "$TMP/game/Game.ini"
"$RUBY" -rzlib -e '
  File.binwrite(ARGV[1], Marshal.dump([[1, "WASM Long Run", Zlib::Deflate.deflate(File.binread(ARGV[0]))]]))
' "$HERE/longrun.rb" "$TMP/game/Data/Scripts.rxdata"
export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
export SUSANOO_GUEST_PRELOAD="$HERE/longrun-preload.rb"
cargo build --locked -p susanoo-app --example run_guest --features wasm-compiler
"${CARGO_TARGET_DIR:-target}/debug/examples/run_guest" \
  "$MODULE" "$TMP/game" "$TMP/data" "$RUBY_USR" 4201 "$TMP/frame.png" 2>&1 | tee "$TMP/run.log"
grep -q '^WASM_LONG_RUN ok frames=4200 ticks=4200' "$TMP/run.log"
echo 'PASS preload hook: 4200 frames without machine-stack growth'
