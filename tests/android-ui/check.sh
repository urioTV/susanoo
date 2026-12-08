#!/usr/bin/env bash
# UI acceptance for the Compose launcher, on the emulator, through the
# accessibility tree.
#
#   tests/android-ui/check.sh
#   SERIAL=emulator-5554 tests/android-ui/check.sh
#
# The APK is built and installed by the Compose build (android/compose/
# build-smoke.sh --install); this script never builds or installs anything and
# never uninstalls. It drives the screens the way a player does — the launcher
# icon, taps on tagged nodes, the search field, Back — and reads them back from
# `uiautomator dump`, so no display coordinate is written down and a layout
# change cannot silently pass. The handles are the launcher's stable test tags
# (LauncherTags.kt, exposed as resource ids by `testTagsAsResourceId`); a tap is
# the centre of that node's own bounds.
#
# What it accepts, in order:
#
#   1. the launcher icon opens LauncherActivity and the library root draws;
#   2. without shared-storage access the library says so (the banner and the
#      empty state), ALLOW ACCESS opens the system page, and the banner goes
#      when the access is granted and the launcher resumes;
#   3. a scan finds the fixture games placed under an isolated root, which is
#      in the settings' own scan_roots — the optional setting, so shared
#      storage's games are neither needed nor touched;
#   4. the menu keeps its sort and view chips (menu-sort-*, menu-view-*), and
#      the folder picker's REFRESH keeps the picker open; CANCEL goes back;
#   5. the search field narrows the library to the fixture and clears again;
#      the library's toolbar has no SORT or VIEW node, and the count (library-
#      count) is drawn only while searching; the screens are compared with
#      their references (visual, side by side, when a reference is committed);
#   6. the favourite star is icon-only: pressing it selects it (content
#      description "Remove from favorites"), FAVORITES holds the game, the
#      library file records it, and pressing it again undoes all of that;
#   6. the menu opens the settings, a switch writes the settings file, Back
#      returns to the library;
#   7. PLAY (the card) hands the game to the engine activity, or the launcher
#      says the engine is not in this build; a started engine is finished with
#      Back and the library returns;
#   8. the debug launch extra (dev.susanoo.app.extra.DEBUG_GAME_DIR) starts the
#      named folder through the same launcher.
#
# Isolation: the fixtures live in the app's own data directory
# (files/android-ui/<run>/games), never in shared storage, so no other test's
# or player's game and no shared folder is written. The launcher's own files
# (settings, library, session) and the MANAGE_EXTERNAL_STORAGE app-op are
# saved before the run and restored after it, whatever the outcome; the
# fixture root is removed. Nothing is uninstalled and no other package's data
# is read or written.
#
# Output is machine-readable: one `PASS|FAIL|SKIP <check-id>: <message>` line
# per check, a `result.json` with the same records, and the dumps and logcat
# under the artifacts directory printed at the end. Exit: 0 all passed
# (skips are allowed and named), 1 a check failed, 2 the run could not start
# (not installed, not an emulator, no python3).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SERIAL="${SERIAL:-emulator-5554}"
# The emulator lock, adb helpers and the device-shell quoting.
# shellcheck source=../../android/dev/harness.sh
. "$ROOT/android/dev/harness.sh"

# The engine's own pause marker (crates/susanoo-app/src/pause.rs), reached from
# the Compose pause overlay through nativeSetGamePaused.
PARKED="pause: the host parked the game at its next frame boundary"
# EngineTags (agent/compose-build a04d77a): the pause overlay and the concrete
# node that leaves the game, which is how a running game returns to the library.
LEAVE_TAG="engine-pause-leave"
DEBUG_EXTRA=dev.susanoo.app.extra.DEBUG_GAME_DIR
STORAGE_OP=MANAGE_EXTERNAL_STORAGE
# The launcher's first draw is the slowest wait (a cold process on SwiftShader);
# UI_LAUNCH_TIMEOUT is the one knob a slower or faster machine needs.
UI_LAUNCH_TIMEOUT="${UI_LAUNCH_TIMEOUT:-45}"

UI_PY="$ROOT/tests/android-ui/uia.py"
DATA_PY="$ROOT/tests/android-ui/appdata.py"
UI_REMOTE=/data/local/tmp/susanoo-ui
# The committed references for the screenshots (tests/android-ui/visual/README.md);
# VISUAL_REFERENCE points a run at another set.
UI_VISUAL_REF="${VISUAL_REFERENCE:-$ROOT/tests/android-ui/visual/reference}"
export UI_VISUAL_REF
UI_WORK="$(mktemp -d "${TMPDIR:-/tmp}/android-ui-XXXXXX")"
RUN_ID="$(date +%Y%m%d-%H%M%S)-$$"
RECORDS="$UI_WORK/records.tsv"
ARTIFACTS="$UI_WORK"
STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
fail=0
FINAL_CODE=0
: >"$RECORDS"

# shellcheck source=uia.sh
. "$ROOT/tests/android-ui/uia.sh"
# shellcheck source=game.sh
. "$ROOT/tests/android-ui/game.sh"
# The package under test (SUSANOO_TEST_PACKAGE, allowlisted in package.sh).
APP="$TEST_APP"
LAUNCHER_COMPONENT="$TEST_LAUNCHER_COMPONENT"
LAUNCHER_CLASS="$TEST_LAUNCHER_CLASS"
ENGINE_CLASS="$TEST_ENGINE_CLASS"

a() { timeout --kill-after=5 120 adb -s "$SERIAL" "$@" < /dev/null; }

record() { # record <pass|fail|skip> <id> <message> [evidence]
  local status="$1" id="$2" message="$3" evidence="${4:-${UI_XML:-}}"
  printf '%s\t%s\t%s\t%s\n' "$id" "$status" "$message" "$evidence" >>"$RECORDS"
  case "$status" in
    pass) printf 'PASS %s: %s\n' "$id" "$message" ;;
    fail)
      fail=$((fail + 1))
      printf 'FAIL %s: %s\n' "$id" "$message"
      [ -n "$evidence" ] && printf '  evidence: %s\n' "$evidence"
      ;;
    skip) printf 'SKIP %s: %s\n' "$id" "$message" ;;
  esac
}
pass() { record pass "$@"; }
bad() { record fail "$@"; }
skip() { record skip "$@"; }

