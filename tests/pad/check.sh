#!/usr/bin/env bash
# The physical pad's D-pad, end to end, on the emulator, against a running
# game: the engine's pad source, its buttons, its stick, and what must never
# become one of them.
#
#   tests/pad/build.sh                 # once: the uinput tool (x86_64)
#   adb -s emulator-5554 root           # /dev/uinput is root-only
#   android/dev/install.sh             # the Compose APK (debug build, debug extra)
#   tests/pad/check.sh                 # this script
#
# Every scenario creates a new virtual gamepad through /dev/uinput, so the
# whole Android path runs: InputReader, the native input queue, the engine
# activity, the Rust pad source and the engine's bindings. The assertions read
# the engine's own `pad:` lines from logcat (`crates/susanoo-app/src/
# pad_source.rs`), the same ones the README lists.
#
# The pad source lives in the engine process, so the scenarios run inside the
# fixture game `tests/pad/make.sh` builds (a probe that just keeps ticking),
# started through the launcher's debug extra. The old egui host ran the pad in
# the library too; the Compose launcher has no pad routing of its own (its A/B
# buttons only map to the keyboard), so the library is not where this is
# checked any more.
#
# Scenarios:
#   1. D-pad as keys, first press, no A before it  -> "pad: button 11 down"
#   2. D-pad as ABS_HAT0X/Y                          -> the same four buttons
#   3. D-pad and stick on one device                 -> both work, no repeats
#   4. keyboard arrows and system Back               -> never the pad's; Back
#      opens the Compose pause overlay instead
#   5. focus lost while a direction is held          -> no stuck button
#
# The on-screen pad is the Compose GameControls overlay (a later slice). Its
# planned tags are `game-controls-root`, `game-controls-pad` and
# `game-controls-pad-show`; when the engine screen carries them the visibility
# checks run, and while it does not they are a named SKIP, never a silent pass.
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
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# The engine's pause markers and the Compose overlay's tag (EngineTags).
PARKED="pause: the host parked the game at its next frame boundary"
CONTINUED="pause: the host continued the game"
PAUSE_TAG="engine-pause"
CONTINUE_TAG="engine-pause-continue"
# The pause window's Hide pad / Show pad row (bb1e720): the same visibility as
# the pad's own SHOW PAD.
TOGGLE_TAG="engine-pause-toggle-pad"
# The GameControls overlay (GameControlsTags, agent/game-controls 3ba8513).
CONTROLS_ROOT="game-controls-root"
CONTROLS_PAD="game-controls-pad"
# The pad's own accessible labels: the D-pad's description starts with this
# (`Directional pad, <style>`), and a pad put away draws only SHOW PAD.
PAD_DPAD_PART="Directional pad,"
SHOW_PAD_DESC="Show the on-screen pad"
fail=0
skips=0
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# uia.sh reads these; the pad script itself does not.
# shellcheck disable=SC2034
export UI_PY="$ROOT/tests/android-ui/uia.py"
export UI_WORK="$work"
export UI_REMOTE=/data/local/tmp/susanoo-ui
# The visual references (tests/android-ui/visual/README.md); unset or empty
# references are a named SKIP, never a pass.
export UI_VISUAL_REF="${VISUAL_REFERENCE:-$ROOT/tests/android-ui/visual/reference}"

a() { timeout --kill-after=5 60 adb -s "$SERIAL" "$@" < /dev/null; }
say() { printf '\n== %s\n' "$*"; }
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }
skip() { echo "SKIP: $*"; skips=$((skips + 1)); }
logs() { a logcat -d -s susanoo:I 2>/dev/null; }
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
pad() { a shell "$PAD $*" >/dev/null 2>&1; }
# SwiftShader frames take a moment on the emulator; a log line can trail its
# event by a frame or two. Give the buffer a beat before reading it.
settle() { sleep 2; }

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

# start_game: the pad fixture through the launcher's debug extra, then wait for
# its first tick (the engine is running and the game loop is alive).
start_game() {
  compose_launch_game "$DEVICE_GAMES/PadProbe" || return 1
  wait_for "PAD: tick" 40
}

