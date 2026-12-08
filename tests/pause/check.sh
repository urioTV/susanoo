#!/usr/bin/env bash
# The pause, end to end, on the emulator: the game stops at its frame boundary,
# the soundtrack's position stops with it, and no input reaches the game while
# the pause overlay is up — including across a trip to the home screen.
#
#   android/dev/install.sh            # the Compose APK (debug build, debug extra)
#   tests/pause/check.sh              # this script
#   WITH_WAIT=1 tests/pause/check.sh  # plus the `Graphics.wait` probe
#
# What it proves, against the fixture games `tests/pause/make.sh` builds:
#
#   1. the game runs: `Graphics.frame_count`, `Audio.bgm_pos` and the probe's
#      `System.uptime` all advance;
#   2. BACK opens the Compose pause overlay (`engine-pause` on the screen) and
#      the game stops: no tick of the game at all while the overlay is up,
#      `frame_count` and `bgm_pos` frozen against the wall clock
#      (`System.uptime`), which is what "the audio position stopped" means
#      (`Audio.bgm_pos` would have run on if the pause only muted the mix);
#   3. the keyboard's key (Shift, RGSS A) and the D-pad, pressed with the
#      overlay up, never become game input — not while paused and not after it;
#   4. CONTINUE resumes exactly once and the overlay goes; a second BACK after
#      it opens the pause again rather than leaving the game;
#   5. the pause survives Android's Home: the app is paused by the platform,
#      coming back shows the same pause overlay, and one BACK continues the
#      game — Back closed it rather than opening it;
#   6. (`WITH_WAIT=1`) a pause inside `Graphics.wait` holds the frame count too.
#
# The probe game is `tests/pause/probe.rb`; its log lines are
# `PAUSE: tick fc=… bgm=… uptime=… taps=…`. The engine (the Rust host behind
# the Compose screen) logs the pause itself as
# `pause: the host parked the game at its next frame boundary` /
# `pause: the host continued the game`, and the app's lifecycle as
# `engine: the app went to the background` / `engine: the app came back to the
# foreground`; those markers bound the windows the checks compare.
#
# The game is started by the launcher's debug extra (tests/android-ui/game.sh),
# so no library entry and no launcher tap is involved. The screen is read with
# `uiautomator dump` (tests/android-ui/uia.sh): the overlay, CONTINUE and the
# rest are its stable EngineTags, tapped at their node's bounds.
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
DEVICE_GAMES=/storage/emulated/0/Games
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WITH_WAIT="${WITH_WAIT:-0}"
# The probes' own cadence: `probe.rb` logs every 15 frames, `wait.rb` after
# every `Graphics.wait(40)`. A pause comparison can only be as tight as these.
TICK=15
WAIT_ROUND=40
# The engine's own pause markers (`crates/susanoo-app/src/pause.rs`, reached
# from the Compose overlay through `nativeSetGamePaused`).
PAUSE_OPEN="pause: the host parked the game at its next frame boundary"
PAUSE_CLOSED="pause: the host continued the game"
# The engine process's lifecycle, from its JNI host (`engine_jni.rs`).
BG="engine: the app went to the background"
FG="engine: the app came back to the foreground"
# The Compose pause overlay (`EngineTags` in the engine screen, agent/compose-
# build a04d77a): its tag is the modal itself; the heading and the texts are
# asserted through it.
PAUSE_TAG="engine-pause"
CONTINUE_TAG="engine-pause-continue"
TOGGLE_TAG="engine-pause-toggle-pad"

fail=0
ime_reported=0
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# uia.sh reads these; the pause script itself does not.
# shellcheck disable=SC2034
export UI_PY="$ROOT/tests/android-ui/uia.py"
export UI_WORK="$work"
export UI_REMOTE=/data/local/tmp/susanoo-ui

a() { timeout --kill-after=5 120 adb -s "$SERIAL" "$@" < /dev/null; }
say() { printf '\n== %s\n' "$*"; }
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }
logs() { a logcat -d 2>/dev/null; }

