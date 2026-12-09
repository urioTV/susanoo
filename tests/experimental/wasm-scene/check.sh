#!/usr/bin/env bash
# wasm32 feasibility probe for susanoo-scene (see README.md).
# Runs in the throwaway toolchain flake next to this script; artefacts go to
# $WASM_PROBE_TARGET (default /tmp), never into the tree.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
target="${WASM_PROBE_TARGET:-/tmp/susanoo-wasm-scene-target}"
export CARGO_TARGET_DIR="$target"
cd "$here"

nix develop "path:$here/toolchain" --option builders '' -c bash -c '
  set -euo pipefail
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test --release
  cargo build --release --lib --target wasm32-unknown-unknown
  cargo run -q --release --bin oracle > "$CARGO_TARGET_DIR/native.txt"
  node run-wasm.mjs "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/susanoo_wasm_scene_probe.wasm" > "$CARGO_TARGET_DIR/wasm.txt"
  cmp oracle/expected.txt "$CARGO_TARGET_DIR/native.txt"
  cmp oracle/expected.txt "$CARGO_TARGET_DIR/wasm.txt"
  echo "OK: native and wasm32 oracles identical ($(wc -l < oracle/expected.txt) lines)"
'
