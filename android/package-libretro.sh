#!/usr/bin/env bash
# Packs the Android libretro core into release archives for host applications
# (PokeDaisy and similar).
#
#   android/package-libretro.sh <version> <symbols-dir> <output-dir>
#
# Run after SYMBOLS_DIR=<symbols-dir> ./crates/susanoo-libretro/build-android.sh:
# the stripped core is in android/out/libretro and the unstripped copy in
# <symbols-dir>. Writes:
#
#   susanoo-libretro-<version>-android.zip   jniLibs/<abi>/libsusanoo_libretro.so,
#       include/susanoo_companion.h, package README, LICENSE and NOTICE
#   susanoo-libretro-<version>-symbols.zip   the same core libraries unstripped
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="${1:?the version, for example 0.2.0}"
symbols="${2:?the directory of the unstripped OUT from build-android.sh}"
out="${3:?the output directory}"
built="$ROOT/android/out/libretro"
core_lib="libsusanoo_libretro.so"

fail() {
  echo "package-libretro: $*" >&2
  exit 1
}
[ -d "$built" ] || fail "no $built: run crates/susanoo-libretro/build-android.sh first"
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

name="susanoo-libretro-$version-android"
pkg="$work/$name"
mkdir -p "$pkg/jniLibs" "$pkg/include"
abis=""
for dir in "$built"/*/; do
  abi="$(basename "$dir")"
  [ -f "$dir/$core_lib" ] || fail "no $core_lib for $abi in $dir"
  mkdir -p "$pkg/jniLibs/$abi"
  cp "$dir/$core_lib" "$pkg/jniLibs/$abi/"
  abis="$abis $abi"
done
[ -n "$abis" ] || fail "no ABI in $built"
cp "$ROOT/crates/susanoo-app/include/susanoo_companion.h" "$pkg/include/"
sed "s/@VERSION@/$version/g" "$ROOT/libretro/PACKAGE.md" >"$pkg/README.md"
cp "$ROOT/LICENSE" "$ROOT/NOTICE" "$pkg/"
zipdir "$name" "$out/$name.zip"

sym="susanoo-libretro-$version-symbols"
mkdir -p "$work/$sym"
for abi in $abis; do
  mkdir -p "$work/$sym/$abi"
  [ -f "$symbols/$abi/$core_lib" ] || fail "no unstripped $core_lib for $abi in $symbols"
  cp "$symbols/$abi/$core_lib" "$work/$sym/$abi/"
done
zipdir "$sym" "$out/$sym.zip"
ls -l "$out/$name.zip" "$out/$sym.zip"
