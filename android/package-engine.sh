#!/usr/bin/env bash
# Packs the engine the APK was built with into release archives for people who
# embed it in their own Android app.
#
#   android/package-engine.sh <version> <symbols-dir> <output-dir>
#
# Run after android/compose/build-apk.sh (with SYMBOLS_DIR=<symbols-dir>): it
# reads the stripped libraries from android/compose/out/lib and the SoundFont
# from android/compose/out/assets, so the archives hold exactly what the APK
# holds. Writes:
#
#   susanoo-engine-<version>-android.zip    jniLibs/<abi>/libsusanoo.so and
#       libruby.so, assets/soundfonts (GeneralUser GS and its licence), the
#       JNI bridge's Kotlin source, README, LICENSE and NOTICE
#   susanoo-engine-<version>-symbols.zip    the same libraries unstripped
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="${1:?the version, for example 0.1.0}"
symbols="${2:?the SYMBOLS_DIR build-apk.sh wrote}"
out="${3:?the output directory}"
built="$ROOT/android/compose/out"
engine_libs="libsusanoo.so libruby.so"

fail() {
  echo "package-engine: $*" >&2
  exit 1
}
[ -d "$built/lib" ] || fail "no $built/lib: run android/compose/build-apk.sh first"
[ -d "$symbols" ] || fail "no symbols directory $symbols: build with SYMBOLS_DIR set"

# zipdir <directory in $work> <archive>: a zip whose entries start with the
# directory's name, in a stable order.
zipdir() {
  (cd "$work" && python3 - "$1" "$2" <<'PY'
import os, sys, zipfile
src, dst = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for base, _, files in sorted(os.walk(src)):
        for f in sorted(files):
            path = os.path.join(base, f)
            z.write(path, path)
PY
  )
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"
out="$(cd "$out" && pwd)"

name="susanoo-engine-$version-android"
pkg="$work/$name"
mkdir -p "$pkg/jniLibs" "$pkg/assets/soundfonts" "$pkg/kotlin/dev/susanoo/app/engine"
abis=""
for dir in "$built"/lib/*/; do
  abi="$(basename "$dir")"
  mkdir -p "$pkg/jniLibs/$abi"
  for lib in $engine_libs; do
    [ -f "$dir/$lib" ] || fail "no $lib for $abi in $dir"
    cp "$dir/$lib" "$pkg/jniLibs/$abi/"
  done
  abis="$abis $abi"
done
[ -n "$abis" ] || fail "no ABI in $built/lib"
cp "$built"/assets/soundfonts/* "$pkg/assets/soundfonts/"
cp "$ROOT/engine/kotlin/dev/susanoo/app/engine/EngineBridge.kt" "$pkg/kotlin/dev/susanoo/app/engine/"
sed "s/@VERSION@/$version/g" "$ROOT/engine/PACKAGE.md" >"$pkg/README.md"
cp "$ROOT/LICENSE" "$ROOT/NOTICE" "$pkg/"
zipdir "$name" "$out/$name.zip"

sym="susanoo-engine-$version-symbols"
mkdir -p "$work/$sym"
for abi in $abis; do
  mkdir -p "$work/$sym/$abi"
  for lib in $engine_libs; do
    [ -f "$symbols/$abi/$lib" ] || fail "no unstripped $lib for $abi in $symbols"
    cp "$symbols/$abi/$lib" "$work/$sym/$abi/"
  done
done
zipdir "$sym" "$out/$sym.zip"
ls -l "$out/$name.zip" "$out/$sym.zip"
