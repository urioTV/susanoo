#!/usr/bin/env bash
# The WASI guest probe (see README.md): build CRuby 3.4.1 for wasm32-wasip1
# with the real `Table` of crates/susanoo-ruby linked in, post-process it with
# Binaryen's Asyncify (CRuby's wasm setjmp needs it), and drive it from a
# native Rust host in `wasmi`.
#
#   tests/experimental/wasm-guest/check.sh           # the whole probe
#   tests/experimental/wasm-guest/check.sh --quick   # build + run, no report
#
# Everything it downloads and builds lands under $GUEST_ROOT (default
# /tmp/susanoo-wasm-guest); nothing is written into the repository. The two
# downloads are pinned by URL and sha256, and are only needed once.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
GUEST_ROOT=${GUEST_ROOT:-/tmp/susanoo-wasm-guest}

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

QUICK=0
[ "${1:-}" = "--quick" ] && QUICK=1

say() { printf '[guest] %s\n' "$*"; }

# The guest is Rust *and* C-ABI work (the linker is wasi-sdk's clang), and the
# host needs a C compiler for its build scripts. Re-enter through the probe's
# toolchain flake when the shell has neither.
if ! command -v cargo >/dev/null 2>&1 || ! command -v cc >/dev/null 2>&1 \
  || ! command -v wasm-opt >/dev/null 2>&1; then
  exec nix develop "path:$HERE/toolchain" --option builders '' --command "$0" "$@"
fi

fetch() {
  local url=$1 file=$2 sha256=$3
  mkdir -p "$GUEST_ROOT/download"
  if [ ! -f "$GUEST_ROOT/download/$file" ]; then
    say "fetching $file"
    curl -fsSL -o "$GUEST_ROOT/download/$file.part" "$url"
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
}

prepare

RUBY_PREFIX="$GUEST_ROOT/sysroot/$RUBY_INSTALL"
WASI_SDK="$GUEST_ROOT/$WASI_SDK_DIR"
WASI_SYSROOT="$WASI_SDK/share/wasi-sysroot"
OUT="$GUEST_ROOT/out"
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
)
# The guest ABI (src/lib.rs), exported explicitly: wasm-ld's `--gc-sections`
# would drop an unreferenced `#[no_mangle]` function, and the host would be
# left without the symbol.
for symbol in susanoo_boot susanoo_register susanoo_scratch_ptr susanoo_scratch_capacity \
  susanoo_result_ptr susanoo_result_len susanoo_eval susanoo_set_buttons; do
  LINK_FLAGS+=("-Wl,--export=$symbol")
done
export CARGO_TARGET_DIR="$GUEST_ROOT/target"

say "building the guest archive for wasm32-wasip1 (libruby-static.a from $RUBY_PREFIX)"
cargo build --release --target wasm32-wasip1 \
  --manifest-path "$HERE/guest/Cargo.toml" 1>&2
ARCHIVE="$CARGO_TARGET_DIR/wasm32-wasip1/release/libsusanoo_wasm_guest.a"
RAW="$OUT/susanoo_guest.raw.wasm"

say "linking $RAW with $("$WASI_SDK/bin/clang" --version | head -1)"
# wasi-sdk clang opportunistically runs wasm-opt from PATH at -O2. Do not
# optimize before Asyncify: that pass can fold paths used during rewind.
PATH="$WASI_SDK/bin" "$WASI_SDK/bin/clang" "${LINK_FLAGS[@]}" -o "$RAW" \
  -I"$RBCONFIG_rubyhdrdir" -I"$RBCONFIG_rubyarchhdrdir" "$HERE/guest/entry.c" "$ARCHIVE" \
  "$RUBY_PREFIX/lib/libruby-static.a" \
  -lwasi-emulated-mman -lwasi-emulated-signal -lwasi-emulated-getpid \
  -lwasi-emulated-process-clocks -lm 1>&2
ASYNCIFIED="$OUT/susanoo_guest.wasm"

say "asyncifying with $("wasm-opt" --version | head -1)"
# CRuby's wasm setjmp/unwind state machine is Binaryen's Asyncify, and the
# pinned build's own flag set is `--pass-arg=asyncify-ignore-imports` (the
# `asyncify` imports in wasm/setjmp.c are turned into the pass's runtime).
wasm-opt --asyncify -O2 --pass-arg=asyncify-ignore-imports \
  -o "$ASYNCIFIED" "$RAW" 1>&2

# The shape the host relies on, checked on the artefact, not assumed.
SHAPE=$(wasm-tools print --skeleton "$ASYNCIFIED")
if grep -q '(import "asyncify"' <<<"$SHAPE"; then
  say "FAIL: the asyncified module still imports the asyncify runtime"
  exit 1
fi
if ! grep -q '(export "susanoo_eval"' <<<"$SHAPE"; then
  say "FAIL: the asyncified module does not export susanoo_eval"
  exit 1
fi
if ! grep -q '(export "asyncify_get_state"' <<<"$SHAPE"; then
  say "FAIL: Asyncify did not install its state exports"
  exit 1
fi
say "$(stat -c '%s' "$RAW") B -> $(stat -c '%s' "$ASYNCIFIED") B after Asyncify"

say "building the host"
CARGO_TARGET_DIR="$GUEST_ROOT/target-host" cargo build --release \
  --manifest-path "$HERE/host/Cargo.toml" 1>&2

HOST_BIN="$GUEST_ROOT/target-host/release/host"
export SPIKE_FRAMES="$OUT/frames"
mkdir -p "$SPIKE_FRAMES"
"$HOST_BIN" "$ASYNCIFIED" "$HERE/scripts"
say "the frame probe: 12 frames in one process, then 5 + 7 across a memory image"
"$HOST_BIN" "$ASYNCIFIED" "$HERE/scripts" control "$SPIKE_FRAMES/unused" >"$SPIKE_FRAMES/control.out" 2>"$SPIKE_FRAMES/control.log"
"$HOST_BIN" "$ASYNCIFIED" "$HERE/scripts" save "$SPIKE_FRAMES/frames-a.mem" >"$SPIKE_FRAMES/save.out" 2>"$SPIKE_FRAMES/save.log"
"$HOST_BIN" "$ASYNCIFIED" "$HERE/scripts" resume "$SPIKE_FRAMES/frames-a.mem" >"$SPIKE_FRAMES/resume.out" 2>"$SPIKE_FRAMES/resume.log"
cat "$SPIKE_FRAMES/save.out" "$SPIKE_FRAMES/resume.out" >"$SPIKE_FRAMES/chain.out"
cat "$SPIKE_FRAMES/control.out"
if diff -u "$SPIKE_FRAMES/control.out" "$SPIKE_FRAMES/chain.out"; then
  say "PASS: the restored frames are byte-identical to the control"
else
  say "FAIL: the restored frames differ from the control"
  exit 1
fi
