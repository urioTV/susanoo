#!/usr/bin/env bash
# The offline half of the Compose launcher's UI acceptance.
#
#   tests/android-ui/selftest.sh
#
# No device and no emulator: every screen here is a sample `uiautomator dump`
# under tests/android-ui/sample/, every adb call goes to a stub that records
# its arguments, and the launcher's Kotlin is only read, never built. What it
# proves:
#
#   1. the dump reader (`uia.py`) finds tags, text and bounds, and says "not
#      found" in its exit code and one stderr line;
#   2. `uia.sh` taps the *centre of the node's bounds* — the stub adb records
#      the exact `input tap x y`, so a layout change moves the tap with it —
#      and finds the engine overlay's buttons by their visible text;
#   2b. `game.sh` starts a game through the launcher's debug extra, reports an
#      extra the launcher ignores, and brings the engine back after HOME;
#   3. every tag the two scripts use is declared in the launcher's
#      `LauncherTags.kt`: against the snapshot in sample/ (always), and against
#      the real file when the Compose sources are in the tree;
#   4. `check.sh` refuses a device that is not emulator-5554 before it calls
#      adb at all, and turns "not installed" and "not debuggable" into
#      machine-readable failures with a result.json;
#   5. the test's own data file reader (`appdata.py`) reads a library entry the
#      same way the assertions do.
#
# The device run itself is check.sh; this cannot replace it, and says so.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
UI="$ROOT/tests/android-ui"
UIA_PY="$UI/uia.py"
DATA_PY="$UI/appdata.py"
SAMPLE="$UI/sample"
REAL_TAGS="$ROOT/android/compose/app/src/main/kotlin/dev/susanoo/app/launcher/LauncherTags.kt"
REAL_DEBUG="$ROOT/android/compose/app/src/main/kotlin/dev/susanoo/app/launcher/DebugGameDir.kt"
REAL_ENGINE="$ROOT/android/compose/app/src/main/kotlin/dev/susanoo/app/launcher/EngineIntent.kt"
fail=0
work="$(mktemp -d "${TMPDIR:-/tmp}/android-ui-selftest-XXXXXX")"
trap 'rm -rf "$work"' EXIT

ok() { printf 'ok: %s\n' "$*"; }
bad() { printf 'FAIL %s\n' "$*"; fail=$((fail + 1)); }
say() { printf '\n== %s\n' "$*"; }
expect_eq() { # expect_eq <want> <got> <what>
  if [ "$1" = "$2" ]; then ok "$3"; else bad "$3: want [$1], got [$2]"; fi
}
expect_status() { # expect_status <want> <got> <what>
  if [ "$1" = "$2" ]; then ok "$3"; else bad "$3: want exit $1, got $2"; fi
}
uia() { python3 "$UIA_PY" "$@"; }
# The joined arguments of the last call the section-2 stub recorded.
last_call() {
  cat "$(ls "$work/calls"/joined/* 2>/dev/null | sort | tail -1)" |
    sed 's/^-s emulator-5554 shell //'
}
appdata() { python3 "$DATA_PY" "$@"; }
# The launcher component as the platform prints it (`resolve-activity --brief`):
# the ".x" shorthand for a class inside the package, the full class otherwise.
# The clone's classes are in dev.susanoo.app, so the clone prints the full form.
brief_launcher() {
  local c="$TEST_LAUNCHER_COMPONENT" pkg cls
  pkg="${c%%/*}"
  cls="${c#*/}"
  case "$cls" in
    "$pkg".*) printf '%s/.%s\n' "$pkg" "${cls#"$pkg".}" ;;
    *) printf '%s\n' "$c" ;;
  esac
}

# ---- 0. the package under test and the target -------------------------------

say "0. SUSANOO_TEST_PACKAGE: an allowlist, derived components, emulators only"
# Each case runs in its own shell, so nothing here reaches the suites' state.
pkg_case() { # pkg_case <SUSANOO_TEST_PACKAGE or -> <SERIAL> <script> : prints output, sets pkg_status
  local pkg="$1" serial="$2" script="$3"
  if [ "$pkg" = - ]; then
    pkg_out="$(env -u SUSANOO_TEST_PACKAGE SERIAL="$serial" bash -c "$script" 2>&1)"
  else
    pkg_out="$(env SUSANOO_TEST_PACKAGE="$pkg" SERIAL="$serial" bash -c "$script" 2>&1)"
  fi
  pkg_status=$?
}
select_script='. "'"$UI"'/package.sh" && printf "%s" "$TEST_APP"'
pkg_case - emulator-5554 "$select_script"
expect_eq "dev.susanoo.app" "$pkg_out" "unset, the production package is the default"
expect_status 0 "$pkg_status" "the default is accepted"
pkg_case dev.susanoo.app.parity emulator-5554 "$select_script"
expect_eq "dev.susanoo.app.parity" "$pkg_out" "the emulator-only clone is allowlisted"
pkg_case dev.susanoo.app.parity emulator-5554 '. "'"$UI"'/package.sh" && printf "%s %s" "$TEST_LAUNCHER_COMPONENT" "$TEST_ENGINE_COMPONENT"'
expect_eq "dev.susanoo.app.parity/dev.susanoo.app.launcher.LauncherActivity dev.susanoo.app.parity/dev.susanoo.app.engine.GameActivity" \
  "$pkg_out" "the clone's components keep the dev.susanoo.app classes under the clone's package"
for bad in com.example.evil dev.susanoo.app.parity.evil dev.susanoo com.android.settings; do
  pkg_case "$bad" emulator-5554 "$select_script"
  if [ "$pkg_status" = 2 ] && grep -q "not allowlisted" <<<"$pkg_out"; then
    ok "$bad is refused before any adb call (exit 2)"
  else
    bad "$bad was not refused: exit $pkg_status, $pkg_out"
  fi
done
# An environment override of the derived names cannot route a suite elsewhere.
pkg_case dev.susanoo.app.parity emulator-5554 '. "'"$UI"'/game.sh" && printf "%s" "$COMPOSE_APP"'
expect_eq "dev.susanoo.app.parity" "$pkg_out" "a COMPOSE_APP from the environment is not used (the package is derived)"
for serial in 192.0.2.10:5555 R58M1234567 usb:1-1; do
  pkg_case - "$serial" "$select_script"
  if [ "$pkg_status" = 2 ] && grep -q "refusing to run against $serial" <<<"$pkg_out"; then
    ok "the target $serial is refused: not an emulator (exit 2)"
  else
    bad "the target $serial was not refused: exit $pkg_status"
  fi
done
pkg_case - emulator-5554 "$select_script"
expect_status 0 "$pkg_status" "emulator-5554 is accepted"

# The resumed component, parsed the same whichever form the platform prints.
resumed_case() { # resumed_case <dumpsys line> [package] : the component class
  # compose_resumed_component reads the dump through compose_resumed_activity,
  # which takes no argument: the dump is passed in the environment instead.
  env SUSANOO_TEST_PACKAGE="${2:-dev.susanoo.app}" DUMP="$1" bash -c '
    . "'"$UI"'/game.sh"
    compose_resumed_activity() { printf "%s\n" "$DUMP"; }
    compose_resumed_component' 2>&1
}
expect_eq "dev.susanoo.app.launcher.LauncherActivity" \
  "$(resumed_case 'topResumedActivity=ActivityRecord{ecc495b u0 dev.susanoo.app/.launcher.LauncherActivity t48}')" \
  "the default's shorthand (.launcher) is the full class"
expect_eq "dev.susanoo.app.launcher.LauncherActivity" \
  "$(resumed_case 'topResumedActivity=ActivityRecord{ecc495b u0 dev.susanoo.app.parity/dev.susanoo.app.launcher.LauncherActivity t48}' dev.susanoo.app.parity)" \
  "the clone's full class is the class, not the package-prefixed name"
expect_eq "dev.susanoo.app.engine.GameActivity" \
  "$(resumed_case 'topResumedActivity=ActivityRecord{ecc495b u0 dev.susanoo.app.parity/dev.susanoo.app.engine.GameActivity t48}' dev.susanoo.app.parity)" \
  "the clone's engine activity parses to its class"

# ---- 1. the dump reader ------------------------------------------------------

say "1. uia.py reads the sample dumps"
out="$(uia ids "$SAMPLE/library.xml")"
for tag in launcher-root library-screen library-search \
  library-menu library-games library-tab-favorites; do
  if grep -qx -- "$tag" <<<"$out"; then ok "ids lists $tag"; else bad "ids does not list $tag"; fi
done
if grep -qx -- menu-scan <<<"$out"; then bad "menu-scan is not on the library screen but ids lists it"; else
  ok "an absent tag is not invented"
fi

alpha="$(uia find "$SAMPLE/library-filtered.xml" --tag game-card-3473a5d5c7cb0a32)"
case "$alpha" in
  *"Ui Fixture Alpha"*"0,540,1080,1440") ok "find reads the card's title and bounds" ;;
  *) bad "find on the fixture card: $alpha" ;;
esac
expect_eq "540 990" "$(uia center "$SAMPLE/library-filtered.xml" --tag game-card-3473a5d5c7cb0a32)" \
  "center is the middle of the card's bounds"
expect_eq "2" "$(uia count "$SAMPLE/library.xml" --prefix game-card-)" "count counts both fixture cards"
expect_eq "1" "$(uia count "$SAMPLE/library-filtered.xml" --prefix game-card-)" \
  "count counts only the filtered card"
case "$(uia text "$SAMPLE/library-filtered.xml" --tag library-search --subtree)" in
  *"Ui Fixture Alpha"*) ok "text --subtree reads the search field's value" ;;
  *) bad "the search field's text was not read" ;;
esac
case "$(uia text "$SAMPLE/library-no-access.xml" --tag library-empty-title)" in
  *"NO STORAGE ACCESS"*) ok "text reads the empty state's title" ;;
  *) bad "the empty state's title was not read" ;;
esac
case "$(uia text "$SAMPLE/library-notice.xml" --tag launcher-notice --subtree)" in
  *"engine is not in this build"*) ok "text reads the engine-missing notice" ;;
  *) bad "the engine-missing notice was not read" ;;
esac
case "$(uia text "$SAMPLE/settings.xml" --tag setting-debug --subtree)" in
  *"Verbose engine log"*) ok "text reads a settings switch's row" ;;
  *) bad "the settings switch was not read" ;;
esac

uia find "$SAMPLE/library.xml" --tag game-card-doesnotexist >"$work/out" 2>"$work/err"
expect_status 3 "$?" "a missing tag exits 3"
grep -q "game-card-doesnotexist" "$work/err" && ok "a missing tag names itself on stderr" || bad "no stderr for a missing tag"

# ---- 1b. the on-screen pad's layout rules (layout.py) ------------------------

