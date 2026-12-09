#!/usr/bin/env bash
# The native-Rust-host probe (see README.md): boot the pinned upstream CRuby
# WASI reactor in a Rust WebAssembly interpreter, drive the RGSS frame-yield
# fixture of ../wasm-state one frame per rb-eval-string-protect call, snapshot
# at a dialog frame and at a battle frame, restore each in a *fresh native
# process*, and compare with a one-process control run.
#
# No Node anywhere: the pinned ruby.wasm tarball is fetched with curl and
# checked against its sha256, and the host is a Rust binary.
#
#   tests/experimental/wasm-rust-host/run.sh          # the whole probe
#   tests/experimental/wasm-rust-host/run.sh --quick  # build + one control run
#
# Everything it writes lives under $SPIKE_ROOT (default /tmp/susanoo-wasm-state,
# shared with the JavaScript probes) and nothing is written into the repository.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
QUICK=0
[ "${1:-}" = "--quick" ] && QUICK=1

SPIKE_ROOT=${SPIKE_ROOT:-/tmp/susanoo-wasm-state}
SPIKE_DIR=${SPIKE_DIR:-$SPIKE_ROOT/out-rust}
SPIKE_FIXTURES=${SPIKE_FIXTURES:-$SPIKE_ROOT/fixtures}
export SPIKE_ROOT SPIKE_DIR SPIKE_FIXTURES
export RUBY_WASM=${RUBY_WASM:-$SPIKE_ROOT/ruby+stdlib.wasm}
export SPIKE_SRC=${SPIKE_SRC:-$HERE/../wasm-state}

# The pinned package: @ruby/3.4-wasm-wasi@2.10.1 from upstream ruby/ruby.wasm.
RUBY_PKG_TARBALL=ruby-3.4-wasm-wasi-2.10.1.tgz
RUBY_PKG_URL="https://registry.npmjs.org/@ruby/3.4-wasm-wasi/-/${RUBY_PKG_TARBALL}"
# sha256 of the pinned tarball and of the `ruby+stdlib.wasm` inside it: the
# snapshot manifest compares the second, so a different build is refused.
RUBY_PKG_SHA256=2e709bd9eddefe1c5d63e9fc0391a35cce4754e936d8a2f24b8582f6d5c2ea88
RUBY_WASM_SHA256=4b814fc9d13505ea5b4c1f3bd3a7cc7ccca137f551196b9b21f0a7caf9cc5878

say() { printf '[run] %s\n' "$*"; }

# The crate needs the devshell's cargo *and* a C compiler for build scripts (the
# standalone system profile has neither). If either is missing, re-enter through
# the rust devshell.
if ! command -v cargo >/dev/null 2>&1 || ! command -v cc >/dev/null 2>&1; then
  exec nix develop "$ROOT#rust" --option builders '' --command "$0" "$@"
fi

prepare_ruby() {
  [ -f "$RUBY_WASM" ] && return 0
  say "fetching ${RUBY_PKG_URL##*/} (about 30 MB) into $SPIKE_ROOT/pkg"
  mkdir -p "$SPIKE_ROOT/pkg"
  curl -fsSL -o "$SPIKE_ROOT/pkg/$RUBY_PKG_TARBALL" "$RUBY_PKG_URL"
  echo "$RUBY_PKG_SHA256  $SPIKE_ROOT/pkg/$RUBY_PKG_TARBALL" | sha256sum -c -
  tar xzf "$SPIKE_ROOT/pkg/$RUBY_PKG_TARBALL" -C "$SPIKE_ROOT/pkg"
  cp "$SPIKE_ROOT/pkg/package/dist/ruby+stdlib.wasm" "$RUBY_WASM"
  echo "$RUBY_WASM_SHA256  $RUBY_WASM" | sha256sum -c -
}

