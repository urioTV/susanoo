#!/usr/bin/env bash
# Screen helpers for the Compose launcher's UI acceptance test.
#
# Everything here goes through the accessibility tree: `uiautomator dump` is
# the screen, the launcher's test tags (`LauncherTags.kt`, exposed as resource
# ids) are the handles, and a tap is the centre of a node's own bounds. No
# display coordinate is written down anywhere, so the test follows the layout
# instead of a screenshot of it.
#
# Source this from `tests/android-ui/check.sh`, after `android/dev/harness.sh`
# (which brings the emulator lock, `harness_adb` and the quoting) and after the
# caller's own `a()` wrapper:
#
#   UI_WORK=/tmp/run          # host side: where the dumps land
#   UI_REMOTE=/data/local/tmp # device side: scratch for uiautomator
#   ui_init
#   ui_dump library && ui_has library-screen
#   ui_tap library-menu
#
# The XML is parsed by `tests/android-ui/uia.py`, whose exit codes are part of
# the interface: 0 found, 3 not found (with one line on stderr).
set -uo pipefail

UI_XML="${UI_XML:-}"
UI_DUMP_TRIES="${UI_DUMP_TRIES:-8}"
UI_DUMP_WAIT="${UI_DUMP_WAIT:-1}"

ui_init() {
  : "${UI_PY:?set UI_PY to tests/android-ui/uia.py}"
  : "${UI_WORK:?set UI_WORK to a writable directory for the dumps}"
  : "${UI_REMOTE:?set UI_REMOTE to a device scratch directory}"
  mkdir -p "$UI_WORK"
  a shell mkdir -p "$UI_REMOTE" >/dev/null 2>&1
}

ui_uia() {
  python3 "$UI_PY" "$@"
}

# ui_dump <name>: a fresh dump into "$UI_WORK/<name>.xml" and "$UI_XML".
# uiautomator refuses while the window is busy ("could not get idle state"), so
# it is retried; a dump that never arrives is a failure, never an empty screen.
ui_dump() {
  local name="${1:-screen}" output
  local remote="$UI_REMOTE/window-$name.xml"
  for _ in $(seq 1 "$UI_DUMP_TRIES"); do
    output="$(a shell uiautomator dump "$remote" 2>&1 | tr -d '\r')"
    case "$output" in
      *"dumped to"* | *"UI hierchary dumped"*)
        UI_XML="$UI_WORK/$name.xml"
        a exec-out cat "$remote" > "$UI_XML" 2>/dev/null
        a shell rm -f "$remote" >/dev/null 2>&1
        if [ -s "$UI_XML" ] && grep -q "<hierarchy" "$UI_XML"; then
          return 0
        fi
        ;;
    esac
    sleep "$UI_DUMP_WAIT"
  done
  UI_XML=""
  printf 'ui: no window dump after %s tries: %s\n' "$UI_DUMP_TRIES" "$output" >&2
  return 1
}

ui_ids() { ui_uia ids "$UI_XML"; }

ui_has() { # ui_has <tag>
  ui_uia find "$UI_XML" --tag "$1" >/dev/null 2>&1
}

ui_attr() { # ui_attr <tag> <attribute>
  ui_uia attr "$UI_XML" --tag "$1" --name "$2"
}

# ui_selected <tag>: a Compose selectable (a FilterChip) reports its state as
# `selected`; a toggleable as `checked`. Either is "the one in force".
ui_selected() { # ui_selected <tag>
  local value
  value="$(ui_attr "$1" selected 2>/dev/null || true)"
  [ "$value" = true ] && return 0
  value="$(ui_attr "$1" checked 2>/dev/null || true)"
  [ "$value" = true ]
}

ui_count_prefix() { # ui_count_prefix <prefix>
  ui_uia count "$UI_XML" --prefix "$1"
}

ui_text() { # ui_text <tag> [--subtree]
  ui_uia text "$UI_XML" --tag "$1" "${@:2}"
}

ui_center() { # ui_center <tag>; prints "x y"
  ui_uia center "$UI_XML" --tag "$1"
}

