#!/usr/bin/env bash
# Builds the Android artifact of the libretro core:
# android/out/libretro/<abi>/libsusanoo_libretro.so, one per ABI, checked.
#
#   nix develop .#default -c ./crates/susanoo-libretro/build-android.sh
#   ABIS=x86_64 ./crates/susanoo-libretro/build-android.sh   # the emulator ABI only
#
# This is the PokeDaisy artifact: the app loads
# libsusanoo_libretro.so from its own native libraries (jniLibs/<abi>/) and
# drives it through libretro API version 1 (the contract is
# `native-capture/susanoo_host/pk_susanoo.c` in the PokeDaisy tree; the
# companion side is app/src/main/cpp/pk_susanoo_jni.c there). It is the same
# engine as the APK's libsusanoo.so, built as a separate cdylib: the Android
# application keeps using libsusanoo.so and its JNI session unchanged.
#
# Environment (read, never guessed):
#   ABIS            default "x86_64 arm64-v8a"; the Core's ABIs are the APK's
#   API             Android API level (default 28, as android/compose/build-apk.sh)
#   PROFILE         release (default) or debug
#   STRIP           STRIP=0 keeps the symbols
#   CARGO_TARGET_DIR  default android/out/target
#   OUT             default android/out/libretro
#   WASM_RUNTIME    kept for old invocations; every build bundles the WASI
#                   engine now, so only 1 (the default) is accepted
#
# Ruby is the engine's mkxp-z fork for the target ABI (runtime/ruby-android),
# and it is a *build-time* input only: no code in the core reaches the native
# engine, so the linker drops CRuby (no byte of it ships — the same as a release
# APK, docs/android.md's "The native engine in a release APK"), and the Ruby a
# game runs on is the one inside the embedded WASI guest. The host Ruby only
# reads the target's rbconfig (the same wrapper android/compose/build-apk.sh
# makes).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ABIS="${ABIS:-x86_64 arm64-v8a}"
API="${API:-28}"
PROFILE="${PROFILE:-release}"
STRIP="${STRIP:-1}"
OUT="${OUT:-$ROOT/android/out/libretro}"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/android/out/target}"
HOST_RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
WASM_RUNTIME="${WASM_RUNTIME:-1}"

say() { printf '==> %s\n' "$*"; }
fail() {
  printf 'build-android: %s\n' "$*" >&2
  exit 1
}
need() {
  [ -n "${!1:-}" ] || fail "$1 is not set: run inside 'nix develop .#default'"
}

need ANDROID_HOME
need ANDROID_NDK_HOME
command -v cargo-ndk >/dev/null || fail "no cargo-ndk: run inside 'nix develop .#default'"
[ -x "$HOST_RUBY" ] || fail "no host Ruby at $HOST_RUBY: run 'runtime/ruby-host/build.sh all'"

TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
READELF="$TOOLCHAIN/llvm-readelf"
NM="$TOOLCHAIN/llvm-nm"
STRIPPER="$TOOLCHAIN/llvm-strip"
for tool in "$READELF" "$NM"; do [ -x "$tool" ] || fail "missing NDK tool: $tool"; done

