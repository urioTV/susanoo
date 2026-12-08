#!/usr/bin/env bash
# Fast-forward's pace, end to end, on the emulator: what the multiplier buys
# the game, what it must not buy, and where the player's own multiplier is used.
#
#   android/dev/install.sh        # the Compose APK (debug build, debug extra)
#   tests/speed/check.sh          # this script
#   MULTIPLIER=3 PICKER_MULTIPLIER=5 tests/speed/check.sh
#
# What it proves, against the fixture game `tests/speed/make.sh` builds:
#
#   1. at 1x the game runs at its frame rate and every frame is presented (no
#      skipping): the probe's own counter and the presented-frame average agree;
#   2. the player's `fast_forward_multiplier` setting is the speed the pad's
#      `>>` control turns on — the game host reads the setting itself
#      (GameControlsSetup / SpeedPolicy), so a tap on `>>` starts fast-forward
#      at that multiplier and a second tap turns it off;
#   3. a long press on `>>` opens the speed picker (`2x`..`5x`), and a choice
#      there is the speed in force;
#   4. at a higher multiplier the *steps* of the game speed up — the probe walks
#      the way Infinite Fusion's `Game_Character#update_move` walks, so the
#      movement per second of host time is the measure — while the pictures stay
#      at what the device can present (`drawn` < `framed`); nothing is dropped:
#      the game's loop, `Input.update` and `Graphics.frame_count` keep moving;
#   5. the game's own clock keeps up: the probe's `mu` counter (Infinite
#      Fusion's `delta_s`, i.e. `Graphics.delta / 1_000_000`, microseconds) moves
#      at the game's pace, and at 1x it is the host's;
#   6. the pause window's secondary panel chips (`engine-pause-speed-<n>x`, 1x-5x, the one in
#      force selected) choose the speed too, and 1x puts the game back with no
#      leftovers;
#   7. a pause (BACK) and a trip to the home screen do not jump the clock: the
#      frame after the resume is no longer than a frame, and the pace comes back.
#
# Every rate is read from the probe's own `SPEED: tick fc=... now=...` lines,
# where `now` is `Time.now` — Ruby's own clock, the host's, which fast-forward
# must not touch — so a fixture that only counted frames could not tell a
# faster game from a slower clock. `up` (`System.uptime`) is the *game's*
# clock: the check measures how much faster than `now` it runs.
#
# The controls are the Compose game screen's own (GameControlsTags): the pad's
# `>>` control is found by its content description and tapped (a tap) or held
# (`input swipe` from the point to itself, 800 ms: the long press the picker
# needs); the picker and its choices are tags; the pause chips are EngineTags.
# No display coordinate is written down, and nothing here needs the launcher's
# `EXTRA_FAST_FORWARD`: the setting is read by the game host.
set -uo pipefail
export LC_ALL=C   # the rates below are formatted with a dot

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SERIAL="${SERIAL:-emulator-5554}"
# shellcheck source=../../android/dev/harness.sh
. "$ROOT/android/dev/harness.sh"
# shellcheck source=../android-ui/uia.sh
. "$ROOT/tests/android-ui/uia.sh"
# shellcheck source=../android-ui/game.sh
. "$ROOT/tests/android-ui/game.sh"
APP="$TEST_APP"
DATA_PY="$ROOT/tests/android-ui/appdata.py"
DEVICE_GAMES=/storage/emulated/0/Games
# The setting the game host reads (`SpeedPolicy.startingMultiplier`): the
# multiplier `>>` turns on. It has to be one of the picker's options (2x..5x).
MULTIPLIER="${MULTIPLIER:-3}"
# The long-press picker's choice.
PICKER_MULTIPLIER="${PICKER_MULTIPLIER:-5}"
# The pause menu's chips are 1x-5x (SpeedPolicy.chips), the one in force
# selected; this is the chip the pause section chooses.
PAUSE_CHIP_MULTIPLIER="${PAUSE_CHIP_MULTIPLIER:-2}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WINDOW="${WINDOW:-8}"   # seconds per measurement window
# The engine's own pause markers (`crates/susanoo-app/src/pause.rs`).
PARKED="pause: the host parked the game at its next frame boundary"
CONTINUED="pause: the host continued the game"
# The engine process's lifecycle, from its JNI host (`engine_jni.rs`).
BG="engine: the app went to the background"
FG="engine: the app came back to the foreground"
# EngineTags (agent/game-controls 3ba8513).
PAUSE_TAG="engine-pause"
CONTINUE_TAG="engine-pause-continue"
SPEED_TAG_PREFIX="engine-pause-speed-"
# GameControlsTags: the pad's `>>` control and the long-press picker.
TOGGLE_DESC=">>"
PICKER_TAG="game-controls-speed-picker"
PICKER_OPTION_PREFIX="game-controls-speed-picker-"

