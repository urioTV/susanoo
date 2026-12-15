#!/usr/bin/env bash
# Builds Susanoo's engine as one WebAssembly module: CRuby 3.4 for
# wasm32-wasip1 (the pinned upstream ruby.wasm build) with the whole engine
# (`susanoo-app` through `crates/susanoo-guest`) linked in, instrumented with
# Binaryen's Asyncify (CRuby's setjmp and fibers need it).
#
#   crates/susanoo-guest/build-guest.sh     # -> $GUEST_OUT/susanoo.wasm
#
# Downloads and builds land under $GUEST_ROOT (default target/wasm-guest).
# Upstream inputs are pinned by URL and SHA-256.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
GUEST_ROOT=${GUEST_ROOT:-$ROOT/target/wasm-guest}
GUEST_OUT=${GUEST_OUT:-$GUEST_ROOT/out}

# The pinned upstream CRuby WASI build: ruby/ruby.wasm's release tarball holds
# the install tree (`libruby-static.a`, the Ruby headers for wasm32-wasi and
# `rbconfig.rb`), so the guest needs no CRuby build of its own.
RUBY_TARBALL=ruby-3.4-wasm32-unknown-wasip1-full.tar.gz
RUBY_TARBALL_URL="https://github.com/ruby/ruby.wasm/releases/download/2026-12-09-a/$RUBY_TARBALL"
RUBY_TARBALL_SHA256=440f9a48a3bae258c70de610f7a78cfc56b536bdb9b81ef750f8d3918382515e
RUBY_INSTALL=ruby-3.4-wasm32-unknown-wasip1-full/usr/local

# The wasi-sdk release Ruby 3.4's WASI build was made with (`rbconfig.rb`:
# `wasi-sdk-22.0`, clang 18.1.2). Linking with it keeps one libc and one
# `libwasi-emulated-*` set in the module.
WASI_SDK_TARBALL=wasi-sdk-22.0-linux.tar.gz
WASI_SDK_URL="https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-22/$WASI_SDK_TARBALL"
WASI_SDK_SHA256=fa46b8f1b5170b0fecc0daf467c39f44a6d326b80ced383ec4586a50bc38d7b8
WASI_SDK_DIR=wasi-sdk-22.0

# The upstream WASI archive does not link Ruby's Zlib extension. Games use
# it directly as well as loading compressed sections via the Rust runner.
RUBY_SOURCE=ruby-3.4.1.tar.gz
RUBY_SOURCE_SHA256=3d385e5d22d368b064c817a13ed8e3cc3f71a7705d7ed1bae78013c33aa7c87f
ZLIB_SOURCE=zlib-1.3.2.tar.gz
ZLIB_SOURCE_SHA256=bb329a0a2cd0274d05519d61c667c062e06990d72e125ee2dfa8de64f0119d16

say() { printf '[guest] %s\n' "$*"; }

# The guest is Rust *and* C-ABI work (the linker is wasi-sdk's clang), and the
# host needs a C compiler for its build scripts. Re-enter through the probe's
# toolchain flake when the shell has neither.
if ! command -v cargo >/dev/null 2>&1 || ! command -v cc >/dev/null 2>&1 \
  || ! command -v wasm-opt >/dev/null 2>&1; then
  exec nix develop "path:$HERE/toolchain" --option builders '' --command "$HERE/build-guest.sh" "$@"
fi

fetch() {
  local url=$1 file=$2 sha256=$3
  mkdir -p "$GUEST_ROOT/download"
  if [ ! -f "$GUEST_ROOT/download/$file" ]; then
    say "fetching $file"
    # Retries: a transient upstream error during a release build must not fail it.
    curl -fsSL --retry 5 --retry-delay 5 --retry-all-errors --connect-timeout 20 \
      -o "$GUEST_ROOT/download/$file.part" "$url"
    mv "$GUEST_ROOT/download/$file.part" "$GUEST_ROOT/download/$file"
  fi
  echo "$sha256  $GUEST_ROOT/download/$file" | sha256sum -c --status -
}