# expect_some <pattern> <what>
expect_some() {
  if grep -qF -- "$1" "$work/dump"; then ok "$2"; else bad "$2: no '$1'"; fi
}
# expect_count <pattern> <want> <what>
expect_count() {
  local got
  got="$(grep -cF -- "$1" "$work/dump")"
  if [ "$got" = "$2" ]; then ok "$3 ($got)"; else bad "$3: want $2 of '$1', got $got"; fi
}
# less <a> <b> <what>: a < b
less() { if awk -v a="$1" -v b="$2" 'BEGIN{exit !(a<b)}'; then ok "$3 ($1 < $2)"; else bad "$3 ($1 !< $2)"; fi; }
# at_most <a> <b> <what>: a <= b
at_most() {
  if awk -v a="$1" -v b="$2" 'BEGIN{exit !(a<=b)}'; then ok "$3 ($1 <= $2)"; else bad "$3 ($1 > $2)"; fi;
}

# wait_for <pattern> [seconds]. The log is captured before it is matched: a
# `grep -q` in the pipe would turn its own SIGPIPE into "not found" under
# `pipefail`, and the engine's log is long enough for that to happen.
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

# field <value-of name=>: the number after `name=` on a probe line
field() { sed -n "s/.*$2=\([0-9.eE-]*\).*/\1/p" <<<"$1"; }

# The last probe line before the first line matching $1. $2 is the probe's
# line pattern (`PAUSE: tick` by default; the wait probe logs `WAIT: wait`).
tick_before() {
  awk -v marker="$1" -v tick="${2:-PAUSE: tick}" '
    $0 ~ marker && !found { print last; found = 1 }
    index($0, tick) { last = $0 }' "$work/dump"
}
# The first probe line after the first line matching $1.
tick_after() {
  awk -v marker="$1" -v tick="${2:-PAUSE: tick}" '
    found && index($0, tick) && !printed { print; printed = 1 }
    $0 ~ marker { found = 1 }' "$work/dump"
}
# How many probe lines sit between the first line matching $1 and the first
# line matching $2.
ticks_between() {
  awk -v a="$1" -v b="$2" -v tick="${3:-PAUSE: tick}" '
    !started && $0 ~ a { started = 1; next }
    started && !done && $0 ~ b { done = 1 }
    started && !done && index($0, tick) { count++ }
    END { print count + 0 }' "$work/dump"
}

# start_game <folder>: the launcher starts the fixture at $DEVICE_GAMES/<folder>
# through the debug extra, and the engine activity takes the screen.
start_game() {
  compose_launch_game "$DEVICE_GAMES/$1"
}

# pause_open <dump-name>: BACK opens the pause overlay; both the engine's own
# marker and the overlay's heading have to be there.
pause_open() {
  local name="${1:-pause-open}" rc
  compose_pause_game "$name"
  rc=$?
  case "$rc" in
    0)
      if [ "$COMPOSE_IME_BACK" = 1 ]; then
        ok "$name: the soft keyboard owned the first Back; the game kept running"
      fi
      if wait_for "$PAUSE_OPEN" 15; then ok "$name: the pause overlay is up"; else
        bad "$name: the engine logged no pause marker"
        return 1
      fi
      return 0
      ;;
    3)
      bad "$name: the IME's Back also parked the game (product bug: hiding the keyboard must not pause)"
      return 1
      ;;
    2) bad "$name: the game never presented its controls"; return 1 ;;
    *)
      bad "$name: Back did not open the pause overlay ($PAUSE_TAG)"
      return 1
      ;;
  esac
}

# pause_continue <dump-name>: BACK on a paused game continues it; the engine
# marker and the overlay leaving are both checked.
pause_continue() {
  local name="${1:-pause-continue}"
  if ! compose_continue_game "$name"; then
    bad "$name: the pause did not continue (no $PAUSE_CLOSED, or the overlay stayed)"
    return 1
  fi
  if [ "$COMPOSE_IME_UNDER_OVERLAY" = 1 ] && [ "$ime_reported" = 0 ]; then
    ime_reported=1
    bad "$name/ime-under-overlay: a key pressed while paused opened the soft keyboard and took the next Back (product bug: GameActivity's IME relay keeps the input connection while paused; min repro: pause, input keyevent 59, Back hides the keyboard instead of resuming)"
  fi
  if wait_for "$PAUSE_CLOSED" 15; then ok "$name: the game continued"; else
    bad "$name: the engine logged no continue marker"
    return 1
  fi
  return 0
}

