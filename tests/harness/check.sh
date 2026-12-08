#!/usr/bin/env bash
# Unit tests for `android/dev/harness.sh`: the debug launch intent's arguments
# and quoting, the canonical spelling of a game path, the emulator lock, and
# both start modes.
#
#   tests/harness/check.sh
#
# No device and no emulator: a stub `adb` on PATH records every call (one file
# per call, one argument per line) and answers from canned output, so this runs
# anywhere bash does. What it cannot prove is that a real launcher honours the
# extra — that belongs to the Compose launcher and its own test, and the harness
# fails loudly until it does (docs/android.md, *Starting a game for tests*).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HARNESS="$ROOT/android/dev/harness.sh"
fail=0
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }
expect_eq() { # expect_eq <want> <got> <what>
  if [ "$1" = "$2" ]; then ok "$3"; else bad "$3: want [$1], got [$2]"; fi
}
expect_status() { # expect_status <want> <what>
  local got
  got="$(cat "$STUB/status")"
  expect_eq "$1" "$got" "$2"
}
expect_err() { # expect_err <pattern> <what>
  if grep -qF -- "$1" "$STUB/err"; then ok "$2"; else bad "$2: no '$1' in:"$'\n'"$(cat "$STUB/err")"; fi
}
expect_no_call() { # expect_no_call <substring> <what>
  if grep -qF -- "$1" "$STUB"/calls/* 2>/dev/null; then
    bad "$2: a call holds '$1'"
  else
    ok "$2"
  fi
}
expect_call() { # expect_call <substring> <what>
  if calls_holding "$1" >/dev/null; then ok "$2"; else bad "$2: no call holds '$1'"; fi
}
calls_holding() { grep -lF -- "$1" "$STUB"/calls/* 2>/dev/null | head -1; }
expect_argv() { # expect_argv <call file> <what> < expected arguments, one per line
  local file want
  file="$(calls_holding "$1")"
  if [ -z "$file" ]; then bad "$2: no call holds '$1'"; return; fi
  want="$work/argv-want"
  cat > "$want"
  if diff -u "$want" "$file"; then ok "$2"; else bad "$2: the adb arguments differ"; fi
}

# --- the stub adb ------------------------------------------------------------
mkdir -p "$work/bin"
cat > "$work/bin/adb" <<'STUB'
#!/usr/bin/env bash
# Records the call and answers from $ADB_STUB:
#   calls/NNNNN        one argument per line
#   logcat             what `logcat -d` prints; `logcat -c` empties it
#   am-start-out       what `am start -W` prints (default: Status: ok)
#   am-start-status    its exit status (default 0)
#   accept             the game path `am start -W` reports as started
#   game-ini           present: `shell test -f` says the game folder exists
set -u
dir=$ADB_STUB
mkdir -p "$dir/calls"
n=$(printf '%05d' $(($(find "$dir/calls" -type f | wc -l) + 1)))
printf '%s\n' "$@" > "$dir/calls/$n"
args=("$@")
command=''
for i in "${!args[@]}"; do
  if [ "${args[$i]}" = shell ]; then
    command="${args[$((i + 1))]:-}"
    break
  fi
done
case "$command" in
  'test -f '*)
    [ -f "$dir/game-ini" ] && exit 0 || exit 1
    ;;
  'am start'*)
    if [ -s "$dir/accept" ]; then
      printf 'I susanoo : window: starting Probe from %s\n' "$(cat "$dir/accept")" >> "$dir/logcat"
    fi
    case "$command" in
      'am start -W'*)
        if [ -f "$dir/am-start-out" ]; then cat "$dir/am-start-out"; else echo 'Status: ok'; fi
        if [ -s "$dir/am-start-status" ]; then exit "$(cat "$dir/am-start-status")"; fi
        ;;
    esac
    ;;
esac
if [ "${args[2]:-}" = logcat ]; then
  case "${args[3]:-}" in
    -c) : > "$dir/logcat" ;;
    -d) cat "$dir/logcat" 2>/dev/null ;;
  esac
fi
exit 0
STUB
chmod +x "$work/bin/adb"
PATH="$work/bin:$PATH"
export PATH

# --- driving the harness -----------------------------------------------------
# A fresh stub per scenario: the recorded calls are the scenario's own.
scenario() {
  STUB="$work/stub-$1"
  mkdir -p "$STUB/calls"
  export ADB_STUB="$STUB"
  rm -f "$STUB/status" "$STUB/err" "$STUB/out"
  unset SUSANOO_START_MODE SUSANOO_UI_SETTLE SUSANOO_UI_TAP_SETTLE SUSANOO_LAUNCH_TIMEOUT \
    SUSANOO_LAUNCH_COMPONENT SUSANOO_DEBUG_GAME_EXTRA TEST_SERIAL
  : > "$STUB/logcat"
  printf 'x' > "$STUB/game-ini"
}
# run_harness <function> [args...]: source the harness afresh, as a caller
# would, and run one of its functions. `TEST_SERIAL` lets a scenario be the
# phone that must be refused.
run_harness() {
  (
    export SERIAL="${TEST_SERIAL-emulator-5554}"
    # shellcheck source=../../android/dev/harness.sh
    . "$HARNESS"
    "$@"
  ) >"$STUB/out" 2>"$STUB/err"
  printf '%s\n' "$?" > "$STUB/status"
}
start() { run_harness harness_launch_game "$@"; }
canonical() { run_harness harness_canonical_game_dir "$@"; }
quote() { run_harness harness_shell_quote "$@"; }
intent_shell() { run_harness harness_launch_intent_shell "$@"; }

say() { printf '\n== %s\n' "$*"; }

# --- paths -------------------------------------------------------------------
say "1. a game path is spelled the way the library spells it"
scenario paths
for pair in \
  "/sdcard/Games/One|/storage/emulated/0/Games/One" \
  "/mnt/sdcard/Games/One|/storage/emulated/0/Games/One" \
  "/storage/self/primary/Games/One|/storage/emulated/0/Games/One" \
  "/storage/emulated/0/Games/One/|/storage/emulated/0/Games/One" \
  "/storage//emulated/0/./Games/One|/storage/emulated/0/Games/One" \
  "/storage/emulated/0/Games/Two/../One|/storage/emulated/0/Games/One" \
  "/storage/emulated/0/Games/Test VX|/storage/emulated/0/Games/Test VX" \
  "/storage/emulated/0/Games/Lord's Test|/storage/emulated/0/Games/Lord's Test" \
  "/storage/emulated/0/Games/Star*|/storage/emulated/0/Games/Star*"; do
  want="${pair#*|}"; input="${pair%%|*}"
  canonical "$input"
  expect_eq "$want" "$(cat "$STUB/out")" "canonical $input"
done

say "2. what cannot be a game folder is refused"
scenario refuse
for input in "Games/One" "" "/" "/sdcard/../../.." "/storage/../.."; do
  canonical "$input"
  expect_eq 2 "$(cat "$STUB/status")" "refused [$input]"
  if [ -s "$STUB/err" ]; then ok "a reason is printed for [$input]"; else bad "no reason for [$input]"; fi
done

say "3. quoting survives the device shell"
scenario quoting
quote "plain"
expect_eq "'plain'" "$(cat "$STUB/out")" "a plain word is quoted"
quote "two words"
expect_eq "'two words'" "$(cat "$STUB/out")" "a space stays inside the quotes"
quote "Lord's Test"
expect_eq "'Lord'\\''s Test'" "$(cat "$STUB/out")" "an apostrophe is escaped for the device shell"
intent_shell "/storage/emulated/0/Games/Lord's Test"
expect_eq "am start -W -n 'dev.susanoo.app/.launcher.LauncherActivity' -a android.intent.action.MAIN --es 'dev.susanoo.app.extra.DEBUG_GAME_DIR' '/storage/emulated/0/Games/Lord'\\''s Test'" \
  "$(cat "$STUB/out")" "the intent command quotes the path for the device shell"

# --- the emulator lock -------------------------------------------------------
say "4. only emulator-5554 is used, whatever SERIAL says"
scenario phone
export TEST_SERIAL=192.0.2.10:5555
start /storage/emulated/0/Games/One
expect_eq 2 "$(cat "$STUB/status")" "the phone is refused"
expect_err "refusing to run against 192.0.2.10:5555" "the refusal names the device"
if [ -z "$(find "$STUB/calls" -type f -print -quit)" ]; then ok "nothing was sent to the phone"; else bad "adb was called anyway"; fi
export TEST_SERIAL=
start /storage/emulated/0/Games/One
unset TEST_SERIAL
expect_eq 2 "$(cat "$STUB/status")" "an unset SERIAL is refused"

# --- the intent --------------------------------------------------------------
say "5. the launch intent names the exact path, with the agreed extra"
scenario intent
printf 'Status: ok\n' > "$STUB/am-start-out"
printf '%s' "/storage/emulated/0/Games/Lord's Test" > "$STUB/accept"
start "/sdcard/Games/Lord's Test"
expect_status 0 "the launch succeeds once the engine reports the game"
expect_argv "am start -W" "the adb arguments are the agreed intent" <<'ARGV'
-s
emulator-5554
shell
am start -W -n 'dev.susanoo.app/.launcher.LauncherActivity' -a android.intent.action.MAIN --es 'dev.susanoo.app.extra.DEBUG_GAME_DIR' '/storage/emulated/0/Games/Lord'\''s Test'
ARGV
expect_argv "test -f" "the game folder is checked by its canonical path" <<'ARGV'
-s
emulator-5554
shell
test -f '/storage/emulated/0/Games/Lord'\''s Test/Game.ini'
ARGV
expect_no_call "input tap" "no launcher tap is made in intent mode"
expect_no_call "input text" "nothing is typed in intent mode"

say "6. the component is the confirmed launcher, and both names are configurable"
scenario overrides
printf '%s' "/storage/emulated/0/Games/One" > "$STUB/accept"
export SUSANOO_LAUNCH_COMPONENT='dev.susanoo.app/.ComposeMain'
export SUSANOO_DEBUG_GAME_EXTRA='dev.susanoo.app.extra.GAME'
start /storage/emulated/0/Games/One
expect_status 0 "the launch succeeds"
got="$(cat "$(calls_holding 'am start -W')" | tail -1)"
expect_eq "am start -W -n 'dev.susanoo.app/.ComposeMain' -a android.intent.action.MAIN --es 'dev.susanoo.app.extra.GAME' '/storage/emulated/0/Games/One'" \
  "$got" "the overrides reach the intent"

say "7. an intent Android refuses fails the launch"
scenario deliver-error
printf 'Starting: Intent { ... }\nError type 3\nError: Activity class {dev.susanoo.app/dev.susanoo.app.launcher.LauncherActivity} does not exist.\n' > "$STUB/am-start-out"
printf '1' > "$STUB/am-start-status"
start /storage/emulated/0/Games/One
expect_status 1 "the launch fails"
expect_err "am start failed" "am's own error is reported"
expect_eq 0 "$(grep -lF -- '-d' "$STUB"/calls/* 2>/dev/null | wc -l)" "the start marker is not waited for"

say "8. an intent that only opens the library fails, and says why"
scenario not-honoured
printf 'Status: ok\n' > "$STUB/am-start-out"
export SUSANOO_LAUNCH_TIMEOUT=2
start /storage/emulated/0/Games/One
expect_status 1 "the launch fails although am said ok"
expect_err "was not started" "the failure names the missing start"
expect_err "dev.susanoo.app.extra.DEBUG_GAME_DIR" "the failure names the extra"
expect_err "SUSANOO_START_MODE=ui" "the failure names the temporary adapter"

say "9. a missing game folder is caught before the intent"
scenario missing-game
rm -f "$STUB/game-ini"
start /sdcard/Games/One
expect_status 2 "the launch fails on the path"
expect_err "no Game.ini in /storage/emulated/0/Games/One" "the canonical path is in the message"
expect_no_call "am start -W" "nothing is started"

# --- the temporary tap adapter ----------------------------------------------
say "10. the tap adapter is explicit, and still checked against the path"
scenario ui
printf '%s' "/storage/emulated/0/Games/SusanooTestVX" > "$STUB/accept"
export SUSANOO_START_MODE=ui SUSANOO_UI_SETTLE=0 SUSANOO_UI_TAP_SETTLE=0
start /sdcard/Games/SusanooTestVX "Test VX"
expect_status 0 "the adapter starts the game"
expect_argv "input tap 540 180" "the search box is tapped" <<'ARGV'
-s
emulator-5554
shell
input tap 540 180
ARGV
expect_argv "input text" "the words are typed for the launcher" <<'ARGV'
-s
emulator-5554
shell
input text 'Test%sVX'
ARGV
expect_argv "input tap 540 792" "the first result is tapped" <<'ARGV'
-s
emulator-5554
shell
input tap 540 792
ARGV
expect_no_call "--es" "the adapter sends no debug extra"
expect_no_call "am start -W" "the adapter sends no launch intent"

say "11. the adapter cannot pass for the wrong game"
scenario ui-wrong
printf '%s' "/storage/emulated/0/Games/Other" > "$STUB/accept"
export SUSANOO_START_MODE=ui SUSANOO_UI_SETTLE=0 SUSANOO_UI_TAP_SETTLE=0 SUSANOO_LAUNCH_TIMEOUT=2
start /storage/emulated/0/Games/SusanooTestVX "Test VX"
expect_status 1 "a card that opens another game fails the launch"

say "12. an unknown mode and a bad timeout are refused"
scenario mode
export SUSANOO_START_MODE=magic
start /storage/emulated/0/Games/One
expect_eq 2 "$(cat "$STUB/status")" "the mode is refused"
expect_err "neither intent nor ui" "the mode is named"

scenario timeout
export SUSANOO_LAUNCH_TIMEOUT=soon
start /storage/emulated/0/Games/One
expect_eq 2 "$(cat "$STUB/status")" "a timeout that is not a number is refused"
expect_err "SUSANOO_LAUNCH_TIMEOUT=soon" "the timeout is named"

# --- the wrapper -------------------------------------------------------------
say "13. android/dev/launch.sh starts the path it is given"
scenario wrapper
printf '%s' "/storage/emulated/0/Games/One" > "$STUB/accept"
SERIAL=emulator-5554 "$ROOT/android/dev/launch.sh" /sdcard/Games/One 0 > "$STUB/out" 2>"$STUB/err"
expect_eq 0 "$?" "launch.sh exits 0"
if calls_holding "am start -W" >/dev/null; then ok "launch.sh sends the intent"; else bad "launch.sh sent no intent"; fi
SERIAL=192.0.2.10:5555 "$ROOT/android/dev/launch.sh" /sdcard/Games/One 0 > /dev/null 2>"$STUB/err"
expect_eq 2 "$?" "launch.sh refuses the phone"

echo
if [ "$fail" -eq 0 ]; then
  echo "all harness checks passed"
else
  echo "$fail check(s) failed"
fi
exit $((fail > 0 ? 1 : 0))
