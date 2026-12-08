#!/usr/bin/env bash
# Cross-builds Ruby (mkxp-z fork) for Android.
#
#   ./runtime/ruby-android/build.sh fetch
#   ./runtime/ruby-android/build.sh configure
#   ./runtime/ruby-android/build.sh build
#   ./runtime/ruby-android/build.sh all
#
# Run inside `nix develop .#default`, which provides autotools plus the NDK.
#
# Source is the mkxp-z project's own Ruby fork (`mkxp-z/ruby`, branch
# `mkxp-z-3.1`), not a third-party copy.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORK="$ROOT/runtime/ruby-android"
SRC="$WORK/src"

# shellcheck source=../android-abi.sh
. "$ROOT/runtime/android-abi.sh"
CLANG_PREFIX="$TRIPLE"

PREFIX="$WORK/install/$ABI"
# Out-of-tree build directory, one per ABI.
BUILD="$WORK/build-$ABI"

: "${ANDROID_NDK_HOME:?run inside 'nix develop .#default'}"
TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64"
BIN="$TOOLCHAIN/bin"

case "${1:-all}" in
  fetch)
    if [ ! -d "$SRC" ]; then
      git clone --depth 1 -b mkxp-z-3.1 https://github.com/mkxp-z/ruby "$SRC"
    fi
    ;;

  configure)
    cd "$SRC"
    # An in-tree configure (older layout) blocks out-of-tree builds.
    if [ -f Makefile ] || [ -f config.status ]; then
      make distclean >/dev/null 2>&1 || true
    fi

    # Ruby 3.1 declares `char *strerror();` unconditionally in
    # syserr_initialize(), which conflicts with the typed prototype in the
    # NDK's string.h. Drop the declaration; the real one is already visible.
    if grep -q 'char \*strerror();' error.c; then
      sed -i '/char \*strerror();/d' error.c
      echo "==> patched error.c (strerror declaration)"
    fi
    [ -f configure ] || autoreconf -i
    rm -rf "$BUILD"
    mkdir -p "$BUILD"
    cd "$BUILD"

    # Ruby 3.1 predates modern clang diagnostics: ANYARGS-based function
    # pointers and old-style conversions are hard errors in clang 21 (NDK 29).
    # -std=gnu17: clang 21 defaults to C23, where `()` means "no parameters".
# Ruby 3.1 relies on the pre-C23 meaning ("unspecified"), so unprototyped
# function pointers and old-style declarations break without this.
CFLAGS="-std=gnu17 -O2 -D_Nonnull= -D_Nullable= -D_Null_unspecified= -Wno-macro-redefined -Wno-error=incompatible-function-pointer-types -Wno-incompatible-function-pointer-types -Wno-error=int-conversion -Wno-int-conversion -Wno-error=implicit-function-declaration -Wno-implicit-function-declaration" \
    DLDFLAGS="-Wl,-soname,libruby.so" \
    CC="$BIN/${CLANG_PREFIX}${API}-clang" \
    CXX="$BIN/${CLANG_PREFIX}${API}-clang++" \
    AR="$BIN/llvm-ar" \
    NM="$BIN/llvm-nm" \
    RANLIB="$BIN/llvm-ranlib" \
    STRIP="$BIN/llvm-strip" \
    OBJCOPY="$BIN/llvm-objcopy" \
    "$SRC/configure" \
      --host="$TRIPLE" \
      --build="$(uname -m)-linux-gnu" \
      --prefix="$PREFIX" \
      --enable-shared \
      --enable-static \
      --enable-install-static-library \
      --disable-install-doc \
      --disable-rubygems \
      --with-static-linked-ext \
      --with-out-ext=readline,dbm,gdbm,win32,win32ole,fiddle \
      --without-gmp \
      ac_cv_header_pwd_h=no \
      ac_cv_header_langinfo_h=no \
      ac_cv_func_strerror=yes \
      ac_cv_func_strerror_r=no \
      ac_cv_func_setpgrp_void=yes \
      ac_cv_func_clock_gettime=yes
    ;;

  build)
    cd "$BUILD"
    make -j"$(nproc)"
    make install
    echo "==> ruby for $ABI installed in $PREFIX"
    ls -la "$PREFIX/lib"/libruby.so* 2>/dev/null | head -3
    ;;

  all)
    "$0" fetch
    "$0" configure
    "$0" build
    ;;

  *)
    echo "usage: $0 {fetch|configure|build|all}" >&2
    exit 2
    ;;
esac