ruby_rbconfig() {
  ls "$ROOT"/runtime/ruby-android/install/"$1"/lib/ruby/3.1.0/*/rbconfig.rb 2>/dev/null | head -1
}

# The libretro entry points the PokeDaisy host resolves with dlsym
# (native-capture/susanoo_host/pk_susanoo.c in its tree); a core missing one is
# refused before anything runs.
VRETRO="retro_api_version retro_get_system_info retro_init retro_deinit retro_run retro_reset"
VRETRO="$VRETRO retro_unload_game retro_set_environment retro_set_video_refresh"
VRETRO="$VRETRO retro_set_audio_sample retro_set_audio_sample_batch retro_set_input_poll"
VRETRO="$VRETRO retro_set_input_state retro_load_game retro_get_system_av_info retro_get_region"
VRETRO="$VRETRO retro_cheat_reset retro_cheat_set retro_serialize_size retro_serialize"
VRETRO="$VRETRO retro_unserialize"
# The optional extension (not libretro): the trusted, app-owned preload and the
# directory the engine keeps its own files in.
VRETRO="$VRETRO susanoo_libretro_api_version susanoo_libretro_set_preload"
VRETRO="$VRETRO susanoo_libretro_set_data_dir"
# The WASM build's optional save-state helpers (0/absent in a native build).
VRETRO="$VRETRO susanoo_libretro_wasm_available susanoo_libretro_state_load_limit"
# The companion channel's C ABI (crates/susanoo-app/include/susanoo_companion.h),
# exported from this library because it is the one the app loads.
VRETRO="$VRETRO susanoo_companion_protocol susanoo_companion_read susanoo_companion_submit"
VRETRO="$VRETRO susanoo_companion_request susanoo_companion_request_result"

profile_flag=()
[ "$PROFILE" = release ] && profile_flag=(--release)

[ "$WASM_RUNTIME" = 1 ] || fail "WASM_RUNTIME=0 is gone: the core runs the game as a WASI module"

feature_flags=(--features wasm-runtime)
# One guest build, then the AOT module of each ABI and the shared stdlib, made by
# the tool every packaging path uses (crates/susanoo-guest/build-artifacts.sh).
export GUEST_ROOT="$ROOT/target/wasm-guest"
export GUEST_OUT="$GUEST_ROOT/out"
artifacts="$("$ROOT/crates/susanoo-guest/build-artifacts.sh" $ABIS)"

while IFS=$'\t' read -r tag abi triple aot stdlib; do
  [ "$tag" = artifact ] || continue
  export SUSANOO_GUEST_AOT="$aot"
  export SUSANOO_GUEST_STDLIB="$stdlib"
  # The guest is this core's only game runtime: both artifacts are embedded
  # byte for byte below, so an empty one is a core that cannot boot a game.
  [ -s "$SUSANOO_GUEST_AOT" ] && [ -s "$SUSANOO_GUEST_STDLIB" ] ||
    fail "no WASI guest artifacts for $abi (see crates/susanoo-guest/build-artifacts.sh)"
  rbconfig="$(ruby_rbconfig "$abi")"
  [ -n "$rbconfig" ] || fail "no Ruby for $abi: run 'ABI=$abi runtime/ruby-android/build.sh all'"
  target_os="$(sed -n 's/^ *CONFIG\["target_os"\] = "\([^"]*\)".*/\1/p' "$rbconfig" | head -1)"
  [ -n "$target_os" ] || fail "cannot read target_os from $rbconfig"
  wrapper="$OUT/ruby-$abi"
  mkdir -p "$OUT"
  printf '#!/bin/sh\nexec "%s" -I "%s" "$@"\n' "$HOST_RUBY" "$(dirname "$rbconfig")" >"$wrapper"
  chmod +x "$wrapper"

  # rb-sys bundles libruby-static.a into its own rlib when it is compiled, so a
  # rebuilt Ruby (runtime/ruby-android/build.sh) is not seen until rb-sys is.
  archive="$ROOT/runtime/ruby-android/install/$abi/lib/libruby-static.a"
  deps="$CARGO_TARGET_DIR/$triple/$PROFILE/deps"
  # The archive is newer than every rb-sys rlib built so far.
  if [ -f "$archive" ] && [ -d "$deps" ] &&
     [ -n "$(find "$deps" -maxdepth 1 -name 'librb_sys-*.rlib' -print -quit)" ] &&
     [ -z "$(find "$deps" -maxdepth 1 -name 'librb_sys-*.rlib' -newer "$archive" -print -quit)" ]; then
    say "Ruby's archive changed: rebuilding rb-sys for $abi"
    rm -rf "$deps"/librb_sys-* "$CARGO_TARGET_DIR/$triple/$PROFILE"/.fingerprint/rb-sys-* \
      "$CARGO_TARGET_DIR/$triple/$PROFILE"/build/rb-sys-*
  fi

  say "libsusanoo_libretro.so ($abi, $PROFILE, api $API)"
  (cd "$ROOT" && \
    RUBY="$wrapper" \
    RBCONFIG_target_os="$target_os" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR" \
    cargo ndk -t "$abi" -P "$API" build -p susanoo-libretro "${profile_flag[@]}" "${feature_flags[@]}")

  built="$CARGO_TARGET_DIR/$triple/$PROFILE/libsusanoo_libretro.so"
  [ -f "$built" ] || fail "cargo produced no $built"
  # This core has one game runtime, the WASI guest (`wasm-runtime` is the only
  # mode), and no code in it reaches the native engine: the linker drops CRuby
  # and the static archive's extension table with it. An artifact that carries
  # the marker therefore has a native runtime back, which this core does not
  # drive — the same guard android/compose/build-apk.sh applies to the release
  # APK, so it cannot regress quietly.
  if grep -aq 'cgi/escape.so' "$built"; then
    fail "$built links the native CRuby; the core runs games in the WASI guest only"
  fi
  # What the core must carry instead is the guest itself, as the bytes this
  # build embedded: this ABI's AOT module and the pinned Ruby standard library
  # (`include_bytes!` in susanoo-app's build.rs, empty when the inputs were not
  # set). Only the data can say so — the release profile has already stripped
  # the symbol table, and a size would not tell the guest from anything else.
  if ! python3 - "$built" "$SUSANOO_GUEST_AOT" "$SUSANOO_GUEST_STDLIB" <<'PY'; then
import sys

library = open(sys.argv[1], "rb").read()
for name, path in (("AOT module", sys.argv[2]), ("stdlib", sys.argv[3])):
    data = open(path, "rb").read()
    if not data or data not in library:
        sys.exit(f"the {name} ({path}) is not embedded in {sys.argv[1]}")
PY
    fail "$abi $built does not embed the WASI guest (AOT $SUSANOO_GUEST_AOT, stdlib $SUSANOO_GUEST_STDLIB)"
  fi
  printf '    %s: guest only; no native CRuby in the library\n' "$abi"
  printf '    %s: WASI guest embedded (AOT %s MiB, stdlib %s MiB)\n' "$abi" \
    "$(( $(stat -c %s "$SUSANOO_GUEST_AOT") / 1048576 ))" \
    "$(( $(stat -c %s "$SUSANOO_GUEST_STDLIB") / 1048576 ))"
  dest="$OUT/$abi"
  mkdir -p "$dest"
  cp "$built" "$dest/libsusanoo_libretro.so"

  # The libretro entry points and the companion ABI: a core is only useful to
  # the app if every one of them is exported by name (not stripped, not LTO'd
  # away, not hidden by the cdylib link).
  exported="$("$NM" -D --defined-only "$dest/libsusanoo_libretro.so" | awk '$2 == "T" { print $3 }')"
  for symbol in $VRETRO; do
    grep -qx "$symbol" <<<"$exported" || fail "$abi libsusanoo_libretro.so does not export $symbol"
  done
  count="$(grep -c '^retro_' <<<"$exported")"
  [ "$count" -ge 24 ] || fail "$abi exports only $count retro_* symbols"

  # Only Android system libraries may be needed: the core is loaded from the
  # app's own native library folder and ships nothing else. No Ruby library is
  # needed: the game's Ruby is inside the embedded guest.
  needed="$("$READELF" -d "$dest/libsusanoo_libretro.so" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')"
  for lib in $needed; do
    case "$lib" in
      libc.so|libm.so|libdl.so|liblog.so|libandroid.so|libaaudio.so|libz.so|libunwindstack.so) ;;
      *) fail "$abi libsusanoo_libretro.so has an unexpected shared dependency: $lib" ;;
    esac
  done

  soname="$("$READELF" -d "$dest/libsusanoo_libretro.so" | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p')"
  printf '    %s: %s; %s retro_* symbols; soname %s\n' \
    "$abi" "$(du -h "$dest/libsusanoo_libretro.so" | cut -f1)" \
    "$count" "${soname:-none}"

  if [ "$STRIP" != 0 ]; then
    chmod u+w "$dest/libsusanoo_libretro.so"
    "$STRIPPER" --strip-unneeded "$dest/libsusanoo_libretro.so"
  fi
done <<<"$artifacts"

say "done: $OUT/<abi>/libsusanoo_libretro.so"
