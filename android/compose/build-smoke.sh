#!/usr/bin/env bash
# Builds, packages and smoke-tests the Compose launcher APK.
#
#   nix develop .#android -c ./android/compose/build-smoke.sh              # build + verify the APK
#   nix develop .#android -c ./android/compose/build-smoke.sh --install    # ... and install it
#   nix develop .#android -c ./android/compose/build-smoke.sh --smoke      # ... install, launch, check
#
#   SERIAL=emulator-5554 nix develop .#android -c ./android/compose/build-smoke.sh --smoke
#
# The toolchain is the Nix devshell's: Gradle, JDK 21, SDK platform 35,
# build-tools 35.0.0. Versions of AGP, Kotlin and Compose are pinned in
# gradle/libs.versions.toml. Nothing is downloaded into the (read-only) SDK;
# Gradle itself takes its dependencies from the official Google Maven and
# Maven Central into $GRADLE_USER_HOME (the devshell points it at the project).
#
# Only an emulator is ever addressed: SERIAL must start with `emulator-`, and
# the default is emulator-5554. This script never uninstalls anything, so an
# existing dev.susanoo.app install (legacy APK, its saves and library) stays
# where it is; the APK is signed with android/debug.keystore, the same key
# android/build-apk.sh signs with, and carries the same versionCode, so
# `adb install -r` updates in place.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="$ROOT/android/compose"
APK="$PROJECT/app/build/outputs/apk/debug/app-debug.apk"
KEYSTORE="$ROOT/android/debug.keystore"
SERIAL="${SERIAL:-emulator-5554}"
MODE="build"
case "${1:-}" in
  "") ;;
  --build) MODE="build" ;;
  --install) MODE="install" ;;
  --smoke) MODE="smoke" ;;
  *)
    echo "usage: $0 [--build|--install|--smoke]" >&2
    exit 2
    ;;
esac

: "${ANDROID_HOME:?run inside 'nix develop .#android' (or .#default)}"
: "${JAVA_HOME:?run inside 'nix develop .#android'}"
BUILD_TOOLS="$ANDROID_HOME/build-tools/35.0.0"
AAPT2="$BUILD_TOOLS/aapt2"
APKSIGNER="$BUILD_TOOLS/apksigner"
ANDROID_JAR="$ANDROID_HOME/platforms/android-35/android.jar"
for tool in "$AAPT2" "$APKSIGNER" "$ANDROID_JAR"; do
  [ -e "$tool" ] || { echo "missing $tool; the SDK composition does not have it" >&2; exit 1; }
done
command -v gradle >/dev/null || { echo "no gradle in PATH: run inside 'nix develop .#android'" >&2; exit 1; }

# AGP 8.13 needs Gradle 8.13+ and JDK 17+. Refuse early rather than have Gradle
# explain it halfway through configuration.
gradle_version="$(gradle --version 2>/dev/null | sed -n 's/^Gradle //p' | head -1)"
java_version="$("$JAVA_HOME/bin/java" -version 2>&1 | sed -n 's/.*version "\([0-9]*\).*/\1/p' | head -1)"
echo "==> toolchain: gradle $gradle_version, jdk $java_version, sdk ${ANDROID_HOME##*/}"
gradle_minor="$(echo "$gradle_version" | cut -d. -f1-2)"
if [ "$(printf '%s\n' 8.13 "$gradle_minor" | sort -V | head -1)" != "8.13" ]; then
  echo "Gradle $gradle_version is older than the 8.13 AGP 8.13.2 needs" >&2
  exit 1
fi
[ "$java_version" -ge 17 ] || { echo "JDK $java_version is older than the 17 AGP needs" >&2; exit 1; }

# The project's debug key, created exactly as android/build-apk.sh creates it:
# one key for both build paths, so neither has to uninstall the other's APK.
if [ ! -f "$KEYSTORE" ]; then
  echo "==> creating the project debug keystore (same key build-apk.sh uses)"
  keytool -genkeypair -v -keystore "$KEYSTORE" \
    -storepass android -keypass android -alias androiddebugkey \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
fi

echo "==> gradle assembleDebug"
# --no-daemon: a build agent should not leave a JVM watching the project.
(cd "$ROOT" && gradle --project-dir "$PROJECT" --no-daemon --console=plain :app:assembleDebug)
[ -f "$APK" ] || { echo "Gradle produced no APK at $APK" >&2; exit 1; }

