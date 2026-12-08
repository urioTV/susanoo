#!/usr/bin/env bash
# The per-game keyboard shortcuts, end to end, on the emulator.
#
#   android/dev/install.sh            # the Compose APK (debug build, debug extra)
#   tests/pad/build.sh                # the virtual pad (x86_64)
#   adb -s emulator-5554 root         # /dev/uinput is root-only
#   tests/shortcuts/check.sh          # this script
#
# What it is about: a game's own shortcut profile
# (`saves/<folder>-<id8>/shortcuts.json`, the Kotlin `ShortcutsStore` file the
# Rust `shortcuts.rs` used to read) turns a pad button into a keyboard key the
# game reads, and the Extra Keys bar offers the same key to a finger. The
# profile is per game and lives in the game's own data directory, never in the
# game folder.
#
# The Rust shortcut module is gone: the controls model (`ControlsSession`,
# `Shortcuts.kt`) and the in-game controls are Kotlin now, and the host forwards
# a shortcut's scancode to the engine. That forwarding is the game host wiring,
# in progress. This script asks for one Kotlin log line, `shortcuts: loaded`,
# from the host when it loads a game's profile: while the line is absent (the
# wiring is not in the build yet) the checks that need it are named SKIPs —
#   pad button A sends D, the hold it gives the key, and the latch across two
#   sources —
# with the exact requirement in the message, never a silent pass. When the line
# is there they run, against the probe's own `SHORTCUT:` lines.
#
# Checks that do not need the wiring run always: the profile is written in the
# store's schema, and the virtual keyboard's D still reaches the game (the
# engine's key path, which shortcuts must not break).
#
# The game is started through the launcher's debug extra, not a library card.
# The virtual pad is a real Android input device created through /dev/uinput.
#
# The Extra Keys bar's own geometry and hold are unit tests in the Kotlin slice;
# this script does not tap it: the bar's Compose tags are
# `game-controls-extra-keys` / `game-controls-key-<scancode>` (announced), and
# when they are in the engine screen a later step can tap one.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SERIAL="${SERIAL:-emulator-5554}"
# shellcheck source=../../android/dev/harness.sh
. "$ROOT/android/dev/harness.sh"
# shellcheck source=../android-ui/uia.sh
. "$ROOT/tests/android-ui/uia.sh"
# shellcheck source=../android-ui/game.sh
. "$ROOT/tests/android-ui/game.sh"
APP="$TEST_APP"
PAD="${PAD:-/data/local/tmp/uinput-pad}"
DEVICE_GAMES=/storage/emulated/0/Games
DEVICE_DATA=files/data/susanoo
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# The engine host's debug-controls contract (`SusanooControls`, metadata only):
# a debuggable build logs it when the launcher forwards the Boolean extra.
SHORTCUTS_LOADED="shortcuts: loaded"
# The debug-mode Boolean the launcher forwards to the private GameActivity; the
# shortcut suite is the only one that asks for it.
export COMPOSE_DEBUG_CONTROLS=1
fail=0
skips=0
work="$(mktemp -d)"
PROFILE_REL=""
PROFILE_BACKUP="$work/profile-backup.json"
PROFILE_EXISTED=0
PROFILE_TOUCHED=0
restore_profile() {
  [ -n "$PROFILE_REL" ] || return 0
  [ "$PROFILE_TOUCHED" = 1 ] || return 0
  if [ "$PROFILE_EXISTED" = 1 ]; then
    if ! compose_app_restore "$PROFILE_BACKUP" "$PROFILE_REL"; then
      printf 'FAIL: the game profile was not restored byte for byte (backup: %s)\n' "$PROFILE_BACKUP" >&2
      fail=$((fail + 1))
    fi
  else
    if ! compose_app_remove "$PROFILE_REL"; then
      printf 'FAIL: the run created the game profile and it could not be removed\n' >&2
      fail=$((fail + 1))
    fi
  fi
  a shell am force-stop "$APP" >/dev/null 2>&1
}
on_exit() {
  local code=$?
  set +e
  restore_profile
  rm -rf "$work"
  exit "$code"
}
trap on_exit EXIT
# uia.sh reads these; the shortcuts script itself does not.
# shellcheck disable=SC2034
export UI_PY="$ROOT/tests/android-ui/uia.py"
export UI_WORK="$work"
export UI_REMOTE=/data/local/tmp/susanoo-ui

