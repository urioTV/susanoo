#!/usr/bin/env bash
# Cross-compile the native host for Android (arm64-v8a and x86_64) with the NDK.
#
# This is a *compile* check, not a runtime one: the assignment that produced this
# probe forbade adb, the emulator and pushing anything, so no result here says
# the host runs on Android. What it does say is that the runtime choice (a pure
# Rust interpreter, no JIT, no external process) builds and links against bionic
# for both ABI triples, with only libc and libdl in DT_NEEDED.
#
#   tests/experimental/wasm-rust-host/android-cross.sh [--release]
#
# Artefacts: $CARGO_TARGET_DIR/{aarch64,x86_64}-linux-android/release/host
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
SELF=$HERE/$(basename "${BASH_SOURCE[0]}")
ROOT=$(cd "$HERE/../../.." && pwd)
PROFILE_FLAG=()
[ "${1:-}" = "--release" ] && PROFILE_FLAG=(--release)
PROFILE=debug
[ "${1:-}" = "--release" ] && PROFILE=release

say() { printf '[android] %s\n' "$*"; }

# The NDK side of the toolchain lives in the default devshell. Enter it from the
# repository root: the devshell's start-up runs `gradle --version`, whose cache
# lands in $PRJ_ROOT/.gradle, and the root one is already git-ignored.
if [ -z "${ANDROID_NDK_HOME:-}" ] || ! command -v cargo >/dev/null 2>&1 ||
  ! command -v cc >/dev/null 2>&1; then
  cd "$ROOT"
  exec nix develop "$ROOT#default" --option builders '' --command "$SELF" "$@"
fi

TOOL=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin
API=${API_LEVEL:-21}
[ -x "$TOOL/aarch64-linux-android${API}-clang" ] ||
  { say "no NDK clang for API $API under $TOOL"; exit 1; }

export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}

for triple in aarch64-linux-android x86_64-linux-android; do
  cc_var="CC_${triple//-/_}"
  linker_var="CARGO_TARGET_$(echo "$triple" | tr 'a-z-' 'A-Z_')_LINKER"
  export "$cc_var=$TOOL/${triple}${API}-clang"
  export "$linker_var=$TOOL/${triple}${API}-clang"
  say "cargo build --target $triple (API $API, profile $PROFILE)"
  (cd "$HERE" && cargo build --target "$triple" "${PROFILE_FLAG[@]}")
  artifact="$CARGO_TARGET_DIR/$triple/$PROFILE/host"
  [ -f "$artifact" ] || { say "no artifact at $artifact"; exit 1; }
  say "  $artifact ($(stat -c%s "$artifact") bytes)"
  "$TOOL/llvm-readelf" -h "$artifact" |
    sed -n 's/^ *Machine: */  machine: /p'
  "$TOOL/llvm-readelf" -d "$artifact" |
    sed -n 's/.*(NEEDED).*\[\(.*\)\]/  NEEDED \1/p'
done

say "compile-only: nothing here was executed, and no device or emulator was used"