# Fixture resources: the same keys, bytes and directory layout the JavaScript
# probe creates (frame_yield.mjs's make_fixtures in run-frames.sh), so the two
# hosts can be compared on the same directory.
make_fixtures() {
  rm -rf "$SPIKE_FIXTURES"
  mkdir -p "$SPIKE_FIXTURES/Graphics/Tilesets" "$SPIKE_FIXTURES/Audio/BGM"
  printf 'windowskin fixture v1\n%s\n' "$(seq 1 40 | tr '\n' ' ')" \
    >"$SPIKE_FIXTURES/Graphics/Windowskin.png"
  printf 'field tileset fixture v1\n%s\n' "$(seq 1 200 | tr '\n' ' ')" \
    >"$SPIKE_FIXTURES/Graphics/Tilesets/Field.png"
  printf 'field bgm fixture v1\n' >"$SPIKE_FIXTURES/Audio/BGM/Field.ogg"
}

run_mode() {
  local mode=$1
  say "host $mode (separate process)"
  "$HOST_BIN" "$mode" 2>"$SPIKE_DIR/host-$mode.log"
}

prepare_ruby
make_fixtures
mkdir -p "$SPIKE_DIR"

say "building the native host"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
(cd "$HERE" && cargo build --release)
HOST_BIN=$CARGO_TARGET_DIR/release/host
[ -x "$HOST_BIN" ] || { say "no host binary at $HOST_BIN"; exit 1; }

say "guest fixture: $SPIKE_SRC (read, not copied)"
say "pinned ruby.wasm: $RUBY_WASM"

run_mode probe

if [ "$QUICK" = 1 ]; then
  run_mode control
  say "quick run: $(wc -l <"$SPIKE_DIR/control.out") lines of guest output"
  exit 0
fi

run_mode control
run_mode save1
run_mode resume2
run_mode resume3
run_mode stale

cat "$SPIKE_DIR/stage1.out" "$SPIKE_DIR/stage2.out" "$SPIKE_DIR/stage3.out" \
  >"$SPIKE_DIR/chain.out"

echo
echo "--- control (one native process, 12 host steps, 12 frames) ---"
cat "$SPIKE_DIR/control.out"
echo
echo "--- snapshot at frame 5 + restore in a fresh native process + snapshot at"
echo "    frame 8 + restore in a fresh native process ---"
cat "$SPIKE_DIR/chain.out"
echo

if diff -u "$SPIKE_DIR/control.out" "$SPIKE_DIR/chain.out"; then
  say "PASS: the two restores reproduce the control output byte for byte"
else
  say "FAIL: the restored chain differs from the control"
  exit 1
fi

if grep -q "^HOST-REFUSED refusing to restore" "$SPIKE_DIR/stale.out"; then
  say "PASS: a fresh process refused the snapshot after a resource changed"
  cat "$SPIKE_DIR/stale.out"
else
  say "FAIL: the stale-resource restore was not refused"
  exit 1
fi

# Cross-host check: the JavaScript host of ../wasm-state writes the same guest
# output. Only run when its artefacts are already there (this probe never
# starts Node); a mismatch is reported as a note, not a failure of this host.
NODE_CONTROL=$SPIKE_ROOT/out-frames/control.out
if [ -f "$NODE_CONTROL" ]; then
  if diff -q "$NODE_CONTROL" "$SPIKE_DIR/control.out" >/dev/null; then
    say "PASS: the native host's guest output is byte-identical to the Node host's"
  else
    say "NOTE: the Node host's control.out differs (different fixture run?)"
    diff -u "$NODE_CONTROL" "$SPIKE_DIR/control.out" || true
  fi
else
  say "note: no Node artefacts at $NODE_CONTROL to compare against"
fi

echo
echo "--- snapshot metadata (host manifest included) ---"
cat "$SPIKE_DIR/frames-a.json"
echo
cat "$SPIKE_DIR/frames-b.json"
echo
echo "--- host log, the restore at frame 6 (resource ids re-resolved) ---"
cat "$SPIKE_DIR/host-resume2.log"

echo
say "artefacts: $SPIKE_DIR (fixtures: $SPIKE_FIXTURES)"