prepare() {
  mkdir -p "$GUEST_ROOT"
  if [ ! -d "$GUEST_ROOT/sysroot/$RUBY_INSTALL" ]; then
    fetch "$RUBY_TARBALL_URL" "$RUBY_TARBALL" "$RUBY_TARBALL_SHA256"
    say "extracting $RUBY_TARBALL"
    mkdir -p "$GUEST_ROOT/sysroot"
    tar xzf "$GUEST_ROOT/download/$RUBY_TARBALL" -C "$GUEST_ROOT/sysroot"
  fi
  if [ ! -d "$GUEST_ROOT/$WASI_SDK_DIR" ]; then
    fetch "$WASI_SDK_URL" "$WASI_SDK_TARBALL" "$WASI_SDK_SHA256"
    say "extracting $WASI_SDK_TARBALL"
    tar xzf "$GUEST_ROOT/download/$WASI_SDK_TARBALL" -C "$GUEST_ROOT"
  fi
  # The whole source tree: the extensions above, and vm.c with its headers
  # for the patched VM object below. Re-extracted when vm.c is missing, so the
  # patch always applies to pristine upstream source.
  if [ ! -f "$GUEST_ROOT/ruby-3.4.1/vm.c.upstream" ]; then
    fetch "https://cache.ruby-lang.org/pub/ruby/3.4/$RUBY_SOURCE" "$RUBY_SOURCE" "$RUBY_SOURCE_SHA256"
    rm -rf "$GUEST_ROOT/ruby-3.4.1"
    tar xzf "$GUEST_ROOT/download/$RUBY_SOURCE" -C "$GUEST_ROOT"
    cp "$GUEST_ROOT/ruby-3.4.1/vm.c" "$GUEST_ROOT/ruby-3.4.1/vm.c.upstream"
  fi
  if [ ! -f "$GUEST_ROOT/zlib-1.3.2/zlib.h" ]; then
    fetch "https://github.com/madler/zlib/releases/download/v1.3.2/$ZLIB_SOURCE" "$ZLIB_SOURCE" "$ZLIB_SOURCE_SHA256"
    tar xzf "$GUEST_ROOT/download/$ZLIB_SOURCE" -C "$GUEST_ROOT"
  fi
}

prepare

RUBY_PREFIX="$GUEST_ROOT/sysroot/$RUBY_INSTALL"
WASI_SDK="$GUEST_ROOT/$WASI_SDK_DIR"
WASI_SYSROOT="$WASI_SDK/share/wasi-sysroot"
OUT="$GUEST_OUT"
mkdir -p "$OUT"

# rb-sys reads the target Ruby's configuration from the environment when it is
# cross-compiling (it would otherwise run a native `$RUBY`, which cannot report
# a `wasm32-wasi` install). These are the target's real `rbconfig.rb` values.
export RBCONFIG_CROSS_COMPILING=yes
export RBCONFIG_MAJOR=3
export RBCONFIG_MINOR=4
export RBCONFIG_TEENY=1
export RBCONFIG_PATCHLEVEL=0
export RBCONFIG_RUBY_API_VERSION=3.4
export RBCONFIG_ruby_version=3.4.0
export RBCONFIG_target_os=wasi
export RBCONFIG_arch=wasm32-wasi
export RBCONFIG_platform=wasm32-wasi
export RBCONFIG_libdir="$RUBY_PREFIX/lib"
export RBCONFIG_includedir="$RUBY_PREFIX/include"
export RBCONFIG_rubyhdrdir="$RUBY_PREFIX/include/ruby-3.4.0"
export RBCONFIG_rubyarchhdrdir="$RUBY_PREFIX/include/ruby-3.4.0/wasm32-wasi"
export RBCONFIG_ENABLE_SHARED=no
# `rbconfig.rb`'s LIBRUBYARG_STATIC / MAINLIBS: the static archive and the
# emulated libc bits CRuby's WASI build links.
export RBCONFIG_LIBRUBYARG_STATIC="-lruby-static -lm -lwasi-emulated-mman -lwasi-emulated-signal -lwasi-emulated-getpid -lwasi-emulated-process-clocks"
export RBCONFIG_LIBS="-lm -lwasi-emulated-mman -lwasi-emulated-signal -lwasi-emulated-getpid -lwasi-emulated-process-clocks"

# bindgen (rb-sys) parses the wasm32-wasi Ruby headers with libclang: it needs
# the wasm sysroot and the emulated-feature defines `rbconfig.rb` carries.
export BINDGEN_EXTRA_CLANG_ARGS_wasm32_wasip1="--target=wasm32-wasi --sysroot=$WASI_SYSROOT -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_GETPID -D_WASI_EMULATED_PROCESS_CLOCKS"

