#!/usr/bin/env bash
# Builds the virtual gamepad test tool for the emulator's ABI and pushes it.
#
#   tests/pad/build.sh            # x86_64 (the project AVD)
#   ABI=arm64-v8a tests/pad/build.sh
#
# Run inside `nix develop .#default` (the NDK's clang is what builds it). The
# binary is a static NDK executable, so nothing has to be installed on the
# device: it is pushed to /data/local/tmp and run there. The emulator needs
# root for /dev/uinput: `adb -s emulator-5554 root`.
set -euo pipefail

: "${ANDROID_NDK_HOME:?run inside 'nix develop .#default'}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SERIAL="${SERIAL:-emulator-5554}"
ABI="${ABI:-x86_64}"
case "$ABI" in
  x86_64) TRIPLE=x86_64-linux-android ;;
  arm64-v8a) TRIPLE=aarch64-linux-android ;;
  *)
    echo "unknown ABI: $ABI" >&2
    exit 2
    ;;
esac
OUT="$ROOT/android/out/uinput-pad-$ABI"

CC="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/$TRIPLE"28-clang
[ -x "$CC" ] || {
  echo "no NDK compiler at $CC" >&2
  exit 1
}
mkdir -p "$ROOT/android/out"
"$CC" -O1 -static -o "$OUT" "$ROOT/tests/pad/uinput-pad.c"
echo "==> $OUT"

adb -s "$SERIAL" push "$OUT" /data/local/tmp/uinput-pad >/dev/null
adb -s "$SERIAL" shell chmod 755 /data/local/tmp/uinput-pad
echo "==> pushed to $SERIAL:/data/local/tmp/uinput-pad"
