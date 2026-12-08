#!/usr/bin/env bash
# Runs both test games on the emulator in present mode and compares every
# golden frame they save with tests/golden. Prints the SANITY summaries and
# one line per scene: its name and the number of differing pixels (0 is the
# only acceptable result). Exits non-zero if a game did not start, did not
# finish, or any scene differs.
#
#   nix develop .#default -c tests/golden/check.sh
#
# Needs: the APK built with DEBUGGABLE=1 (android/dev/install.sh; the debug
# launch intent is honoured by a debuggable APK only), both games generated
# and pushed to /sdcard/Games (tests/game/README.md), the emulator running.
# The games are started by their device path through the launcher's debug
# launch extra (tests/android-ui/game.sh), not by the library's search box and a
# card tap, so the library's contents and the launcher's layout do not matter.
# Snapshots land in /tmp/golden-now.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT" || exit 1
SERIAL="${SERIAL:-emulator-5554}"
# shellcheck source=../../android/dev/harness.sh
. "$ROOT/android/dev/harness.sh"
# shellcheck source=../android-ui/uia.sh
. "$ROOT/tests/android-ui/uia.sh"
# shellcheck source=../android-ui/game.sh
. "$ROOT/tests/android-ui/game.sh"

a() { adb -s "$SERIAL" "$@"; }
UI_PY="$ROOT/tests/android-ui/uia.py"
UI_WORK="$(mktemp -d)"
UI_REMOTE=/data/local/tmp/susanoo-ui
export UI_PY UI_WORK UI_REMOTE
ui_init
saves=files/data/susanoo/saves
games=/storage/emulated/0/Games
fail=0

a shell setprop debug.susanoo.render present
for d in $(a shell run-as $TEST_APP find "$saves" -type d -name golden | tr -d '\r'); do
  a shell run-as $TEST_APP rm -rf "$d"
done

# run_game <label> <folder> <seconds>: start it by its path, let it run, and
# keep its SANITY lines. The harness clears logcat before the launch, so the
# lines belong to this run and this game.
run_game() {
  local label="$1" folder="$2" seconds="$3" sanity
  if ! compose_launch_game "$games/$folder"; then
    echo "$label: the game did not start (the harness said why)" >&2
    fail=1
    return
  fi
  sleep "$seconds"
  sanity="$(a logcat -d | grep -oE "SANITY: (DONE.*|FAIL.*)|Fatal signal.*")"
  [ -n "$sanity" ] && printf '%s\n' "$sanity" | sed "s/^/$label /"
  case "$sanity" in
    *"SANITY: DONE"*) ;;
    *) echo "$label: no SANITY: DONE in the log" >&2; fail=1 ;;
  esac
  case "$sanity" in
    *"SANITY: FAIL"*) fail=1 ;;
  esac
}

run_game VX SusanooTestVX 40
a shell am force-stop $TEST_APP
sleep 8
run_game XP SusanooTest 100

rm -rf /tmp/golden-now
mkdir -p /tmp/golden-now
for d in $(a shell run-as $TEST_APP find "$saves" -type d -name golden | tr -d '\r'); do
  for f in $(a shell run-as $TEST_APP find "$d" -name '*.png' | tr -d '\r'); do
    rel=${f#"$d"/}; mkdir -p "/tmp/golden-now/$(dirname "$rel")"
    a exec-out run-as $TEST_APP cat "$f" > "/tmp/golden-now/$rel"
  done
done

nix shell nixpkgs#imagemagick --option builders '' -c bash -c '
status=0
for f in $(cd tests/golden && find . -name "*.png" | sort); do
  if [ ! -f "/tmp/golden-now/$f" ]; then echo "$f MISSING"; status=1; continue; fi
  n=$(magick compare -metric AE "tests/golden/$f" "/tmp/golden-now/$f" null: 2>&1 | cut -d" " -f1)
  echo "$f $n"
  [ "$n" = 0 ] || status=1
done
exit $status' || fail=1

if [ "$fail" = 0 ]; then
  echo "every scene matches its golden"
else
  echo "the golden check failed"
fi
exit "$fail"
