#!/usr/bin/env bash
# The shared Android test harness: starts a game by its device path, not by a
# finger on the launcher.
#
# Source this file from a test script; it refuses to run anywhere but the
# project emulator.
#
#   SERIAL=emulator-5554 . android/dev/harness.sh
#   harness_launch_game /storage/emulated/0/Games/SusanooTest \
#     || { echo "the game did not start" >&2; exit 1; }
#
# `harness_launch_game` sends the launcher a debug launch intent naming the
# game's exact, canonical device path:
#
#   am start -W -n dev.susanoo.app/.launcher.LauncherActivity \
#     -a android.intent.action.MAIN \
#     --es dev.susanoo.app.extra.DEBUG_GAME_DIR '/storage/emulated/0/Games/X'
#
# and waits for the engine to say it started *that* game
# (`window: starting <title> from <path>` in logcat). The launcher is
# `dev.susanoo.app.launcher.LauncherActivity`; it accepts the extra only when its
# package is `FLAG_DEBUGGABLE`, canonicalises the path itself and must answer it
# in `onNewIntent` as well. That side is the launcher's half of the contract
# (docs/android.md, *Starting a game for tests*).
#
# The wait is deliberate: "am start said ok" only proves Android delivered the
# intent, and a launcher that ignores the extra opens the library instead. A
# test that keeps tapping afterwards would then time out on a game that never
# began; here it fails at the launch, saying why.
#
# What not to do: do not add a silent fallback to launcher taps. A test whose
# launch was not honoured must fail, not quietly run the old way. The tap
# adapter below (`SUSANOO_START_MODE=ui`) exists only until the Compose
# launcher implements the extra, and it still verifies through the same log
# marker, so a wrong card is a failure rather than a pass.
#
# Environment:
#   SERIAL                          must be emulator-5554 (checked on source)
#   SUSANOO_LAUNCH_COMPONENT        launcher component; default
#                                   dev.susanoo.app/.launcher.LauncherActivity
#   SUSANOO_DEBUG_GAME_EXTRA        the String extra; default
#                                   dev.susanoo.app.extra.DEBUG_GAME_DIR
#   SUSANOO_START_MODE              intent (default) or ui (temporary adapter)
#   SUSANOO_LAUNCH_TIMEOUT          seconds to wait for the start marker (60)
#   SUSANOO_UI_SETTLE               ui adapter: library settle (10 s)
#   SUSANOO_UI_TAP_SETTLE           ui adapter: after each tap (3 s)
#   SUSANOO_UI_SEARCH_TAP           ui adapter: search box, "x y" (540 180)
#   SUSANOO_UI_CARD_TAP             ui adapter: first result, "x y" (540 792)
#
# The harness only reads: it never writes a game folder, and it never touches
# the library file (the path is the argument, so a card's position, the sort
# order and whatever else the emulator holds do not matter).
if [ -z "${SUSANOO_HARNESS_LOADED:-}" ]; then
  SUSANOO_HARNESS_LOADED=1

  HARNESS_APP="${SUSANOO_APP:-dev.susanoo.app}"
  HARNESS_COMPONENT="${SUSANOO_LAUNCH_COMPONENT:-dev.susanoo.app/.launcher.LauncherActivity}"
  HARNESS_GAME_EXTRA="${SUSANOO_DEBUG_GAME_EXTRA:-dev.susanoo.app.extra.DEBUG_GAME_DIR}"
  HARNESS_START_MODE="${SUSANOO_START_MODE:-intent}"
  HARNESS_LAUNCH_TIMEOUT="${SUSANOO_LAUNCH_TIMEOUT:-60}"
  HARNESS_ADB_TIMEOUT="${HARNESS_ADB_TIMEOUT:-120}"
  HARNESS_UI_SETTLE="${SUSANOO_UI_SETTLE:-10}"
  HARNESS_UI_TAP_SETTLE="${SUSANOO_UI_TAP_SETTLE:-3}"
  HARNESS_UI_SEARCH_TAP="${SUSANOO_UI_SEARCH_TAP:-540 180}"
  HARNESS_UI_CARD_TAP="${SUSANOO_UI_CARD_TAP:-540 792}"

  # The one device these scripts may touch. The user's phone is never a test
  # device (AGENTS.md), and a serial picked up from the environment by accident
  # must not become one, so this is not overridable.
  harness_require_emulator() {
    if [ "${SERIAL:-}" = emulator-5554 ]; then
      return 0
    fi
    printf 'harness: refusing to run against %s: the Android tests only ever use emulator-5554\n' \
      "${SERIAL:-an unset SERIAL}" >&2
    exit 2
  }

  harness_require_mode() {
    case "$HARNESS_START_MODE" in
      intent | ui) return 0 ;;
      *)
        printf 'harness: SUSANOO_START_MODE=%s is neither intent nor ui\n' "$HARNESS_START_MODE" >&2
        exit 2
        ;;
    esac
  }

  harness_adb() {
    timeout --kill-after=5 "$HARNESS_ADB_TIMEOUT" adb -s "$SERIAL" "$@" < /dev/null
  }

  # A value quoted for the *device's* shell. The whole device command travels
  # as one adb argument, so the quoting is ours to get right: a game folder may
  # hold a space or an apostrophe, and `adb shell` joins its own arguments
  # without quoting them on older platform-tools.
  harness_shell_quote() {
    local value="$1" escaped
    escaped=$(printf '%s' "$value" | sed "s/'/'\\\\''/g")
    printf "'%s'" "$escaped"
  }

  # The canonical device path of a game folder: absolute, no duplicate or
  # trailing slash, no `.`/`..`, and `/sdcard` and friends spelled the way
  # shared storage is (`/storage/emulated/0`). The launcher canonicalises the
  # path itself; sending the same spelling is what lets the start marker's path
  # be compared with the argument byte for byte.
  #
  # Prints the path; returns 2 with a reason on stderr for anything that cannot
  # be a game folder. Never calls adb.
  harness_canonical_game_dir() {
    local input="${1:-}" alias part result=''
    local -a parts=()
    case "$input" in
      '')
        printf 'harness: the game directory is empty\n' >&2
        return 2
        ;;
      *$'\n'* | *$'\r'*)
        printf 'harness: the game directory has a newline: %q\n' "$input" >&2
        return 2
        ;;
      /*) ;;
      *)
        printf 'harness: the game directory must be an absolute device path: %s\n' "$input" >&2
        return 2
        ;;
    esac
    for alias in /sdcard /mnt/sdcard /storage/self/primary; do
      if [ "$input" = "$alias" ]; then
        input=/storage/emulated/0
      elif [ "${input#"$alias"/}" != "$input" ]; then
        input="/storage/emulated/0/${input#"$alias"/}"
      fi
    done
    # Globbing off: a folder name may hold a `*` and it is a name, not a glob.
    set -f
    local IFS=/
    for part in $input; do
      case "$part" in
        '' | .) ;;
        ..)
          if [ "${#parts[@]}" -eq 0 ]; then
            set +f
            printf 'harness: %s climbs above the storage root\n' "$input" >&2
            return 2
          fi
          unset 'parts[-1]'
          ;;
        *) parts+=("$part") ;;
      esac
    done
    set +f
    for part in ${parts[@]+"${parts[@]}"}; do
      result+="/$part"
    done
    if [ -z "$result" ]; then
      printf 'harness: %s is the storage root, not a game folder\n' "$input" >&2
      return 2
    fi
    printf '%s\n' "$result"
  }

  # The device-side `am start` command for a canonical game path, quoted. This
  # is what the tests pin: the extra's exact name and value, the component, and
  # the fact that the path is one argument all the way down.
  harness_launch_intent_shell() {
    printf 'am start -W -n %s -a android.intent.action.MAIN --es %s %s' \
      "$(harness_shell_quote "$HARNESS_COMPONENT")" \
      "$(harness_shell_quote "$HARNESS_GAME_EXTRA")" \
      "$(harness_shell_quote "$1")"
  }

  harness_logs() {
    harness_adb logcat -d 2>/dev/null | tr -d '\r'
  }

  # Whether the engine reported starting the game at this path. Read line by
  # line rather than through `grep -q`: a caller's `pipefail` turns the SIGPIPE
  # of a grep that found its line into a failure, which would read as "the game
  # never started".
  harness_saw_start() {
    local path="$1" logs line
    logs=$(harness_logs 2>/dev/null) || return 1
    while IFS= read -r line; do
      if [[ $line == *"window: starting "* && $line == *" from $path"* ]]; then
        return 0
      fi
    done <<<"$logs"
    return 1
  }

  harness_wait_for_start() {
    local path="$1" limit="${2:-$HARNESS_LAUNCH_TIMEOUT}" i
    for ((i = 0; i < limit; i++)); do
      harness_saw_start "$path" && return 0
      sleep 1
    done
    return 1
  }

  # Starts a game through the debug launch intent. Returns non-zero if Android
  # did not deliver it; the wait for the start marker is the caller's job.
  harness_launch_intent() {
    local path="$1" command output status failed=0
    command=$(harness_launch_intent_shell "$path")
    harness_adb shell "am force-stop $HARNESS_APP" >/dev/null 2>&1
    sleep 1
    # A marker from an earlier run of the same game would pass for this one.
    harness_adb logcat -c >/dev/null 2>&1
    output=$(harness_adb shell "$command" 2>&1)
    status=$?
    output=${output//$'\r'/}
    if [ -z "$output" ]; then
      printf 'harness: am start said nothing for %s: is %s installed?\n' \
        "$path" "$HARNESS_APP" >&2
      return 1
    fi
    if [ "$status" -ne 0 ]; then
      failed=1
    fi
    case "$output" in
      *Error* | *Exception* | *"does not exist"* | *"Permission Denial"*) failed=1 ;;
    esac
    if [ "$failed" -ne 0 ]; then
      printf 'harness: am start failed for %s:\n%s\n' "$path" "$output" >&2
      return 1
    fi
    return 0
  }

  # The temporary adapter: the library's search box, the first result, a tap.
  # It is the launcher UI, so it is not what any of these tests are about; it
  # stays only while the Compose launcher has no debug launch extra. The words
  # are the search terms (default: the folder's name), and the start is still
  # verified against the engine's own line for the *path*.
  harness_launch_ui() {
    local path="$1" words="${2:-}" query
    if [ -z "$words" ]; then
      words="${path##*/}"
    fi
    query=${words// /%s}
    harness_adb shell "am force-stop $HARNESS_APP" >/dev/null 2>&1
    harness_adb shell 'settings put secure immersive_mode_confirmations confirmed' >/dev/null 2>&1
    # The taps below are the project AVD's portrait geometry.
    harness_adb shell 'settings put system user_rotation 0' >/dev/null 2>&1
    sleep 1
    harness_adb logcat -c >/dev/null 2>&1
    harness_adb shell "am start -n $(harness_shell_quote "$HARNESS_COMPONENT")" >/dev/null 2>&1
    sleep "$HARNESS_UI_SETTLE"
    # shellcheck disable=SC2086 # the geometry is "x y" on purpose
    harness_adb shell "input tap $HARNESS_UI_SEARCH_TAP" >/dev/null 2>&1
    sleep "$HARNESS_UI_TAP_SETTLE"
    harness_adb shell "input text $(harness_shell_quote "$query")" >/dev/null 2>&1
    sleep "$HARNESS_UI_TAP_SETTLE"
    # shellcheck disable=SC2086 # the geometry is "x y" on purpose
    harness_adb shell "input tap $HARNESS_UI_CARD_TAP" >/dev/null 2>&1
    return 0
  }

  harness_missing_start() {
    printf 'harness: %s was not started: no "window: starting ... from %s" in logcat\n' \
      "$1" "$1" >&2
    printf '         within %s s: the launcher must start the game %s names, in a\n' \
      "$HARNESS_LAUNCH_TIMEOUT" "$HARNESS_GAME_EXTRA" >&2
    printf '         debuggable APK (contract: docs/android.md, *Starting a game for tests*).\n' >&2
    printf '         Check `adb -s %s logcat -d | grep "window: starting"`.\n' "$SERIAL" >&2
    if [ "$HARNESS_START_MODE" = intent ] && [ -z "${SUSANOO_START_MODE:-}" ]; then
      printf '         While the launcher does not honour the extra yet, the old tap adapter runs:\n' >&2
      printf '           SUSANOO_START_MODE=ui SUSANOO_LAUNCH_COMPONENT=dev.susanoo.app/.MainActivity\n' >&2
    fi
  }

  # The whole job: canonicalise the path, start the game, wait until the engine
  # reports that game, exactly. $2 names the game for the tap adapter (intent
  # mode ignores it). Returns 1 on a launch that did not happen, 2 on a path
  # that cannot be one.
  harness_launch_game() {
    local path search="${2:-}"
    harness_require_mode
    path=$(harness_canonical_game_dir "${1:-}") || return 2
    if ! harness_adb shell "test -f $(harness_shell_quote "$path/Game.ini")" >/dev/null 2>&1; then
      printf 'harness: no Game.ini in %s on the device: push the game first\n' "$path" >&2
      return 2
    fi
    case "$HARNESS_START_MODE" in
      intent) harness_launch_intent "$path" || return 1 ;;
      ui) harness_launch_ui "$path" "$search" ;;
    esac
    if harness_wait_for_start "$path"; then
      return 0
    fi
    harness_missing_start "$path"
    return 1
  }

  case "$HARNESS_LAUNCH_TIMEOUT" in
    '' | *[!0-9]*)
      printf 'harness: SUSANOO_LAUNCH_TIMEOUT=%s is not a number of seconds\n' \
        "$HARNESS_LAUNCH_TIMEOUT" >&2
      exit 2
      ;;
  esac
  harness_require_emulator
fi
