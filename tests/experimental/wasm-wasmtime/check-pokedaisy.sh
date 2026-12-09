#!/usr/bin/env bash
# Runs PokeDaisy's real fixture and companion preload on the full WASI engine.
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
cd "$ROOT"
if [ -z "${RUBY:-}" ]; then
  exec nix develop .#rust --option builders '' -c "$0" "$@"
fi

MODULE=${1:?usage: check-pokedaisy.sh module.cwasm ruby-usr companion.rb}
RUBY_USR=${2:?usage: check-pokedaisy.sh module.cwasm ruby-usr companion.rb}
PRELOAD=${3:?usage: check-pokedaisy.sh module.cwasm ruby-usr companion.rb}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
"$ROOT/tests/pokedaisy/make.sh" "$TMP/PokeDaisyFixture" >/dev/null
mkdir -p "$TMP/data"
export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
export SUSANOO_GUEST_PRELOAD="$PRELOAD"
export SUSANOO_GUEST_TIMELINE=pokedaisy
cargo build --locked -p susanoo-app --example run_guest --features wasm-compiler
"${CARGO_TARGET_DIR:-target}/debug/examples/run_guest" \
  "$MODULE" "$TMP/PokeDaisyFixture" "$TMP/data" "$RUBY_USR" 900 "$TMP/frame.png" 2>&1 | tee "$TMP/run.log"
if grep -q 'PKFIX: FAIL' "$TMP/run.log"; then
  echo 'FAIL PokeDaisy fixture marker' >&2
  exit 1
fi
grep -q 'PKFIX: DONE ok=9 fail=0 ' "$TMP/run.log"
echo 'PASS PokeDaisy: field, menu, battle, companion and ordinary save'