say "1b. layout.py: the pad's buttons, from their real bounds"
LAYOUT_PY="$UI/layout.py"
VISUAL_PY="$UI/visual.py"
layout() { python3 "$LAYOUT_PY" overlap "$@"; }
layout "$SAMPLE/game-controls.xml" >"$work/lay.out" 2>&1
expect_status 0 "$?" "the announced pad sample holds every layout rule"
grep -q "9 button(s) on 1080x2404" "$work/lay.out" && ok "the sample's nine buttons (five controls, four direction squares) are counted" ||
  bad "the sample's buttons were not counted: $(cat "$work/lay.out")"
layout "$SAMPLE/game-controls.xml" --preset Cross >/dev/null 2>&1
expect_status 0 "$?" "the sample's D-pad carries the preset it names (Cross)"
layout "$SAMPLE/game-controls.xml" --preset Stick >"$work/lay.out" 2>&1
expect_status 1 "$?" "a D-pad with another preset breaks the preset rule"
grep -q "preset: 'Directional pad, Cross' is not the preset 'Stick'" "$work/lay.out" &&
  ok "the preset violation names the D-pad" || bad "the preset violation was not named"
layout "$SAMPLE/game-controls.xml" --root no-such-root >/dev/null 2>"$work/lay.err"
expect_status 3 "$?" "a root tag that is not on the screen exits 3"
# SHOW PAD keeps its own 24 dp minimum (ae2e704): 59 px at the emulator's 390 dpi
# (24 x 390 / 160 = 58.5, rounded up). Its right edge is 59 px from the screen's.
layout "$SAMPLE/game-controls-pad-hidden.xml" --affordance-margin 59 >"$work/lay.out" 2>&1
expect_status 0 "$?" "SHOW PAD holds its 24 dp minimum (59 px at 390 dpi)"
layout "$SAMPLE/game-controls-pad-hidden.xml" --affordance-margin 60 >"$work/lay.out" 2>&1
expect_status 1 "$?" "SHOW PAD is flagged one pixel past its minimum"
grep -q "margin: 'Show the on-screen pad'" "$work/lay.out" && ok "the margin violation names SHOW PAD" ||
  bad "the margin violation did not name SHOW PAD"
layout "$SAMPLE/game-controls-pad-hidden.xml" --margin 59 >"$work/lay.out" 2>&1
expect_status 0 "$?" "a control margin (--margin) does not apply to SHOW PAD: its own minimum does"

# Synthetic pads: each rule on its own, with the buttons placed by hand.
python3 - "$work" <<'PY'
import os, sys
work = sys.argv[1]
ATTR = ('class="android.widget.Button" package="dev.susanoo.app" checkable="false" checked="false" '
        'enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" '
        'password="false" selected="false"')

def button(desc, bounds, children="", rid=""):
    return (f'<node index="0" text="" resource-id="{rid}" content-desc="{desc}" clickable="true" '
            f'{ATTR} bounds="{bounds}">{children}</node>')

def dump(name, buttons):
    body = "".join(buttons)
    xml = ('<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>\n<hierarchy rotation="0">'
           '<node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="dev.susanoo.app" '
           'content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" '
           'focused="false" scrollable="false" long-clickable="false" password="false" selected="false" '
           'bounds="[0,0][1080,2404]">'
           '<node index="0" text="" resource-id="game-controls-root" class="android.view.View" package="dev.susanoo.app" '
           'content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="true" '
           'focused="false" scrollable="false" long-clickable="false" password="false" selected="false" '
           'bounds="[0,0][1080,2404]">' + body + '</node></node></hierarchy>')
    open(os.path.join(work, name), "w", encoding="utf-8").write(xml)

dpad = "[90,1750][390,2050]"
subzones_ok = [
    button("Up", "[150,1750][330,1870]"),
    button("Left", "[90,1870][210,1930]"),
    button("Right", "[270,1870][390,1930]"),
    button("Down", "[150,1930][330,2050]"),
]
dump("pad-ok.xml", [
    button("Directional pad, Cross", dpad, "".join(subzones_ok)),
    button("A", "[880,1960][1040,2120]"),
    button("B", "[700,2000][860,2160]"),
])
dump("pad-siblings.xml", [
    button("A", "[880,1960][1040,2120]"),
    button("B", "[960,2050][1040,2200]"),
])
dump("pad-outside.xml", [
    button("Directional pad, Cross", dpad, button("Left", "[40,1850][120,1930]")),
])
dump("pad-offscreen.xml", [button("Pause", "[1000,2300][1120,2400]")])
# The announced pad's direction squares meet at corners: fine. A centre inside
# another direction square is not.
dump("pad-subzones.xml", [
    button("Directional pad, Cross", dpad, "".join([
        button("Up", "[180,1750][300,1870]", rid="game-controls-dpad-up"),
        button("Down", "[180,1930][300,2050]", rid="game-controls-dpad-down"),
        button("Left", "[90,1840][210,1960]", rid="game-controls-dpad-left"),
        button("Right", "[270,1840][390,1960]", rid="game-controls-dpad-right"),
    ])),
])
dump("pad-covered.xml", [
    button("Directional pad, Cross", dpad, "".join([
        button("Up", "[150,1750][330,1900]", rid="game-controls-dpad-up"),
        button("Left", "[90,1700][250,1980]", rid="game-controls-dpad-left"),
    ])),
])
# Circles: touching is not overlap; a D-pad corner whose box overlaps a button's
# box, but whose drawn circles are apart, is not an overlap either.
dump("circles-touch.xml", [
    button("X", "[100,100][260,260]"), button("Y", "[260,100][420,260]")])
dump("circles-overlap.xml", [
    button("X", "[100,100][260,260]"), button("Y", "[250,100][410,260]")])
dump("pad-corner.xml", [
    button("Directional pad, Cross", dpad, "".join(subzones_ok)),
    button("C", "[350,2010][390,2050]")])
# Drawing order: Small is listed before Big, so Big (on top) hides Small's centre.
dump("hit-occluded.xml", [
    button("Small", "[450,450][550,550]"),
    button("Big", "[300,300][700,700]")])
PY
layout "$work/pad-ok.xml" --preset Cross >"$work/lay.out" 2>&1
expect_status 0 "$?" "a D-pad whose subzones nest in it and touch each other is not an overlap"
layout "$work/pad-siblings.xml" >"$work/lay.out" 2>&1
expect_status 1 "$?" "two buttons sharing area are an overlap"
grep -q "overlap: 'A' .* and 'B' .* share" "$work/lay.out" && ok "the overlap names both buttons" ||
  bad "the overlap did not name both buttons: $(cat "$work/lay.out")"
# Direction squares state their direction and may meet at a corner (ae2e704):
# they are not an overlap; what must hold is that no other square covers a centre.
layout "$work/pad-subzones.xml" >"$work/lay.out" 2>&1
expect_status 0 "$?" "two direction squares meeting at a corner are not an overlap"
layout "$work/pad-covered.xml" >"$work/lay.out" 2>&1
expect_status 1 "$?" "a direction whose centre lies inside another direction is broken"
grep -q "direction: the centre of 'Up' is inside 'Left'" "$work/lay.out" && ok "the covered direction names both" ||
  bad "the covered direction did not name both: $(cat "$work/lay.out")"
layout "$work/pad-outside.xml" >"$work/lay.out" 2>&1
expect_status 1 "$?" "a subzone outside its D-pad is broken"
grep -q "subzone: 'Left'" "$work/lay.out" && ok "the subzone rule names the subzone" ||
  bad "the subzone rule did not name the subzone"
layout "$work/pad-offscreen.xml" --root game-controls-root >"$work/lay.out" 2>&1
expect_status 1 "$?" "a button off the screen is broken"
grep -q "screen: 'Pause'" "$work/lay.out" && ok "the off-screen rule names the button" ||
  bad "the off-screen rule did not name the button"
layout "$work/pad-ok.xml" --preset Stick >/dev/null 2>&1
expect_status 1 "$?" "a D-pad off the requested preset is broken"
layout "$work/pad-ok.xml" --margin 200 >/dev/null 2>&1
expect_status 1 "$?" "a margin larger than the buttons' inset is broken"
layout "$work/circles-touch.xml" --margin 0 >"$work/lay.out" 2>&1
expect_status 0 "$?" "two circles that only touch are not an overlap"
layout "$work/circles-overlap.xml" --margin 0 >"$work/lay.out" 2>&1
expect_status 1 "$?" "two circles nearer than the sum of their radii overlap"
layout "$work/pad-corner.xml" --preset Cross >"$work/lay.out" 2>&1
expect_status 0 "$?" "a button in a D-pad's box corner, outside the drawn circles, is not an overlap"
grep -q "2 circle(s)\|3 circle(s)\|circle(s)" "$work/lay.out" && ok "the corner case counts its circles" ||
  bad "the corner case did not report circles: $(cat "$work/lay.out")"
python3 "$LAYOUT_PY" hit "$SAMPLE/game-controls.xml" >"$work/lay.out" 2>&1
expect_status 0 "$?" "the announced pad's buttons are not hidden by drawing order"
python3 "$LAYOUT_PY" hit "$work/pad-ok.xml" >"$work/lay.out" 2>&1
expect_status 0 "$?" "the D-pad's direction nodes, drawn on top of it, are not occluded"
python3 "$LAYOUT_PY" hit "$work/hit-occluded.xml" >"$work/lay.out" 2>&1
expect_status 1 "$?" "a button under a later button is reported as occluded"
grep -q "occluded: 'Small'" "$work/lay.out" && ok "the occlusion names the hidden button" ||
  bad "the occlusion did not name the hidden button: $(cat "$work/lay.out")"

# ---- 1c. the screenshot comparison (visual.py) -------------------------------

say "1c. visual.py: side by side, tolerant, and refusing a different orientation"
export VISUAL_PY="$VISUAL_PY"
python3 - "$work" <<'PY'
import os, random, sys
work = sys.argv[1]
import importlib.util
spec = importlib.util.spec_from_file_location("visual", os.environ["VISUAL_PY"])
visual = importlib.util.module_from_spec(spec)
spec.loader.exec_module(visual)
random.seed(7)
W, H = 64, 96
rgb = [bytearray(b for x in range(W) for b in ((x * 3 + y) % 256, (x * 2) % 256, y % 256)) for y in range(H)]
visual.write_png(os.path.join(work, "ref.png"), W, H, rgb)
near = [bytearray(min(255, v + (3 if random.random() < 0.08 else 0)) for v in row) for row in rgb]
visual.write_png(os.path.join(work, "near.png"), W, H, near)
visual.write_png(os.path.join(work, "far.png"), W, H, [bytearray(255 - v for v in row) for row in rgb])
land = [bytearray(b for x in range(H) for b in ((x * 3 + y) % 256, 0, 0)) for y in range(W)]
visual.write_png(os.path.join(work, "landscape.png"), H, W, land)
# A label that changed (a 10x10 block): the tolerance must not hide a real change,
# and the ignore rectangle must.
changed = [bytearray(row) for row in rgb]
for y in range(40, 50):
    for x in range(20, 30):
        changed[y][x * 3:x * 3 + 3] = bytes([255, 255, 255])