# controls_present: whether the Compose GameControls overlay is on the screen.
# It is wired into the game activity (3ba8513); a build without it is a real
# regression of this suite, not a state to skip.
controls_present() {
  ui_dump controls >/dev/null 2>&1 || return 1
  ui_has "$CONTROLS_ROOT" && ui_has "$CONTROLS_PAD"
}

# The game's own input count, from the probe's tick lines (`inputs=N`, the RGSS
# button edges it received). It is the last tick's: the probe does not run while
# the game is parked, so the count holds through a pause.
probe_inputs() { logs | grep -F 'PAD: tick' | tail -1 | sed -n 's/.*inputs=\([0-9]*\).*/\1/p'; }
probe_ticks() { logs | grep -cF 'PAD: tick'; }
# wait_new_ticks <mark> <n>: until the probe has logged n ticks after the mark.
wait_new_ticks() {
  local target=$(( $1 + $2 )) i
  for i in $(seq 1 40); do
    [ "$(probe_ticks)" -ge "$target" ] && return 0
    sleep 1
  done
  return 1
}

a wait-for-device
if [ "$(a shell id -u | tr -d '\r')" != 0 ]; then
  echo "the emulator must be root for /dev/uinput: adb -s $SERIAL root" >&2
  exit 2
fi
a shell test -x "$PAD" || {
  echo "no $PAD: run tests/pad/build.sh" >&2
  exit 2
}
a shell pm list packages | grep -q "$APP" || {
  echo "$APP is not installed: run the Compose build (build-smoke.sh --install)" >&2
  exit 2
}
ui_init

say "0. the fixture game runs, and pad input reaches it"
GAME_DIR="${GAME_DIR:-$work/PadProbe}"
[ -f "$GAME_DIR/Game.ini" ] || "$HERE/make.sh" "$GAME_DIR" >/dev/null || {
  echo "the fixture game could not be built" >&2
  exit 2
}
a push "$GAME_DIR" "$DEVICE_GAMES/" >/dev/null 2>&1 || {
  echo "could not push the fixture game" >&2
  exit 2
}
if start_game; then ok "the pad fixture is running"; else
  bad "the pad fixture did not start: $DEVICE_GAMES/PadProbe"
  exit 1
fi

say "1. drift inside the deadzone hides nothing, and a controller is learned"
a logcat -c
pad "sleep 300 axis x 2000 sleep 400 axis x 0 sleep 1200 quit"
settle
expect_at_least 1 "a controller's input arrived"
if ! controls_present; then
  bad "the on-screen controls ($CONTROLS_ROOT/$CONTROLS_PAD) are not on the screen"
fi
if ui_wait_desc_part_visible "$PAD_DPAD_PART" 10 drift-pad; then
  ok "the on-screen pad is still drawn after drift inside the deadzone"
else
  bad "the on-screen pad went away on drift inside the deadzone"
fi

# The pad's layout on the screen the game draws, read from the buttons' real
# bounds (tests/android-ui/layout.py): no two buttons share area, the D-pad's
# subzones nest in it, every button keeps the safe margin, and the D-pad carries
# the preset asked for. Then the picture, against its reference when one is
# committed (tests/android-ui/visual/reference/pad-running.png).
if ui_wait "$CONTROLS_ROOT" 10 pad-layout; then
  pad_args=(--affordance-margin "$(ui_pad_margin_px)")
  [ -n "${PAD_LAYOUT_PRESET:-}" ] && pad_args+=(--preset "$PAD_LAYOUT_PRESET")
  if ui_layout_pad "$CONTROLS_ROOT" "${pad_args[@]}" >"$work/pad-layout.txt" 2>&1; then
    ok "the on-screen pad's buttons do not overlap and keep the safe margin ($(tail -1 "$work/pad-layout.txt"))"
  else
    bad "the on-screen pad breaks a layout rule: $(grep 'layout:' "$work/pad-layout.txt" | tail -n 3 | tr '\n' ' ')"
  fi
  if ui_shot pad-running >/dev/null 2>&1; then
    ui_visual pad-running >"$work/pad-running-visual.txt" 2>&1
    case "$?" in
      0) ok "the on-screen pad's picture matches its reference ($(head -1 "$work/pad-running-visual.txt"))" ;;
      1) bad "the on-screen pad's picture differs from its reference ($(head -1 "$work/pad-running-visual.txt")); side by side: $work/pad-running-side-by-side.png" ;;
      2) bad "the on-screen pad's picture cannot be compared: $(tail -1 "$work/pad-running-visual.txt")" ;;
      *) skip "pad/visual: no reference for pad-running in ${UI_VISUAL_REF:-(unset)}; the screenshot is $work/pad-running.png" ;;
    esac
  else
    bad "pad/visual: no screenshot of the on-screen pad"
  fi