a() { timeout --kill-after=5 120 adb -s "$SERIAL" "$@" < /dev/null; }
say() { printf '\n== %s\n' "$*"; }
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }
skip() { echo "SKIP: $*"; skips=$((skips + 1)); }
logs() { a logcat -d 2>/dev/null; }
count() { logs | grep -c -- "$1"; }
expect() { # expect <count> <pattern>
  local want="$1" what="$2" got
  got="$(count "$what")"
  if [ "$got" = "$want" ]; then ok "$what ($got)"; else bad "$what: want $want, got $got"; fi
}
expect_at_least() {
  local want="$1" what="$2" got
  got="$(count "$what")"
  if [ "$got" -ge "$want" ]; then ok "$what ($got)"; else bad "$what: want >= $want, got $got"; fi
}
ordered() { # ordered <earlier> <later>
  logs | grep -n -E -- "$1|$2" |
    awk -v a="$1" -v b="$2" '{ if ($0 ~ a) la = NR; if (!lb && $0 ~ b) lb = NR }
      END { exit !(la && lb && la < lb) }'
}
run_as() { a shell run-as "$APP" "$@"; }

# wait_for <pattern> [seconds]; captured before matching (no `grep -q` at the
# end of a pipeline whose writer can get SIGPIPE under `pipefail`).
wait_for() {
  local pattern="$1" limit="${2:-40}"
  for _ in $(seq 1 "$limit"); do
    case "$(logs)" in
      *"$pattern"*) return 0 ;;
    esac
    sleep 1
  done
  return 1
}

a wait-for-device
a shell pm list packages | grep -q "$APP" || {
  echo "$APP is not installed: run the Compose build (build-smoke.sh --install)" >&2
  exit 2
}
run_as ls files >/dev/null 2>&1 || {
  echo "run-as cannot read the app's data: the installed APK must be debuggable" >&2
  echo "(the Compose debug build is; build-smoke.sh --install installs it)" >&2
  exit 2
}
a shell test -x "$PAD" || {
  echo "no $PAD: run tests/pad/build.sh" >&2
  exit 2
}
command -v python3 >/dev/null || {
  echo "python3 is needed to compute the game's profile directory" >&2
  exit 2
}
ui_init

say "0. the fixture game and its profile"
GAME_DIR="${GAME_DIR:-$work/ShortcutProbe}"
[ -f "$GAME_DIR/Game.ini" ] || "$HERE/make.sh" "$GAME_DIR" >/dev/null
a push "$GAME_DIR" "$DEVICE_GAMES/" >/dev/null 2>&1 || {
  echo "could not push the fixture game" >&2
  exit 2
}

python3 - "$work" "$DEVICE_GAMES/ShortcutProbe" <<'PY'
import json, sys

out_dir, game_path = sys.argv[1:3]

# `susanoo_core::entry::stable_id`: FNV-1a 64 over the path.
value, prime = 0xCBF29CE484222325, 0x100000001B3
for byte in game_path.replace("\\", "/").encode():
    value ^= byte
    value = (value * prime) & 0xFFFFFFFFFFFFFFFF
identifier = f"{value:016x}"

# One shortcut: keyboard D, sent by the pad's A, and on the Extra Keys bar.
# The schema is `ShortcutsFormat` in the Kotlin store (and the Rust fixture
# `tests/compat/android-controls/shortcuts-v1-rust.json`): key, pad_button,
# touch.
with open(f"{out_dir}/shortcuts.json", "w") as handle:
    json.dump(
        {"version": 1, "shortcuts": [{"key": "D", "pad_button": "A", "touch": True}]},
        handle,
        indent=2,
    )