visual.write_png(os.path.join(work, "label.png"), W, H, changed)
PY
export VISUAL_PY
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/near.png" --sbs "$work/sbs.png" >"$work/vis.out" 2>&1
expect_status 0 "$?" "a screen with small noise matches its reference"
grep -q "^visual: match" "$work/vis.out" && ok "the match is reported with its measures" || bad "no match line: $(cat "$work/vis.out")"
python3 "$VISUAL_PY" info "$work/sbs.png" | grep -q "^144x96 rgb$" &&
  ok "the side-by-side image holds both screens with a gap" || bad "the side-by-side image has the wrong size"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/far.png" >"$work/vis.out" 2>&1
expect_status 1 "$?" "an inverted picture differs"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/label.png" >"$work/vis.out" 2>&1
expect_status 1 "$?" "a changed label is not hidden by the tolerance"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/label.png" --ignore 16,32,36,52 >"$work/vis.out" 2>&1
expect_status 0 "$?" "a rectangle over the changed label leaves it out"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/landscape.png" >"$work/vis.out" 2>&1
expect_status 2 "$?" "a landscape screen is not compared with a portrait reference"
grep -q "orientation differs" "$work/vis.out" && ok "the orientation refusal says so" ||
  bad "no orientation refusal: $(cat "$work/vis.out")"
printf 'not a png' >"$work/junk.png"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/junk.png" >"$work/vis.out" 2>&1
expect_status 2 "$?" "a file that is not a PNG cannot be compared"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/ref.png" --ignore 0,0,64,96 >/dev/null 2>&1
expect_status 2 "$?" "an image with every block ignored is refused, not passed"
python3 "$VISUAL_PY" compare "$work/ref.png" "$work/ref.png" --ignore 5,5,4,9 >/dev/null 2>&1
expect_status 2 "$?" "an ignore rectangle with no area is refused"

# The legacy baseline (visual/legacy): the owner's captures of the pre-Compose
# product. Used offline to check the tool on real screens, not as references.
LEGACY="$UI/visual/legacy"
if (cd "$LEGACY" && LC_ALL=C sha256sum -c MANIFEST.sha256 >"$work/legacy-manifest.out" 2>&1); then
  ok "the 16 legacy captures match their MANIFEST.sha256"
else
  bad "the legacy captures do not match their manifest: $(grep -v ': OK$' "$work/legacy-manifest.out" | head -2 | tr '\n' ' ')"
fi
python3 "$VISUAL_PY" compare "$LEGACY/02-menu-portrait.png" "$LEGACY/02-menu-portrait.png" >"$work/vis.out" 2>&1
expect_status 0 "$?" "a legacy capture matches itself"
python3 "$VISUAL_PY" compare "$LEGACY/02-menu-portrait.png" "$LEGACY/07-game-pad-portrait.png" >"$work/vis.out" 2>&1
expect_status 1 "$?" "the legacy menu and the legacy game with the pad are different screens"
python3 "$VISUAL_PY" compare "$LEGACY/01-library-portrait.png" "$LEGACY/09-library-landscape.png" >"$work/vis.out" 2>&1
expect_status 2 "$?" "the legacy portrait and landscape library are not compared"

# ---- 1e. a pad under a scrim: dimmed, not removed (pixels, no reference) -----

say "1e. visual.py dimmed: the pad under the pause is dimmed and still stands out; a hidden or undimmed pad fails"
python3 - "$work" <<'PY'
import math, os, random, sys
import importlib.util
work = sys.argv[1]
spec = importlib.util.spec_from_file_location("visual", os.environ["VISUAL_PY"])
visual = importlib.util.module_from_spec(spec)
spec.loader.exec_module(visual)
random.seed(11)
W = H = 240
CX, CY, R = 120, 120, 60
game = [[random.randrange(40, 200) for _ in range(W * 3)] for _ in range(H)]
def ring_on(x, y):
    return abs(math.hypot(x - CX, y - CY) - R) <= 1.0
def frame(scale, ring_value):
    rows = []
    for y in range(H):
        row = bytearray()
        for x in range(W):
            base = [int(game[y][x * 3 + k] * scale) for k in range(3)]
            if ring_value is not None and ring_on(x, y):
                base = [ring_value] * 3
            row += bytes(min(255, max(0, v)) for v in base)
        rows.append(row)
    return rows
visual.write_png(os.path.join(work, "dim-pre.png"), W, H, frame(1.0, 255))
visual.write_png(os.path.join(work, "dim-dimmed.png"), W, H, frame(0.5, 127))
visual.write_png(os.path.join(work, "dim-hidden.png"), W, H, frame(0.5, None))
visual.write_png(os.path.join(work, "dim-undimmed.png"), W, H, frame(0.5, 255))
PY
export VISUAL_PY
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-dimmed.png" --circle 120,120,60 >"$work/dim.out" 2>&1
expect_status 0 "$?" "a pad dimmed by the scrim is judged dimmed and still standing out"
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-hidden.png" --circle 120,120,60 >"$work/dim.out" 2>&1
expect_status 1 "$?" "a pad that is gone under the pause is not dimmed (its outline does not stand out)"
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-undimmed.png" --circle 120,120,60 >"$work/dim.out" 2>&1
expect_status 1 "$?" "a pad drawn above the scrim (not dimmed) is refused"
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-dimmed.png" --circle 400,400,60 >"$work/dim.out" 2>&1
expect_status 2 "$?" "a circle off the screen cannot be judged, and is not a pass"
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-dimmed.png" --circle 120,120,0 >"$work/dim.out" 2>&1
expect_status 2 "$?" "a circle with no radius is refused"
python3 "$VISUAL_PY" dimmed "$work/dim-pre.png" "$work/dim-dimmed.png" --circle 120,120,60 --circle 120,120,60 >/dev/null 2>&1
expect_status 0 "$?" "the same circle named twice is judged twice, the same way"

# ---- 1f. the parity clone's real dumps (sample/parity), read offline ---------

say "1f. the real dumps of the parity run: the pad, the undone favourite, the pause's primary page"
PARITY="$SAMPLE/parity"
python3 "$UI/layout.py" overlap "$PARITY/pad-running.xml" --screen 2404x1080 >"$work/real-pad.out" 2>&1
expect_status 0 "$?" "the real landscape pad holds the layout rules (controls at the edge are contained, not margin-checked)"
python3 "$UI/layout.py" overlap "$PARITY/pad-running-portrait.xml" --screen 1080x2404 --preset Cross >"$work/real-pad-p.out" 2>&1
expect_status 0 "$?" "the real portrait pad (D-pad 58 px from the edge, KEY and >> close to it) holds every rule with no margin"
grep -q "8 circle(s)" "$work/real-pad-p.out" && ok "the real portrait pad has its eight drawn circles" ||
  bad "the real portrait pad's circles were not counted: $(cat "$work/real-pad-p.out")"
python3 "$UI/layout.py" overlap "$PARITY/pad-running-portrait.xml" --screen 1080x2404 --affordance-margin 59 >/dev/null 2>&1
expect_status 0 "$?" "the portrait pad's SHOW PAD minimum is not in the way (no SHOW PAD on the running screen)"
real_pause_circles="$(python3 "$UI/layout.py" circles "$PARITY/pad-running-portrait.xml" \
  --avoid-xml "$PARITY/pause-paused-portrait.xml" --avoid-prefix engine-pause --avoid-margin 64 2>/dev/null)"
if [ "$(printf '%s\n' "$real_pause_circles" | grep -c ',')" = 7 ]; then
  ok "the pause window covers its own rows, not the screen: 7 of the 8 real circles are clear of it"
else
  bad "the pause cover is wrong on the real pause dump: $(printf '%s\n' "$real_pause_circles" | grep -c ',') clear circle(s), want 7"
fi
if python3 "$UI/layout.py" circles "$PARITY/pad-running-portrait.xml" \
  --avoid-xml "$PARITY/pause-paused-portrait.xml" --avoid-prefix engine-pause >/dev/null 2>&1; then
  ok "with no margin the same real pause leaves circles to judge too"
else
  bad "no circle is clear of the real pause dump even without a margin"
fi
python3 "$UI/layout.py" hit "$PARITY/pad-running.xml" >/dev/null 2>&1
expect_status 0 "$?" "no real pad button is occluded in the tree"
real_circles="$(python3 "$UI/layout.py" circles "$PARITY/pad-running.xml")"
if [ "$(printf '%s\n' "$real_circles" | grep -c ',')" -ge 5 ]; then
  ok "the real pad has drawn circles to judge its dimming by ($(printf '%s\n' "$real_circles" | grep -c ',') circles)"
else
  bad "the real pad's circles were not read"
fi
uia find "$PARITY/favourite-undone-favorites.xml" --tag game-card-9bbcc6170178ecd5 >/dev/null 2>&1 &&
  bad "a real FAVORITES dump still lists the undone game" ||
  ok "the real FAVORITES dump after the undo has no card for the game (it leaves the list at once)"
uia find "$PARITY/favourite-undone-favorites.xml" --tag library-tab-favorites >/dev/null 2>&1 &&
  ok "the real FAVORITES dump still has its tab" || bad "the real FAVORITES dump lost its tab"
expect_eq "Continue" "$(uia text "$PARITY/pause-primary.xml" --tag engine-pause-continue --subtree)" \
  "the real pause row keeps its label in a child: Continue (read with --subtree)"
expect_eq "Controls" "$(uia text "$PARITY/pause-primary.xml" --tag engine-pause-shortcuts --subtree)" \
  "the real Controls row reads Controls through its child"
expect_eq "Back to library" "$(uia text "$PARITY/pause-primary.xml" --tag engine-pause-leave --subtree)" \
  "the real leave row reads Back to library through its child"
if uia find "$PARITY/pause-primary.xml" --tag engine-pause-toggle-pad --text-exact "Hide pad" >/dev/null 2>&1; then
  ok "the real toggle row is found by its child's exact label Hide pad"
else
  bad "the real toggle row is not found by its label"
fi

# ---- 1g. the real pad's pixels (a trimmed crop of the parity run) -----------