else
  skip "pad/layout: the on-screen pad is not on the screen, so its layout and picture are not checked"
fi

say "2. D-pad as keys: the first press is the pad's, with no A before it"
a logcat -c
# The press is held while the screen is read: the hide has to be visible *while
# the physical pad is in use*. Reading after the tool exits would see the pad
# back (the last pad leaving shows it again), which would hide a redraw bug.
pad "sleep 300 btn up 1 sleep 4000 btn up 0 sleep 800 quit" &
uinput=$!
for _ in $(seq 1 20); do
  case "$(logs)" in *"pad: button 11 down"*) break ;; esac
  sleep 0.5
done
expect 1 "pad: button 11 down"
expect_at_least 1 "a controller's input arrived"
if ui_wait_desc_visible "$SHOW_PAD_DESC" 10 press-hidden &&
  ui_wait_desc_part_gone "$PAD_DPAD_PART" 10 press-pad-gone; then
  ok "a real pad press puts the on-screen pad away while it is held"
  if ui_tap_desc "$SHOW_PAD_DESC" >/dev/null 2>&1 &&
    ui_wait_desc_part_visible "$PAD_DPAD_PART" 10 press-shown; then
    ok "SHOW PAD brings the on-screen pad back"
  else
    bad "SHOW PAD did not bring the pad back (dump: ${UI_XML:-none})"
  fi
else
  bad "the on-screen pad did not hide while a real pad press was held (dump: ${UI_XML:-none})"
fi
wait "$uinput"
sleep 2
expect 1 "pad: button 11 up"
# The device left: the last pad leaving shows the on-screen pad again.
if ui_wait_desc_part_visible "$PAD_DPAD_PART" 10 press-returned; then
  ok "the on-screen pad comes back when the physical pad leaves"
else
  bad "the on-screen pad did not come back after the physical pad left"
fi

say "3. D-pad as ABS_HAT0X/ABS_HAT0Y: the same four buttons"
a logcat -c
pad "sleep 300 axis hatx -1 sleep 400 axis hatx 0 sleep 300 axis haty -1 sleep 400 axis haty 0 sleep 1200 quit"
settle
expect 1 "pad: button 13 down"   # left
expect 1 "pad: button 13 up"
expect 1 "pad: button 11 down"   # up
expect 1 "pad: button 11 up"

a logcat -c
pad "sleep 300 axis hatx 1 sleep 400 axis hatx 0 sleep 300 axis haty 1 sleep 400 axis haty 0 sleep 1200 quit"
settle
expect 1 "pad: button 14 down"   # right
expect 1 "pad: button 12 down"   # down
expect 1 "pad: button 14 up"
expect 1 "pad: button 12 up"

say "4. D-pad and stick on one device: both work, one press each"
a logcat -c
pad "sleep 300 btn south 1 sleep 200 btn south 0 sleep 200 axis x 30000 sleep 300 axis hatx 1 sleep 300 axis hatx 0 sleep 300 axis x 0 sleep 1200 quit"
settle
expect 1 "pad: button 0 down"
expect 1 "pad: button 0 up"
expect 1 "the left stick went past its deadzone (axis 0 at 30000)"
expect 1 "pad: button 14 down"
expect 1 "pad: button 14 up"

