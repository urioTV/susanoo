#!/usr/bin/env bash
# Builds the WASI guest once and precompiles it (Wasmtime AOT) for each target
# a package needs. Used by the libretro core (crates/susanoo-libretro/
# build-android.sh) and meant for standalone APK and Linux packaging too.
#
#   crates/susanoo-guest/build-artifacts.sh arm64-v8a x86_64
#   crates/susanoo-guest/build-artifacts.sh x86_64-unknown-linux-gnu
#
# Each argument is an Android ABI (arm64-v8a, x86_64) or a Rust target triple.
# stdout gets one tab-separated line per argument, tagged so that a caller can
# skip any other stdout (a devshell's banner):
#   artifact<TAB><argument><TAB><rust triple><TAB><AOT .cwasm><TAB><stdlib.tar.gz>
# Everything else (build logs) goes to stderr. The stdlib is the same file for
# every target; only the AOT module is per triple.
#
# Layout under $GUEST_OUT (default $GUEST_ROOT/out, GUEST_ROOT defaults to
# target/wasm-guest):
#   susanoo.wasm, stdlib.tar.gz         the guest (built once per call)
#   aot/<triple>/susanoo.cwasm          AOT module for <triple>
#   aot/<triple>/susanoo.cwasm.key      its inputs (wasm sha256, run_guest
#                                       sha256, triple); an AOT whose key
#                                       matches the current inputs is reused
#
# The AOT compiler is the `run_guest` example of susanoo-app (feature
# `wasm-compiler`), built with the cargo of the current shell, so run this in
# `nix develop .#default --option builders ''` (or `.#rust`). The guest build
# re-enters its own pinned toolchain when it needs more tools.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
GUEST_ROOT=${GUEST_ROOT:-$ROOT/target/wasm-guest}
GUEST_OUT=${GUEST_OUT:-$GUEST_ROOT/out}
export GUEST_ROOT GUEST_OUT

say() { printf '[artifacts] %s\n' "$*" >&2; }
fail() {
  printf 'build-artifacts: %s\n' "$*" >&2
  exit 1
}

[ "$#" -ge 1 ] || fail "usage: $0 <abi|triple>...  (e.g. arm64-v8a x86_64)"
command -v cargo >/dev/null 2>&1 || fail "no cargo on PATH: run inside 'nix develop .#default'"

# Android ABI names map to their NDK triples; anything else must already be a
# Rust target triple (its own dash-separated name), which Wasmtime validates.
triple_of() {
  case "$1" in
    arm64-v8a) echo aarch64-linux-android ;;
    x86_64) echo x86_64-linux-android ;;
    *-*-*) echo "$1" ;;
    *) fail "unsupported target: $1 (an ABI such as arm64-v8a or x86_64, or a triple)" ;;
  esac
}
for target in "$@"; do triple_of "$target" >/dev/null; done

# One guest build for all targets. build-guest.sh writes its progress to
# stdout; keep stdout clean for the result lines.
say "guest: building $GUEST_OUT/susanoo.wasm and stdlib.tar.gz"
"$HERE/build-guest.sh" >&2
WASM="$GUEST_OUT/susanoo.wasm"
STDLIB="$GUEST_OUT/stdlib.tar.gz"
[ -s "$WASM" ] || fail "guest build produced no $WASM"
[ -s "$STDLIB" ] || fail "guest build produced no $STDLIB"

# The host compiler: the same example the Wasmtime probe uses.
COMPILER_TARGET="$GUEST_ROOT/target-aot"
say "host AOT compiler: run_guest"
(cd "$ROOT" && CARGO_TARGET_DIR="$COMPILER_TARGET" cargo build --locked --release \
  -p susanoo-app --example run_guest --features wasm-compiler) >&2
COMPILER="$COMPILER_TARGET/release/examples/run_guest"
[ -x "$COMPILER" ] || fail "cargo produced no $COMPILER"

wasm_sha="$(sha256sum "$WASM" | cut -d' ' -f1)"
compiler_sha="$(sha256sum "$COMPILER" | cut -d' ' -f1)"

for target in "$@"; do
  triple="$(triple_of "$target")"
  dir="$GUEST_OUT/aot/$triple"
  aot="$dir/susanoo.cwasm"
  key="$aot.key"
  want="$wasm_sha $compiler_sha $triple"
  mkdir -p "$dir"
  if [ -f "$aot" ] && [ "$(cat "$key" 2>/dev/null || true)" = "$want" ]; then
    say "$triple: reusing $aot"
  else
    say "$triple: precompiling $aot"
    rm -f "$key"
    "$COMPILER" compile "$WASM" "$aot.part" "$triple" >&2
    mv -f "$aot.part" "$aot"
    printf '%s\n' "$want" >"$key"
  fi
  printf 'artifact\t%s\t%s\t%s\t%s\n' "$target" "$triple" "$aot" "$STDLIB"
done
say "done"