# The game's own data directory: `<folder>-<first 8 of its id>`, next to its
# saves (`susanoo_core::engine::game_data_dir`).
profile_dir = f"saves/{game_path.rsplit('/', 1)[-1]}-{identifier[:8]}"
with open(f"{out_dir}/profile-dir", "w") as handle:
    handle.write(profile_dir)
PY

profile_dir="$(cat "$work/profile-dir")"
PROFILE_REL="files/data/susanoo/$profile_dir/shortcuts.json"
compose_app_backup "$PROFILE_REL" "$PROFILE_BACKUP"
case $? in
  0) PROFILE_EXISTED=1 ;;
  2) PROFILE_EXISTED=0 ;;
  *)
    echo "the game's shortcuts.json could not be read for a backup; not changing it" >&2
    exit 2
    ;;
esac
PROFILE_TOUCHED=1
if compose_app_write "$work/shortcuts.json" "$PROFILE_REL"; then
  ok "the profile is in the game's own directory ($profile_dir)"
else
  bad "the profile could not be written"
  exit 1
fi
a exec-out run-as "$APP" cat "$DEVICE_DATA/$profile_dir/shortcuts.json" >"$work/profile-read.json" 2>/dev/null
if [ "$(python3 "$ROOT/tests/android-ui/appdata.py" get "$work/profile-read.json" shortcuts.0.key 2>/dev/null)" = D ] &&
  [ "$(python3 "$ROOT/tests/android-ui/appdata.py" get "$work/profile-read.json" shortcuts.0.pad_button 2>/dev/null)" = A ]; then
  ok "the profile reads back as the store's schema (D from pad A)"
else
  bad "the profile does not read back as written" "$work/profile-read.json"
fi

say "1. start the game through the launcher and wait for the probe"
if compose_launch_game "$DEVICE_GAMES/ShortcutProbe"; then
  ok "the launch named $DEVICE_GAMES/ShortcutProbe"
else
  bad "the probe game did not start: $DEVICE_GAMES/ShortcutProbe"
  exit 1
fi
for _ in $(seq 1 40); do
  case "$(logs)" in
    *"SHORTCUT: probe started"*) break ;;
  esac
  sleep 1
done
if wait_for "SHORTCUT: probe started" 1; then
  ok "the probe game is running"
else
  bad "the probe game did not start"
  exit 1
fi

# The host names the profile it loaded (the game data directory's leaf name),
# not the path: `shortcuts: loaded <N> for <leaf>` under `SusanooControls`.
profile_leaf="${profile_dir##*/}"
if wait_for "$SHORTCUTS_LOADED 1 for $profile_leaf" 20; then
  ok "the host loaded the profile's one shortcut ($SHORTCUTS_LOADED 1 for $profile_leaf)"
else
  bad "the host did not log '$SHORTCUTS_LOADED 1 for $profile_leaf' (is the launcher forwarding $COMPOSE_DEBUG_CONTROLS_EXTRA in a debuggable build?)"
fi

# The profile is visible in the game: the Extra Keys bar shows its touch row.
if ui_wait game-controls-extra-keys 20 keys-bar && ui_has_desc "Key D"; then
  ok "the Extra Keys bar shows the profile's Key D"
else
  bad "the Extra Keys bar with Key D is not on the game screen (dump: ${UI_XML:-none})"
fi

say "2. the physical keyboard's D still reaches the game"
compose_hide_ime
# Scope the counts to this press: the probe's start-up and the launch's log
# lines belong to no key, and a previous up would be counted as this one's.
a logcat -c
a shell input keyevent 32
sleep 2
if compose_ime_shown; then
  bad "shortcuts/keyboard-ime-steals: the keyboard's D opened the soft keyboard instead of reaching the game (product bug: the engine's IME relay holds the input connection; min repro: game running, mInputShown=false, input keyevent 32 -> mInputShown=true, no SHORTCUT: D lines)"
else
  expect 1 "SHORTCUT: D raw=down pressex=down"
  expect 1 "SHORTCUT: D raw=up pressex=up"