say "1g. the dimming on the real crops: the >> outline dims to about a third under the pause; negatives must fail"
REAL_RUN="$SAMPLE/parity/pad-crop-running.png"
REAL_PAUSE="$SAMPLE/parity/pad-crop-paused.png"
# The >> control in the crop: centre (977.5, 1619.5) minus the crop's origin (880, 1520),
# drawn radius 58.5 (the semantics bounds 919,1561,1036,1678).
CROP_CIRCLE="97.5,99.5,58.5"
python3 "$VISUAL_PY" dimmed "$REAL_RUN" "$REAL_PAUSE" --circle "$CROP_CIRCLE" >"$work/real-dim.out" 2>&1
expect_status 0 "$?" "the real >> outline is dimmed under the pause and still stands out"
grep -q "paused/pre 0\.3" "$work/real-dim.out" && ok "the measured ratio is about a third (the scrim): $(cat "$work/real-dim.out" | head -1 | cut -c1-120)" ||
  bad "the real ratio is not about a third: $(cat "$work/real-dim.out")"
python3 "$VISUAL_PY" dimmed "$REAL_RUN" "$REAL_RUN" --circle "$CROP_CIRCLE" >"$work/real-neg.out" 2>&1
expect_status 1 "$?" "negative control: the running picture against itself is not dimmed"
python3 - "$REAL_PAUSE" "$work/real-hidden.png" <<'PY'
import math, os, sys
import importlib.util
spec = importlib.util.spec_from_file_location("visual", os.environ["VISUAL_PY"])
visual = importlib.util.module_from_spec(spec)
spec.loader.exec_module(visual)
w, h, c, rows = visual.read_png(sys.argv[1])
rgb = visual.rgb_of(rows, c)
cx, cy, r_out = 97.5, 99.5, 45.0
bg = [rgb[0][0], rgb[0][1], rgb[0][2]]  # the corner: the scrim-dimmed background
out = []
for y in range(h):
    row = bytearray()
    for x in range(w):
        if abs(math.hypot(x - cx, y - cy) - r_out) <= 4:
            row += bytes(bg)  # the outline erased: a pad that is gone under the pause
        else:
            row += bytes(rgb[y][x * 3:x * 3 + 3])
    out.append(row)
visual.write_png(sys.argv[2], w, h, out)
PY
python3 "$VISUAL_PY" dimmed "$REAL_RUN" "$work/real-hidden.png" --circle "$CROP_CIRCLE" >"$work/real-hid.out" 2>&1
expect_status 1 "$?" "negative control: the same pad with its outline erased from the pause is not dimmed (no outline left)"
python3 "$VISUAL_PY" dimmed "$REAL_RUN" "$REAL_PAUSE" --circle 30,30,20 >"$work/real-bare.out" 2>&1
st=$?
if [ "$st" != 0 ]; then ok "negative control: a circle on bare background is not a dimmed outline (exit $st, named)"; else
  bad "a circle on bare background passed as a dimmed outline"
fi

# ---- 1d. the planned launcher's sample screens --------------------------------

say "1d. the samples show the planned launcher: icon-only star, no sort/view toolbar, count while searching"
for dump in library.xml library-no-access.xml library-notice.xml; do
  if [ -z "$(uia ids "$SAMPLE/$dump" | grep -E '^library-(sort|view|count)$')" ]; then
    ok "$dump has no toolbar SORT, VIEW or count"
  else
    bad "$dump still has a toolbar node: $(uia ids "$SAMPLE/$dump" | grep -E '^library-(sort|view|count)$' | tr '\n' ' ')"
  fi
done
expect_eq "1 shown" "$(uia text "$SAMPLE/library-filtered.xml" --tag library-count)" \
  "the count is drawn while searching"
expect_eq "Add to favorites" "$(uia attr "$SAMPLE/library.xml" --tag game-favorite-3473a5d5c7cb0a32 --name content-desc)" \
  "the star's description is Favorite when not favourited"
expect_eq "false" "$(uia attr "$SAMPLE/library.xml" --tag game-favorite-3473a5d5c7cb0a32 --name selected)" \
  "an unfavourited star is not selected"
expect_eq "" "$(uia text "$SAMPLE/library.xml" --tag game-favorite-3473a5d5c7cb0a32)" \
  "the star is icon-only: no text label"
expect_eq "Remove from favorites" "$(uia attr "$SAMPLE/library-favorite.xml" --tag game-favorite-3473a5d5c7cb0a32 --name content-desc)" \
  "a favourited star says Remove from favorites"
expect_eq "true" "$(uia attr "$SAMPLE/library-favorite.xml" --tag game-favorite-3473a5d5c7cb0a32 --name selected)" \
  "a favourited star is selected"
expect_eq "FAVORITES 1" "$(uia text "$SAMPLE/library-favorite.xml" --tag library-tab-favorites)" \
  "the favourited game is counted in FAVORITES"
for chip in menu-sort-title_asc menu-sort-title_desc menu-sort-recent menu-sort-manual menu-view-grid menu-view-list; do
  if uia find "$SAMPLE/menu-sheet.xml" --tag "$chip" >/dev/null 2>&1; then :; else bad "the menu sheet has no $chip"; fi
done
[ "$(uia count "$SAMPLE/menu-sheet.xml" --prefix menu-sort-)" = 4 ] && [ "$(uia count "$SAMPLE/menu-sheet.xml" --prefix menu-view-)" = 2 ] &&
  ok "the menu sheet keeps its four sort and two view chips" || bad "the menu sheet's chips are not 4 sort and 2 view"
uia find "$SAMPLE/picker.xml" --tag picker-refresh >/dev/null 2>&1 && ok "the folder picker has picker-refresh" ||
  bad "the folder picker has no picker-refresh"
if grep -qE 'const val (SORT|VIEW) ' "$SAMPLE/LauncherTags.kt"; then
  bad "the LauncherTags snapshot still declares SORT or VIEW"
else
  ok "the LauncherTags snapshot declares no SORT or VIEW tag"
fi
grep -q 'PICKER_REFRESH = "picker-refresh"' "$SAMPLE/LauncherTags.kt" && ok "the snapshot declares PICKER_REFRESH" ||
  bad "the snapshot does not declare PICKER_REFRESH"

# ---- 2. the taps -------------------------------------------------------------

say "2. uia.sh taps the node's own bounds, through a stub adb"
mkdir -p "$work/bin" "$work/calls"
cat >"$work/bin/adb" <<'STUB'
#!/usr/bin/env bash
# Records one file per call (one argument per line) and answers the calls
# tests/android-ui/uia.sh makes from the files in $ADB_STUB.
set -u
dir=$ADB_STUB
mkdir -p "$dir/calls"
n=$(printf '%04d' $(($(find "$dir/calls" -type f | wc -l) + 1)))
printf '%s\n' "$@" > "$dir/calls/$n"
mkdir -p "$dir/calls/joined"
printf '%s\n' "$*" > "$dir/calls/joined/$n"
args=("$@")
command=''
for i in "${!args[@]}"; do
  if [ "${args[$i]}" = shell ]; then command="${args[*]:$((i + 1))}"; break; fi
done
case "$command" in
  uiautomator\ dump*) echo "UI hierchary dumped to: ${command##* }" ;;
  "mkdir -p"*) ;;
esac
case "${args[*]}" in
  *exec-out*) cat "$dir/window.xml" ;;
esac
exit 0
STUB
chmod +x "$work/bin/adb"
PATH="$work/bin:$PATH"
export PATH
export ADB_STUB="$work"
cp "$SAMPLE/library.xml" "$work/window.xml"

# The helpers only need `a`; the emulator lock is check.sh's (selftest has no
# device to protect).
export SERIAL=emulator-5554
# shellcheck source=../../android/dev/harness.sh
. "$ROOT/android/dev/harness.sh"
# shellcheck source=uia.sh
. "$UI/uia.sh"
# shellcheck source=game.sh
. "$UI/game.sh"
a() { adb -s emulator-5554 "$@" </dev/null; }
# The stub answers for the package under test (the allowlisted one, from game.sh).
export ADB_STUB_APP="$TEST_APP"
# uia.sh reads these three; the selftest itself never touches them directly.
# shellcheck disable=SC2034
{
  UI_PY="$UIA_PY"
  UI_WORK="$work/dumps"
  UI_REMOTE=/data/local/tmp/susanoo-ui
}
ui_init
if ui_dump library; then ok "ui_dump wrote a window dump"; else bad "ui_dump failed"; fi
expect_eq "$work/dumps/library.xml" "$UI_XML" "ui_dump sets UI_XML"
if grep -q "<hierarchy" "$UI_XML"; then ok "the dump holds the hierarchy"; else bad "the dump is empty"; fi

ui_tap library-menu >/dev/null
expect_eq "input tap 978 79" "$(last_call)" \
  "library-menu was tapped at the centre of its bounds"
ui_tap game-card-3473a5d5c7cb0a32 >/dev/null
expect_eq "input tap 540 990" "$(last_call)" \
  "the grid card was tapped at the centre of its bounds"

if ui_wait_text library-tab-favorites "FAVORITES 0" 2 selftest; then
  ok "ui_wait_text finds a node's text"
else
  bad "ui_wait_text did not find the favourite label"
fi
if ui_wait storage-banner 1 selftest; then bad "ui_wait found a tag that is not there"; else
  ok "ui_wait fails for a tag that is not on screen"
fi
if ui_wait_gone storage-banner 1 selftest; then ok "ui_wait_gone passes when the tag is absent"; else
  bad "ui_wait_gone failed on an absent tag"
fi

# The two rules the review would otherwise have to take on trust.
if grep -nE 'input tap +[0-9]' "$UI/check.sh" "$UI/uia.sh"; then
  bad "a fixed display coordinate is written in the scripts"
else
  ok "no fixed display coordinate in the scripts (taps come from node bounds)"
fi
if grep -nE 'pm clear|adb .*uninstall|shell uninstall' "$UI/check.sh"; then
  bad "check.sh clears or uninstalls app data"
else
  ok "check.sh never clears or uninstalls anything"
fi

# ---- 1a. the pad's safe inset in pixels (24 dp on every density) -------------

say "1a. the pad's 24 dp inset is pixels at the device's density"
expect_eq "59" "$(PAD_DENSITY=390 ui_pad_margin_px)" "24 dp at 390 dpi (the emulator) is 59 px, rounded up from 58.5"
expect_eq "24" "$(PAD_DENSITY=160 ui_pad_margin_px)" "24 dp at mdpi is 24 px"
expect_eq "72" "$(PAD_DENSITY=480 ui_pad_margin_px)" "24 dp at 480 dpi is 72 px"
expect_eq "36" "$(PAD_DENSITY=240 PAD_SAFE_MARGIN_DP=24 ui_pad_margin_px)" "24 dp at 240 dpi is 36 px"

# ---- 2b. the engine screen's tags and text handles ---------------------------

say "2b. the engine overlay's tags and labels are handles"
cp "$SAMPLE/engine-pause.xml" "$work/window.xml"
ui_dump engine-pause
if ui_has engine-root && ui_has engine-surface && ui_has engine-pause &&
  ui_has engine-pause-continue && ui_has engine-pause-shortcuts &&
  ui_has engine-pause-leave && ui_has engine-pause-toggle-pad; then
  ok "the pause overlay's primary EngineTags are readable"