fail=0
work="$(mktemp -d)"
SETTINGS_REL=files/.config/susanoo/settings.json
SETTINGS_BACKUP="$work/settings-backup.json"
SETTINGS_EXISTED=0
SETTINGS_TOUCHED=0
restore_settings() {
  # Only undo what the run actually changed; a file that was never read back
  # exactly is never written (a missing file used to be mistaken for a readable
  # one because `exec-out cat` exits 0 with the `cat:` error on stdout, and the
  # error text was then restored into settings.json).
  [ "$SETTINGS_TOUCHED" = 1 ] || return 0
  if [ "$SETTINGS_EXISTED" = 1 ]; then
    if ! compose_app_restore "$SETTINGS_BACKUP" "$SETTINGS_REL"; then
      printf 'FAIL: settings.json was not restored byte for byte (backup: %s)\n' "$SETTINGS_BACKUP" >&2
      fail=$((fail + 1))
    fi
  else
    if ! compose_app_remove "$SETTINGS_REL"; then
      printf 'FAIL: the run created settings.json and it could not be removed\n' >&2
      fail=$((fail + 1))
    fi
  fi
  a shell am force-stop "$APP" >/dev/null 2>&1
}
on_exit() {
  local code=$?
  set +e
  restore_settings
  rm -rf "$work"
  exit "$code"
}
trap on_exit EXIT
# uia.sh reads these; the speed script itself does not.
# shellcheck disable=SC2034
export UI_PY="$ROOT/tests/android-ui/uia.py"
export UI_WORK="$work"
export UI_REMOTE=/data/local/tmp/susanoo-ui

a() { timeout --kill-after=5 120 adb -s "$SERIAL" "$@" < /dev/null; }
say() { printf '\n== %s\n' "$*"; }
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }
logs() { a logcat -d 2>/dev/null; }
run_as() { a shell run-as "$APP" "$@"; }

# at_least <a> <b> <what>: a >= b
at_least() { if awk -v a="$1" -v b="$2" 'BEGIN{exit !(a>=b)}'; then ok "$3 ($1 >= $2)"; else bad "$3 ($1 < $2)"; fi; }
# at_most <a> <b> <what>: a <= b
at_most() { if awk -v a="$1" -v b="$2" 'BEGIN{exit !(a<=b)}'; then ok "$3 ($1 <= $2)"; else bad "$3 ($1 > $2)"; fi; }

# wait_for <pattern> [seconds]; captured before matching (no `grep -q` in a
# pipeline whose writer can get SIGPIPE under `pipefail`).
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

# field <line> <name>: the number after `name=` on a probe line
field() { sed -n "s/.*$2=\([0-9.eE-]*\).*/\1/p" <<<"$1"; }

# speed_chip <n>: the EngineTag of the pause overlay's chip for n x.
speed_chip() { printf '%s%sx' "$SPEED_TAG_PREFIX" "$1"; }

# set_multiplier <n>: the player's fast-forward setting, the one the game host
# reads for the `>>` control (Settings::fast_forward_multiplier). Written
# through the verified helper and read back through the app's own JSON reader.
set_multiplier() {
  local got
  printf '{\n  "version": 1,\n  "fast_forward_multiplier": %s\n}\n' "$1" >"$work/settings.json"
  SETTINGS_TOUCHED=1
  compose_app_write "$work/settings.json" "$SETTINGS_REL" || {
    bad "settings.json could not be written"
    return 1
  }
  compose_app_read "$SETTINGS_REL" >"$work/settings-read.json" 2>/dev/null
  got="$(python3 "$DATA_PY" get "$work/settings-read.json" fast_forward_multiplier 2>/dev/null || true)"
  if [ "$got" = "$1" ]; then
    ok "settings.json reads back with fast_forward_multiplier=$1"
  else
    bad "settings.json does not read back the multiplier (want $1, got '${got:-unreadable}')"
    return 1
  fi
}