say "5. keyboard arrows and system Back are not the pad's"
# `input` is the Virtual keyboard (device -1), never a pad; the app must treat
# its arrows as keys even though the same key code is a pad's when a real pad
# sends it. Back is the host's: on the running game it opens the pause overlay.
compose_hide_ime
a logcat -c
a shell input keyevent KEYCODE_DPAD_UP >/dev/null 2>&1
a shell input keyevent KEYCODE_DPAD_DOWN >/dev/null 2>&1
a shell input keyevent KEYCODE_DPAD_LEFT >/dev/null 2>&1
a shell input keyevent KEYCODE_DPAD_RIGHT >/dev/null 2>&1
expect 0 "pad: button"
# The state before the pause: is the pad drawn, and what the game had received.
ui_dump pre-pause >/dev/null 2>&1
pad_before_pause=0
ui_has "$CONTROLS_PAD" && pad_before_pause=1
inputs_before_pause="$(probe_inputs)"
# The pad as drawn before the pause: its tree (the circles' bounds) and a picture.
cp "$UI_XML" "$work/pad-prepause.xml" 2>/dev/null
ui_shot pad-prepause >/dev/null 2>&1
compose_pause_game back-pause
# The paused screen: the pad is not in its tree (hidden from accessibility under
# the pause, by design), so the pad is judged on this picture, not on the tree.
sleep 2
ui_dump pad-paused >/dev/null 2>&1 && cp "$UI_XML" "$work/pad-paused.xml" 2>/dev/null
ui_shot pad-paused >/dev/null 2>&1
case $? in
  0)
    if [ "$COMPOSE_IME_BACK" = 1 ]; then
      ok "back-pause: the soft keyboard owned the first Back; the game kept running"
    fi
    if wait_for "$PARKED" 15; then
      ok "Back opened the pause overlay, not a pad button"
    else
      bad "Back opened the overlay but logged no pause marker"
    fi
    ;;
  3) bad "back-pause: the IME's Back also parked the game (product bug)" ;;
  2) bad "back-pause: the game never presented its controls" ;;
  *) bad "Back did not open the pause overlay" ;;
esac
# The pause keeps the pad drawn, dimmed under the scrim, and makes it inert
# (bb1e720). Checked on the tree (the pad and the Hide pad row) and on the game's
# own input count, which a leaked press would move.
if [ "$pad_before_pause" = 1 ]; then
  # The pad's drawn circles, from the tree taken while the pad was drawn; those
  # the pause window covers are left out (their pixels are the window's).
  circles_out="$(python3 "$UI_LAYOUT" circles "$work/pad-prepause.xml" --root "$CONTROLS_ROOT" \
    --avoid-xml "$work/pad-paused.xml" --avoid-prefix engine-pause \
    --avoid-margin "$(ui_dp_px 26)" 2>"$work/circles.err")"
  if [ -z "$circles_out" ]; then
    skip "pad/dimmed: no drawn circle of the pad is clear of the pause window ($(cat "$work/circles.err" 2>/dev/null))"
  elif [ ! -s "$work/pad-prepause.png" ] || [ ! -s "$work/pad-paused.png" ]; then
    bad "pad/dimmed: the pad's picture was not taken before or during the pause"
  else
    circle_args=()
    while IFS= read -r line; do circle_args+=(--circle "$line"); done <<<"$circles_out"
    python3 "$UI_VISUAL" dimmed "$work/pad-prepause.png" "$work/pad-paused.png" "${circle_args[@]}" \
      >"$work/pad-dimmed.txt" 2>&1
    case "$?" in
      0) ok "the pad stays drawn under the pause and dimmed, not put away ($(tail -1 "$work/pad-dimmed.txt"))" ;;
      1) bad "the pad is not dimmed under the pause, or is gone: $(grep 'not dimmed' "$work/pad-dimmed.txt" | head -2 | tr '\n' ' ')" ;;
      *) skip "pad/dimmed: the pad's dimming cannot be judged on this picture: $(tail -1 "$work/pad-dimmed.txt")" ;;
    esac
  fi
  if ui_text_has "$TOGGLE_TAG" "Hide pad" --subtree; then
    ok "the pause offers Hide pad while the pad shows"
  else
    bad "the pause does not offer Hide pad (dump: ${UI_XML:-none})"
  fi
  # A touch on the pad while paused: the centre of its first drawn circle, from
  # that same tree (a real touch on the surface, which the pause must swallow).
  first_circle="$(printf '%s\n' "$circles_out" | head -1)"
  if [ -n "$first_circle" ]; then
    tap_x="$(printf '%s' "$first_circle" | cut -d, -f1 | cut -d. -f1)"
    tap_y="$(printf '%s' "$first_circle" | cut -d, -f2 | cut -d. -f1)"
    a shell "input tap $tap_x $tap_y" >/dev/null 2>&1 || true
  fi