else
  bad "an EngineTag of the pause overlay was not found"
fi
if ui_has_text Paused; then ok "the overlay's heading 'Paused' is its visible text"; else
  bad "the heading 'Paused' was not found"
fi
# The legacy window's labels (bb1e720): the rows and their tags are the handles,
# and the wording is the contract the captures show.
expect_eq "Continue" "$(ui_text engine-pause-continue --subtree)" "the Continue row keeps its tag and its label"
expect_eq "Controls" "$(ui_text engine-pause-shortcuts --subtree)" "the Controls row is engine-pause-shortcuts"
expect_eq "Back to library" "$(ui_text engine-pause-leave --subtree)" "the leave row is engine-pause-leave, labelled Back to library"
if ui_text_has engine-pause-toggle-pad "Hide pad" --subtree; then ok "the toggle is engine-pause-toggle-pad, labelled Hide pad while the pad shows"; else
  bad "engine-pause-toggle-pad is not labelled Hide pad"
fi
expect_eq "540 1195" "$(ui_center engine-pause-toggle-pad)" "the Hide pad row is tapped at the centre of its tag's bounds"
ui_tap engine-pause-toggle-pad >/dev/null
expect_eq "input tap 540 1195" "$(last_call)" "Hide pad is tapped by its tag"
expect_eq "540 935" "$(ui_center engine-pause-continue)" "CONTINUE is found by its tag"
# The chips are NOT on the primary page (6d780bf): Controls holds them.
if ui_has engine-pause-speeds || ui_has engine-pause-speed-1x; then
  bad "the fast-forward chips are on the primary page; they belong on Controls"
else
  ok "the primary page holds only the four legacy rows (no chips)"
fi
# The Controls page (engine-pause-controls): the chips, the editor and Back.
cp "$SAMPLE/engine-controls.xml" "$work/window.xml"
ui_dump engine-controls
if ui_has engine-pause-controls && ui_has engine-pause-speeds && ui_has engine-pause-speed-1x &&
  ui_has engine-pause-speed-5x && ui_has engine-pause-controls-shortcuts && ui_has engine-pause-controls-back; then
  ok "the Controls page holds the chips, Edit shortcuts and Back"
else
  bad "the Controls page's tags were not found"
fi
expect_eq "Edit shortcuts" "$(ui_text engine-pause-controls-shortcuts --subtree)" "the editor row is engine-pause-controls-shortcuts"
if ui_selected engine-pause-speed-1x && ! ui_selected engine-pause-speed-5x; then
  ok "the chip in force is the selected one"
else
  bad "the selected chip was not read from the Controls dump"
fi
ui_tap engine-pause-speed-2x >/dev/null
expect_eq "input tap 370 1180" "$(last_call)" "the 2x chip is tapped at the centre of its tag's bounds, on the Controls page"
cp "$SAMPLE/engine-pause.xml" "$work/window.xml"
ui_dump engine-pause-back
ui_tap_text_fresh "Back to library" >/dev/null
expect_eq "input tap 540 1325" "$(last_call)" "Back to library is found by its text when asked by text"
cp "$SAMPLE/engine-running.xml" "$work/window.xml"
if ui_wait_gone engine-pause 1 engine-running; then
  ok "the pause overlay is gone while the game runs"
else
  bad "engine-pause was still found on the running screen"
fi
if ui_wait engine-pause 1 engine-pause-again; then
  bad "engine-pause was found on a screen without it"
else
  ok "a tag that is not on the screen is not invented"
fi

# ---- 2d. the on-screen controls: tags and content descriptions ----------------

say "2d. the pad, the bar and the picker are handles too"
cp "$SAMPLE/game-controls.xml" "$work/window.xml"
ui_dump game-controls
if ui_has game-controls-root && ui_has game-controls-pad && ui_has game-controls-extra-keys; then
  ok "the controls' GameControlsTags are readable"
else
  bad "a GameControlsTag of the on-screen controls was not found"
fi
if ui_has_desc "Directional pad, Cross" && ui_has_desc ">>" && ui_has_desc "Key D"; then
  ok "the pad, the >> control and the bar key have their content descriptions"
else
  bad "a control's content description was not found"
fi
expect_eq "990 1630" "$(ui_desc_center ">>")" "the >> control is found by its content description"
ui_tap_desc ">>" >/dev/null
expect_eq "input tap 990 1630" "$(last_call)" "the >> control is tapped at the centre of its bounds"
ui_hold_desc ">>" 800 >/dev/null
expect_eq "input swipe 990 1630 990 1630 800" "$(last_call)" \
  "a long press on >> is a held swipe, not a tap"
ui_tap_desc_fresh "Key D" >/dev/null
expect_eq "input tap 87 1235" "$(last_call)" "the Extra Keys bar's D is found by its description"
cp "$SAMPLE/game-controls-pad-hidden.xml" "$work/window.xml"
ui_dump game-controls-hidden
if ui_has_desc "Show the on-screen pad" && ! ui_has_desc "Directional pad, Cross"; then
  ok "a pad put away by a physical pad is its SHOW PAD, not the D-pad"
else
  bad "the hidden pad's screen was not read as hidden"
fi
ui_tap_desc "Show the on-screen pad" >/dev/null
expect_eq "input tap 931 2260" "$(last_call)" "SHOW PAD is tapped by its description, at its 24 dp inset"
cp "$SAMPLE/game-controls-picker.xml" "$work/window.xml"
ui_dump game-controls-picker
if ui_has game-controls-speed-picker && ui_has game-controls-speed-picker-5x; then
  ok "the long-press picker and its 2x..5x choices are tagged"
else
  bad "the speed picker's tags were not found"
fi
ui_tap game-controls-speed-picker-5x >/dev/null
expect_eq "input tap 830 1050" "$(last_call)" "a picker choice is tapped at the centre of its tag"
cp "$SAMPLE/menu-sheet.xml" "$work/window.xml"
ui_dump menu-sheet
if ui_has menu-scan && ui_has menu-settings; then
  ok "the menu sheet's own window exposes its tags"
else
  bad "the menu sheet's tags are not on its window"
fi
ui_tap menu-scan >/dev/null
expect_eq "input tap 540 1265" "$(last_call)" "the sheet's SCAN LIBRARY is tapped at its tag's bounds"
cp "$SAMPLE/engine-shortcuts.xml" "$work/window.xml"
ui_dump engine-shortcuts
if ui_has engine-shortcuts && ui_has_text "Key D"; then
  ok "the pause menu's shortcut editor and the profile's D row are readable"
else
  bad "the shortcut editor's screen was not read"
fi

# ---- 2e. screenshots, references and check.sh's helpers, through a stub ------

say "2e. ui_shot and ui_visual take a screenshot and compare it, the helpers of check.sh read the dumps"
cp "$SAMPLE/library-favorite.xml" "$work/window.xml"
python3 - "$work" <<'PY'
import os, sys
work = sys.argv[1]
import importlib.util
spec = importlib.util.spec_from_file_location("visual", os.environ["VISUAL_PY"])
visual = importlib.util.module_from_spec(spec)
spec.loader.exec_module(visual)
W, H = 64, 96
rgb = [bytearray(b for x in range(W) for b in ((x * 3 + y) % 256, (x * 2) % 256, y % 256)) for y in range(H)]
visual.write_png(os.path.join(work, "screen.png"), W, H, rgb)
PY
cat >"$work/bin/adb" <<'STUB'
#!/usr/bin/env bash
# The screen-reading stub for section 2e: screencap returns screen.png, the
# uiautomator dump and its exec-out read return window.xml.
set -u
dir=$ADB_STUB
joined="$*"
case "$joined" in
  *screencap*) cat "$dir/screen.png" ;;
  *"uiautomator dump"*) echo "UI hierchary dumped to: /data/local/tmp/window.xml" ;;
  *exec-out*) cat "$dir/window.xml" ;;
esac
exit 0
STUB
chmod +x "$work/bin/adb"
UI_VISUAL_REF="$work/refs-none"
export UI_VISUAL_REF
if shot="$(ui_shot screen-test)" && [ -s "$shot" ] && [ "$shot" = "$UI_WORK/screen-test.png" ]; then
  ok "ui_shot writes the screenshot into the work directory"
else
  bad "ui_shot did not write a screenshot ($shot)"
fi
ui_visual screen-test >/dev/null 2>&1
expect_status 3 "$?" "ui_visual with no reference is 'no reference', not a pass"
mkdir -p "$work/refs"
cp "$work/screen.png" "$work/refs/screen-test.png"
UI_VISUAL_REF="$work/refs"
ui_visual screen-test >"$work/vis.out" 2>&1
expect_status 0 "$?" "ui_visual against an identical reference matches"
[ -s "$UI_WORK/screen-test-side-by-side.png" ] && ok "ui_visual keeps the side-by-side image" ||
  bad "no side-by-side image was kept"
: >"$work/refs/screen-test.png"
ui_visual screen-test >/dev/null 2>&1
expect_status 3 "$?" "an empty reference file is no reference"

# check.sh's helpers (between their marker and step 4) run on the real dumps.
sed -n '/^# ---- helpers for steps 4-6/,/^# ---- 4. scan the fixture root/p' "$UI/check.sh" >"$work/helpers.sh"
if [ -s "$work/helpers.sh" ]; then
  # shellcheck disable=SC1091
  pass() { printf 'PASS %s\n' "$1"; }
  skip() { printf 'SKIP %s\n' "$1"; }
  UI_VISUAL_REF="$work/refs"
  . "$work/helpers.sh"
  cp "$SAMPLE/library.xml" "$work/window.xml"
  ui_dump favourite-before >/dev/null 2>&1
  expect_eq "Add to favorites|false" "$(favourite_state 3473a5d5c7cb0a32)" "the unfavourited star reads as Add to favorites, not selected"
  cp "$SAMPLE/library-favorite.xml" "$work/window.xml"
  if wait_favourite 3473a5d5c7cb0a32 "Remove from favorites|true" 3 favourite-after; then
    ok "wait_favourite sees the favourited star (Remove from favorites, selected)"
  else
    bad "wait_favourite did not see the favourited star"
  fi
  if wait_favourite 3473a5d5c7cb0a32 "Add to favorites|false" 1 favourite-wrong >/dev/null 2>&1; then
    bad "wait_favourite passed a star that is still favourited"
  else
    ok "wait_favourite refuses a star in the other state"
  fi
  cp "$SAMPLE/menu-sheet.xml" "$work/window.xml"
  ui_dump menu-sheet >/dev/null 2>&1
  menu_chips_check | grep -q "^PASS menu/chips" && ok "menu_chips_check passes on the menu's sample" ||
    bad "menu_chips_check did not pass on the menu's sample"
  cp "$SAMPLE/library.xml" "$work/window.xml"
  ui_dump library-only >/dev/null 2>&1
  # A subshell: its `bad` is the expected outcome here, not a failure of this run.
  (menu_chips_check) | grep -q "^FAIL menu/chips" && ok "menu_chips_check fails on a screen with no menu" ||
    bad "menu_chips_check passed without the menu"
  cp "$SAMPLE/library-filtered.xml" "$work/window.xml"
  ui_dump library-filtered >/dev/null 2>&1
  ui_union_bounds library-tab-library library-tab-favorites >"$work/tabs.out" 2>&1
  expect_eq "0,150,1080,254" "$(cat "$work/tabs.out")" "the tab row's bounds cover both tabs"
  # visual_check on a screen whose reference is absent: a named skip, and a
  # screenshot file is still left for a person to look at.
  UI_VISUAL_REF="$work/refs-none"
  visual_check screen-test visual/check-test "the test screen" | grep -q "^SKIP visual/check-test" &&
    ok "visual_check skips, named, when no reference is committed" || bad "visual_check did not skip without a reference"
  cp "$work/screen.png" "$work/refs/screen-test.png"
  UI_VISUAL_REF="$work/refs"
  visual_check screen-test visual/check-test "the test screen" | grep -q "^PASS visual/check-test" &&
    ok "visual_check passes against a reference" || bad "visual_check did not pass against its reference"