say() { printf '\n== %s\n' "$*"; }

# ---- the device's own state, saved before anything is changed ---------------

APP_DATA=""
FIXTURE_ROOT=""
GAMES_DIR=""
GAME_ALPHA=""
GAME_BETA=""
ID_ALPHA=""
ID_BETA=""
BACKUP_DIR="$UI_WORK/backup"
BACKED_UP=()
BACKED_UP_EXISTED=()
OLD_APPOP_RAW=""
OLD_APPOP=""
CLEANED=0

app_sh() { # app_sh <shell command>: run it as the app, from the app's data dir
  a shell "run-as $APP sh -c $(harness_shell_quote "$1")"
}
app_cat() { # app_cat <relative path>: only an existing file is read
  compose_app_has "$1" && compose_app_read "$1"
}
app_has() { a shell "run-as $APP test -f $(harness_shell_quote "$1")" >/dev/null 2>&1; }
app_put() { # app_put <host file> <path relative to the app's data dir>
  a push "$1" /data/local/tmp/susanoo-ui-put >/dev/null 2>&1 || return 1
  app_sh "mkdir -p $(harness_shell_quote "$(dirname "$2")") && cp /data/local/tmp/susanoo-ui-put $(harness_shell_quote "$2")" >/dev/null 2>&1
}

# The resumed activity is parsed to its component (game.sh): the dumpsys line
# is `topResumedActivity=ActivityRecord{ecc495b u0 pkg/.Class t48}`, and the
# component inside it, not the whole line, is what a test can compare.
logs_have() { # logs_have <substring>: captured before matching (no `grep -q`)
  local logs
  logs="$(a logcat -d 2>/dev/null | tr -d '\r')"
  case "$logs" in
    *"$1"*) return 0 ;;
  esac
  return 1
}

# pause_engine <dump-name>: the game must be presented, a soft keyboard that is
# still up owns the first Back, and the pause is the Back after that. A Back
# that hides the keyboard *and* parks the game is a product bug, reported as
# one (compose_pause_game returns 3 for it).
pause_engine() {
  local name="${1:-engine-paused}" rc
  compose_pause_game "$name"
  rc=$?
  case "$rc" in
    0)
      if [ "$COMPOSE_IME_BACK" = 1 ]; then
        pass "$name/ime" "the first Back hid the soft keyboard; the game kept running"
      else
        pass "$name/ime" "no soft keyboard was up, so the first Back is the pause"
      fi
      return 0
      ;;
    3)
      bad "$name/ime" "the IME's Back also parked the game (product bug: hiding the keyboard must not pause)"
      return 1
      ;;
    2) bad "$name/presented" "the game never presented its controls"; return 1 ;;
    *) bad "$name" "Back did not open the pause overlay"; return 1 ;;
  esac
}
hide_ime() { compose_hide_ime; }

backup_app_files() {
  local rel name
  mkdir -p "$BACKUP_DIR"
  for rel in files/.config/susanoo/settings.json files/data/susanoo/game-library.json files/data/susanoo/library-session.json; do
    name="$(printf '%s' "$rel" | tr '/' '_')"
    BACKED_UP+=("$rel")
    compose_app_backup "$rel" "$BACKUP_DIR/$name"
    case $? in
      0) BACKED_UP_EXISTED+=("1") ;;
      2) BACKED_UP_EXISTED+=("0") ;;
      *)
        printf 'the launcher file %s could not be read for a backup\n' "$rel" >&2
        return 1
        ;;
    esac
  done
}

restore_app_files() {
  local i rel name existed ok=0
  for i in "${!BACKED_UP[@]}"; do
    rel="${BACKED_UP[$i]}"
    existed="${BACKED_UP_EXISTED[$i]}"
    name="$(printf '%s' "$rel" | tr '/' '_')"
    if [ "$existed" = 1 ]; then
      compose_app_restore "$BACKUP_DIR/$name" "$rel" || ok=1
    else
      compose_app_remove "$rel" || ok=1
    fi
  done
  return "$ok"
}

appops_state() {
  local raw state
  raw="$(a shell appops get --uid "$APP" "$STORAGE_OP" 2>/dev/null | tr -d '\r')"
  state=""
  case "$raw" in
    *": allow"*) state=allow ;;
    *": deny"* | *": ignore"*) state=deny ;;
    *": default"*) state=default ;;
  esac
  printf '%s\n' "$state"
}

cleanup_device() {
  set +e
  # Every step below is recorded, so a half-cleaned device is visible in the
  # report instead of being assumed clean.
  if [ -n "$OLD_APPOP" ] && [ -n "$OLD_APPOP_RAW" ]; then
    a shell appops set --uid "$APP" "$STORAGE_OP" "$OLD_APPOP" >/dev/null 2>&1
    if [ "$(appops_state)" = "$OLD_APPOP" ]; then
      pass cleanup/appops "MANAGE_EXTERNAL_STORAGE restored to $OLD_APPOP"
    else
      bad cleanup/appops "could not restore MANAGE_EXTERNAL_STORAGE to $OLD_APPOP (was: $OLD_APPOP_RAW)"
    fi
  else
    skip cleanup/appops "no readable MANAGE_EXTERNAL_STORAGE state to restore (was: ${OLD_APPOP_RAW:-unreadable})"
  fi
  if [ "${#BACKED_UP[@]}" -gt 0 ]; then
    if restore_app_files; then
      pass cleanup/appdata "settings, library and session restored byte for byte"
    else
      bad cleanup/appdata "a launcher data file was not restored; backups are in $BACKUP_DIR"
    fi
  fi
  if [ -n "$FIXTURE_ROOT" ]; then
    app_sh "rm -rf $(harness_shell_quote "$FIXTURE_ROOT")" >/dev/null 2>&1
    if app_has "$FIXTURE_ROOT"; then
      bad cleanup/fixture "the fixture root $FIXTURE_ROOT is still on the device"
    else
      pass cleanup/fixture "the fixture root was removed"
    fi
  fi
  a shell am force-stop "$APP" >/dev/null 2>&1
  a shell rm -rf "$UI_REMOTE" >/dev/null 2>&1
  a shell rm -f /data/local/tmp/susanoo-ui-put >/dev/null 2>&1
}