else
  skip "pad/paused: the pad was put away before the pause, so there is no dimmed pad under it to check"
fi
# While paused: a physical D-pad press and A, and a touch on the pad.
pad "sleep 200 axis hatx 1 sleep 300 axis hatx 0 sleep 200 btn south 1 sleep 300 btn south 0 sleep 300 quit"
sleep 1
expect 0 "pad: button"
# Continue with the overlay's own button, so the next scenarios see the game.
if ui_tap "$CONTINUE_TAG" >/dev/null 2>&1 && wait_for "$CONTINUED" 15; then
  ok "CONTINUE resumed the game"
else
  bad "the game did not continue after the pause"
fi
ticks_at_resume="$(probe_ticks)"
if ui_wait "$CONTROLS_ROOT" 10 resumed-controls; then
  ok "the on-screen controls came back with the running game"
else
  bad "the on-screen controls did not come back after CONTINUE"
fi
# Inert while paused, read from the game: the input count after the resume must
# equal the count before the pause. A press kept from the game shows here, once
# the probe runs again.
if wait_new_ticks "$ticks_at_resume" 3; then
  inputs_after="$(probe_inputs)"
  if [ -n "$inputs_before_pause" ] && [ "$inputs_after" = "$inputs_before_pause" ]; then
    ok "while paused, the pad's presses and the touch reached the game as nothing (inputs $inputs_before_pause before and after)"
  else
    bad "the game received input while paused: inputs $inputs_before_pause -> ${inputs_after:-none}"
  fi
else
  bad "the game logged no tick after CONTINUE, so its input count is unknown"
fi
# Positive control: the same counter sees a D-pad press while running.
control_before="$(probe_inputs)"
pad "sleep 300 axis hatx 1 sleep 300 axis hatx 0 sleep 800 quit"
wait_new_ticks "$(probe_ticks)" 2 >/dev/null 2>&1
control_after="$(probe_inputs)"
if [ -n "$control_before" ] && [ -n "$control_after" ] && [ "$control_after" -gt "$control_before" ]; then
  ok "a D-pad press while running reaches the game (inputs $control_before -> $control_after): the counter sees the pad"
else
  bad "a D-pad press while running did not reach the game's counter (inputs ${control_before:-none} -> ${control_after:-none})"
fi

# A real touch on the pad's right direction node (ae2e704: the node carries the
# press): the tap goes to the centre of the node's own bounds, from a fresh tree of
# the running game, and the game's input count must rise. The physical pad's press
# above and the paused negatives are the other two sides of this check.
if ui_wait "$CONTROLS_ROOT" 10 touch-dpad && ui_has game-controls-dpad-right; then
  touch_centre="$(ui_center game-controls-dpad-right)"
  touch_mark="$(probe_ticks)"
  touch_before="$(probe_inputs)"
  # shellcheck disable=SC2086 # two coordinates, split on purpose
  a shell input tap $touch_centre >/dev/null 2>&1
  wait_new_ticks "$touch_mark" 2 >/dev/null 2>&1
  touch_after="$(probe_inputs)"
  if [ -n "$touch_before" ] && [ -n "$touch_after" ] && [ "$touch_after" -gt "$touch_before" ]; then
    ok "a real touch on the D-pad's right direction at $touch_centre reaches the game (inputs $touch_before -> $touch_after)"
  else
    bad "a real touch on the D-pad's right direction at $touch_centre did not reach the game's counter (inputs ${touch_before:-none} -> ${touch_after:-none})"
  fi
else
  bad "the D-pad's right direction node (game-controls-dpad-right) is not on the running screen (dump: ${UI_XML:-none})"
fi