else
  bad "check.sh has no helper block between its marker and step 4"
fi
# The helpers must not ask for a coordinate of their own.
if grep -nE 'input tap +[0-9]' "$UI/layout.py" "$UI/visual.py" >/dev/null; then
  bad "layout or visual writes a display coordinate"
else
  ok "the layout and visual helpers write no display coordinate"
fi

# ---- 2f. the pad's pause checks: the probe's input count, read from its log --

say "2f. the pad check reads the probe's input count; the probe counts the game's own button edges"
sed -n '/^probe_inputs() /p;/^probe_ticks() /p;/^wait_new_ticks() /,/^}/p' "$ROOT/tests/pad/check.sh" >"$work/probe-helpers.sh"
if [ -s "$work/probe-helpers.sh" ]; then
  logs() {
    printf '%s\n' "PAD: start fc=0" "PAD: tick fc=30 uptime=0.75 inputs=0" \
      "PAD: tick fc=60 uptime=1.50 inputs=3" "PAD: tick fc=90 uptime=2.25 inputs=3"
  }
  # shellcheck disable=SC1091
  . "$work/probe-helpers.sh"
  expect_eq "3" "$(probe_inputs)" "probe_inputs reads the newest tick's input count"
  expect_eq "3" "$(probe_ticks)" "probe_ticks counts the tick lines"
  logs() { printf '%s\n' "PAD: start fc=0"; }
  expect_eq "" "$(probe_inputs)" "probe_inputs is empty before the first tick (no count to compare)"
  unset -f logs
else
  bad "tests/pad/check.sh has no probe helpers (probe_inputs, probe_ticks, wait_new_ticks)"
fi
if grep -q 'inputs=%d' "$ROOT/tests/pad/probe.rb" && grep -q 'Input.trigger?(key)' "$ROOT/tests/pad/probe.rb"; then
  ok "the pad probe logs its input count from Input.trigger? edges"
else
  bad "the pad probe does not count its input edges"
fi
if grep -q 'paused-controls-gone' "$ROOT/tests/pad/check.sh"; then
  bad "the pad check still asserts the pad is put away while paused (bb1e720 keeps it, dimmed)"
else
  ok "the pad check no longer expects the pad to be put away by the pause"
fi
if grep -q 'Hide pad' "$ROOT/tests/pad/check.sh" && grep -q 'Hide pad' "$ROOT/tests/pause/check.sh"; then
  ok "the pad and pause checks read Hide pad from the window"
else
  bad "the pad or pause check does not read the Hide pad row"
fi

# ---- 2c. starting a game through the launcher's debug extra ------------------

say "2c. game.sh starts the engine through the launcher, and says when it is ignored"
cp "$SAMPLE/stub-adb.py" "$work/bin/adb"
chmod +x "$work/bin/adb"
: >"$work/files"
: >"$work/logcat"
: >"$work/calls.log"
: >"$work/resumed"
printf '/data/user/0/%s/files/games/Ui Fixture Alpha/Game.ini\n' "$TEST_APP" >"$work/files"
expect_eq "/data/data/$TEST_APP/files/games/Ui Fixture Alpha" \
  "$(compose_canonical_path "/data/user/0/$TEST_APP/files/games/Ui Fixture Alpha")" \
  "the launch path is the canonical one the launcher logs"
if compose_launch_game "/data/user/0/$TEST_APP/files/games/Ui Fixture Alpha" 3 >"$work/launch.out" 2>"$work/launch.err"; then
  ok "compose_launch_game started the engine"
else
  bad "compose_launch_game failed: $(cat "$work/launch.err")"
fi
expect_eq "dev.susanoo.app.engine.GameActivity" "$(compose_resumed_component)" \
  "the resumed component is parsed out of the dumpsys line"
grep -q "am start -W -n '$TEST_LAUNCHER_COMPONENT' -a android.intent.action.MAIN --es 'dev.susanoo.app.extra.DEBUG_GAME_DIR' '/data/data/$TEST_APP/files/games/Ui Fixture Alpha'" \
  "$work/calls.log" && ok "the launcher got the debug extra with the canonical path" ||
  bad "the debug extra was not sent as expected"
# The debug-controls Boolean is appended (quoted) only when a suite asks for it.
: >"$work/resumed"
: >"$work/calls.log"
if COMPOSE_DEBUG_CONTROLS=1 compose_launch_game "/data/user/0/$TEST_APP/files/games/Ui Fixture Alpha" 3 \
  >"$work/controls.out" 2>"$work/controls.err"; then
  ok "the shortcut suite's launch with debug controls started the engine"
else
  bad "the debug-controls launch failed: $(cat "$work/controls.err")"
fi
grep -q -- "--ez 'dev.susanoo.app.engine.extra.DEBUG_CONTROLS' true" "$work/calls.log" &&
  ok "the debug-controls Boolean is sent, quoted, for that launch only" ||
  bad "the debug-controls extra was not sent as expected"

sleep 1
: >"$work/ignore-extra"
if compose_launch_game "/data/user/0/$TEST_APP/files/games/Ui Fixture Alpha" 2 >"$work/ignored.out" 2>"$work/ignored.err"; then
  bad "compose_launch_game passed although the extra was ignored"
else
  ok "compose_launch_game fails when the launcher ignores the extra"
fi
rm -f "$work/ignore-extra"
grep -q "did not accept the debug launch extra" "$work/ignored.err" &&
  ok "the ignored extra is named" || bad "no message for the ignored extra"
: >"$work/resumed"
: >"$work/calls.log"
if compose_bring_engine_forward 2 >"$work/forward.out" 2>"$work/forward.err"; then
  ok "compose_bring_engine_forward brings the engine back"
else
  bad "compose_bring_engine_forward failed: $(cat "$work/forward.err")"
fi
grep -q "run-as $TEST_APP am start -n '$TEST_ENGINE_COMPONENT'" "$work/calls.log" &&
  ok "the return after HOME starts the engine as the app's own uid" ||
  bad "the return after HOME did not use run-as"

# ---- 2e. app-file backups: a read error is never a file -----------------------

say "2e. the app-file backup/restore never records a read error as content"
cp "$SAMPLE/stub-adb.py" "$work/bin/adb"
chmod +x "$work/bin/adb"
: >"$work/files"
: >"$work/calls.log"
: >"$work/logcat"
: >"$work/resumed"
rm -f "$work/app-files.json" "$work/poison"
rm -rf "$work/pushed"
printf '0' >"$work/run-as-ok"
export ADB_STUB="$work"

rel=files/.config/susanoo/settings.json
# The speed suite's own setting, written through the helper.
printf '{\n  "version": 1,\n  "fast_forward_multiplier": 3\n}\n' >"$work/settings-host.json"
compose_app_write "$work/settings-host.json" "$rel"
expect_eq 0 "$?" "the settings file is written through the app's uid"
if compose_app_has "$rel"; then ok "the written settings file exists"; else bad "the settings file does not exist"; fi
if compose_app_backup "$rel" "$work/settings-backup.json"; then
  ok "the settings file is backed up"
else
  bad "the settings file could not be backed up"
fi
if cmp -s "$work/settings-host.json" "$work/settings-backup.json"; then
  ok "the backup is byte-identical to the file that was written"
else
  bad "the backup differs from the file that was written"
fi
# The adb argv and the exact path the device's run-as cwd resolves.
case "$(cat "$work/calls.log")" in
  *"shell run-as $TEST_APP test -f 'files/.config/susanoo/settings.json'"*)
    ok "the existence check names the app-relative settings path" ;;
  *) bad "the existence check does not name the settings path" ;;
esac
case "$(cat "$work/calls.log")" in
  *"shell run-as $TEST_APP md5sum 'files/.config/susanoo/settings.json'"*)
    ok "the backup verifies the device's md5 at the same path" ;;
  *) bad "the backup does not verify the device's md5" ;;
esac
case "$(cat "$work/calls.log")" in
  *"exec-out run-as $TEST_APP cat files/.config/susanoo/settings.json"*)
    ok "the backup reads the file through exec-out cat" ;;
  *) bad "the backup does not read the file" ;;
esac

# A changed device file is put back exactly from the backup.
printf '{"version": 1, "fast_forward_multiplier": 5}\n' >"$work/settings-other.json"
compose_app_write "$work/settings-other.json" "$rel" >/dev/null 2>&1
if compose_app_restore "$work/settings-backup.json" "$rel"; then
  ok "the backup is restored through the app's uid"
else
  bad "the backup could not be restored"
fi
if [ "$(compose_app_read "$rel")" = "$(cat "$work/settings-host.json")" ]; then
  ok "the restored file reads back byte for byte"
else
  bad "the restored file does not read back as the backup"
fi

# A file that does not exist is *absent*, not a 68-byte `cat:` error line.
rm -f "$work/missing-backup.json"
compose_app_backup files/.config/susanoo/missing.json "$work/missing-backup.json"
expect_eq 2 "$?" "a missing file is reported as absent"
if [ ! -e "$work/missing-backup.json" ]; then
  ok "no backup file is written for a missing file"
else
  bad "a missing file produced a backup file"
fi

# The platform's `exec-out cat` exits 0 with the `cat:` error on stdout for a
# missing file; a read that cannot be trusted must be refused, not backed up.
printf '{"version": 1}\n' >"$work/poison-host.json"
compose_app_write "$work/poison-host.json" files/.config/susanoo/poison.json >/dev/null 2>&1
printf '%s' "/data/user/0/$TEST_APP/files/.config/susanoo/poison.json" >"$work/poison"
rm -f "$work/poison-backup.json"
compose_app_backup files/.config/susanoo/poison.json "$work/poison-backup.json" 2>/dev/null
expect_eq 1 "$?" "a mistrusted read is refused"
if [ ! -e "$work/poison-backup.json" ]; then
  ok "a mistrusted read leaves no backup behind"