# open_pause <dump-name>: BACK opens the pause overlay; the engine marker and
# the overlay's tag are both checked.
open_pause() {
  local name="${1:-speed-pause}" rc
  compose_pause_game "$name"
  rc=$?
  case "$rc" in
    0)
      if [ "$COMPOSE_IME_BACK" = 1 ]; then
        ok "$name: the soft keyboard owned the first Back; the game kept running"
      fi
      if ! wait_for "$PARKED" 15; then
        bad "$name: the pause marker never appeared"
        return 1
      fi
      return 0
      ;;
    3)
      bad "$name: the IME's Back also parked the game (product bug)"
      return 1
      ;;
    2) bad "$name: the game never presented its controls"; return 1 ;;
    *) bad "$name: Back did not open the pause overlay"; return 1 ;;
  esac
}

# continue_game <dump-name>: BACK on a paused game continues it.
continue_game() {
  local name="${1:-speed-continue}"
  if ! compose_continue_game "$name"; then
    bad "$name: the pause did not continue (no $CONTINUED, or the overlay stayed)"
    return 1
  fi
  return 0
}

# pause_expect <chip> <dump-name>: pause, check the menu offers 1x-5x and that
# the chip in force is the selected one; leaves the pause overlay up.
pause_expect() {
  local chip="$1" name="$2" label
  open_pause "$name" || return 1
  # The chips are on the Controls page (6d780bf): open it, read, go back.
  if ! compose_open_controls; then
    bad "$name: the pause's Controls page did not open (dump: ${UI_XML:-none})"
    return 1
  fi
  for label in 1 2 3 4 5; do
    if ! ui_has "$(speed_chip "$label")"; then
      bad "$name: the pause menu has no $(speed_chip "$label")"
      return 1
    fi
  done
  ok "$name: the pause menu offers 1x-5x"
  if ui_selected "$chip"; then
    ok "$name: $chip is the selected chip"
  else
    bad "$name: $chip is not selected (dump: ${UI_XML:-none})"
  fi
  compose_close_controls || {
    bad "$name: Back from the Controls page did not return to the pause"
    return 1
  }
  return 0
}

# pause_choose <n> <dump-name>: choose the n x chip in the open pause overlay
# and continue. The speed is set on the paused engine and measured after.
pause_choose() {
  local n="$1" name="$2" chip
  chip="$(speed_chip "$n")"
  compose_open_controls || {
    bad "$name: the pause's Controls page did not open"
    return 1
  }
  if ! ui_tap "$chip"; then
    bad "$name: the $chip chip could not be tapped"
    return 1
  fi
  compose_close_controls || {
    bad "$name: Back from the Controls page did not return to the pause"
    return 1
  }
  if ! ui_tap "$CONTINUE_TAG"; then
    bad "$name: CONTINUE could not be tapped after choosing $n x"
    return 1
  fi
  if ! wait_for "$CONTINUED" 15; then
    bad "$name: CONTINUE logged no continue marker for $n x"
    return 1
  fi
  ui_wait_gone "$PAUSE_TAG" 15 "$name-continued" || {
    bad "$name: the pause overlay stayed after CONTINUE"
    return 1
  }
  return 0
}

# toggle_fast_forward <dump-name>: a tap on the pad's `>>` control.
toggle_fast_forward() {
  local name="${1:-speed-toggle}"
  if ! ui_tap_desc_fresh "$TOGGLE_DESC" "$name"; then
    bad "the pad's $TOGGLE_DESC control could not be tapped"
    return 1
  fi
  return 0
}

# start_game: the fixture at $DEVICE_GAMES/SpeedProbe, by its path through the
# launcher's debug extra.
start_game() {
  compose_launch_game "$DEVICE_GAMES/SpeedProbe"
}