a wait-for-device
a shell pm list packages | grep -q "$APP" || {
  echo "$APP is not installed: run the Compose build (build-smoke.sh --install)" >&2
  exit 2
}
ui_init

say "0. the fixture game"
GAME_DIR="${GAME_DIR:-$work/PauseProbe}"
[ -f "$GAME_DIR/Game.ini" ] || "$HERE/make.sh" "$GAME_DIR" pause >/dev/null || {
  echo "the fixture game could not be built" >&2
  exit 2
}
a push "$GAME_DIR" "$DEVICE_GAMES/" >/dev/null 2>&1 || {
  echo "could not push the fixture game" >&2
  exit 2
}
ok "the fixture is on the device"

say "1. the game runs"
if start_game PauseProbe; then ok "the probe game is running"; else
  bad "the probe game did not start: $DEVICE_GAMES/PauseProbe"
  exit 1
fi
if wait_for "PAUSE: start" 40; then ok "the probe announced itself"; else
  bad "no PAUSE: start in the log"
fi
sleep 4
logs > "$work/dump"
# The emulator's first frames after a cold boot are slow (SwiftShader compiles
# its pipelines); wait for the game to tick rather than assume a frame rate.
if wait_for "PAUSE: tick" 30; then ok "the game ticks"; else
  bad "the game never ticked"
fi
sleep 3
logs > "$work/dump"
ticks="$(grep -cF 'PAUSE: tick' "$work/dump")"
if [ "$ticks" -ge 2 ]; then ok "the game ticks ($ticks lines)"; else bad "the game did not tick ($ticks lines)"; fi
expect_some "bgm_moved=1" "the soundtrack's position advances"
first="$(grep -m1 -F 'PAUSE: tick' "$work/dump")"
last="$(grep -F 'PAUSE: tick' "$work/dump" | tail -1)"
less "$(field "$first" fc)" "$(field "$last" fc)" "frame_count moved while running"

# The probe's counter must move while the game runs, or "it did not move under
# the overlay" would prove nothing. Shift is the probe's RGSS A. The latch
# replays a press the next snapshot has not seen yet, so poll the probe's lines
# until one shows it (a slow frame must not turn this into a failure of the
# input).
taps_before="$(field "$last" taps)"
a shell input keyevent 59
sleep 1
a shell input keyevent 59
taps_after="$taps_before"
for _ in $(seq 1 10); do
  sleep 1
  logs > "$work/dump"
  last="$(grep -F 'PAUSE: tick' "$work/dump" | tail -1)"
  taps_after="$(field "$last" taps)"
  [ -n "$taps_after" ] && [ "$taps_after" -gt "$taps_before" ] && break
done
less "$taps_before" "$taps_after" "a key the game is given is counted (taps)"

say "2. BACK opens the pause overlay and the game stops"
a logcat -c
# A tick on the near side of the pause: the probe logs one every 15 frames, so
# without waiting for one the log could hold no `frame_count` to compare with.
if wait_for "PAUSE: tick" 10; then ok "a tick before the pause"; else
  bad "no tick before the pause"
fi
sleep 1
pause_open pause-board
sleep 1
# The primary page's wording and rows (bb1e720, the legacy captures): the four
# legacy rows, read from the tree's text (the label is in a child TextView).
ui_dump pause-labels >/dev/null 2>&1
label_ok=1
ui_has_text Paused || label_ok=0
ui_text_is "$CONTINUE_TAG" Continue --subtree || label_ok=0
ui_text_is engine-pause-shortcuts Controls --subtree || label_ok=0
ui_text_has "$TOGGLE_TAG" "Hide pad" --subtree || ui_text_has "$TOGGLE_TAG" "Show pad" --subtree || label_ok=0
ui_text_is engine-pause-leave "Back to library" --subtree || label_ok=0
if [ "$label_ok" = 1 ]; then
  ok "the pause window reads Paused, Continue, Controls, Hide/Show pad, Back to library"
else
  bad "the pause window's rows or labels differ from the legacy window (dump: ${UI_XML:-none})"
