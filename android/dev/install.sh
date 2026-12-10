#!/usr/bin/env bash
# Builds the Compose application — the Kotlin/Compose launcher plus the JNI
# engine (libsusanoo.so with embedded Ruby and SoundFont) — for the emulator and
# installs it. This is the regular build entrypoint; the legacy NativeActivity
# APK (android/build-apk.sh) still builds, but nothing here uses it.
#
#   android/dev/install.sh                 # from the repository root, outside nix
#   SERIAL=emulator-5554 android/dev/install.sh
#
# Environment is forwarded to android/compose/build-apk.sh (see its header):
# ABIS, PROFILE, API, SERIAL, STRIP, BUILD_RUBY, CARGO_TARGET_DIR, WASM. The
# standard build embeds the WASI guest (WASM=1); WASM=0 is the native-engine
# comparison build and is only accepted with PROFILE=debug.
#
# The Ruby prerequisites are the mkxp-z fork: runtime/ruby-host/build.sh all
# and runtime/ruby-android/build.sh all (or BUILD_RUBY=1, the default, builds a
# missing one); the WASI guest is built by crates/susanoo-guest/build-artifacts.sh.
# Logs: /tmp/susanoo-compose-apk.log.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
SERIAL="${SERIAL:-emulator-5554}"
ABIS="${ABIS:-x86_64}"
PROFILE="${PROFILE:-release}"
log=/tmp/susanoo-compose-apk.log

ABIS="$ABIS" PROFILE="$PROFILE" SERIAL="$SERIAL" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/t-susanoo-compose}" \
  nix develop .#default --option builders '' -c ./android/compose/build-apk.sh --install "$@" >"$log" 2>&1
status=$?
if [ "$status" != 0 ]; then
  grep -E "^build-apk:|^error|error\[" -A6 "$log" | head -40 || tail -30 "$log"
  exit "$status"
fi
tail -8 "$log"