# measure <label> [seconds]: a window of the probe's own lines, reduced to the
# rates they imply. Writes `frame=`, `drawn=`, `tiles=`, `mu=` and `delta=` to
# `$work/rate-<label>` as well, so a failure can be read afterwards.
measure() {
  local label="$1" secs="${2:-$WINDOW}"
  R_frame=0; R_drawn=0; R_tiles=0; R_mu=0; R_clock=0; R_delta=0; R_taps=0
  a logcat -c
  sleep "$secs"
  logs > "$work/dump-$label"
  python3 - "$label" "$work/dump-$label" "$work/rate-$label" <<'PY'
import re, sys
label, path, out = sys.argv[1:4]
rows = []
for line in open(path, errors="replace"):
    if "SPEED: tick" not in line:
        continue
    fields = dict(re.findall(r"(\w+)=([-0-9.eE]+)", line))
    rows.append({k: float(v) for k, v in fields.items()})
if len(rows) < 2:
    print(f"NOT_ENOUGH_LINES=1")
    raise SystemExit
first, last = rows[0], rows[-1]
span = last["now"] - first["now"]               # the host's seconds
game = last["up"] - first["up"]                 # the game's seconds
frames = last["fc"] - first["fc"]
rate = {
    "frame": frames / span,                       # steps of the game per host second
    "drawn": last["fps"],                         # presented frames per second
    "tiles": (last["step"] - first["step"]) / span / 128.0,   # the walk, per host second
    "mu": (last["mu"] - first["mu"]) / span,      # IF's delta_s mover (60 px per game second)
    "clock": (game / span) if span else 0.0,      # the game's clock against the host's
    "delta": last["d"],                           # the last Graphics.delta (microseconds)
    "taps": last["taps"],
    "lines": len(rows),
}
with open(out, "w") as handle:
    for key, value in rate.items():
        handle.write(f"{key}={value}\n")
print(rate.get("frame", 0.0))
PY
  # shellcheck disable=SC2046
  while IFS='=' read -r key value; do printf -v "R_$key" '%s' "$value"; done < "$work/rate-$label"
  if [ "$R_frame" = 0 ]; then bad "$label: the probe logged $WINDOW s of nothing"; return 1; fi
  printf '   %-24s steps/s=%.1f drawn/s=%.1f tiles/s=%.2f mu/s=%.1f clock=%.2fx delta=%.0fus taps=%s\n' \
    "$label" "$R_frame" "$R_drawn" "$R_tiles" "$R_mu" "$R_clock" "$R_delta" "$R_taps"
}

# expect_1x <label>: a window that has to be normal speed, with nothing skipped.
expect_1x() {
  local label="$1"
  at_most "$R_clock" 1.4 "$label: System.uptime is the host clock at 1x"
  at_least "$(awk -v a="$R_frame" -v b="$R_drawn" 'BEGIN{print (b>0)?a/b:0}')" 0.7 \
    "$label: the game's steps are its pictures"
  at_most "$(awk -v a="$R_frame" -v b="$R_drawn" 'BEGIN{print (b>0)?a/b:0}')" 1.4 \
    "$label: no picture is skipped"
  at_least "$R_frame" 8 "$label: the game runs"
  at_most "$R_delta" 500000 "$label: Graphics.delta is a frame, not a pause (microseconds)"
}

