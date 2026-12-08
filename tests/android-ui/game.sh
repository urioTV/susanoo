#!/usr/bin/env bash
# Shared game-session helpers for the Android regression suites (pause, speed,
# pad, shortcuts, android-ui).
#
# The Compose application has two activities in two tasks: the launcher
# (`LauncherActivity`, the icon) and the engine (`GameActivity`, process
# `:engine`, task affinity `dev.susanoo.app.engine`). The launcher starts the
# engine through an explicit, non-exported intent, and the engine is where the
# Rust pad, pause and fast-forward live. Every suite therefore starts a game
# the same way — the launcher's debug launch extra, `am start -W` at
# `LauncherActivity` — and then reads the engine's own log and screen.
#
# Source after android/dev/harness.sh (emulator lock, canonical paths, quoting)
# and after the caller's `a()` wrapper:
#
#   SERIAL=emulator-5554 . android/dev/harness.sh
#   a() { ... adb -s "$SERIAL" ...; }
#   . tests/android-ui/game.sh
#   compose_launch_game /storage/emulated/0/Games/SusanooTest
#
# `compose_launch_game` fails loudly when the launcher does not honour the
# extra (the log line `debug: direct game <path>` is the launcher's own
# statement that it did) and when the engine activity never comes up. It never
# falls back to tapping the launcher: a start that did not happen is reported.
set -uo pipefail

# The package under test and its components come from package.sh (the
# allowlisted SUSANOO_TEST_PACKAGE), never from the environment directly: an
# override here could point a suite at an arbitrary package.
# shellcheck source=package.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/package.sh"
COMPOSE_APP="$TEST_APP"
COMPOSE_LAUNCHER_COMPONENT="$TEST_LAUNCHER_COMPONENT"
COMPOSE_ENGINE_COMPONENT="$TEST_ENGINE_COMPONENT"
COMPOSE_ENGINE_CLASS="$TEST_ENGINE_CLASS"
COMPOSE_LAUNCHER_CLASS="$TEST_LAUNCHER_CLASS"
# The extras are names in the code (their namespace stays dev.susanoo.app).
COMPOSE_DEBUG_EXTRA="${COMPOSE_DEBUG_EXTRA:-dev.susanoo.app.extra.DEBUG_GAME_DIR}"
# The engine's explicit debug-mode Boolean (`GameActivity.EXTRA_DEBUG_CONTROLS`):
# only a debuggable build honours it, and only the shortcut suite asks for it,
# to read the `SusanooControls` contract lines.
COMPOSE_DEBUG_CONTROLS_EXTRA="${COMPOSE_DEBUG_CONTROLS_EXTRA:-dev.susanoo.app.engine.extra.DEBUG_CONTROLS}"
COMPOSE_START_TIMEOUT="${COMPOSE_START_TIMEOUT:-45}"

# The resumed activity, captured rather than piped into `grep -q`: under a
# caller's `pipefail` the SIGPIPE of an early-exiting grep would read as "no".
compose_resumed_activity() {
  local dump
  dump="$(a shell dumpsys activity activities 2>/dev/null | tr -d '\r' |
    grep -m1 -E 'ResumedActivity|topResumedActivity')"
  printf '%s\n' "$dump"
}

# The component of the resumed activity, parsed out of the line rather than
# compared whole:
#   topResumedActivity=ActivityRecord{ecc495b u0 dev.susanoo.app/.launcher.LauncherActivity t48}
# prints dev.susanoo.app.launcher.LauncherActivity: the class, whichever form the
# platform used. The shorthand (".x") is shown for a class inside the package
# (the default); the full class is shown for the clone, whose package is
# dev.susanoo.app.parity while its classes stay in dev.susanoo.app.
compose_resumed_component() {
  local line component full
  line="$(compose_resumed_activity)"
  component="$(printf '%s\n' "$line" | grep -oE '[A-Za-z0-9._]+/[A-Za-z0-9._$]+' | head -1)"
  [ -n "$component" ] || return 0
  full="$(susanoo_expand_component "$component")"
  printf '%s\n' "${full#*/}"
}