echo "==> verifying the APK"
mkdir -p "$PROJECT/build"
"$APKSIGNER" verify --print-certs "$APK" >"$PROJECT/build/certs.txt" || {
  echo "the APK's signature does not verify" >&2
  exit 1
}
signer="$(sed -n 's/.*SHA-256 digest: //p' "$PROJECT/build/certs.txt" | head -1 | tr -d ':A-F' | tr 'a-f' 'A-F')"
expected="$(keytool -list -v -keystore "$KEYSTORE" -storepass android -alias androiddebugkey 2>/dev/null \
  | sed -n 's/.*SHA256: //p' | tr -d ':' | tr 'a-f' 'A-F')"
[ "$signer" = "$expected" ] || {
  echo "signer $signer is not android/debug.keystore's ($expected)" >&2
  exit 1
}

badging="$("$AAPT2" dump badging "$APK")"
echo "$badging" >"$PROJECT/build/badging.txt"
echo "$badging" | sed -n '1p'
grep -q "^package: name='dev.susanoo.app'" <<<"$badging" \
  || { echo "the APK is not dev.susanoo.app" >&2; exit 1; }
grep -q "launchable-activity: name='dev.susanoo.app.launcher.LauncherActivity'" <<<"$badging" \
  || { echo "the launcher icon does not open LauncherActivity" >&2; exit 1; }
# This slice is Compose only: libsusanoo.so or libruby.so here would mean the
# engine was packed by accident (android/build-apk.sh owns that path until the
# cutover). Compose itself ships one small native helper,
# libandroidx.graphics.path.so, which is expected.
native_libs="$(python3 -c '
import sys, zipfile

names = zipfile.ZipFile(sys.argv[1]).namelist()
for name in sorted(n for n in names if n.startswith("lib/")):
    print(name)
' "$APK")"
grep -q "^lib/x86_64/libandroidx.graphics.path.so$" <<<"$native_libs" \
  || { echo "Compose's native helper is missing; is the APK really a Compose build?" >&2; exit 1; }
if grep -qE "lib/(libsusanoo|libruby)\.so$" <<<"$native_libs"; then
  echo "the smoke APK carries the engine's libraries:" >&2
  echo "$native_libs" >&2
  exit 1
fi
echo "    native libraries: $(tr '\n' ' ' <<<"$native_libs")"
# The permissions are exactly the ones the launcher needs for shared storage
# (the games live there) plus the signature-level one androidx.core adds for
# its own receivers. Anything else is a mistake; a missing MANAGE_EXTERNAL_STORAGE
# means the library can never scan.
perms="$(echo "$badging" | grep "^uses-permission:" | sed -n "s/.*name='\([^']*\)'.*/\1/p" | sort)"
expected="$(printf '%s\n' \
  dev.susanoo.app.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION \
  android.permission.INTERNET \
  android.permission.MANAGE_EXTERNAL_STORAGE \
  android.permission.READ_EXTERNAL_STORAGE \
  android.permission.WRITE_EXTERNAL_STORAGE | sort)"
if [ "$perms" != "$expected" ]; then
  echo "the APK's permissions are not the expected set:" >&2
  echo "  expected: $(echo "$expected" | tr '\n' ' ')" >&2
  echo "  found:    $(echo "$perms" | tr '\n' ' ')" >&2
  exit 1
fi
echo "    permissions: INTERNET, MANAGE_EXTERNAL_STORAGE, READ/WRITE_EXTERNAL_STORAGE, app-private receiver"
echo "    $(echo "$badging" | grep -c .) badging lines, no engine libraries"

if [ "$MODE" = build ]; then
  echo "==> $APK"
  ls -la "$APK"
  exit 0
fi

case "$SERIAL" in
  emulator-*) ;;
  *)
    echo "SERIAL=$SERIAL is not an emulator; this build is only smoke-tested on emulator-5554" >&2
    exit 1
    ;;
esac
adb -s "$SERIAL" get-state >/dev/null 2>&1 || {
  echo "$SERIAL is not available: start it with android/emulator.sh start" >&2
  exit 1
}

echo "==> installing on $SERIAL (in place, never uninstalling)"
if ! adb -s "$SERIAL" install -r -t "$APK"; then
  echo "install failed. If it says INSTALL_FAILED_UPDATE_INCOMPATIBLE, the" >&2
  echo "installed copy was signed with another key; do not uninstall it blindly." >&2
  exit 1
fi

[ "$MODE" = smoke ] || exit 0

echo "==> the launcher icon entry"
# The library needs shared storage; granting it here is what the player's ALLOW
# ACCESS does, and without it the library rightly reports no access.
adb -s "$SERIAL" shell appops set --uid dev.susanoo.app MANAGE_EXTERNAL_STORAGE allow
adb -s "$SERIAL" shell am force-stop dev.susanoo.app
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell monkey -p dev.susanoo.app -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true
sleep 4
# Both spellings exist across releases: ResumedActivity: and topResumedActivity=.
resumed="$(adb -s "$SERIAL" shell dumpsys activity activities | grep -m1 -E 'ResumedActivity' || true)"
grep -q "dev.susanoo.app/.launcher.LauncherActivity" <<<"$resumed" \
  || { echo "the launcher icon did not open LauncherActivity: $resumed" >&2; exit 1; }