# expect_pace <label> <multiplier>: a fast-forwarded window, against the 1x base.
expect_pace() {
  local label="$1" m="$2"
  at_least "$(awk -v a="$R_frame" -v b="$base_frame" 'BEGIN{print (b>0)?a/b:0}')" \
    "$(awk -v m="$m" 'BEGIN{print m*0.7}')" \
    "$label: the steps speed up with ${m}x (and the settings' $MULTIPLIER is what >> turns on)"
  at_least "$R_frame" "$(awk -v m="$m" 'BEGIN{print m*40*0.7}')" \
    "$label: and reach the multiplied frame budget (40 x $m x 0.7)"
  at_least "$(awk -v a="$R_tiles" -v b="$base_tiles" 'BEGIN{print (b>0)?a/b:0}')" \
    "$(awk -v m="$m" 'BEGIN{print m*0.7}')" \
    "$label: the walk speeds up with the multiplier"
  at_least "$(awk -v a="$R_frame" -v b="$R_drawn" 'BEGIN{print (b>0)?a/b:0}')" 1.3 \
    "$label: the pictures stay at the display's rate while the steps run ahead"
  at_least "$(awk -v a="$R_mu" -v b="$base_mu" 'BEGIN{print (b>0)?a/b:0}')" \
    "$(awk -v m="$m" 'BEGIN{print m*0.7}')" \
    "$label: the game's clock runs at the multiplier"
  at_least "$R_clock" "$(awk -v m="$m" 'BEGIN{print m*0.7}')" \
    "$label: System.uptime runs at ${m}x while Time.now does not"
  at_most "$R_clock" "$(awk -v m="$m" 'BEGIN{print m*1.4}')" \
    "$label: and no faster than the multiplier"
  at_least "$base_mu" 30 "$label: Graphics.delta is microseconds (60 px a second, not 60 a game lifetime)"
}

# The command line's checks are only meaningful if the game really runs.
a wait-for-device
a shell pm list packages | grep -q "$APP" || {
  echo "$APP is not installed: run the Compose build (build-smoke.sh --install)" >&2
  exit 2
}
run_as ls files >/dev/null 2>&1 || {
  echo "run-as cannot read the app's data: the installed APK must be debuggable" >&2
  exit 2
}
if ! command -v python3 >/dev/null; then
  echo "python3 is needed to read the settings back" >&2
  exit 2
fi
# The run writes the player's fast-forward setting; back the file up exactly
# (or record that there is none) before anything is written, and put it back on
# the way out. A failed or mistrusted read aborts before the first write.
compose_app_backup "$SETTINGS_REL" "$SETTINGS_BACKUP"
case $? in
  0) SETTINGS_EXISTED=1 ;;
  2) SETTINGS_EXISTED=0 ;;
  *)
    echo "the app's settings.json could not be read for a backup; not changing it" >&2
    exit 2
    ;;
esac
command -v python3 >/dev/null || {
  echo "python3 is needed to parse the probe's lines" >&2
  exit 2
}
ui_init

GAME_DIR="${GAME_DIR:-/tmp/SpeedProbe}"
[ -f "$GAME_DIR/Game.ini" ] || "$HERE/make.sh" "$GAME_DIR" >/dev/null || {
  echo "the fixture game could not be built" >&2
  exit 2
}
a push "$GAME_DIR" "$DEVICE_GAMES/" >/dev/null 2>&1 || {
  echo "could not push the fixture game" >&2
  exit 2
}

say "1. the game starts at 1x, though the player's multiplier is ${MULTIPLIER}x"
if ! set_multiplier "$MULTIPLIER"; then
  bad "the player's multiplier could not be written; not starting the game"
  exit 1
fi
if start_game; then ok "the probe game is running"; else
  bad "the probe game did not start: $DEVICE_GAMES/SpeedProbe"
  exit 1
fi
if wait_for "SPEED: tick" 40; then ok "the probe is ticking"; else
  bad "the probe logged no tick"
  logs > "$work/dump-start"
  exit 1
fi
sleep 2   # warm-up: the first frames of a cold start are not what we measure
measure "1x-start"
base_frame="$R_frame"; base_tiles="$R_tiles"; base_mu="$R_mu"
expect_1x "1x-start"

say "2. the pad's >> turns the settings' ${MULTIPLIER}x on, and off again"
if toggle_fast_forward speed-toggle-on; then
  ok "the pad's >> control was tapped"
else
  bad "the pad's >> control is not on the screen"
fi
sleep 1
measure "remembered-${MULTIPLIER}x"
expect_pace "remembered-${MULTIPLIER}x" "$MULTIPLIER"
# The chip in force is the player's setting: the pause menu selects it.
if pause_expect "$(speed_chip "$MULTIPLIER")" pause-remembered; then
  continue_game "pause-remembered-continued" || exit 1
fi
if toggle_fast_forward speed-toggle-off; then
  ok "the pad's >> control was tapped again"
else
  bad "the pad's >> control is not on the screen"
fi
sleep 1
measure "off-again"
expect_1x "off-again"

