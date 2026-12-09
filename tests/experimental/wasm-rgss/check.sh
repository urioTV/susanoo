#!/usr/bin/env bash
# The RGSS/wasm frame probe (see README.md).
#
# One devshell, two builds of the same scene records (wasm32 and native) and
# four Node processes that share nothing but a raw memory image and a host
# manifest:
#
#   control   steps 1..12 in one process (reference)
#   save      steps 1..5, then snapshot the guest + the host's scene state
#   resume    a fresh process restores the snapshot, seeds a fresh scene module
#             and steps 6..12
#   refusals  the three fail-closed checks
#
# Artefacts go to $SPIKE_ROOT/out-rgss, fixtures to $SPIKE_ROOT/rgss-fixtures;
# nothing is written into the repository.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
export HERE="$here"
export SPIKE_ROOT="${SPIKE_ROOT:-/tmp/susanoo-wasm-state}"
export WASM_RGSS_TARGET="${WASM_RGSS_TARGET:-/tmp/susanoo-wasm-rgss-target}"
export CARGO_TARGET_DIR="$WASM_RGSS_TARGET"
export OUT="$SPIKE_ROOT/out-rgss"
export FIXTURES="$SPIKE_ROOT/rgss-fixtures"

export RGSS_SRC="$here"
export RGSS_FIXTURES="$FIXTURES"
export SPIKE_DIR="$OUT"
export RGSS_WASM="$WASM_RGSS_TARGET/wasm32-unknown-unknown/release/susanoo_wasm_rgss_probe.wasm"

# The Ruby/WASI runtime, the JS glue and Node come from the sibling experiment's
# bootstrap (same cache, same pinned upstream ruby.wasm). Nothing there changes.
if [ ! -f "$here/../wasm-state/bootstrap.sh" ]; then
  echo "missing $here/../wasm-state/bootstrap.sh" >&2
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT"

# The toolchain (Rust with the wasm32 target, Node) is the wasm-scene probe's
# throwaway flake, reused as it is.
nix develop "path:$here/../wasm-scene/toolchain" --option builders '' -c bash <<'INNER'
set -euo pipefail
cd "$HERE"

echo "[wasm-rgss] cargo gates"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --release
cargo build --release --lib --target wasm32-unknown-unknown
cargo build --release --bin native

# shellcheck source=../../wasm-state/bootstrap.sh
source "$HERE/../wasm-state/bootstrap.sh"
spike_prepare_runtime

# Node resolves @ruby/wasm-wasi from the shared app dir, so the host scripts
# (and the ABI they import) are copied next to the glue. The wasm-state files
# are only read, never written.
cp "$HERE"/host/*.mjs "$SPIKE_APP_DIR/"
cp "$HERE/../wasm-state/ruby_abi.mjs" "$SPIKE_APP_DIR/"

# Fixture resources: placeholder bytes with RGSS-shaped keys. The host hashes
# them to pin a resource identity to content; the 64x48 the manifest declares
# is the placeholder descriptor (a real port would decode the bitmap).
rm -rf "$FIXTURES"
mkdir -p "$FIXTURES/Graphics/Faces" "$FIXTURES/Characters"
printf 'windowskin fixture v1\n%s\n' "$(seq 1 40 | tr '\n' ' ')" \
  >"$FIXTURES/Graphics/Windowskin.png"
printf 'actor1 face fixture v1\n%s\n' "$(seq 1 120 | tr '\n' ' ')" \
  >"$FIXTURES/Graphics/Faces/Actor1.png"
printf 'hero character fixture v1\n%s\n' "$(seq 1 200 | tr '\n' ' ')" \
  >"$FIXTURES/Characters/Hero.png"

run_mode() {
  echo "[wasm-rgss] $1 (separate node process)"
  (cd "$SPIKE_APP_DIR" && node rgss_frame.mjs "$1" 2>"$OUT/$1.log")
}

run_mode control
run_mode save
run_mode resume
run_mode refusals

cat "$OUT/quads-save.txt" "$OUT/quads-resume.txt" >"$OUT/quads-chain.txt"

echo
echo "--- control: frame 5 (mid-dialog, snapshotted here) ---"
sed -n '/^frame 5 sprite/,/^frame 5 end/p' "$OUT/quads-control.txt"
echo "--- control: frame 6 (the first frame after the snapshot) ---"
sed -n '/^frame 6 sprite/,/^frame 6 end/p' "$OUT/quads-control.txt"
echo "--- resume: frame 6, from the fresh process ---"
sed -n '/^frame 6 sprite/,/^frame 6 end/p' "$OUT/quads-resume.txt"
echo

# 1. The cross-process claim: the snapshot + a fresh process + a fresh scene
#    module describe exactly the control quads, frame by frame.
if cmp "$OUT/quads-control.txt" "$OUT/quads-chain.txt"; then
  echo "[wasm-rgss] PASS: save+resume quads are byte-identical to the control" \
    "($(grep -c '^  item ' "$OUT/quads-control.txt") items in" \
    "$(grep -c '^frame .* end ' "$OUT/quads-control.txt") frames)"
else
  diff -u "$OUT/quads-control.txt" "$OUT/quads-chain.txt" | head -40
  echo "[wasm-rgss] FAIL: the restored chain differs from the control"
  exit 1
fi

# 2. Native/wasm parity on the guest-produced descriptions (not on a fixed case
#    list): the native binary replays the control descriptions in order.
"$CARGO_TARGET_DIR/release/native" "$OUT"/desc-control-*.bin >"$OUT/quads-native.txt"
if cmp "$OUT/quads-native.txt" "$OUT/quads-control.txt"; then
  echo "[wasm-rgss] PASS: the native build describes the same quads as the wasm32 module"
else
  diff -u "$OUT/quads-control.txt" "$OUT/quads-native.txt" | head -40
  echo "[wasm-rgss] FAIL: native and wasm32 disagree"
  exit 1
fi

# 3. Fail closed: one refusal per bad id / changed asset, each printed.
if [ "$(grep -c '^HOST-REFUSED' "$OUT/refusals.out")" -ne 3 ]; then
  echo "[wasm-rgss] FAIL: expected three refusals"
  cat "$OUT/refusals.out"
  exit 1
fi
echo "[wasm-rgss] PASS: every bad id and the changed asset were refused"
cat "$OUT/refusals.out"

echo
echo "--- snapshot manifest, host-owned part ---"
node -e '
const m = require(process.env.OUT + "/rgss-a.json");
console.log(JSON.stringify({
  step: m.step,
  suspend: m.suspend,
  formatVersion: m.formatVersion,
  memPages: m.memPages,
  memBytes: m.memBytes,
  asyncifyState: m.asyncifyState,
  retainedSceneRecords: m.retainedSceneRecords,
  spriteIds: m.spriteIds,
  alias: m.alias,
  sceneState: m.sceneState,
}, null, 2));
'
echo
echo "[wasm-rgss] artefacts: $OUT (fixtures: $FIXTURES)"
INNER