# ui_wait <tag> [timeout-seconds] [dump-name]: dump until the tag is on the
# screen. Leaves that dump in $UI_XML, so the caller can read the node.
ui_wait() {
  local tag="$1" timeout="${2:-20}" name="${3:-wait}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_has "$tag"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: %s did not appear within %s s (dump: %s)\n' "$tag" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

# ui_wait_gone <tag> [timeout-seconds] [dump-name]: dump until the tag is not
# on the screen (a scan's progress line, a notice that faded).
ui_wait_gone() {
  local tag="$1" timeout="${2:-20}" name="${3:-wait-gone}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ! ui_has "$tag"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: %s was still on screen after %s s (dump: %s)\n' "$tag" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

# ui_tap <tag>: the centre of the node's bounds in the current dump. A stale
# dump would tap where the node used to be, so the caller dumps first; ui_tap
# never guesses.
ui_tap() {
  local tag="$1" center
  if [ -z "$UI_XML" ]; then
    printf 'ui: ui_tap %s before any dump\n' "$tag" >&2
    return 1
  fi
  center="$(ui_center "$tag")" || {
    printf 'ui: cannot tap %s: not on the dumped screen\n' "$tag" >&2
    return 1
  }
  # shellcheck disable=SC2086 # two coordinates, split on purpose
  a shell input tap $center >/dev/null 2>&1
  printf '  tap %s at %s\n' "$tag" "$center"
}

# ui_tap_fresh <tag> [dump-name]: dump, then tap the node in that dump.
ui_tap_fresh() {
  local tag="$1" name="${2:-tap}"
  if ! ui_wait "$tag" "${UI_TAP_TIMEOUT:-20}" "$name"; then
    return 1
  fi
  ui_tap "$tag"
}

# ui_wait_text <tag> <substring> [timeout-seconds] [dump-name]: dump until the
# node's text (its own, then its children's) holds the substring.
ui_wait_text() {
  local tag="$1" want="$2" timeout="${3:-20}" name="${4:-wait-text}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_text_has "$tag" "$want" --subtree; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: %s never held %q within %s s (dump: %s)\n' \
        "$tag" "$want" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_text_is() { # ui_text_is <tag> <expected> [--subtree]
  local got
  got="$(ui_text "$1" "${@:3}")" || return 1
  [ "$got" = "$2" ]
}

# ---- text handles ------------------------------------------------------------
# The engine screen (the game's surface with the Compose overlay) carries no
# test tags: its pause, Continue, the fast-forward chips and Back to library are
# found by the visible text the overlay draws. A text node is tapped at its own
# centre, so a button moved by a layout change moves the tap with it.

ui_has_text() { # ui_has_text <exact visible text>
  ui_uia find "$UI_XML" --text-exact "$1" >/dev/null 2>&1
}

ui_text_center() { # ui_text_center <exact visible text>; prints "x y"
  ui_uia center "$UI_XML" --text-exact "$1"
}

ui_tap_text() { # ui_tap_text <exact visible text>
  local text="$1" center
  if [ -z "$UI_XML" ]; then
    printf 'ui: ui_tap_text %q before any dump\n' "$text" >&2
    return 1
  fi
  center="$(ui_text_center "$text")" || {
    printf 'ui: cannot tap %q: not on the dumped screen\n' "$text" >&2
    return 1
  }
  # shellcheck disable=SC2086 # two coordinates, split on purpose
  a shell input tap $center >/dev/null 2>&1
  printf '  tap "%s" at %s\n' "$text" "$center"
}

ui_wait_text_visible() { # ui_wait_text_visible <text> [timeout] [dump-name]
  local text="$1" timeout="${2:-20}" name="${3:-wait-text}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_has_text "$text"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: %q was not on the screen within %s s (dump: %s)\n' \
        "$text" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_wait_text_gone() { # ui_wait_text_gone <text> [timeout] [dump-name]
  local text="$1" timeout="${2:-20}" name="${3:-wait-text-gone}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ! ui_has_text "$text"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: %q was still on the screen after %s s (dump: %s)\n' \
        "$text" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_tap_text_fresh() { # ui_tap_text_fresh <text> [dump-name]
  local text="$1" name="${2:-tap-text}"
  ui_wait_text_visible "$text" "${UI_TAP_TIMEOUT:-20}" "$name" || return 1
  ui_tap_text "$text"
}

# ---- content-description handles --------------------------------------------
# The on-screen pad and the Extra Keys bar draw canvas controls whose stable
# label is the accessibility content description (`>>`, `Directional pad, …`,
# `Key D`, `Show the on-screen pad`), not a renderable text node.

ui_has_desc() { # ui_has_desc <exact content description>
  ui_uia find "$UI_XML" --desc-exact "$1" >/dev/null 2>&1
}

ui_has_desc_part() { # ui_has_desc_part <part of a content description>
  ui_uia find "$UI_XML" --desc-contains "$1" >/dev/null 2>&1
}

ui_wait_desc_part_visible() { # ui_wait_desc_part_visible <part> [timeout] [dump-name]
  local part="$1" timeout="${2:-20}" name="${3:-wait-desc-part}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_has_desc_part "$part"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: no content-desc containing %q within %s s (dump: %s)\n' \
        "$part" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_wait_desc_part_gone() { # ui_wait_desc_part_gone <part> [timeout] [dump-name]
  local part="$1" timeout="${2:-20}" name="${3:-wait-desc-part-gone}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ! ui_has_desc_part "$part"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: a content-desc still contains %q after %s s (dump: %s)\n' \
        "$part" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_desc_center() { # ui_desc_center <exact content description>; prints "x y"
  ui_uia center "$UI_XML" --desc-exact "$1"
}

ui_tap_desc() { # ui_tap_desc <exact content description>
  local desc="$1" center
  if [ -z "$UI_XML" ]; then
    printf 'ui: ui_tap_desc %q before any dump\n' "$desc" >&2
    return 1
  fi
  center="$(ui_desc_center "$desc")" || {
    printf 'ui: cannot tap %q: not on the dumped screen\n' "$desc" >&2
    return 1
  }
  # shellcheck disable=SC2086 # two coordinates, split on purpose
  a shell input tap $center >/dev/null 2>&1
  printf '  tap "%s" at %s\n' "$desc" "$center"
}

ui_wait_desc_visible() { # ui_wait_desc_visible <desc> [timeout] [dump-name]
  local desc="$1" timeout="${2:-20}" name="${3:-wait-desc}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ui_has_desc "$desc"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: content-desc %q was not on the screen within %s s (dump: %s)\n' \
        "$desc" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_wait_desc_gone() { # ui_wait_desc_gone <desc> [timeout] [dump-name]
  local desc="$1" timeout="${2:-20}" name="${3:-wait-desc-gone}" deadline
  deadline=$((SECONDS + timeout))
  while :; do
    if ui_dump "$name" && ! ui_has_desc "$desc"; then
      return 0
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      printf 'ui: content-desc %q was still on the screen after %s s (dump: %s)\n' \
        "$desc" "$timeout" "${UI_XML:-none}" >&2
      return 1
    fi
    sleep 1
  done
}

ui_tap_desc_fresh() { # ui_tap_desc_fresh <desc> [dump-name]
  local desc="$1" name="${2:-tap-desc}"
  ui_wait_desc_visible "$desc" "${UI_TAP_TIMEOUT:-20}" "$name" || return 1
  ui_tap_desc "$desc"
}

# ui_hold_desc <desc> <milliseconds> [dump-name]: a real long press on the
# control (`input swipe` from a point to itself, held), which is how the pad's
# `>>` opens the speed picker.
ui_hold_desc() {
  local desc="$1" millis="$2" name="${3:-hold-desc}" center
  ui_wait_desc_visible "$desc" "${UI_TAP_TIMEOUT:-20}" "$name" || return 1
  center="$(ui_desc_center "$desc")" || return 1
  # shellcheck disable=SC2086 # two coordinates, split on purpose
  a shell input swipe $center $center "$millis" >/dev/null 2>&1
  printf '  hold "%s" %s ms at %s\n' "$desc" "$millis" "$center"
}

ui_text_has() { # ui_text_has <tag> <substring> [--subtree]
  local got
  got="$(ui_text "$1" "${@:3}")" || return 1
  case "$got" in
    *"$2"*) return 0 ;;
    *) return 1 ;;
  esac
}