say "6. focus lost while a direction is held: nothing is stuck"
fails_before=$fail
a logcat -c
PHASE=/data/local/tmp/uinput-pad-phase
# A tool left over from an earlier run would share the phase path and steal
# this run's script; clear the field before the held device starts.
a shell "pkill -f uinput-pad" >/dev/null 2>&1
a shell rm -f "$PHASE" >/dev/null 2>&1
# One device, alive for the whole scenario: it holds the direction across HOME.
# The test *writes* the release and the second press into the tool's phase file
# (`uinput-pad wait <file>`) once the game is running again, so the events land
# after the return by construction, not after a guessed sleep.
(timeout 240 adb -s "$SERIAL" shell "/data/local/tmp/uinput-pad sleep 300 btn up 1 wait $PHASE" >/dev/null 2>&1) &
uinput=$!
sleep 1
a shell input keyevent KEYCODE_HOME >/dev/null 2>&1
if wait_for "engine: the app went to the background" 20; then
  ok "the engine went to the background"
else
  bad "the engine did not report the background"
fi
sleep 1
if compose_bring_engine_forward; then ok "the game came back"; else
  bad "the game did not come back after HOME"
fi
if wait_for "engine: the app came back to the foreground" 20; then
  ok "the engine came back to the foreground"
else
  bad "the engine did not report the foreground"
fi
if ui_wait "$PAUSE_TAG" 20 held-pause; then
  a shell input keyevent 4 >/dev/null 2>&1
  if wait_for "$CONTINUED" 15; then
    ok "the game continued after the return"
  else
    bad "the game did not continue after the return"
  fi
fi
ui_wait "$CONTROLS_ROOT" 15 held-running || bad "the game was not running before the next press"
if compose_ime_shown; then
  compose_hide_ime || bad "the soft keyboard could not be hidden"
fi
# The held D-pad's events are KEY_UP/KEY_DOWN, delivered to the *focused*
# window: before the phase write, the engine's window must be the input
# dispatcher's focused window, or the events cannot reach the app at all.
focused="$(a shell "dumpsys input | grep -A2 FocusedWindows" 2>/dev/null | tr -d '\r')"
case "$focused" in
  *"dev.susanoo.app.engine.GameActivity"*)
    ok "the engine window has input focus before the held device's phase"
    ;;
  *)
    bad "the engine window does not have input focus before the phase ($(printf '%s' "$focused" | tr '\n' ' '))"
    ;;
esac
# Deterministic phase: the held device's own release and second press, written
# now that the game is running. The tool consumes the file and runs it.
a shell "printf '%s\n' 'btn up 0' 'sleep 300' 'btn up 1' 'sleep 300' 'btn up 0' 'sleep 1200' 'quit' > $PHASE"
wait "$uinput"
if [ -n "$(a shell pgrep -f uinput-pad 2>/dev/null | tr -d '\r')" ]; then
  bad "the held device's tool was left running (its adb shell timed out); killing it"
  a shell "pkill -f uinput-pad" >/dev/null 2>&1
fi
a shell rm -f "$PHASE" >/dev/null 2>&1
settle
expect 2 "pad: button 11 down"
# One up is the release that lands after the return; the press that was held
# across the focus loss was let go by the source (its up is not a new edge).
expect_at_least 1 "pad: button 11 up"
if [ "$fail" -ne "$fails_before" ]; then
  echo "  timestamped pad/pause lines:"
  a logcat -d -v time -s susanoo:I 2>/dev/null |
    grep -E "pad: button 11|pause: the host|engine: the app" | tail -12 | sed 's/^/    /'
  echo "  focus and activity at the failure:"
  a shell "dumpsys input | grep -A2 FocusedWindows" 2>/dev/null | sed 's/^/    /'
  a shell "dumpsys activity activities | grep -m1 topResumedActivity" 2>/dev/null | sed 's/^/    /'
  a shell "pgrep -af uinput-pad" 2>/dev/null | sed 's/^/    /'
fi

say "7. the same, on the second screen's panel (manual, see README)"
skip "pad/panel: the AVD has no presentation display, so the panel (game-controls-panel-*) is not asserted here; the README says how to run it by hand"

a shell am force-stop "$APP" >/dev/null 2>&1

say "result"
if [ "$fail" = 0 ]; then
  echo "all pad checks passed ($skips named skip(s))"
else
  echo "$fail check(s) failed ($skips named skip(s))"
fi
exit "$fail"
