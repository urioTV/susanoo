#!/usr/bin/env bash
# Bounded feasibility probe: an RGSS-shaped game whose Graphics.update is a
# guest-side Fiber.yield, stepped one frame at a time by the host through
# rb-eval-string-protect, snapshotted at a dialog frame and at a battle frame,
# restored in fresh processes, and compared with a one-process control.
#
# It needs the same pinned upstream ruby.wasm build as run.sh (fetched by
# bootstrap.sh into $SPIKE_ROOT, about 30 MB, cached after the first run).
# Everything it writes lives under $SPIKE_ROOT/out-frames and $SPIKE_ROOT/fixtures.
# Nothing is written into the repository.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=bootstrap.sh
source "$HERE/bootstrap.sh"

spike_require_node
spike_prepare_runtime

export SPIKE_DIR="$SPIKE_ROOT/out-frames"
export SPIKE_SRC="$HERE"
export SPIKE_FIXTURES

rm -rf "$SPIKE_DIR"
mkdir -p "$SPIKE_DIR"
cp "$HERE/ruby_abi.mjs" "$HERE/frame_yield.mjs" "$HERE/nested_fiber.mjs" \
  "$SPIKE_APP_DIR/"

# Fixture resources. The bytes are placeholders; the host only hashes them, to
# pin a resource identity to content. The keys are real RGSS-shaped paths.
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
  local script=$1 mode=$2
  echo "[run] ${script} ${mode} (separate node process)"
  (cd "$SPIKE_APP_DIR" && node "$script" "$mode" 2>"$SPIKE_DIR/${script%.mjs}-$mode.log")
}

make_fixtures

run_mode frame_yield.mjs control
run_mode frame_yield.mjs save1
run_mode frame_yield.mjs resume2
run_mode frame_yield.mjs resume3
run_mode frame_yield.mjs restore-stale

cat "$SPIKE_DIR/stage1.out" "$SPIKE_DIR/stage2.out" "$SPIKE_DIR/stage3.out" \
  >"$SPIKE_DIR/chain.out"

echo
echo "--- control (one process, 12 host steps, 12 frames) ---"
cat "$SPIKE_DIR/control.out"
echo
echo "--- snapshot at frame 5 + restore in a fresh process + snapshot at frame 8"
echo "    + restore in a fresh process ---"
cat "$SPIKE_DIR/chain.out"
echo

if diff -u "$SPIKE_DIR/control.out" "$SPIKE_DIR/chain.out"; then
  echo "[run] PASS: the two restores reproduce the control output byte for byte"
else
  echo "[run] FAIL: the restored chain differs from the control"
  exit 1
fi

if grep -q "^HOST-REFUSED refusing to restore" "$SPIKE_DIR/restore-stale.out"; then
  echo "[run] PASS: a fresh process refused the snapshot after a resource changed"
  cat "$SPIKE_DIR/restore-stale.out"
else
  echo "[run] FAIL: the stale-resource restore was not refused"
  exit 1
fi

echo
echo "--- snapshot metadata (host manifest included) ---"
cat "$SPIKE_DIR/frames-a.json"
echo
cat "$SPIKE_DIR/frames-b.json"
echo
echo "--- host log, the restore at frame 6 (resource ids re-resolved) ---"
cat "$SPIKE_DIR/frame_yield-resume2.log"

echo
echo "--- nested-fiber probe ---"
run_mode nested_fiber.mjs control
run_mode nested_fiber.mjs save
run_mode nested_fiber.mjs restore

cat "$SPIKE_DIR/nested-stage1.out" "$SPIKE_DIR/nested-stage2.out" \
  >"$SPIKE_DIR/nested-chain.out"

if diff -u "$SPIKE_DIR/nested-control.out" "$SPIKE_DIR/nested-chain.out"; then
  echo "[run] PASS: the restored chain (two live fibers in the snapshot)"
  echo "[run]       reproduces the control output byte for byte"
else
  echo "[run] FAIL: the restored nested-fiber chain differs from the control"
  exit 1
fi

echo
echo "--- nested-fiber result ---"
grep "^NESTED-FIBER" "$SPIKE_DIR/nested_fiber-restore.log"

echo
echo "[run] artefacts: $SPIKE_DIR (fixtures: $SPIKE_FIXTURES)"