# The link: wasi-sdk's clang (one libc with libruby-static.a) as a reactor,
# with the stack the pinned build asks for. `cargo` only makes the archive;
# this step is the guest's build path.
LINK_FLAGS=(
  -O2
  -mexec-model=reactor
  -Wl,--stack-first
  -Wl,-z,stack-size=16777216
  -Wl,--export=__stack_pointer
  -Wl,--wrap=__wasi_path_open,--wrap=__wasi_fd_close,--wrap=__wasi_fd_renumber
  # setjmp_fix.c: ruby/ruby 72fc9c7b15, missing from the pinned 3.4.1.
  -Wl,--wrap=rb_wasm_try_catch_init
)
for symbol in susanoo_guest_alloc susanoo_guest_free susanoo_guest_argument \
  susanoo_guest_preload susanoo_guest_boot susanoo_guest_step susanoo_guest_key susanoo_guest_event_v1 \
  susanoo_guest_audio \
  susanoo_guest_frame_rate susanoo_guest_screen_size susanoo_guest_reset \
  susanoo_guest_status_ptr susanoo_guest_status_len susanoo_guest_can_snapshot susanoo_guest_fast; do
  LINK_FLAGS+=("-Wl,--export=$symbol")
done
export CARGO_TARGET_DIR="$GUEST_ROOT/target"
# The engine crate is also a cdylib (the Android library). Built for WASI that
# throwaway module would miss CRuby, which only the final link supplies.
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C link-arg=--allow-undefined"

say "building the engine archive for wasm32-wasip1"
cargo build --release --target wasm32-wasip1 -p susanoo-guest \
  --manifest-path "$ROOT/Cargo.toml" 1>&2
ARCHIVE="$CARGO_TARGET_DIR/wasm32-wasip1/release/libsusanoo_guest.a"
RAW="$OUT/susanoo.raw.wasm"

say "building Ruby's Zlib extension"
ZLIB="$GUEST_ROOT/zlib-1.3.2"
ZLIB_OBJECTS=()
for file in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite \
  infback inffast inflate inftrees trees uncompr zutil; do
  obj="$OUT/zlib-$file.o"
  "$WASI_SDK/bin/clang" -O2 -DHAVE_UNISTD_H -c "$ZLIB/$file.c" -o "$obj"
  ZLIB_OBJECTS+=("$obj")
done
"$WASI_SDK/bin/clang" -O2 -I"$ZLIB" -I"$RBCONFIG_rubyhdrdir" -I"$RBCONFIG_rubyarchhdrdir" \
  -DOS_CODE=OS_UNIX -DHAVE_ZLIB_H -DHAVE_CRC32_COMBINE -DHAVE_ADLER32_COMBINE \
  -DHAVE_TYPE_Z_CRC_T -DHAVE_ZLIB_SIZE_T_FUNCS \
  -c "$GUEST_ROOT/ruby-3.4.1/ext/zlib/zlib.c" -o "$OUT/ruby-zlib.o"

# vm.c with ruby-vm-tag-jmpbuf.patch: on WASI every VM tag's jump buffer is a
# 24 KiB heap block, and a break, throw or exception that leaves a `vm_exec`
# through its handler popped the tag without freeing it. Essentials games do
# that on every frame (Infinite Fusion's map leaks ~250 KiB a frame and traps
# once the heap is exhausted). Built with the flags of the pinned archive's
# own vm.o (`rbconfig.rb`, plus ruby.wasm's 24 KiB Asyncify buffers, which
# `rbconfig.rb` does not record: a different `rb_wasm_jmp_buf` corrupts the
# heap at boot), the object replaces the archive member: it is linked before
# libruby-static.a and defines every symbol that member does.
say "building the patched CRuby VM (vm.c)"
RUBY_SRC="$GUEST_ROOT/ruby-3.4.1"
cp "$RUBY_SRC/vm.c.upstream" "$RUBY_SRC/vm.c"
patch -s -d "$RUBY_SRC" -p1 < "$HERE/ruby-vm-tag-jmpbuf.patch"
# The tarball ships the probes as a dummy header; the archive was built with it.
cp "$RUBY_SRC/probes.dmyh" "$RUBY_SRC/probes.h"
"$WASI_SDK/bin/clang" -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2 -fdeclspec -O3 -fno-fast-math -g -w \
  -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_GETPID -D_WASI_EMULATED_PROCESS_CLOCKS \
  -DWASM_SETJMP_STACK_BUFFER_SIZE=24576 -DWASM_FIBER_STACK_BUFFER_SIZE=24576 \
  -DRUBY_EXPORT -I"$RUBY_SRC" -I"$RBCONFIG_rubyarchhdrdir" -I"$RUBY_SRC/include" \
  -c "$RUBY_SRC/vm.c" -o "$OUT/ruby-vm.o"