finish() {
  local code="$1" ok
  python3 - "$RECORDS" "$ARTIFACTS/result.json" "$SERIAL" "$STARTED" "$FIXTURE_ROOT" <<'PY'
import json
import sys

records, out, serial, started, fixture = sys.argv[1:6]
checks = []
with open(records, encoding="utf-8") as handle:
    for line in handle:
        line = line.rstrip("\n")
        if not line:
            continue
        identifier, status, message, evidence = (line.split("\t") + ["", "", "", ""])[:4]
        check = {"id": identifier, "status": status, "message": message}
        if evidence:
            check["evidence"] = evidence
        checks.append(check)
failed = [check for check in checks if check["status"] == "fail"]
result = {
    "ok": not failed,
    "serial": serial,
    "started": started,
    "fixture_root": fixture,
    "checks": checks,
    "failed": len(failed),
    "skipped": len([check for check in checks if check["status"] == "skip"]),
}
with open(out, "w", encoding="utf-8") as handle:
    json.dump(result, handle, indent=2)
    handle.write("\n")
print(f"result.json: ok={result['ok']} checks={len(checks)} failed={result['failed']} skipped={result['skipped']}")
PY
  printf '\n== result\n'
  printf 'checks: %s, failures: %s\n' "$(grep -c . "$RECORDS" 2>/dev/null || echo 0)" "$fail"
  printf 'artifacts: %s\n' "$ARTIFACTS"
  printf 'json: %s\n' "$ARTIFACTS/result.json"
  if [ "$code" -ne 0 ]; then
    # An explicit exit (preflight refusals) keeps its own code: 2 is "the run
    # could not start", 1 is "a check failed".
    FINAL_CODE="$code"
  elif [ "$fail" -ne 0 ]; then
    printf 'android-ui: %s check(s) failed; the dumps and logcat are in %s\n' "$fail" "$ARTIFACTS" >&2
    FINAL_CODE=1
  else
    FINAL_CODE=0
  fi
}

on_exit() {
  local code=$?
  set +e
  if [ "$CLEANED" -eq 0 ]; then
    CLEANED=1
    a logcat -d >"$ARTIFACTS/logcat.txt" 2>/dev/null || true
    cleanup_device
  fi
  finish "$code"
  exit "$FINAL_CODE"
}
trap on_exit EXIT

# ---- preflight --------------------------------------------------------------

say "0. preflight"
if ! command -v python3 >/dev/null; then
  bad preflight/python3 "python3 is needed to parse the window dumps"
  exit 2
fi
if ! a wait-for-device >/dev/null 2>&1; then
  bad preflight/device "$SERIAL is not available (start it with android/emulator.sh start)"
  exit 2
fi
packages="$(a shell pm list packages 2>/dev/null | tr -d '\r')"
case $'\n'"$packages"$'\n' in
  *$'\n'"package:$APP"$'\n'*) ;;
  *)
    bad preflight/installed "$APP is not installed; the Compose build installs it (build-smoke.sh --install)"
    exit 2
    ;;
esac
pass preflight/installed "$APP is installed"
ui_init

entry_line="$(a shell cmd package resolve-activity --brief -c android.intent.category.LAUNCHER "$APP" 2>/dev/null | tr -d '\r' | tail -1)"
entry_full="$(susanoo_expand_component "$entry_line")"
# `cmd package resolve-activity --brief` prints the shorthand
# (dev.susanoo.app/.launcher.LauncherActivity); the full class is what the
# activity itself reports. Either spelling names the same entry.
case "$entry_full" in
  "$LAUNCHER_COMPONENT")
    pass preflight/launcher-entry "the icon entry is $LAUNCHER_CLASS"
    ;;
  *) bad preflight/launcher-entry "the LAUNCHER intent resolves to '$entry_line', not $LAUNCHER_CLASS" ;;
esac

if ! app_sh true >/dev/null 2>&1; then
  bad preflight/run-as "run-as cannot run as $APP: the installed APK must be debuggable (the fixtures and the backups need it)"
  exit 2
