#!/usr/bin/env bash
# Bounded feasibility probe: real CRuby/WASI state carried between processes by
# snapshotting guest linear memory only (no Marshal, no native process dump).
#
# It downloads the pinned upstream ruby.wasm build into a scratch directory,
# runs four separate Node processes (one snapshot producer, two resumers and one
# single-process control), compares their concatenated output with the control,
# and finally demonstrates the known blocker for a mid-stack suspend.
#
# Everything it writes lives under $SPIKE_ROOT (default /tmp/susanoo-wasm-state).
# Nothing is written into the repository.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=${SPIKE_ROOT:-/tmp/susanoo-wasm-state}
RUBY_PKG=@ruby/3.4-wasm-wasi
RUBY_VER=2.10.1
GLUE_PKG=@ruby/wasm-wasi@${RUBY_VER}
WASI_PKG=@bjorn3/browser_wasi_shim@0.4.2

# Node is only in the devshells; borrow it from nixpkgs when it is missing.
if ! command -v node >/dev/null 2>&1; then
  exec nix shell nixpkgs#nodejs --option builders '' --command "$0" "$@"
fi

mkdir -p "$ROOT/pkg" "$ROOT/app" "$ROOT/out"

if [ ! -f "$ROOT/ruby+stdlib.wasm" ]; then
  echo "[run] fetching ${RUBY_PKG}@${RUBY_VER} (about 30 MB) into $ROOT/pkg"
  (cd "$ROOT/pkg" && npm pack --silent "${RUBY_PKG}@${RUBY_VER}" >/dev/null &&
    tar xzf "ruby-3.4-wasm-wasi-${RUBY_VER}.tgz" &&
    cp package/dist/ruby+stdlib.wasm "$ROOT/ruby+stdlib.wasm")
fi

if [ ! -d "$ROOT/app/node_modules/@ruby/wasm-wasi" ]; then
  echo "[run] installing the JS glue (${GLUE_PKG}) into $ROOT/app"
  (cd "$ROOT/app" && printf '{"type":"module"}\n' >package.json &&
    npm install --silent --no-audit --no-fund "$GLUE_PKG" "$WASI_PKG" >/dev/null)
fi

cp "$HERE/ruby_state.mjs" "$HERE/midstack.mjs" "$ROOT/app/"

export RUBY_WASM="$ROOT/ruby+stdlib.wasm"
export SPIKE_DIR="$ROOT/out"
rm -rf "$SPIKE_DIR"
mkdir -p "$SPIKE_DIR"

run_mode() {
  echo "[run] mode=$1 (separate node process)"
  (cd "$ROOT/app" && node ruby_state.mjs "$1" 2>"$SPIKE_DIR/$1.log")
}

# Four independent processes: stage 1 is snapshotted, stage 2 is restored in a
# fresh process and snapshotted again, stage 3 is restored from that snapshot.
run_mode snapshot1
run_mode resume2
run_mode resume3
run_mode control

cat "$SPIKE_DIR/stage1.out" "$SPIKE_DIR/stage2.out" "$SPIKE_DIR/stage3.out" >"$SPIKE_DIR/chain.out"

echo
echo "--- control (one process) ---"
cat "$SPIKE_DIR/control.out"
echo "--- snapshot 1 + restore in a fresh process + snapshot 2 + restore in a fresh process ---"
cat "$SPIKE_DIR/chain.out"
echo

if diff -u "$SPIKE_DIR/control.out" "$SPIKE_DIR/chain.out"; then
  echo "[run] PASS: the restored chain reproduces the control output byte for byte"
else
  echo "[run] FAIL: restored chain differs from the control"
  exit 1
fi

echo
echo "--- snapshot metadata ---"
cat "$SPIKE_DIR/snapshot-1.json"
echo
cat "$SPIKE_DIR/snapshot-2.json"
echo
echo "--- host <-> guest log, stage 2 (restore in a fresh process) ---"
cat "$SPIKE_DIR/resume2.log"

echo
echo "--- mid-stack suspend probe (expected to fail on this binary) ---"
(cd "$ROOT/app" && node midstack.mjs) | tee "$SPIKE_DIR/midstack.log" >/dev/null
if grep -q "saved stack bytes=0" "$SPIKE_DIR/midstack.log"; then
  echo "[run] CONFIRMED: a host-initiated unwind inside a WASI import saves no stack"
  echo "[run]           frames and traps (see $SPIKE_DIR/midstack.log)"
else
  echo "[run] UNEXPECTED: the mid-stack probe behaved differently"
  cat "$SPIKE_DIR/midstack.log"
  exit 1
fi

echo
echo "[run] artefacts: $SPIKE_DIR"
