#!/usr/bin/env bash
# Builds mkxp-z's Ruby fork for the desktop Susanoo embeds.
#
#   ./runtime/ruby-host/build.sh configure
#   ./runtime/ruby-host/build.sh build
#   ./runtime/ruby-host/build.sh all
#
# The desktop uses the same Ruby as Android (mkxp-z/ruby, branch mkxp-z-3.1,
# extensions linked statically), so a game behaves the same on both. A
# distribution Ruby loads extensions such as zlib from its own directory
# tree, which Susanoo does not search.
#
# Shares the source checkout with runtime/ruby-android and builds out of
# tree. Run inside `nix develop .#default`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SRC="$ROOT/runtime/ruby-android/src"
WORK="$ROOT/runtime/ruby-host"
BUILD="$WORK/build"
PREFIX="$WORK/install"

case "${1:-all}" in
  configure)
    # The same checkout `runtime/ruby-android/build.sh fetch` makes; cloned here
    # so the host build needs no Android NDK (CI builds it in `.#engine`).
    [ -d "$SRC" ] || git clone --depth 1 -b mkxp-z-3.1 https://github.com/mkxp-z/ruby "$SRC"
    # An in-tree configure (older layout) blocks out-of-tree builds.
    if [ -f "$SRC/Makefile" ] || [ -f "$SRC/config.status" ]; then
      (cd "$SRC" && make distclean >/dev/null 2>&1) || true
    fi
    [ -f "$SRC/configure" ] || (cd "$SRC" && autoreconf -i)

    rm -rf "$BUILD"
    mkdir -p "$BUILD"
    cd "$BUILD"

    # The devshell exposes zlib through pkg-config only, not through compiler
    # search paths; the zlib extension (which games need) is otherwise
    # silently skipped.
    zlib_include="$(pkg-config --variable=includedir zlib)"
    zlib_lib="$(pkg-config --variable=libdir zlib)"

    # Same language mode and warnings as the Android build: Ruby 3.1 predates
    # C23, where `()` means "no parameters".
    CFLAGS="-std=gnu17 -O2 -fPIC -Wno-incompatible-function-pointer-types -Wno-int-conversion -Wno-implicit-function-declaration" \
    CPPFLAGS="-I$zlib_include" \
    LDFLAGS="-L$zlib_lib -Wl,-rpath,$zlib_lib" \
    "$SRC/configure" \
      --prefix="$PREFIX" \
      --enable-shared \
      --disable-install-doc \
      --disable-rubygems \
      --with-static-linked-ext \
      --with-out-ext=readline,dbm,gdbm,win32,win32ole,fiddle \
      --without-gmp
    ;;

  build)
    [ -f "$BUILD/Makefile" ] || "$0" configure
    cd "$BUILD"
    make -j"$(nproc)"
    make install
    if ! grep -q "Init_zlib" "$BUILD/ext/extinit.c" 2>/dev/null; then
      echo "zlib extension missing: see $BUILD/ext/zlib/mkmf.log" >&2
      exit 1
    fi
    echo "==> ruby for the desktop installed in $PREFIX"
    ls -la "$PREFIX/lib"/libruby.so* 2>/dev/null | head -3
    ;;

  all)
    "$0" configure
    "$0" build
    ;;

  *)
    echo "usage: $0 {configure|build|all}" >&2
    exit 2
    ;;
esac