# compose_wait_resumed_component <full class> [seconds]
compose_wait_resumed_component() {
  local want="$1" timeout="${2:-$COMPOSE_START_TIMEOUT}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    [ "$(compose_resumed_component)" = "$want" ] && return 0
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep 1
  done
}

# compose_canonical_path <device path>: the path the launcher's own
# `File(raw).canonicalFile` produces (on Android /data/user/0 and /data/data are
# the same tree, and `dumpsys`/the app log the canonical one). Used for the
# debug extra and the log line it must produce.
compose_canonical_path() {
  local path="$1" resolved
  resolved="$(a shell "run-as $COMPOSE_APP sh -c $(harness_shell_quote "cd $(harness_shell_quote "$path") && pwd -P")" 2>/dev/null | tr -d '\r')"
  resolved="$(printf '%s\n' "$resolved" | tail -1)"
  # `/data/user/0` is a bind mount of `/data/data`; the device shell's `pwd -P`
  # keeps the mounted spelling, while the launcher's `File.canonicalFile` (and
  # the log line it writes) names `/data/data`. One tree, one spelling for the
  # assertion.
  case "$resolved" in
    /data/user/0/*) resolved="/data/data/${resolved#/data/user/0/}" ;;
  esac
  case "$resolved" in
    /*) printf '%s\n' "$resolved" ;;
    *) printf '%s\n' "$path" ;;
  esac
}

compose_log() { # compose_log <pattern>: whether the current logcat holds it
  local logs
  logs="$(a logcat -d 2>/dev/null | tr -d '\r')"
  case "$logs" in
    *"$1"*) return 0 ;;
  esac
  return 1
}

compose_wait_log() { # compose_wait_log <pattern> [seconds]
  local pattern="$1" timeout="${2:-20}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    compose_log "$pattern" && return 0
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep 1
  done
}

compose_engine_up() {
  [ "$(compose_resumed_component)" = "$COMPOSE_ENGINE_CLASS" ]
}

# The emulator's first immersive-mode entry shows a one-off confirmation whose
# dialog takes the next Back for itself, and Back is the pause. Confirm it (the
# setting the dialog would write) and, if a dialog from before it is still up,
# press its button instead. Called before every launch; harmless after the
# first, when nothing is on screen.
compose_confirm_immersive() {
  a shell settings put secure immersive_mode_confirmations confirmed >/dev/null 2>&1
  if ! type -t ui_has_text >/dev/null 2>&1; then
    return 0
  fi
  ui_dump immersive >/dev/null 2>&1 || return 0
  local label
  for label in "Got it" "GOT IT" "OK"; do
    if ui_has_text "$label"; then
      ui_tap_text "$label" >/dev/null 2>&1
      printf 'compose: dismissed the immersive-mode confirmation (%s)\n' "$label" >&2
      return 0
    fi
  done
  return 0
}

# compose_launch_game <device game folder> [seconds]: start the game through
# the launcher's debug launch extra and wait for the engine activity. Returns
# non-zero, with the reason, when the launcher ignored the extra or the engine
# never came up.
compose_launch_game() {
  local path canonical timeout="${2:-$COMPOSE_START_TIMEOUT}"
  path="$(harness_canonical_game_dir "${1:-}")" || return 2
  if ! a shell "test -f $(harness_shell_quote "$path/Game.ini")" >/dev/null 2>&1; then
    printf 'compose: no Game.ini in %s on the device: push the game first\n' "$path" >&2
    return 2
  fi
  # Games usually live on shared storage, which needs the all-files grant (the
  # launcher's ALLOW ACCESS, or build-smoke.sh); a launch without it fails
  # inside the engine, so say what to do before the confusing failure.
  case "$(a shell appops get --uid "$COMPOSE_APP" MANAGE_EXTERNAL_STORAGE 2>/dev/null | tr -d '\r')" in
    *": allow"*) ;;
    *)
      printf 'compose: shared storage is not granted to %s; games in /storage are unreadable\n' \
        "$COMPOSE_APP" >&2
      printf '         run: adb -s %s shell appops set --uid %s MANAGE_EXTERNAL_STORAGE allow\n' \
        "$SERIAL" "$COMPOSE_APP" >&2
      ;;
  esac
  a shell am force-stop "$COMPOSE_APP" >/dev/null 2>&1
  sleep 1
  compose_confirm_immersive
  a logcat -c >/dev/null 2>&1
  # The launcher canonicalises the extra itself (`/data/data/...` for an app
  # data path); send and expect that spelling, or the evidence line and the
  # intent would name two different strings for one folder.
  canonical="$(compose_canonical_path "$path")"
  # The debug-controls Boolean is appended only when a suite asks for it
  # (`COMPOSE_DEBUG_CONTROLS=1`, the shortcut contract); everything else stays
  # a plain debug launch. The extra's name is quoted like every other argument.
  local engine_debug=''
  if [ "${COMPOSE_DEBUG_CONTROLS:-0}" = 1 ]; then
    engine_debug=" --ez $(harness_shell_quote "$COMPOSE_DEBUG_CONTROLS_EXTRA") true"
  fi
  a shell "am start -W -n $(harness_shell_quote "$COMPOSE_LAUNCHER_COMPONENT") -a android.intent.action.MAIN --es $(harness_shell_quote "$COMPOSE_DEBUG_EXTRA") $(harness_shell_quote "$canonical")$engine_debug" \
    >/dev/null 2>&1
  if ! compose_wait_log "debug: direct game $canonical" 15; then
    printf 'compose: the launcher did not accept the debug launch extra for %s\n' "$path" >&2
    printf '         (expected the log line "debug: direct game %s"; is the APK debuggable\n' "$canonical" >&2
    printf '         and the launcher the Compose one? See docs/android.md.)\n' >&2
    a logcat -d 2>/dev/null | tr -d '\r' | grep -i "LauncherActivity\|SusanooLauncher" | tail -5 >&2
    return 1
  fi
  if ! compose_wait_resumed_component "$COMPOSE_ENGINE_CLASS" "$timeout"; then
    printf 'compose: %s started, but %s never came up within %s s\n' \
      "$path" "$COMPOSE_ENGINE_COMPONENT" "$timeout" >&2
    printf '         resumed: %s\n' "$(compose_resumed_activity)" >&2
    return 1
  fi
  return 0
}

# ---- the screens a suite presses on -----------------------------------------

compose_ime_shown() {
  local dump
  dump="$(a shell dumpsys input_method 2>/dev/null | tr -d '\r' | grep -m1 -E 'mInputShown[=:] ?true')"
  [ -n "$dump" ]
}

compose_wait_ime_hidden() { # [seconds]
  local timeout="${1:-5}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    compose_ime_shown || return 0
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep 0.5
  done
}

# One Back hides the soft keyboard. Only while it is shown: with no keyboard a
# Back would be the game's (the pause), and that decision belongs to the caller.
compose_hide_ime() {
  compose_ime_shown || return 0
  a shell input keyevent 4 >/dev/null 2>&1
  compose_wait_ime_hidden 5
}

compose_log_count() { # compose_log_count <pattern>: matching log lines
  local logs
  logs="$(a logcat -d 2>/dev/null | tr -d '\r')"
  printf '%s\n' "$logs" | grep -cF -- "$1"
}

# The game's controls are on the screen, which means the engine is past its
# start-up: GameActivity ignores Back while STARTING ("back: the start-up cannot
# be cancelled"), so a pause sent then is lost.
compose_presented() {
  ui_wait game-controls-root 30 game-presented >/dev/null 2>&1 ||
    ui_wait_gone engine-starting 10 game-starting-gone >/dev/null 2>&1
}

# compose_pause_game <dump-name>: pause the running game.
#   0  the pause overlay is up
#   3  the IME's Back also paused the game: a product bug (the keyboard's Back
#      must only hide it); the caller reports it as a failure
#   2  the game never presented its controls
#   1  Back did not raise the overlay
# COMPOSE_IME_BACK is 1 when a soft keyboard owned the first Back (and the game
# kept running), so a caller can say which Back paused it.
export COMPOSE_IME_BACK=0
export COMPOSE_PAUSE_LEAK=0
export COMPOSE_IME_UNDER_OVERLAY=0
compose_pause_game() {
  local name="${1:-compose-pause}" parked_before
  COMPOSE_IME_BACK=0
  COMPOSE_PAUSE_LEAK=0
  COMPOSE_IME_UNDER_OVERLAY=0
  if ! compose_presented; then
    printf 'compose: %s: the game never presented its controls\n' "$name" >&2
    return 2
  fi
  parked_before="$(compose_log_count "pause: the host parked the game")"
  if compose_ime_shown; then
    COMPOSE_IME_BACK=1
    a shell input keyevent 4 >/dev/null 2>&1
    compose_wait_ime_hidden 5
    if [ "$(compose_log_count "pause: the host parked the game")" != "$parked_before" ]; then
      COMPOSE_PAUSE_LEAK=1
      printf 'compose: %s: the IME Back also parked the game (product bug)\n' "$name" >&2
      return 3
    fi
  fi
  a shell input keyevent 4 >/dev/null 2>&1
  ui_wait engine-pause 20 "$name" || return 1
  return 0
}

# compose_continue_game <dump-name>: Back on the pause overlay continues the game.
# A soft keyboard that opened *under* the overlay owns the first Back too; the
# helper hides it, verifies that did not already continue the game (if it did,
# that is a product bug), and sends the Back that continues. The caller can
# report COMPOSE_IME_UNDER_OVERLAY as the keyboard appearing while paused.
COMPOSE_IME_UNDER_OVERLAY=0
compose_continue_game() {
  local name="${1:-compose-continue}" continued_before
  if compose_ime_shown; then
    COMPOSE_IME_UNDER_OVERLAY=1
    continued_before="$(compose_log_count "pause: the host continued the game")"
    a shell input keyevent 4 >/dev/null 2>&1
    compose_wait_ime_hidden 5
    if [ "$(compose_log_count "pause: the host continued the game")" != "$continued_before" ]; then
      printf 'compose: %s: the IME Back also continued the game (product bug)\n' "$name" >&2
    fi
  fi
  a shell input keyevent 4 >/dev/null 2>&1
  compose_wait_log "pause: the host continued the game" 15 || return 1
  ui_wait_gone engine-pause 15 "$name" || return 1
  return 0
}

# ---- the app's own files: read, back up and restore --------------------------
# `adb exec-out run-as <app> cat <missing>` exits 0 and prints the `cat:` error
# line on stdout on this platform, so a bare `cat > backup` records an error
# message as if it were the file's content (a 68-byte "settings.json" that is
# really `cat: files/...: No such file or directory`). These helpers never
# guess: existence is a separate question, and a backup is accepted only when
# the device's md5 matches the bytes that arrived.

compose_app_has() { # compose_app_has <path relative to the app's data dir>
  a shell "run-as $COMPOSE_APP test -f $(harness_shell_quote "$1")" >/dev/null 2>&1
}

compose_app_read() {
  a exec-out run-as "$COMPOSE_APP" cat "$1" 2>/dev/null
}

compose_app_md5() { # compose_app_md5 <path>: the device's md5, empty if absent
  local line
  line="$(a shell "run-as $COMPOSE_APP md5sum $(harness_shell_quote "$1")" 2>/dev/null | tr -d '\r')"
  case "$line" in
    *"$1"*) printf '%s\n' "${line%% *}" ;;
    *) : ;;
  esac
}

compose_app_write() { # compose_app_write <host file> <path relative to the app's data dir>
  local host="$1" rel="$2" dir
  dir="$(dirname "$rel")"
  a push "$host" /data/local/tmp/susanoo-app-put >/dev/null 2>&1 || return 1
  a shell "run-as $COMPOSE_APP sh -c $(harness_shell_quote "mkdir -p $(harness_shell_quote "$dir") && cp /data/local/tmp/susanoo-app-put $(harness_shell_quote "$rel")")" \
    >/dev/null 2>&1 || { a shell rm -f /data/local/tmp/susanoo-app-put >/dev/null 2>&1; return 1; }
  a shell rm -f /data/local/tmp/susanoo-app-put >/dev/null 2>&1
  compose_app_has "$rel"
}

compose_app_remove() { # compose_app_remove <path>: 0 when it is gone
  a shell "run-as $COMPOSE_APP rm -f $(harness_shell_quote "$1")" >/dev/null 2>&1
  ! compose_app_has "$1"
}

# compose_app_backup <path> <host file>: 0 = the file existed and the backup is
# byte-identical (device md5 == the received bytes' md5); 2 = it did not exist
# (nothing is written); 1 = the read could not be trusted (nothing is kept).
compose_app_backup() {
  local rel="$1" host="$2" remote local_sum
  rm -f "$host"
  compose_app_has "$rel" || return 2
  compose_app_read "$rel" >"$host" || return 1
  remote="$(compose_app_md5 "$rel")"
  local_sum="$(md5sum "$host" | awk '{print $1}')"
  if [ -z "$remote" ] || [ "$remote" != "$local_sum" ]; then
    printf 'compose: the backup of %s does not match the device (device %s, read %s)\n' \
      "$rel" "${remote:-unreadable}" "$local_sum" >&2
    rm -f "$host"
    return 1
  fi
  return 0
}

# compose_app_restore <host file> <path>: 0 = the device's file now holds
# exactly the backup's bytes.
compose_app_restore() {
  local host="$1" rel="$2"
  compose_app_write "$host" "$rel" || return 1
  compose_app_read "$rel" | cmp -s - "$host"
}

# compose_bring_engine_forward [seconds]: after HOME the engine sits in its own
# task behind the home screen. It is not exported, so the shell cannot start
# it, but the app's own uid can (run-as): singleTask then brings the running
# game back instead of starting a second one. Falls back to the recents switch
# if that is refused, and says so (never silently passes).
compose_bring_engine_forward() {
  local timeout="${1:-30}"
  # A background activity start is restricted on Android 12+; give the app's own
  # uid a short chance and fall to recents, rather than blocking the caller for
  # the whole timeout before the fallback (a blocked start never arrives).
  a shell "run-as $COMPOSE_APP am start -n $(harness_shell_quote "$COMPOSE_ENGINE_COMPONENT")" \
    >/dev/null 2>&1
  compose_wait_resumed_component "$COMPOSE_ENGINE_CLASS" 3 && return 0
  # Recents: two APP_SWITCH presses in a row switch back to the last task.
  a shell input keyevent 187 >/dev/null 2>&1
  sleep 1
  a shell input keyevent 187 >/dev/null 2>&1
  if compose_wait_resumed_component "$COMPOSE_ENGINE_CLASS" 10; then
    printf 'compose: the engine came forward through recents, not run-as\n' >&2
    return 0
  fi
  printf 'compose: could not bring %s forward after HOME (resumed: %s)\n' \
    "$COMPOSE_ENGINE_CLASS" "$(compose_resumed_component)" >&2
  return 1
}

# ---- the pause's pages (6d780bf) ----------------------------------------------
# The pause window's primary page holds the four legacy rows (Continue, Controls,
# Hide/Show pad, Back to library). Controls (engine-pause-shortcuts) opens the
# Controls page, which holds the fast-forward chips (engine-pause-speed-<n>x,
# under engine-pause-speeds), the shortcut editor (engine-pause-controls-shortcuts)
# and Back (engine-pause-controls-back). The chips and Continue are on different
# pages, so a suite that taps a chip opens Controls first and goes back before
# CONTINUE.

# compose_open_controls: from the primary page, open the Controls page.
compose_open_controls() {
  ui_tap_fresh engine-pause-shortcuts pause-controls-open >/dev/null 2>&1 &&
    ui_wait engine-pause-controls 10 pause-controls-page
}

# compose_close_controls: from the Controls page, Back to the primary page.
compose_close_controls() {
  ui_tap_fresh engine-pause-controls-back pause-controls-back >/dev/null 2>&1 &&
    ui_wait engine-pause-continue 10 pause-primary-page
}

# compose_leave_controls_if_open: back to the primary page when the Controls page
# is up (a shortcut editor returns to whichever page opened it); a no-op otherwise.
compose_leave_controls_if_open() {
  ui_dump pause-page-check >/dev/null 2>&1 || return 1
  if ui_has engine-pause-controls; then
    compose_close_controls
  fi
}