# scan_state.c: the collector's stack scan (`wasm/machine.c`), made aware of Asyncify's state so that a spill never
# overlaps an unwind or rewind that is already in flight (see the file's own comment). It replaces the archive member,
# so it is built with that member's 24 KiB buffer and linked before `libruby-static.a`.
say "building the collector's stack scan (wasm/machine.c)"
"$WASI_SDK/bin/clang" -O2 -w -I"$GUEST_ROOT/ruby-3.4.1" -DWASM_SCAN_STACK_BUFFER_SIZE=24576 \
  -c "$HERE/scan_state.c" -o "$OUT/ruby-machine.o"

say "building Ruby's Digest and JSON extensions"
EXT="$GUEST_ROOT/ruby-3.4.1/ext"
EXT_OBJECTS=()
for file in digest/digest digest/md5/{md5,md5init} digest/sha1/{sha1,sha1init} \
  digest/sha2/{sha2,sha2init} json/{generator/generator,parser/parser}; do
  obj="$OUT/${file//\//-}.o"
  defs=()
  case "$file" in
    json/generator/*) defs+=(-DJSON_GENERATOR) ;;
    json/parser/*) defs+=(-DHAVE_RB_ENC_INTERNED_STR -DHAVE_RB_HASH_NEW_CAPA -DHAVE_RB_HASH_BULK_INSERT -DHAVE_RB_CATEGORY_WARN -DHAVE_STRNLEN) ;;
  esac
  "$WASI_SDK/bin/clang" -O2 -I"$EXT/digest" -I"$EXT/json" \
    -I"$RBCONFIG_rubyhdrdir" -I"$RBCONFIG_rubyarchhdrdir" \
    -DHAVE_STDINT_H -DHAVE_SYS_TYPES_H -DHAVE_UNISTD_H "${defs[@]}" \
    -c "$EXT/$file.c" -o "$obj"
  EXT_OBJECTS+=("$obj")
done

say "linking $RAW"
# wasi-sdk's clang runs any wasm-opt on PATH at -O2 by itself; optimising
# before Asyncify breaks the rewinds, so the link sees only the SDK.
PATH="$WASI_SDK/bin" "$WASI_SDK/bin/clang" "${LINK_FLAGS[@]}" -o "$RAW" \
  "$HERE/threads.c" "$HERE/extensions.c" "$HERE/descriptors.c" "$HERE/setjmp_fix.c" "$OUT/ruby-machine.o" "$ARCHIVE" "$OUT/ruby-zlib.o" \
  "$OUT/ruby-vm.o" \
  "$RUBY_PREFIX/lib/libruby-static.a" "${ZLIB_OBJECTS[@]}" "${EXT_OBJECTS[@]}" \
  -lwasi-emulated-mman -lwasi-emulated-signal -lwasi-emulated-getpid \
  -lwasi-emulated-process-clocks -lm 1>&2

say "instrumenting with Asyncify ($(wasm-opt --version | head -1))"
wasm-opt --asyncify -O2 --pass-arg=asyncify-ignore-imports \
  -o "$OUT/susanoo.wasm" "$RAW" 1>&2
say "$OUT/susanoo.wasm: $(stat -c %s "$OUT/susanoo.wasm") bytes"

# Bundle only the runtime's stdlib tree (no native tools or headers). The
# native host mounts it read-only below /usr.
STAGING=$(mktemp -d "$OUT/stdlib.XXXXXX")
trap 'rm -rf "$STAGING"' EXIT
mkdir -p "$STAGING/local/lib"
cp -r "$RUBY_PREFIX/lib/ruby" "$STAGING/local/lib/ruby"
if [ -n "${SUSANOO_SOUNDFONT:-}" ]; then
  mkdir -p "$STAGING/local/share/soundfonts"
  cp "$SUSANOO_SOUNDFONT" "$STAGING/local/share/soundfonts/GeneralUser-GS.sf2"
fi
tar --sort=name --mtime=@0 --owner=0 --group=0 -C "$STAGING" -czf "$OUT/stdlib.tar.gz" local