adb -s "$SERIAL" shell uiautomator dump /sdcard/launcher.xml >/dev/null
adb -s "$SERIAL" exec-out cat /sdcard/launcher.xml >"$PROJECT/build/launcher-window.xml"
adb -s "$SERIAL" shell rm -f /sdcard/launcher.xml
for tag in launcher-root library-screen; do
  grep -q "resource-id=\"$tag\"" "$PROJECT/build/launcher-window.xml" \
    || { echo "the launcher's $tag is not on the screen" >&2; exit 1; }
done
adb -s "$SERIAL" exec-out screencap -p >"$PROJECT/build/launcher-screen.png"
echo "    LauncherActivity drew the library (android/compose/build/launcher-screen.png)"

echo "==> launching the smoke screen (development check)"
adb -s "$SERIAL" shell am start -W -n dev.susanoo.app/.SmokeActivity
sleep 3
pid="$(adb -s "$SERIAL" shell pidof dev.susanoo.app | tr -d '\r')"
[ -n "$pid" ] || { echo "dev.susanoo.app is not running after the launch" >&2; exit 1; }
echo "    pid $pid"
adb -s "$SERIAL" logcat -d -s SusanooCompose:I | tee "$PROJECT/build/smoke-logcat.txt"
grep -q "smoke: dev.susanoo.app composed" "$PROJECT/build/smoke-logcat.txt" \
  || { echo "the Compose screen never logged its composition" >&2; exit 1; }
grep -q "FATAL EXCEPTION" <(adb -s "$SERIAL" logcat -d -b crash) && {
  echo "the app crashed" >&2
  exit 1
}

# The accessibility tree is what Compose drew: its text nodes show up there,
# without a screenshot or a human looking at the emulator.
adb -s "$SERIAL" shell uiautomator dump /sdcard/compose-smoke.xml >/dev/null
adb -s "$SERIAL" exec-out cat /sdcard/compose-smoke.xml >"$PROJECT/build/smoke-window.xml"
adb -s "$SERIAL" shell rm -f /sdcard/compose-smoke.xml
for tag in smoke-root smoke-title smoke-subtitle smoke-build smoke-tap; do
  grep -q "resource-id=\"$tag\"" "$PROJECT/build/smoke-window.xml" \
    || { echo "the Compose node $tag is not on the screen" >&2; exit 1; }
done
grep -q 'text="Compose launcher smoke screen"' "$PROJECT/build/smoke-window.xml" \
  || { echo "the smoke screen's text is not on the screen" >&2; exit 1; }
echo "    Compose nodes on screen: smoke-root, smoke-title, smoke-subtitle, smoke-build, smoke-tap"

# A tap, not just a draw: press the Compose button and read the new label back
# from a fresh accessibility tree.
tap_xy="$(python3 -c '
import re, sys

xml = open(sys.argv[1], encoding="utf-8").read()
m = re.search(
    r"resource-id=\"smoke-tap\"[^>]*bounds=\"\[(\d+),(\d+)\]\[(\d+),(\d+)\]\"", xml
)
if m is None:
    sys.exit("smoke-tap has no bounds")
x1, y1, x2, y2 = (int(v) for v in m.groups())
print((x1 + x2) // 2, (y1 + y2) // 2)
' "$PROJECT/build/smoke-window.xml")"
echo "    tapping the Compose button at $tap_xy"
# shellcheck disable=SC2086 # two coordinates, split on purpose
adb -s "$SERIAL" shell input tap $tap_xy
sleep 1
adb -s "$SERIAL" shell uiautomator dump /sdcard/compose-smoke.xml >/dev/null
adb -s "$SERIAL" exec-out cat /sdcard/compose-smoke.xml >"$PROJECT/build/smoke-window-after-tap.xml"
adb -s "$SERIAL" shell rm -f /sdcard/compose-smoke.xml
grep -q 'text="TAPPED 1"' "$PROJECT/build/smoke-window-after-tap.xml" \
  || { echo "the Compose button did not react to a tap" >&2; exit 1; }
echo "    the button reacted: TAPPED 1"

adb -s "$SERIAL" exec-out screencap -p >"$PROJECT/build/smoke-screen.png"
echo "==> smoke OK: $SERIAL opened the launcher from its icon and drew the Compose screen"