fi
pass preflight/run-as "run-as can place the fixtures and read the backups"
# The emulator's first immersive-mode entry shows a one-off confirmation whose
# dialog would take the next Back (the pause). Confirm the setting it writes.
a shell settings put secure immersive_mode_confirmations confirmed >/dev/null 2>&1
APP_DATA="$(a shell run-as "$APP" pwd 2>/dev/null | tr -d '\r')"
case "$APP_DATA" in
  /data/*) pass preflight/app-data "the app's data directory is $APP_DATA" ;;
  *) bad preflight/app-data "could not read the app's data directory ('$APP_DATA')"; exit 2 ;;
esac

OLD_APPOP_RAW="$(a shell appops get --uid "$APP" "$STORAGE_OP" 2>/dev/null | tr -d '\r')"
OLD_APPOP="$(appops_state)"
if ! backup_app_files; then
  bad preflight/backup "the launcher data files could not be saved"
  exit 2
fi
pass preflight/backup "settings, library and session saved to $BACKUP_DIR"

# ---- the isolated fixtures --------------------------------------------------

say "1. the fixture root and a settings file that points the scan at it"
FIXTURE_ROOT="$APP_DATA/files/android-ui/$RUN_ID"
GAMES_DIR="$FIXTURE_ROOT/games"
GAME_ALPHA="$GAMES_DIR/Ui Fixture Alpha"
GAME_BETA="$GAMES_DIR/Ui Fixture Beta"
ID_ALPHA="$(python3 "$UI_PY" stable-id "$GAME_ALPHA")"
ID_BETA="$(python3 "$UI_PY" stable-id "$GAME_BETA")"
fixture_host="$UI_WORK/fixtures"
mkdir -p "$fixture_host"

# A real minimal game, not just Game.ini: the engine needs the scripts, or
# PLAY reaches the error overlay (`engine-error`) instead of a running game.
RUBY="${RUBY:-$ROOT/runtime/ruby-host/install/bin/ruby}"
[ -x "$RUBY" ] || RUBY="$(command -v ruby || true)"
if [ -z "$RUBY" ] || [ ! -x "$RUBY" ]; then
  bad fixtures/games "no Ruby to build the fixture games (runtime/ruby-host/build.sh all, or nix shell nixpkgs#ruby)"
  exit 2
fi

make_game() { # make_game <host dir> <title>
  "$RUBY" - "$1" "$2" <<'RUBY'
out, title = ARGV
require "zlib"
require "fileutils"

FileUtils.rm_rf(out)
FileUtils.mkdir_p(File.join(out, "Data"))
File.write(File.join(out, "Game.ini"), <<~INI)
  [Game]
  Library=RGSS104E.dll
  Scripts=Data\\Scripts.rxdata
  Title=#{title}
  RTP1=
INI

# A game that runs and says so: the acceptance needs a running engine (the
# pause overlay and Back to library only exist over one), and the probe's tick is
# how it knows the frame loop is alive.
code = <<~'CODE'
  log = ->(text) { System.puts("UI FIXTURE: #{text}") }
  log.call("start fc=#{Graphics.frame_count}")
  start = Graphics.frame_count
  loop do
    Graphics.update
    Input.update
    fc = Graphics.frame_count
    log.call("tick fc=#{fc}") if (fc % 60).zero?
    break if fc - start >= 6000
  end
CODE
File.binwrite(
  File.join(out, "Data", "Scripts.rxdata"),
  Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])
)
RUBY
}
make_game "$fixture_host/alpha" "Ui Fixture Alpha"
make_game "$fixture_host/beta" "Ui Fixture Beta"

for name in alpha beta; do
  app_put "$fixture_host/$name/Game.ini" "${FIXTURE_ROOT#"$APP_DATA"/}/games/Ui Fixture ${name^}/Game.ini" ||
    bad fixtures/games "the $name Game.ini was not written"
  app_put "$fixture_host/$name/Data/Scripts.rxdata" "${FIXTURE_ROOT#"$APP_DATA"/}/games/Ui Fixture ${name^}/Data/Scripts.rxdata" ||
    bad fixtures/games "the $name Scripts.rxdata was not written"
done

# The settings' optional extra root is the fixture root: shared storage is left
# as it is, and the scan is told to walk the app's own fixtures too.
cat >"$UI_WORK/settings.json" <<EOF
{
  "version": 1,
  "scan_roots": ["$GAMES_DIR"],
  "scan_depth": 1,
  "sort": "title_asc",
  "view": "grid"
}
EOF
app_put "$UI_WORK/settings.json" files/.config/susanoo/settings.json ||
  bad fixtures/settings "the settings file was not written"
# The player's library is left as it is (backed up and restored anyway): with
# cached games the empty state is not what the storage step asserts, and the
# search narrows to the fixtures whatever else is in the library.
# A pending launch or a restored search from an earlier run would change what
# the first screen shows; the backup puts it back afterwards.
app_sh "rm -f $(harness_shell_quote "files/data/susanoo/library-session.json")" >/dev/null 2>&1
if app_has "${FIXTURE_ROOT#"$APP_DATA"/}/games/Ui Fixture Alpha/Data/Scripts.rxdata" &&
  app_has "${FIXTURE_ROOT#"$APP_DATA"/}/games/Ui Fixture Beta/Data/Scripts.rxdata"; then
  pass fixtures/games "two runnable fixture games under $GAMES_DIR"
else
  bad fixtures/games "the fixture games are not on the device under $GAMES_DIR"
fi
app_cat files/.config/susanoo/settings.json >"$UI_WORK/settings-device.json"
if [ "$(python3 "$DATA_PY" get "$UI_WORK/settings-device.json" scan_roots 2>/dev/null)" = "[\"$GAMES_DIR\"]" ]; then
  pass fixtures/settings "the device's settings.json names the fixture root only"
else
  bad fixtures/settings "the device's settings.json does not hold the fixture root" "$UI_WORK/settings-device.json"
fi

# ---- 2. the launcher icon ---------------------------------------------------

say "2. the app icon opens the launcher"
launch_by_icon() {
  a shell am force-stop "$APP" >/dev/null 2>&1
  sleep 1
  a logcat -c >/dev/null 2>&1
  a shell monkey -p "$APP" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1
}
launch_by_icon
if ! ui_wait launcher-root "$UI_LAUNCH_TIMEOUT" icon-launch; then
  # Without the root there is no screen to read: every later step would be a
  # cascade of "not found". Stop here; the report says what was seen.
  bad launch/root "the launcher root never appeared within $UI_LAUNCH_TIMEOUT s (dump: ${UI_XML:-none})"
  exit 1
fi
if ui_has library-screen; then
  pass launch/root "the icon drew the launcher root and the library screen"
else
  bad launch/root "the launcher root is up but the library screen is not (dump: ${UI_XML:-none})"
fi
if compose_wait_resumed_component "$LAUNCHER_CLASS" 20; then
  pass launch/activity "$LAUNCHER_CLASS is the resumed activity"
else
  bad launch/activity "the resumed activity is '$(compose_resumed_component)', not $LAUNCHER_CLASS" "$ARTIFACTS/logcat.txt"
fi

# ---- 3. shared-storage access ----------------------------------------------

say "3. without shared-storage access the library says so, and ALLOW ACCESS asks for it"
a shell appops set --uid "$APP" "$STORAGE_OP" deny >/dev/null 2>&1
launch_by_icon
if ui_wait storage-banner 45 access-banner && ui_has storage-allow-access; then
  pass storage/banner "the banner and its ALLOW ACCESS are on the library"
else
  bad storage/banner "no storage banner with shared-storage access denied (dump: ${UI_XML:-none})"
fi
if ui_tap_fresh storage-allow-access access-request; then
  sleep 3
  case "$(compose_resumed_component)" in
    com.android.settings.*)
      pass storage/request-page "ALLOW ACCESS opened the system page ($(compose_resumed_component))"
      ;;
    *)
      bad storage/request-page "ALLOW ACCESS did not open a system settings page (resumed: $(compose_resumed_component))"
      ;;
  esac
else
  bad storage/request-page "ALLOW ACCESS could not be tapped (dump: ${UI_XML:-none})"
fi
a shell appops set --uid "$APP" "$STORAGE_OP" allow >/dev/null 2>&1
launch_by_icon
if compose_wait_resumed_component "$LAUNCHER_CLASS" 30 && ui_wait library-screen 30 access-granted; then
  if ui_wait_gone storage-banner 20 access-granted-gone; then
    pass storage/granted "granted access removes the banner when the launcher resumes"
  else
    bad storage/granted "the banner is still there with shared-storage access granted (dump: ${UI_XML:-none})"
  fi
else
  bad storage/granted "the launcher did not come back after the grant (resumed: $(compose_resumed_component))"
fi

# ---- helpers for steps 4-6 ----------------------------------------------------

# The launcher's star is icon-only: its state is its content description and
# its `selected` flag, never a text label.
FAV_OFF_DESC="Add to favorites"
FAV_ON_DESC="Remove from favorites"

favourite_state() { # favourite_state <id>: "<content-description>|<selected>" of the dumped star
  local desc selected=false
  desc="$(ui_attr "game-favorite-$1" content-desc 2>/dev/null)" || return 1
  if ui_selected "game-favorite-$1"; then selected=true; fi
  printf '%s|%s\n' "$desc" "$selected"
}

# wait_favourite <id> <"description|selected"> [timeout] [dump-name]: dump until
# the star shows that state. Leaves the dump in $UI_XML.
wait_favourite() {
  local id="$1" want="$2" timeout="${3:-20}" name="${4:-favourite}" deadline got=""
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_has "game-favorite-$id"; then
      got="$(favourite_state "$id")"
      [ "$got" = "$want" ] && return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'favourite: the star of %s is "%s", wanted "%s" (dump: %s)\n' \
        "$id" "$got" "$want" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

# saved_favourite <game folder> <true|false>: the library file holds the flag.
# The save follows the tap, so the file is polled, not read once.
saved_favourite() {
  local folder="$1" want="$2" deadline got=""
  deadline=$((SECONDS + 20))
  while :; do
    app_cat "files/data/susanoo/game-library.json" >"$UI_WORK/library-saved.json" 2>/dev/null
    got="$(python3 "$DATA_PY" entry "$UI_WORK/library-saved.json" "$folder" 2>/dev/null | cut -f4)"
    [ "$got" = "$want" ] && return 0
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep 1
  done
}

# menu_chips_check: the menu sheet keeps its sort and view chips (the planned
# launcher's only sort and layout controls; the library toolbar has none).
menu_chips_check() {
  local key missing=""
  for key in title_asc title_desc recent manual; do
    ui_has "menu-sort-$key" || missing="$missing menu-sort-$key"
  done
  for key in grid list; do
    ui_has "menu-view-$key" || missing="$missing menu-view-$key"
  done
  if [ -z "$missing" ]; then
    pass menu/chips "the menu sheet keeps its four sort and two view chips"
  else
    bad menu/chips "the menu sheet lacks:$missing (dump: ${UI_XML:-none})"
  fi
}

# visual_check <name> <check id> <what>: the screen just read through the tree,
# against its reference in UI_VISUAL_REF, side by side and with a tolerance.
# The tab counts are the player's own library, so the tab row is left out.
visual_check() {
  local name="$1" id="$2" what="$3" tabs detail status
  if ! ui_shot "$name" >/dev/null 2>&1; then
    bad "$id" "no screenshot of $what"
    return
  fi
  tabs="$(ui_union_bounds library-tab-library library-tab-favorites 2>/dev/null)" || tabs=""
  detail="$UI_WORK/$name-visual.txt"
  if [ -n "$tabs" ]; then
    ui_visual "$name" --ignore "$tabs" >"$detail" 2>&1
  else
    ui_visual "$name" >"$detail" 2>&1
  fi
  status=$?
  case "$status" in
    0) pass "$id" "$what matches its reference ($(head -1 "$detail"))" "$UI_WORK/$name.png" ;;
    1) bad "$id" "$what differs from its reference ($(head -1 "$detail"))" "$UI_WORK/$name-side-by-side.png" ;;
    2) bad "$id" "$what cannot be compared with its reference: $(tail -1 "$detail")" "$UI_WORK/$name.png" ;;
    *) skip "$id" "$what has no reference in ${UI_VISUAL_REF:-(unset)}; its screenshot is $UI_WORK/$name.png" ;;
  esac
}

# ---- 4. scan the fixture root ----------------------------------------------

say "4. SCAN finds the fixture root's games"
# The menu is a modal sheet in its own Compose window; that window declares
# `testTagsAsResourceId` itself (bcd8feb), so its entries are tags like the
# launcher's own.
if ui_tap_fresh library-menu menu-open && ui_wait menu-scan 10 menu-sheet; then
  menu_chips_check
  visual_check menu-sheet visual/menu "the menu sheet"
  if ui_tap menu-scan; then
    pass scan/menu "the menu's SCAN LIBRARY (menu-scan) was pressed"
  else
    bad scan/menu "SCAN LIBRARY could not be tapped (dump: ${UI_XML:-none})"
  fi
else
  bad scan/menu "the menu sheet did not open with its menu-scan tag (dump: ${UI_XML:-none})"
fi
scan_found=0
deadline=$((SECONDS + 90))
while :; do
  app_cat "files/data/susanoo/game-library.json" >"$UI_WORK/library-during-scan.json"
  if python3 "$DATA_PY" entry "$UI_WORK/library-during-scan.json" "$GAME_ALPHA" >"$UI_WORK/scan-entry.tsv" 2>/dev/null; then
    scan_found=1
    break
  fi
  [ "$SECONDS" -ge "$deadline" ] && break
  sleep 1
done
if [ "$scan_found" = 1 ]; then
  IFS=$'\t' read -r entry_id entry_title entry_engine entry_favorite <"$UI_WORK/scan-entry.tsv"
  if [ "$entry_id" = "$ID_ALPHA" ] && [ "$entry_title" = "Ui Fixture Alpha" ] &&
    [ "$entry_engine" = rgss1 ] && [ "$entry_favorite" = false ]; then
    pass scan/fixture-root "the scan saved the fixture ($entry_title, $entry_engine, id $entry_id)" "$UI_WORK/library-during-scan.json"
  else
    bad scan/fixture-root "the library entry is '${entry_id} ${entry_title} ${entry_engine}', expected '$ID_ALPHA Ui Fixture Alpha rgss1'" "$UI_WORK/library-during-scan.json"
  fi
else
  bad scan/fixture-root "the fixture root was not scanned into the library within 90 s" "$UI_WORK/library-during-scan.json"
fi
# The library screen must reflect the scan for the next steps, and a scan that
# is still running would keep changing it.
if [ "$scan_found" = 1 ]; then
  ui_wait_gone library-scan-progress 60 scan-done || true
fi

# ---- 4b. the folder picker ------------------------------------------------

say "4b. the folder picker: REFRESH re-reads the folder and keeps the picker open; CANCEL goes back"
if ui_tap_fresh library-menu picker-menu && ui_wait menu-add-folder 10 picker-menu && ui_tap menu-add-folder; then
  if ui_wait picker-screen 20 picker-open; then
    if ui_has picker-refresh; then
      if ui_tap_fresh picker-refresh picker-refresh-tap && ui_wait picker-screen 20 picker-refreshed &&
        ! ui_has picker-error; then
        pass picker/refresh "REFRESH re-reads the folder and the picker stays open"
      else
        bad picker/refresh "REFRESH did not leave the picker open (dump: ${UI_XML:-none})"
      fi
    else
      bad picker/refresh "the folder picker has no picker-refresh (dump: ${UI_XML:-none})"
    fi
    visual_check picker visual/picker "the folder picker"
    if ui_tap_fresh picker-cancel picker-cancel && ui_wait library-screen 20 picker-left; then
      pass picker/cancel "CANCEL returns to the library"
    else
      bad picker/cancel "CANCEL did not return to the library (dump: ${UI_XML:-none})"
    fi
  else
    bad picker/refresh "ADD FOLDER did not open the folder picker (dump: ${UI_XML:-none})"
  fi
else
  bad picker/refresh "ADD FOLDER could not be reached from the menu (dump: ${UI_XML:-none})"
fi

# ---- 5. search --------------------------------------------------------------

say "5. the search field narrows the library to one fixture and clears"
search_for() { # search_for <words>: clear, focus, type, hide the keyboard
  ui_wait library-search 20 search-field || return 1
  # input text inserts at the cursor: a search left from an earlier step would
  # be appended to, not replaced.
  if ui_has library-search-clear; then
    ui_tap library-search-clear || return 1
    sleep 1
    ui_dump search-cleared
  fi
  ui_tap_fresh library-search search-focus || return 1
  sleep 1
  a shell input text "$(printf '%s' "$1" | sed 's/ /%s/g')" >/dev/null 2>&1
  hide_ime || return 1
  sleep 1
  # A fresh dump: the caller reads the typed text and CLEAR from this one.
  ui_dump search-typed
}
if search_for "Ui Fixture Alpha"; then
  if ui_wait "game-card-$ID_ALPHA" 30 search-result && ! ui_has "game-card-$ID_BETA"; then
    if ui_text_has library-count "1 shown" --subtree; then
      pass search/narrows "the search leaves the fixture and the count is 1 shown"
    else
      bad search/narrows "the search leaves the fixture but the count is not '1 shown' (dump: ${UI_XML:-none})"
    fi
    if ui_ids | grep -qE '^library-(sort|view)$'; then
      bad library/toolbar "the library toolbar still has a SORT or VIEW node (dump: ${UI_XML:-none})"
    else
      pass library/toolbar "the library toolbar has no SORT or VIEW node (sort and layout are the menu's)"
    fi
    visual_check library-fixture-search visual/library-search "the library with the fixture found by search"
  else
    bad search/narrows "searching 'Ui Fixture Alpha' did not leave exactly the fixture card (dump: ${UI_XML:-none})"
  fi
else
  bad search/narrows "the search field could not be focused or typed into (dump: ${UI_XML:-none})"
fi
# The card after clearing cannot be asserted by presence: the unfiltered list
# may be longer than the screen. What CLEAR has to do is empty the field.
if ui_has library-search-clear && ui_tap library-search-clear && sleep 1 && ui_dump search-cleared; then
  if ui_text_has library-search "Ui Fixture Alpha" --subtree; then
    bad search/clears "CLEAR did not empty the search field (dump: ${UI_XML:-none})"
  else
    pass search/clears "CLEAR empties the search field"
  fi
  if ui_has library-count; then
    bad library/count "the count is still drawn with an empty search (dump: ${UI_XML:-none})"
  else
    pass library/count "the count is drawn only while searching"
  fi
else
  bad search/clears "the search field has no CLEAR after typing (dump: ${UI_XML:-none})"
fi

# ---- 6. favourite ----------------------------------------------------------

say "6. the star selects the game, FAVORITES holds it and the file records it; the star undoes it"
if search_for "Ui Fixture Alpha" && ui_wait "game-favorite-$ID_ALPHA" 30 favourite-card; then
  if [ "$(favourite_state "$ID_ALPHA")" = "$FAV_OFF_DESC|false" ]; then
    pass favourite/initial "the star starts empty: '$FAV_OFF_DESC', not selected"
  else
    bad favourite/initial "the star does not start as '$FAV_OFF_DESC|false' (dump: ${UI_XML:-none})"
  fi
  if ui_tap "game-favorite-$ID_ALPHA" && wait_favourite "$ID_ALPHA" "$FAV_ON_DESC|true" 20 favourite-on; then
    pass favourite/button "pressing the star selects it: '$FAV_ON_DESC', selected"
  else
    bad favourite/button "pressing the star did not select it (dump: ${UI_XML:-none})"
  fi
  if ui_tap_fresh library-tab-favorites favourites-tab && ui_wait "game-card-$ID_ALPHA" 20 favourites-list; then
    if ! ui_has "game-card-$ID_BETA"; then
      pass favourite/tab "FAVORITES holds the fixture and not the other game"
    else
      bad favourite/tab "FAVORITES also shows the game that was never favourited (dump: ${UI_XML:-none})"
    fi
  else
    bad favourite/tab "the FAVORITES tab does not show the fixture (dump: ${UI_XML:-none})"
  fi
  if saved_favourite "$GAME_ALPHA" true; then
    pass favourite/saved "game-library.json records the favourite"
  else
    app_cat "files/data/susanoo/game-library.json" >"$UI_WORK/library-favourite.json"
    bad favourite/saved "game-library.json does not record the favourite" "$UI_WORK/library-favourite.json"
  fi
  # The same star, inside FAVORITES. The launcher takes the game out of this list
  # at once (the card is gone, not kept with a cleared star), so that is what is
  # asserted here. The star itself is then read back in LIBRARY, where the game
  # is still listed: its description is "Add to favorites" and it is not selected.
  if ui_tap_fresh "game-favorite-$ID_ALPHA" favourite-undo-tap; then
    if ui_wait_gone "game-card-$ID_ALPHA" 20 favourites-emptied; then
      pass favourite/undo "pressing the star in FAVORITES takes the game out of the list at once"
    else
      bad favourite/undo "the game is still in FAVORITES after its star was cleared (dump: ${UI_XML:-none})"
    fi
  else
    bad favourite/undo "the star in FAVORITES could not be tapped (dump: ${UI_XML:-none})"
  fi
  if saved_favourite "$GAME_ALPHA" false; then
    pass favourite/unsaved "game-library.json records the cleared favourite"
  else
    bad favourite/unsaved "game-library.json still records the favourite after the star was cleared"
  fi
  if ui_tap_fresh library-tab-library library-tab; then
    if ui_wait "game-card-$ID_ALPHA" 20 library-after-undo && wait_favourite "$ID_ALPHA" "$FAV_OFF_DESC|false" 20 favourite-library-off; then
      pass favourite/undo-library "LIBRARY lists the game again with its star at 'Add to favorites', not selected"
    else
      bad favourite/undo-library "LIBRARY does not show the cleared star (dump: ${UI_XML:-none})"
    fi
  else
    bad favourite/library-tab "the LIBRARY tab could not be selected"
  fi
else
  bad favourite/button "the fixture card or its star is not on screen (dump: ${UI_XML:-none})"
fi

# ---- 7. settings ------------------------------------------------------------

say "7. the menu opens SETTINGS, a switch writes the settings file, Back returns"
if ui_tap_fresh library-menu settings-menu && ui_wait menu-settings 10 settings-sheet &&
  ui_tap menu-settings; then
  if ui_wait settings-screen 20 settings-screen; then
    pass settings/open "the settings screen is up"
  else
    bad settings/open "the settings screen did not appear (dump: ${UI_XML:-none})"
  fi
  app_cat files/.config/susanoo/settings.json >"$UI_WORK/settings-before.json"
  before_debug="$(python3 "$DATA_PY" get "$UI_WORK/settings-before.json" launch.debug 2>/dev/null || echo "false")"
  if ui_has setting-debug && ui_tap setting-debug; then
    if [ "$before_debug" = true ]; then want=false; else want=true; fi
    debug_changed=0
    deadline=$((SECONDS + 20))
    while :; do
      app_cat files/.config/susanoo/settings.json >"$UI_WORK/settings-after.json"
      if [ "$(python3 "$DATA_PY" get "$UI_WORK/settings-after.json" launch.debug 2>/dev/null)" = "$want" ]; then
        debug_changed=1
        break
      fi
      [ "$SECONDS" -ge "$deadline" ] && break
      sleep 1
    done
    if [ "$debug_changed" = 1 ]; then
      pass settings/toggle "the switch wrote launch.debug=$want to settings.json"
    else
      bad settings/toggle "settings.json never showed launch.debug=$want" "$UI_WORK/settings-after.json"
    fi
  else
    bad settings/toggle "the debug switch is not on the settings screen (dump: ${UI_XML:-none})"
  fi
  if ui_tap_fresh settings-back settings-back && ui_wait library-screen 20 settings-returned && ! ui_has settings-screen; then
    pass settings/back "BACK returned to the library"
  else
    bad settings/back "BACK did not return to the library (dump: ${UI_XML:-none})"
  fi
else
  bad settings/open "the menu's SETTINGS could not be opened (dump: ${UI_XML:-none})"
fi

# ---- 8. play ----------------------------------------------------------------

say "8. PLAY hands the game to the engine, or the launcher says the engine is missing"
PLAY_ENGINE=0
play_outcome() {
  local i
  for i in $(seq 1 45); do
    if [ "$(compose_resumed_component)" = "$ENGINE_CLASS" ]; then
      PLAY_ENGINE=1
      return 0
    fi
    if ui_dump play-outcome >/dev/null 2>&1 && ui_has launcher-notice &&
      ui_text_has launcher-notice "engine" --subtree; then
      return 0
    fi
    sleep 1
  done
  return 1
}
if search_for "Ui Fixture Alpha" && ui_wait "game-card-$ID_ALPHA" 30 play-card; then
  if ui_tap "game-card-$ID_ALPHA"; then
    if play_outcome; then
      if [ "$PLAY_ENGINE" = 1 ]; then
        pass play/card "the card started $ENGINE_CLASS"
      else
        pass play/card "the launcher reported that this build has no engine activity"
      fi
    else
      bad play/card "PLAY neither started $ENGINE_CLASS nor said the engine is missing (dump: ${UI_XML:-none})"
    fi
    app_cat files/data/susanoo/library-session.json >"$UI_WORK/session-after-play.json"
    if [ "$(python3 "$DATA_PY" get "$UI_WORK/session-after-play.json" search 2>/dev/null)" = "Ui Fixture Alpha" ]; then
      pass play/session "the session records the search the player left"
    else
      bad play/session "library-session.json does not hold the search text" "$UI_WORK/session-after-play.json"
    fi
  else
    bad play/card "the card could not be tapped (dump: ${UI_XML:-none})"
  fi
else
  bad play/card "the fixture card is not on screen for PLAY (dump: ${UI_XML:-none})"
fi
if [ "$PLAY_ENGINE" = 1 ]; then
  # The on-screen pad, when this build draws it: its buttons' real bounds must
  # not overlap, must keep the safe margin, and must carry the preset asked for.
  if ui_wait game-controls-root 15 pad-layout; then
    pad_args=(--affordance-margin "$(ui_pad_margin_px)")
    [ -n "${PAD_LAYOUT_PRESET:-}" ] && pad_args+=(--preset "$PAD_LAYOUT_PRESET")
    if ui_layout_pad game-controls-root "${pad_args[@]}" >"$UI_WORK/pad-layout.txt" 2>&1; then
      pass layout/pad "the on-screen pad's buttons do not overlap and keep the safe margin ($(tail -1 "$UI_WORK/pad-layout.txt"))" "$UI_XML"
    else
      bad layout/pad "the on-screen pad breaks a layout rule: $(grep 'layout:' "$UI_WORK/pad-layout.txt" | tail -n 3 | tr '\n' ' ')" "$UI_XML"
    fi
  else
    skip layout/pad "this build's engine screen draws no on-screen pad (game-controls-root), so the pad's layout is not checked"
  fi
  # Back in the engine opens the pause overlay; it does not leave the game.
  # Leaving is the overlay's own Back to library (EngineTags.LEAVE), and only then
  # does the launcher come back — with the library it left.
  if pause_engine play-paused; then
    pass play/pause "Back opened the pause overlay (after the game was presented)"
  else
    bad play/pause "Back did not open the pause overlay (dump: ${UI_XML:-none})"
  fi
  if logs_have "$PARKED"; then
    pass play/parked "the engine parked the game at its frame boundary"
  else
    bad play/parked "the engine logged no pause marker"
  fi
  if ui_tap "$LEAVE_TAG"; then
    returned=0
    deadline=$((SECONDS + 30))
    while :; do
      if [ "$(compose_resumed_component)" = "$LAUNCHER_CLASS" ]; then
        returned=1
        break
      fi
      [ "$SECONDS" -ge "$deadline" ] && break
      sleep 1
    done
    if [ "$returned" = 1 ] && ui_wait library-screen 20 play-returned; then
      pass play/leave "Back to library ended the game and the launcher came back with the library"
    else
      bad play/leave "Back to library did not bring the launcher back (dump: ${UI_XML:-none})"
    fi
  else
    bad play/leave "the pause overlay's Back to library could not be tapped (dump: ${UI_XML:-none})"
  fi
else
  skip play/leave "no engine activity in this build, so there is no game to leave"
fi

# ---- 9. the debug launch extra ---------------------------------------------

say "9. the debug launch extra starts the named folder through the launcher"
a shell am force-stop "$APP" >/dev/null 2>&1
sleep 1
a logcat -c >/dev/null 2>&1
debug_path="$(compose_canonical_path "$GAME_BETA")"
a shell "am start -W -n $(harness_shell_quote "$LAUNCHER_COMPONENT") -a android.intent.action.MAIN --es $(harness_shell_quote "$DEBUG_EXTRA") $(harness_shell_quote "$debug_path")" \
  >"$UI_WORK/debug-intent.txt" 2>&1
sleep 2
logcat="$(a logcat -d 2>/dev/null | tr -d '\r')"
case "$logcat" in
  *"debug: direct game $debug_path"*)
    pass launch/debug-extra "the launcher accepted $GAME_BETA through the extra ($debug_path)"
    ;;
  *)
    bad launch/debug-extra "the launcher did not log 'debug: direct game $debug_path'" "$UI_WORK/debug-intent.txt"
    ;;
esac
PLAY_ENGINE=0
if play_outcome; then
  if [ "$PLAY_ENGINE" = 1 ]; then
    pass launch/debug-extra-engine "the extra started $ENGINE_CLASS"
    if pause_engine debug-extra-paused && ui_tap "$LEAVE_TAG"; then
      if compose_wait_resumed_component "$LAUNCHER_CLASS" 30; then
        pass launch/debug-extra-return "Back to library returned to the launcher from the debug launch"
      else
        bad launch/debug-extra-return "Back to library did not return to the launcher"
      fi
    else
      bad launch/debug-extra-return "the debug launch's pause/LEAVE could not be run (dump: ${UI_XML:-none})"
    fi
  else
    pass launch/debug-extra-engine "the launcher reported that this build has no engine activity"
    if ui_wait library-screen 20 debug-extra-library; then
      pass launch/debug-extra-library "the library is what the player sees when the engine is missing"
    else
      bad launch/debug-extra-library "the launcher neither started the engine nor came back to the library (dump: ${UI_XML:-none})"
    fi
  fi
else
  bad launch/debug-extra-engine "the extra neither started $ENGINE_CLASS nor said the engine is missing (dump: ${UI_XML:-none})"
fi
