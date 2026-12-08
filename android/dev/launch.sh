#!/usr/bin/env bash
# Starts one game on the emulator by its device path and lets it run.
#
#   android/dev/launch.sh /storage/emulated/0/Games/SusanooTest 100
#   android/dev/launch.sh /sdcard/Games/SusanooTestVX 40 "Test VX"
#
# The path is canonicalised (`/sdcard` is spelled `/storage/emulated/0`, no
# trailing slash) and handed to the launcher as a debug launch intent
# (`android/dev/harness.sh`): no search box, no card tap, nothing that a
# launcher redesign would move. The script returns once the engine has logged
# that it started *that* game and the run's seconds have passed. The third
# argument is the launcher's search words for the temporary tap adapter
# (`SUSANOO_START_MODE=ui`); intent mode ignores it.
#
# Needs adb on PATH (nix develop .#default or .#emulator). The game must be
# pushed already; the library does not have to hold it. The APK must be
# debuggable for the extra to be honoured (android/dev/install.sh builds one).
# Between two launches stop the app and wait a few seconds, or the second one
# can miss (the previous game's restart is still settling).
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SERIAL="${SERIAL:-emulator-5554}"
# shellcheck source=harness.sh
. "$ROOT/android/dev/harness.sh"

game="${1:?the game directory on the device}"
wait="${2:-25}"
search="${3:-}"

harness_launch_game "$game" "$search" || exit 1
sleep "$wait"