else
  bad "a mistrusted read produced a backup file"
fi
rm -f "$work/poison"
compose_app_remove files/.config/susanoo/poison.json >/dev/null 2>&1

# Removing a file (the "did not exist before" restore path) leaves nothing.
if compose_app_remove "$rel" && ! compose_app_has "$rel"; then
  ok "remove deletes the file and it is gone"
else
  bad "remove did not delete the file"
fi

# ---- 3. the tag contract -----------------------------------------------------

say "3. every tag the scripts use is declared in LauncherTags.kt"
SUITE_SCRIPTS=(
  "$UI/check.sh"
  "$UI/uia.sh"
  "$UI/game.sh"
  "$UI/../pause/check.sh"
  "$UI/../speed/check.sh"
  "$UI/../pad/check.sh"
  "$UI/../shortcuts/check.sh"
)
# The tags of the planned launcher (agent/launcher-parity) that the scripts use
# before the real LauncherTags.kt declares them.
PLANNED_TAGS="picker-refresh"
contract() { # contract <label> <kotlin file>...
  local label="$1" output status
  shift
  local args=()
  local kotlin
  for kotlin in "$@"; do args+=(--kotlin "$kotlin"); done
  local script
  for script in "${SUITE_SCRIPTS[@]}"; do args+=(--script "$script"); done
  # PadTags.dpadDirection makes these four; the real names are checked against
  # PadLayout.kt's DPAD_DIRECTIONS in section 3, not by the declaration scan.
  local direction
  for direction in up down left right; do args+=(--by-function "game-controls-dpad-$direction"); done
  output="$(uia contract "${args[@]}" 2>&1)"
  status=$?
  if [ "$status" -ne 0 ]; then
    # Tags the planned launcher slice has not declared yet are a named SKIP
    # (PLANNED_TAGS), not a pass: anything else undeclared still fails.
    local unplanned
    unplanned="$(printf '%s\n' "$output" | sed -n "s/^uia: tag '\([^']*\)'.*/\1/p" | sort -u |
      grep -vxF -f <(printf '%s\n' $PLANNED_TAGS) || true)"
    if [ -z "$unplanned" ] && [ -n "$output" ]; then
      printf 'SKIP %s: planned, not declared in the real files yet: %s\n' "$label" "$(printf '%s' "$output" | sed -n "s/^uia: tag '\([^']*\)'.*/\1/p" | sort -u | tr '\n' ' ')"
      return
    fi
    bad "$label: $output"
    return
  fi
  case "$output" in
    *" tag(s) used, all declared"*) ok "$label: $output" ;;
    *) bad "$label: unexpected contract output: $output" ;;
  esac
}
SNAPSHOTS=("$SAMPLE/LauncherTags.kt" "$SAMPLE/EngineTags.kt" "$SAMPLE/GameControlsTags.kt")
contract "the suites against the announced tag snapshots" "${SNAPSHOTS[@]}"
# The real declarations are found by their *tag objects*, not by a hand-kept
# list: `EngineTags` lives in EngineScreen.kt, `GameControlsTags` (which owns
# `engine-shortcuts` and the pad/bar/picker tags) in GameControlsOverlay.kt,
# `LauncherTags` in LauncherTags.kt and the panel's tags in SecondScreenPanel.kt.
# A moved or new tag object is picked up here; the contract is not narrowed to
# whichever files someone remembered (that is how `engine-shortcuts` came to be
# reported as undeclared while it was declared in a real source).
REAL_TAGS_FILES=()
for source_root in \
  "$ROOT/android/compose/app/src/main/kotlin" \
  "$ROOT/engine/kotlin"; do
  [ -d "$source_root" ] || continue
  while IFS= read -r candidate; do
    [ -n "$candidate" ] && REAL_TAGS_FILES+=("$candidate")
  done < <(grep -rlE 'object [A-Za-z0-9_]*Tags[[:space:]]*\{' "$source_root" 2>/dev/null | sort)
done
if [ "${#REAL_TAGS_FILES[@]}" -gt 0 ]; then
  contract "the suites against the real tag declarations" "${REAL_TAGS_FILES[@]}"
else
  printf 'SKIP tags: no Compose tag object in this worktree; the snapshots are what is checked (%s)\n' "$REAL_TAGS"
fi

# The pad's direction nodes and the editor's tags, against the real code
# (ae2e704): what the layout rules read must be what the pad declares.
PAD_TAGS_KT="$ROOT/android/compose/app/src/main/kotlin/dev/susanoo/app/controls/PadTags.kt"
PAD_LAYOUT_KT="$ROOT/android/compose/app/src/main/kotlin/dev/susanoo/app/controls/PadLayout.kt"
if [ -f "$PAD_TAGS_KT" ] && [ -f "$PAD_LAYOUT_KT" ]; then
  if grep -q 'fun dpadDirection(name: String): String = "game-controls-dpad-\$name"' "$PAD_TAGS_KT"; then
    ok "PadTags.dpadDirection names game-controls-dpad-<direction>"
  else
    bad "PadTags.kt no longer names the direction nodes game-controls-dpad-<direction>"
  fi
  directions="$(sed -n 's/^val DPAD_DIRECTIONS: List<String> = listOf(\(.*\))$/\1/p' "$PAD_LAYOUT_KT" | tr -d '" ' | tr ',' ' ')"
  if [ -n "$directions" ] && python3 - $directions <<'PY'
import re, sys
pattern = re.compile(r"^game-controls-dpad-(up|down|left|right)$")
names = sys.argv[1:]
assert sorted(names) == ["down", "left", "right", "up"], names
for name in names:
    assert pattern.match("game-controls-dpad-" + name), name
PY
  then
    ok "the four direction names in PadLayout.kt are the ids layout.py reads"
  else
    bad "PadLayout.kt's DPAD_DIRECTIONS ($directions) and layout.py's direction ids disagree"
  fi
  # PadEditorTags: 19 editor tags carry the pad-editor prefix, and exactly the
  # three inline-settings tags are permitted by name (they belong to the legacy
  # settings section, not the editor, so their pad-settings prefix is the right
  # spelling). Anything else — an unprefixed tag, a fourth pad-settings tag, a
  # tag dropped from either group — fails (none is used by a device check yet:
  # the editor is not in the device suites).
  editor_check="$(python3 - "$PAD_TAGS_KT" <<'PY'
import re, sys
source = open(sys.argv[1], encoding="utf-8").read()
block = source.split("object PadEditorTags", 1)[1].split("\n}", 1)[0]
values = re.findall(r'const val \w+ = "([^"]*)"', block)
# The inline settings section's tags, permitted by name (not by prefix).
settings = {"pad-settings-section", "pad-settings-preview", "pad-settings-edit-layout"}
editor = [value for value in values if value.startswith("pad-editor")]
permitted = [value for value in values if value in settings]
other = [value for value in values if not value.startswith("pad-editor") and value not in settings]
print(f"{len(editor)} {len(permitted)} {len(other)} {' '.join(other)}")
PY
)"
  read -r editor_n editor_settings_n editor_bad editor_rest <<<"$editor_check"
  if [ "$editor_n" -eq 19 ] && [ "$editor_settings_n" -eq 3 ] && [ "$editor_bad" -eq 0 ]; then
    ok "PadEditorTags declares 19 pad-editor-prefixed tags plus the 3 permitted pad-settings tags (no device check uses them yet)"
  else
    bad "PadEditorTags: $editor_n pad-editor tag(s) (want 19), $editor_settings_n permitted pad-settings tag(s) (want 3), $editor_bad other(s)${editor_rest:+: $editor_rest}"
  fi
else
  printf 'SKIP pad tags: %s is not in this worktree\n' "$PAD_TAGS_KT"
fi

# A tag the launcher does not declare must be caught, or the contract above
# would pass for any input.
printf '#!/usr/bin/env bash\nui_tap library-menu\nui_tap library-made-up\n' >"$work/bad-script.sh"
uia contract --kotlin "$SAMPLE/LauncherTags.kt" --script "$work/bad-script.sh" >"$work/out" 2>"$work/err"
expect_status 3 "$?" "an undeclared tag fails the contract"
grep -q "library-made-up" "$work/err" && ok "the undeclared tag is named" || bad "the undeclared tag is not named"

if [ -f "$REAL_DEBUG" ]; then
  if grep -q 'EXTRA = "dev.susanoo.app.extra.DEBUG_GAME_DIR"' "$REAL_DEBUG"; then
    ok "the launcher still names the debug extra the test sends"
  else
    bad "DebugGameDir.kt no longer declares dev.susanoo.app.extra.DEBUG_GAME_DIR"
  fi
else
  printf 'SKIP extra: %s is not in this worktree\n' "$REAL_DEBUG"
fi