# ---- pixels: a screenshot next to a reference ------------------------------
# The visual acceptance compares what the screen draws with a reference capture
# (the pre-Compose look, or the last accepted Compose one), side by side and
# with a tolerance: visual.py averages blocks, it does not demand the same
# glyph rasterisation. Nothing here is a coordinate; a screenshot is only taken
# after the screen was read through the tree (the caller's dump).

UI_HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UI_VISUAL="${UI_VISUAL:-$UI_HERE/visual.py}"
UI_LAYOUT="${UI_LAYOUT:-$UI_HERE/layout.py}"
UI_VISUAL_REF="${UI_VISUAL_REF:-}"

# ui_shot <name>: a fresh screenshot into "$UI_WORK/<name>.png". Returns 1 when
# the device did not give a PNG (never an empty file used as a reference).
ui_shot() {
  local name="$1" file="$UI_WORK/$1.png"
  if ! a exec-out screencap -p >"$file" 2>/dev/null || [ ! -s "$file" ]; then
    rm -f "$file"
    printf 'ui: no screenshot for %s\n' "$name" >&2
    return 1
  fi
  if ! python3 "$UI_VISUAL" info "$file" >/dev/null 2>&1; then
    printf 'ui: the screenshot for %s is not a PNG\n' "$name" >&2
    return 1
  fi
  printf '%s\n' "$file"
}