fi
# The Controls page (6d780bf) holds the fast-forward chips, the editor and Back.
if compose_open_controls; then
  chips_ok=1
  ui_has_text "Fast-forward" || chips_ok=0
  for n in 1 2 3 4 5; do ui_has "engine-pause-speed-${n}x" || chips_ok=0; done
  if [ "$chips_ok" = 1 ] && ui_has engine-pause-controls-shortcuts && ui_has engine-pause-controls-back; then
    ok "the Controls page holds Fast-forward, 1x-5x, Edit shortcuts and Back"
  else
    bad "the Controls page's rows differ (dump: ${UI_XML:-none})"
  fi
  compose_close_controls || bad "Back from the Controls page did not return to the primary page"
else
  bad "Controls did not open the Controls page (dump: ${UI_XML:-none})"
fi
# Input the overlay must swallow: Shift is the probe's :A (no overlay control
# answers it) and the D-pad moves the overlay's own focus. Three of them, over
# five seconds.
a shell input keyevent 59
a shell input keyevent 22
a shell input keyevent 59
a shell input keyevent 21
a shell input keyevent 59
sleep 5
pause_continue pause-resumed
sleep 2
logs > "$work/dump"
waits_between="$(ticks_between "$PAUSE_OPEN" "$PAUSE_CLOSED")"
if [ "$waits_between" = 0 ]; then ok "not one frame of the game ran under the overlay"; else
  bad "$waits_between frames of the game ran under the overlay"
fi
before="$(tick_before "$PAUSE_OPEN")"
after="$(tick_after "$PAUSE_CLOSED")"
if [ -n "$before" ] && [ -n "$after" ]; then
  ok "a tick on either side of the pause"
  dfc=$(( $(field "$after" fc) - $(field "$before" fc) ))
  dup=$(awk -v a="$(field "$after" uptime)" -v b="$(field "$before" uptime)" 'BEGIN{print a-b}')
  dbgm=$(awk -v a="$(field "$after" bgm)" -v b="$(field "$before" bgm)" 'BEGIN{d=a-b; if (d<0) d=-d; print d}')
  at_most "$dfc" $((2 * TICK + 2)) "Graphics.frame_count froze over the pause"
  less 4 "$dup" "the pause lasted about five seconds"
  # A mixer that ran on muted would advance about the whole wall time; a frozen
  # one only the frames the two ticks sit either side of the pause. The probe's
  # ticks are frame-based, so on a slow emulator both sides grow together and
  # the bound is relative to the measured wall time, not a fixed second count.
  dbgm_half="$(awk -v a="$dup" 'BEGIN{printf "%.3f", a / 2}')"
  less "$dbgm" "$dbgm_half" "Audio.bgm_pos froze over the pause (not muted and running on, $dbgm of $dup s)"
  if [ "$(field "$after" taps)" = "$(field "$before" taps)" ]; then
    ok "no key pressed under the overlay became game input"
  else
    bad "a key pressed under the overlay reached the game: $(field "$before" taps) -> $(field "$after" taps)"
  fi
else
  bad "no probe tick on one side of the pause"
fi

say "3. CONTINUE continues exactly once, and the overlay swallows its keys"
a logcat -c
pause_open pause-continue-board || exit 1
sleep 1
# Keys the overlay owns: Shift is the probe's :A and must never reach the game;
# DOWN and RIGHT only move the overlay's focus. ENTER is not pressed: on the
# Compose overlay it would activate the focused button (CONTINUE), which is the
# next check's own action, not an input leak.
a shell input keyevent 59
a shell input keyevent 20
a shell input keyevent 22
sleep 1
if ui_tap_fresh "$CONTINUE_TAG" pause-continue-tap; then
  if wait_for "$PAUSE_CLOSED" 15; then ok "CONTINUE continued the game"; else
    bad "CONTINUE logged no resume marker"
  fi
  ui_wait_gone "$PAUSE_TAG" 15 pause-continue-gone || bad "the overlay stayed after CONTINUE"
else
  bad "CONTINUE could not be tapped on the overlay"
fi
sleep 2
logs > "$work/dump"
expect_count "$PAUSE_CLOSED" 1 "CONTINUE continued the game exactly once"
expect_count "$PAUSE_OPEN" 1 "the overlay never reopened in between"
before="$(tick_before "$PAUSE_OPEN")"
after="$(tick_after "$PAUSE_CLOSED")"
if [ -n "$before" ] && [ -n "$after" ] &&
  [ "$(field "$after" taps)" = "$(field "$before" taps)" ]; then
  ok "the keys pressed under the overlay never became game input"