say "3. a long press on >> opens the picker, and 5x is put in force"
if ui_hold_desc "$TOGGLE_DESC" 800 speed-hold; then
  ok "the pad's >> control was held"
else
  bad "the pad's >> control is not on the screen"
fi
picker_works=0
if ui_wait "$PICKER_TAG" 10 speed-picker; then
  ok "the long press opened the speed picker"
  if ui_has "${PICKER_OPTION_PREFIX}${PICKER_MULTIPLIER}x"; then
    if ui_tap "${PICKER_OPTION_PREFIX}${PICKER_MULTIPLIER}x"; then
      if ui_wait_gone "$PICKER_TAG" 4 speed-picker-closed; then
        picker_works=1
        ok "the picker's ${PICKER_MULTIPLIER}x was chosen and the picker closed"
      else
        # The picker's own buttons must work; its modal scrim consumes every
        # touch in the Initial pass (GameControlsOverlay.kt consumeTouches), so
        # a press never reaches them. Report it as the product bug it is, then
        # dismiss the picker with Back (its CANCEL is eaten too) and put the
        # speed in force through the pause menu, which is a real control.
        bad "speed/picker-choice: tapping the picker's ${PICKER_MULTIPLIER}x left the picker up (product bug: the modal scrim eats the buttons' presses; min repro in tests/speed/README.md)"
        a shell input keyevent 4 >/dev/null 2>&1
        ui_wait_gone "$PICKER_TAG" 10 speed-picker-dismissed || bad "the picker could not be dismissed with Back"
      fi
    else
      bad "the picker's ${PICKER_MULTIPLIER}x could not be tapped"
    fi
  else
    bad "the picker does not offer ${PICKER_MULTIPLIER}x (dump: ${UI_XML:-none})"
  fi
else
  bad "the long press did not open the speed picker (dump: ${UI_XML:-none})"
fi
# 5x through the pause menu's own chip, whether the picker worked or not: the
# engine's fast-forward semantics are the same control behind both.
if open_pause pause-5x && compose_open_controls; then
  if ui_has "$(speed_chip "$PICKER_MULTIPLIER")"; then
    if ui_tap "$(speed_chip "$PICKER_MULTIPLIER")" && compose_close_controls && ui_tap "$CONTINUE_TAG" && wait_for "$CONTINUED" 15 &&
      ui_wait_gone "$PAUSE_TAG" 15 pause-5x-continued; then
      ok "the pause menu's $(speed_chip "$PICKER_MULTIPLIER") was chosen"
    else
      bad "the pause menu's $(speed_chip "$PICKER_MULTIPLIER") could not be chosen"
    fi
  else
    bad "the pause menu has no $(speed_chip "$PICKER_MULTIPLIER")"
  fi
fi
sleep 1
measure "five-x"
expect_pace "five-x" "$PICKER_MULTIPLIER"
if [ "$picker_works" = 1 ]; then
  ok "the picker's own choice was used for the 5x window (the pause chip agreed)"
fi
# A tap of a real key still reaches the game while frames are being skipped:
# the input path is per step, not per picture. The soft keyboard is hidden
# first; a key that *shows* it is taken by the IME, which is a product bug in
# the engine's IME relay, not an input-path failure, and is reported as such.
taps_before="$(awk -v t="$R_taps" 'BEGIN{printf "%d", t}')"
compose_hide_ime
for _ in 1 2 3 4 5 6; do a shell input keyevent 22 >/dev/null 2>&1; done
sleep 1
measure "input-${PICKER_MULTIPLIER}x" 3
at_least "$R_frame" "$(awk -v m="$PICKER_MULTIPLIER" 'BEGIN{print m*40*0.7}')" \
  "while stepping fast the game keeps its frame budget"
if compose_ime_shown; then
  bad "speed/input-ime-steals: a key pressed while the game runs opened the soft keyboard instead of reaching it (product bug: the engine's IME relay holds the input connection; min repro: game running, mInputShown=false, input keyevent 22 -> mInputShown=true, probe taps unchanged)"
elif [ "$R_taps" -lt "$((taps_before + 1))" ]; then
  bad "input still reaches the game while stepping fast ($R_taps < $((taps_before + 1)))"