# ui_visual <name> [--ignore x1,y1,x2,y2]...: compare the screenshot
# "$UI_WORK/<name>.png" with "$UI_VISUAL_REF/<name>.png". Exit 0 match, 1
# differ (the side-by-side image is kept next to the screenshot), 2 cannot
# compare (size or orientation, an unreadable file), 3 no reference is
# committed for this name (the caller SKIPs, and says so).
ui_visual() {
  local name="$1"
  shift
  local reference="$UI_VISUAL_REF/$name.png"
  if [ -z "$UI_VISUAL_REF" ] || [ ! -s "$reference" ]; then
    printf 'ui: no reference for %s in %s\n' "$name" "${UI_VISUAL_REF:-(unset)}" >&2
    return 3
  fi
  python3 "$UI_VISUAL" compare "$reference" "$UI_WORK/$name.png" \
    --sbs "$UI_WORK/$name-side-by-side.png" "$@"
}

# ui_layout_pad [root tag] [extra layout.py args]: the pad's rules on the
# current dump (its buttons' real bounds). Exit codes are layout.py's.
ui_layout_pad() {
  local root="${1:-game-controls-root}"
  shift || true
  python3 "$UI_LAYOUT" overlap "$UI_XML" --root "$root" "$@"
}

ui_union_bounds() { # ui_union_bounds <tag> <tag>: "x1,y1,x2,y2" around both nodes
  local first second
  first="$(ui_uia find "$UI_XML" --tag "$1" | cut -f3)" || return 1
  second="$(ui_uia find "$UI_XML" --tag "$2" | cut -f3)" || return 1
  python3 - "$first" "$second" <<'PY'
import sys
rects = [tuple(int(v) for v in part.split(",")) for part in sys.argv[1:] if part]
if len(rects) != 2:
    sys.exit(3)
print(",".join(str(v) for v in (min(r[0] for r in rects), min(r[1] for r in rects),
                                 max(r[2] for r in rects), max(r[3] for r in rects))))
PY
}

# ui_dp_px <dp>: dp as pixels at the device's density, rounded up. PAD_DENSITY
# overrides the device's own density (`wm density`), for the offline tests.
ui_dp_px() {
  local dp="$1" density="${PAD_DENSITY:-}"
  if [ -z "$density" ]; then
    density="$(a shell wm density 2>/dev/null | tr -d '\r' |
      sed -n 's/.*Physical density: *\([0-9][0-9]*\).*/\1/p' | head -1)"
  fi
  [ -n "$density" ] || density=160
  python3 -c 'import math, sys; print(math.ceil(float(sys.argv[1]) * int(sys.argv[2]) / 160))' "$dp" "$density"
}

# ui_pad_margin_px: SHOW PAD's own minimum from the edge (ae2e704: 24 dp on every
# density). Only the affordance has it; the legacy controls sit where they sit.
ui_pad_margin_px() {
  ui_dp_px "${PAD_SAFE_MARGIN_DP:-24}"
}