else
  bad "a key pressed under the overlay reached the game"
fi
# A BACK while running has to open the pause again, not leave the game.
if pause_open pause-reopened; then ok "BACK opens the pause again after a CONTINUE"; else
  bad "BACK did not open the pause after a CONTINUE"
fi
pause_continue pause-reopened-continue || bad "BACK did not continue the game again"

say "4. the pause survives Android's Home"
a logcat -c
pause_open pause-home || exit 1
sleep 1
a shell input keyevent 3 # HOME
if wait_for "$BG" 20; then ok "the engine went to the background"; else
  bad "the engine did not report the background"
fi
sleep 5
if compose_bring_engine_forward; then ok "the game came back"; else
  bad "the game did not come back after HOME"
fi
if wait_for "$FG" 20; then ok "the engine came back to the foreground"; else
  bad "the engine did not report the foreground"
fi
# The platform paused the game; the overlay is still the pause the player left.
if ui_wait "$PAUSE_TAG" 20 pause-survives-home; then
  ok "the pause window (Paused) survived Home"
else
  bad "the pause did not survive Home"
fi
if compose_continue_game pause-home-continued; then
  ok "one BACK continued the game after Home"
else
  bad "BACK after Home did not continue the game"
fi
sleep 2
logs > "$work/dump"
expect_count "$PAUSE_CLOSED" 1 "one BACK continued the game: the overlay was still up"
expect_count "$PAUSE_OPEN" 1 "the overlay did not open a second time"
expect_some "$BG" "the background is in the log"
expect_some "$FG" "the foreground is in the log"

if [ "$WITH_WAIT" = 1 ]; then
  say "5. a pause inside Graphics.wait holds the frame count too"
  WAIT_DIR="${WAIT_DIR:-$work/WaitProbe}"
  [ -f "$WAIT_DIR/Game.ini" ] || "$HERE/make.sh" "$WAIT_DIR" wait >/dev/null 2>&1
  a push "$WAIT_DIR" "$DEVICE_GAMES/" >/dev/null 2>&1
  if start_game WaitProbe; then ok "the wait probe is running"; else
    bad "the wait probe did not start: $DEVICE_GAMES/WaitProbe"
  fi
  if wait_for "WAIT: start" 60; then ok "the wait probe announced itself"; else
    bad "no WAIT: start in the log"
  fi
  sleep 3
  a logcat -c
  # A WAIT line before the pause: `wait.rb` logs after every `Graphics.wait(40)`,
  # and the comparison needs a frame count on the near side.
  if wait_for "WAIT: wait" 25; then ok "a WAIT line before the pause"; else
    bad "no WAIT line before the pause"
  fi
  pause_open wait-board || exit 1
  sleep 6
  pause_continue wait-continued || exit 1
  # The next WAIT line is a whole `Graphics.wait(40)` away (up to four seconds
  # on this emulator), and the frame count on the far side of the pause is in
  # it. Poll for it rather than guess a sleep.
  for _ in $(seq 1 20); do
    logs > "$work/dump"
    [ -n "$(tick_after "$PAUSE_CLOSED" 'WAIT: wait')" ] && break
    sleep 1
  done
  logs > "$work/dump"
  if [ "$(ticks_between "$PAUSE_OPEN" "$PAUSE_CLOSED" 'WAIT: wait')" = 0 ]; then
    ok "Graphics.wait took no frame while the game was parked"
  else
    bad "Graphics.wait kept drawing while the game was parked"
  fi
  before="$(tick_before "$PAUSE_OPEN" 'WAIT: wait')"
  after="$(tick_after "$PAUSE_CLOSED" 'WAIT: wait')"
  if [ -n "$before" ] && [ -n "$after" ]; then
    dfc=$(( $(field "$after" fc) - $(field "$before" fc) ))
    at_most "$dfc" $((2 * WAIT_ROUND + 2)) "the wait's frame count froze over the pause"
  else
    bad "no WAIT line on one side of the pause"
  fi
fi

say "result"
if [ "$fail" = 0 ]; then
  echo "the pause holds: no frame, no audio position and no input got through"
else
  echo "$fail check(s) failed"
fi
exit $(( fail > 0 ? 1 : 0 ))