else
  ok "input still reaches the game while stepping fast"
fi

say "4. the pause menu's chip ${PAUSE_CHIP_MULTIPLIER}x, then 1x"
# The picker chose ${PICKER_MULTIPLIER}x: the pause menu must show it selected.
if pause_expect "$(speed_chip "$PICKER_MULTIPLIER")" pause-picker; then
  if pause_choose "$PAUSE_CHIP_MULTIPLIER" pause-chip-choice; then
    ok "the pause overlay's $(speed_chip "$PAUSE_CHIP_MULTIPLIER") was chosen"
  else
    bad "fast-forward could not be chosen from the pause overlay"
  fi
  sleep 1
  measure "pause-chip-${PAUSE_CHIP_MULTIPLIER}x"
  expect_pace "pause-chip-${PAUSE_CHIP_MULTIPLIER}x" "$PAUSE_CHIP_MULTIPLIER"
  if pause_expect "$(speed_chip "$PAUSE_CHIP_MULTIPLIER")" pause-chip-selected; then
    if pause_choose 1 pause-back-1x; then
      ok "the pause overlay's $(speed_chip 1) was chosen"
    else
      bad "1x could not be chosen from the pause overlay"
    fi
    sleep 1
    measure "back-1x"
    expect_1x "back-1x"
  fi
fi

say "5. a pause and the home screen do not jump the clock"
open_pause "resume-board" || exit 1
sleep 3
continue_game "resumed-board" || exit 1
measure "resumed" 4
at_most "$R_delta" 500000 "the first frame after the pause is no pause"
at_most "$(awk -v a="$R_frame" -v b="$R_drawn" 'BEGIN{print (b>0)?a/b:0}')" 1.4 \
  "and the pace is 1x again"

a shell input keyevent 3 >/dev/null 2>&1     # HOME
if wait_for "$BG" 20; then ok "the engine went to the background"; else
  bad "the engine did not report the background"
fi
sleep 3
if compose_bring_engine_forward; then ok "the game came back"; else
  bad "the game did not come back after HOME"
fi
if wait_for "$FG" 20; then ok "the engine came back to the foreground"; else
  bad "the engine did not report the foreground"
fi
# The platform paused the game: the overlay is up, and CONTINUE resumes it.
if ui_wait "$PAUSE_TAG" 20 home-paused; then
  ok "the platform's pause shows the pause overlay"
else
  bad "no pause overlay after the return"
fi
continue_game "home-continued" || exit 1
measure "home" 4
at_most "$R_delta" 500000 "the first frame after the home screen is no pause"
at_least "$R_frame" 20 "the game runs again after the home screen"

say "6. a reset (F12) does not jump the clock"
# The run's clock is the process's, so a reset (the scripts restart, the
# process does not) may not move it: not back to zero, not forward by the
# reset's own duration.
before="$(logs | grep -F 'SPEED: tick' | tail -1)"
up_before="$(field "$before" up)"
starts_before="$(logs | grep -cF 'SPEED: start')"
a shell input keyevent 142 >/dev/null 2>&1     # KEYCODE_F12: reset
restarted=0
for _ in $(seq 1 20); do
  sleep 1
  if [ "$(logs | grep -cF 'SPEED: start')" -gt "$starts_before" ]; then restarted=1; break; fi
done
if [ "$restarted" = 1 ]; then ok "the game restarted (a new SPEED: start)"; else
  bad "the reset never restarted the game"
fi
# The restart's own line is read *before* the measurement window clears the
# log: it is the run's clock at the moment the scripts came back.
after="$(logs | grep -F 'SPEED: start' | tail -1)"
up_after="$(field "$after" up)"
sleep 2
measure "reset" 4
expect_1x "reset"
at_least "$up_after" "$up_before" "the game's clock never runs backwards over a reset"
at_most "$(awk -v a="$up_after" -v b="$up_before" 'BEGIN{print a-b}')" 10 \
  "and does not leap over it (seconds of game, $up_before -> $up_after)"

a shell am force-stop "$APP" >/dev/null 2>&1

say "result"
if [ "$fail" = 0 ]; then
  echo "all speed checks passed"
else
  echo "$fail check(s) failed"
fi
exit "$fail"