if [ -f "$REAL_ENGINE" ]; then
  # package.sh derives the engine class from the namespace; the launcher's
  # constant must name the same class, whichever package is selected.
  real_engine="$(sed -n 's/.*ENGINE_ACTIVITY = "\([^"]*\)".*/\1/p' "$REAL_ENGINE")"
  derived_engine="$(bash -c ". '$UI/package.sh' && printf '%s' \"\$TEST_ENGINE_CLASS\"" 2>/dev/null)"
  if [ -n "$real_engine" ] && [ "$real_engine" = "$derived_engine" ]; then
    ok "the launcher and the test name the same engine activity"
  else
    bad "EngineIntent.kt and check.sh disagree about the engine activity"
  fi
else
  printf 'SKIP engine activity: %s is not in this worktree\n' "$REAL_ENGINE"
fi

# ---- 4. check.sh's own refusals ---------------------------------------------

say "4. check.sh refuses what it cannot run, with machine-readable failures"
# The stub is reset for the check.sh scenarios: what it records is the proof
# that a refusal happened before adb was touched.
reset_stub() {
  rm -rf "$work/calls"
  mkdir -p "$work/calls"
  : >"$work/packages"
  : >"$work/resolve"
  printf '0' >"$work/run-as-ok"
  # The content store is per scenario too: a file left by an earlier section
  # must not look like one of this run's fixtures.
  rm -f "$work/app-files.json"
}
check_run() { # check_run <name> [env assignments...]
  local name="$1"
  shift
  env "$@" bash "$UI/check.sh" >"$work/$name.out" 2>"$work/$name.err"
  printf '%s\n' "$?" >"$work/$name.status"
}
reset_stub
check_run phone SERIAL=192.0.2.10:5555
expect_status 2 "$(cat "$work/phone.status")" "check.sh refuses the phone"
grep -q "refusing to run against 192.0.2.10:5555" "$work/phone.err" &&
  ok "the refusal names the phone" || bad "the refusal does not name the phone"
if [ -z "$(find "$work/calls" -type f -print -quit)" ]; then
  ok "nothing was sent to the phone"
else
  bad "adb was called before the serial check"
fi

reset_stub
printf 'package:com.android.settings\n' >"$work/packages"
check_run missing SERIAL=emulator-5554
expect_status 2 "$(cat "$work/missing.status")" "check.sh exits 2 when the app is not installed"
grep -q "FAIL preflight/installed: $TEST_APP is not installed" "$work/missing.out" &&
  ok "the missing app is a machine-readable failure" || bad "no FAIL preflight/installed line"
json_path="$(sed -n 's/^json: //p' "$work/missing.out" | tail -1)"
if [ -n "$json_path" ] && python3 - "$json_path" <<'PY'
import json, sys
result = json.load(open(sys.argv[1]))
assert result["ok"] is False
assert any(c["id"] == "preflight/installed" and c["status"] == "fail" for c in result["checks"])
PY
then
  ok "result.json holds the failure"
else
  bad "result.json is missing or does not hold the failure ($json_path)"
fi

# A package that is installed but not debuggable cannot be given fixtures or
# read for backups, so the run must stop and say why.
reset_stub
printf 'package:%s\n' "$TEST_APP" >"$work/packages"
printf '%s\n' "$(brief_launcher)" >"$work/resolve"
printf '1' >"$work/run-as-ok"
cat >"$work/bin/adb" <<'STUB'
#!/usr/bin/env bash
set -u
dir=$ADB_STUB
mkdir -p "$dir/calls"
n=$(printf '%04d' $(($(find "$dir/calls" -type f | wc -l) + 1)))
printf '%s\n' "$@" > "$dir/calls/$n"
mkdir -p "$dir/calls/joined"
printf '%s\n' "$*" > "$dir/calls/joined/$n"
args=("$@")
command=''
for i in "${!args[@]}"; do
  if [ "${args[$i]}" = shell ]; then command="${args[*]:$((i + 1))}"; break; fi
done
case "$command" in
  "pm list packages") cat "$dir/packages" ;;
  "cmd package resolve-activity"*) cat "$dir/resolve" ;;
  run-as\ *\ sh\ -c*) exit "$(cat "$dir/run-as-ok")" ;;
  run-as\ *\ pwd) pkg="${command#run-as }"; pkg="${pkg% pwd}"; echo "/data/user/0/$pkg" ;;
  uiautomator\ dump*) echo "UI hierchary dumped to: ${command##* }" ;;
esac
case "${args[*]}" in
  *exec-out*) cat "$dir/window.xml" 2>/dev/null ;;
esac
exit 0
STUB
chmod +x "$work/bin/adb"
reset_stub
printf 'package:%s\n' "$TEST_APP" >"$work/packages"
printf '%s\n' "$(brief_launcher)" >"$work/resolve"
printf '1' >"$work/run-as-ok"
check_run notdebuggable SERIAL=emulator-5554
expect_status 2 "$(cat "$work/notdebuggable.status")" "check.sh exits 2 when run-as is refused"
grep -q "FAIL preflight/run-as:" "$work/notdebuggable.out" &&
  ok "the undebuggable APK is a machine-readable failure" || bad "no FAIL preflight/run-as line"

# The whole script, end to end on the simulator: an installed, debuggable app
# whose launcher never draws. This is the state a broken Compose build leaves
# behind, and the run must (a) say so, (b) still put the device's data and the
# storage app-op back, and (c) leave a result.json.
say "4b. a launcher that never draws stops early and still cleans up"
reset_stub
printf 'package:%s\n' "$TEST_APP" >"$work/packages"
printf '%s\n' "$(brief_launcher)" >"$work/resolve"
printf '0' >"$work/run-as-ok"
printf 'allow\n' >"$work/appop"
cp "$SAMPLE/library-empty.xml" "$work/window.xml"
cp "$SAMPLE/stub-adb.py" "$work/bin/adb"
chmod +x "$work/bin/adb"
# The fixture games are built with Ruby; this simulator only needs the files
# the acceptance pushes, so a stub Ruby writes them.
cat >"$work/bin/ruby" <<'RUBY'
#!/usr/bin/env bash
# stub ruby: the args after `-` are <out> <title>
out="$2"; title="$3"
mkdir -p "$out/Data"
printf '[Game]\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\nTitle=%s\nRTP1=\n' "$title" >"$out/Game.ini"
printf 'stub rxdata' >"$out/Data/Scripts.rxdata"
RUBY
chmod +x "$work/bin/ruby"
: >"$work/files"
: >"$work/calls.log"
env SERIAL=emulator-5554 UI_LAUNCH_TIMEOUT=2 RUBY="$work/bin/ruby" PATH="$work/bin:$PATH" ADB_STUB="$work" \
  bash "$UI/check.sh" >"$work/draw.out" 2>"$work/draw.err"
printf '%s\n' "$?" >"$work/draw.status"
expect_status 1 "$(cat "$work/draw.status")" "the run fails when the launcher never draws"
grep -q "FAIL launch/root: the launcher root never appeared" "$work/draw.out" &&
  ok "the never-drawn launcher is a machine-readable failure" || bad "no FAIL launch/root line"
grep -q "PASS preflight/launcher-entry:" "$work/draw.out" &&
  ok "the platform's brief form of the launcher component is accepted" || bad "the brief form of the launcher component was rejected"
for check in cleanup/appdata cleanup/fixture cleanup/appops; do
  grep -q "PASS $check:" "$work/draw.out" && ok "$check passed" || bad "$check did not pass"
done
grep -q "cp /data/local/tmp/susanoo-ui-put .*files/.config/susanoo/settings.json" "$work/calls.log" &&
  ok "the run did write the settings fixture" || bad "the settings fixture was never written"
grep -q "appops set --uid $TEST_APP MANAGE_EXTERNAL_STORAGE allow" "$work/calls.log" &&
  ok "the storage app-op was restored" || bad "the storage app-op was not restored"
grep -q "rm -rf .*/data/user/0/$TEST_APP/files/android-ui/" "$work/calls.log" &&
  ok "the fixture root was removed" || bad "the fixture root was not removed"
if [ ! -s "$work/files" ]; then
  ok "no fixture or launcher file is left behind"
else
  bad "files left behind: $(tr '\n' ' ' <"$work/files")"
fi
draw_json="$(sed -n 's/^json: //p' "$work/draw.out" | tail -1)"
if [ -n "$draw_json" ] && python3 - "$draw_json" <<'PY'
import json, sys
result = json.load(open(sys.argv[1]))
assert result["ok"] is False
ids = {check["id"]: check["status"] for check in result["checks"]}
assert ids.get("launch/root") == "fail", ids
assert ids.get("cleanup/appdata") == "pass", ids
assert ids.get("cleanup/fixture") == "pass", ids
PY
then
  ok "result.json holds the failure and the clean run"
else
  bad "result.json from the never-drawn run is missing or wrong ($draw_json)"
fi

# ---- 4c. the package under test is the only one the run names ---------------

say "4c. a run names only the selected package; nothing is cleared, uninstalled or installed"
# The stub records every adb call of the run above. A package token is the
# application id alone: "dev.susanoo.app" followed by a space, a quote, a slash
# or the end. Class names (dev.susanoo.app.launcher...) keep the namespace and
# are not tokens, and neither is the clone's dev.susanoo.app.parity.
if python3 "$UI/isolation.py" "$work/calls.log" "$TEST_APP" 2>"$work/isolation.err"
then
  ok "the run names $TEST_APP and no other package token; nothing is cleared, installed or uninstalled"
else
  bad "the run's adb calls break isolation: $(tr '\n' ' ' <"$work/isolation.err")"
fi
# The rule must be able to fail: a clone run that names the default package, and
# a run that clears data, are both caught.
printf 'run-as dev.susanoo.app am start -n dev.susanoo.app.parity/dev.susanoo.app.launcher.LauncherActivity\n' >"$work/iso-bad.log"
python3 "$UI/isolation.py" "$work/iso-bad.log" dev.susanoo.app.parity >/dev/null 2>&1
expect_status 1 "$?" "a clone run that names the default package as an application id is refused"
printf 'shell pm clear dev.susanoo.app.parity\n' >"$work/iso-wipe.log"
python3 "$UI/isolation.py" "$work/iso-wipe.log" dev.susanoo.app.parity >/dev/null 2>&1
expect_status 1 "$?" "pm clear is refused"
printf 'shell run-as dev.susanoo.app.parity am start -n dev.susanoo.app.parity/dev.susanoo.app.launcher.LauncherActivity\n' >"$work/iso-good.log"
python3 "$UI/isolation.py" "$work/iso-good.log" dev.susanoo.app.parity >/dev/null 2>&1
expect_status 0 "$?" "a clean clone run is accepted"
python3 "$UI/isolation.py" "$work/iso-good.log" com.example.other >/dev/null 2>&1
expect_status 1 "$?" "a package outside the allowlist is refused by the rule"

# ---- 5. the data reader ------------------------------------------------------

say "5. appdata.py reads a library entry and a settings value"
cat >"$work/library.json" <<JSON
{
  "version": 1,
  "games": [
    {
      "id": "3473a5d5c7cb0a32",
      "path": "/data/user/0/$TEST_APP/files/android-ui/run/games/Ui Fixture Alpha",
      "title": "Ui Fixture Alpha",
      "engine": "rgss1",
      "favorite": true,
      "manual_order": 0
    }
  ]
}
JSON
expect_eq "3473a5d5c7cb0a32	Ui Fixture Alpha	rgss1	true" \
  "$(appdata entry "$work/library.json" "/data/user/0/$TEST_APP/files/android-ui/run/games/Ui Fixture Alpha")" \
  "entry reads id, title, engine and favourite"
appdata entry "$work/library.json" "/data/user/0/$TEST_APP/files/android-ui/run/games/Other" >/dev/null 2>&1
expect_status 3 "$?" "an entry that is not there exits 3"
printf '{"version":1,"launch":{"debug":true}}' >"$work/settings.json"
expect_eq true "$(appdata get "$work/settings.json" launch.debug)" "get reads a dotted settings value"
expect_eq "1" "$(appdata count "$work/library.json")" "count counts the library's games"
expect_eq "3473a5d5c7cb0a32" "$(uia stable-id "/data/user/0/dev.susanoo.app/files/android-ui/sample/games/Ui Fixture Alpha")" \
  "stable-id matches the launcher's FNV-1a id"

echo
if [ "$fail" -eq 0 ]; then
  echo "all selftests passed (the device run is tests/android-ui/check.sh)"
else
  echo "$fail selftest(s) failed"
fi
exit $((fail > 0 ? 1 : 0))