fi

say "3. the pause menu opens the profile in the engine's shortcut editor"
a logcat -c
compose_pause_game shortcuts-pause
case $? in
  0)
    if [ "$COMPOSE_IME_BACK" = 1 ]; then
      ok "shortcuts-pause: the soft keyboard owned the first Back; the game kept running"
    fi
    if wait_for "pause: the host parked the game at its next frame boundary" 15; then
      ok "the pause overlay is up"
    else
      bad "the pause overlay logged no pause marker"
    fi
    ;;
  3) bad "shortcuts-pause: the IME's Back also parked the game (product bug)" ;;
  2) bad "shortcuts-pause: the game never presented its controls" ;;
  *) bad "the pause overlay did not open" ;;
esac
# The editor is on the Controls page (6d780bf): Controls, then Edit shortcuts.
if compose_open_controls && ui_tap_fresh engine-pause-controls-shortcuts 15 shortcuts-button; then
  if ui_wait engine-shortcuts 15 shortcuts-editor; then
    if ui_has_text "Key D" && ui_has_text "Pad: A"; then
      ok "the editor shows the profile's D row, sent by pad A"
    else
      bad "the editor does not show the D-from-A row (dump: ${UI_XML:-none})"
    fi
    ui_tap_text_fresh "Done" shortcuts-done || bad "the editor's Done could not be tapped"
    if ui_wait engine-pause 15 shortcuts-back-to-pause; then
      ok "Done returned to the pause overlay"
    else
      bad "Done did not return to the pause overlay"
    fi
  else
    bad "the shortcut editor did not open (dump: ${UI_XML:-none})"
  fi
else
  bad "the pause's Controls page or its Edit shortcuts could not be tapped (dump: ${UI_XML:-none})"
fi
# Continue is on the primary page: leave the Controls page the editor came from.
compose_leave_controls_if_open || bad "the pause did not return to its primary page after the editor"
compose_continue_game shortcuts-continued || bad "the game did not continue after the pause"

say "4. the pad's A sends keyboard D, with a real hold, and no pad A"
a logcat -c
a shell "$PAD sleep 400 btn south 1 sleep 1200 btn south 0 sleep 800 quit" >/dev/null 2>&1
sleep 3
expect 1 "SHORTCUT: D raw=down pressex=down"
expect_at_least 1 "SHORTCUT: D held 10 frames"
expect 1 "SHORTCUT: D raw=up pressex=up"
expect 0 "SHORTCUT: pad_a down"
# The host names the mapping too: button 0, scancode 7 (D's USB HID usage).
case "$(logs)" in
  *"shortcuts: pad button 0 sends key 7"* | *"shortcuts: pad button 0 sends key D"*)
    ok "the host logged pad button 0 sending key D (scancode 7)"
    ;;
  *) bad "the host did not log 'shortcuts: pad button 0 sends key 7'" ;;
esac

say "5. one source letting go does not lift another source's hold"
a logcat -c
# The pad holds A (which is D) for the whole scenario; halfway through the
# keyboard taps D; then B is pressed as a marker; then A is released.
a shell "$PAD sleep 400 btn south 1 sleep 1600 btn east 1 sleep 200 btn east 0 sleep 600 btn south 0 sleep 800 quit" \
  >/dev/null 2>&1 &
uinput=$!
sleep 1.4
a shell input keyevent 32
wait "$uinput"
sleep 3
expect 1 "SHORTCUT: D raw=down pressex=down"
expect 1 "SHORTCUT: D raw=up pressex=up"
if ordered "SHORTCUT: D raw=up" "pad: button 1 down"; then
  bad "the keyboard's release lifted the pad's hold"
else
  ok "the pad's hold survived the keyboard's release"
fi

say "6. stop the app"
a shell am force-stop "$APP" >/dev/null 2>&1

say "result"
if [ "$fail" -eq 0 ]; then
  echo "all shortcuts checks passed"
else
  echo "$fail check(s) failed"
fi
exit "$fail"
