#!/usr/bin/env bash
# Builds the Compose application APK with the real engine and, with --install,
# puts it on the emulator.
#
#   nix develop .#default -c ./android/compose/build-apk.sh                    # both ABIs, release, WASI guest
#   nix develop .#default -c ./android/compose/build-apk.sh --install          # ... install on emulator
#   ABIS=x86_64 PROFILE=debug ./android/compose/build-apk.sh --install         # emulator fast path
#   ABIS=arm64-v8a ./android/compose/build-apk.sh                              # phones only
#   WASM=0 PROFILE=debug ABIS=x86_64 ./android/compose/build-apk.sh            # native comparison build
#
# This is the regular build entrypoint for the Compose app: Ruby (the mkxp-z
# fork) for the target ABI, the Rust engine as libsusanoo.so, and Gradle for the
# Kotlin/Compose shell.
#
# What is packed for the engine: lib/<abi>/libsusanoo.so (including the WASI
# guest, the Ruby VM the guest itself carries, the default SoundFont and the
# EngineBridge JNI symbols), the SoundFont licence, and the Kotlin/Compose
# classes. No javac/d8/aapt2 step of our own: Gradle packages it.
#
# The application runs games in the WASI guest: every packaged library embeds
# the guest's AOT module and Ruby archive, and a release build refuses to start
# a game in the native engine at all (crates/susanoo-app/src/engine_jni/
# backend.rs). WASM=0 + PROFILE=debug is the development comparison build: it
# embeds no guest and runs the native engine only when the run asks for it.
#
# Environment (all read, none guessed):
#   ABIS            ABIs to pack, default "x86_64 arm64-v8a" (production);
#                   android/dev/install.sh passes x86_64 for the emulator
#   PROFILE         release (default) or debug
#   API             Android API level for the native build (28)
#   SERIAL          emulator for --install (emulator-5554; only emulator-* is allowed)
#   STRIP           STRIP=0 keeps the native symbols
#   WASM            WASM=1 (default): also builds the WASI guest
#                   (crates/susanoo-guest/build-artifacts.sh), embeds its AOT
#                   module and the Ruby archive into each libsusanoo.so
#                   (feature `wasm-host`, build.rs), and checks that the
#                   library carries them. The standard APK is a WASI host.
#                   WASM=0 is the development comparison build and is refused
#                   unless PROFILE=debug: it embeds no guest, runs the native
#                   engine only when debug.susanoo.backend=native asks for it,
#                   and cannot be packaged as a release.
#                   GUEST_ROOT (default target/wasm-guest) holds the guest build.
#   BUILD_RUBY      BUILD_RUBY=0 refuses to build a missing Ruby instead of building it
#   CARGO_TARGET_DIR  cargo's target directory (default: android/compose/out/target)
#   SIGNING         debug (default): a debuggable APK signed with the project's
#                   debug key, which every test script expects; release: Gradle's
#                   release build, not debuggable, signed with the key in
#                   SUSANOO_RELEASE_KEYSTORE (+ _STORE_PASSWORD, _KEY_ALIAS,
#                   _KEY_PASSWORD). The CI release job is the one user.
#   VERSION_NAME, VERSION_CODE   override the app's version (CI passes the tag)
#   SYMBOLS_DIR     keep a copy of every native library before stripping, as
#                   SYMBOLS_DIR/<abi>/*.so
#
# Diagnostics are part of the contract: every prerequisite is printed with its
# version, and a missing one fails with the command that provides it — never a
# silent fall back to the engine-less smoke APK. The packed APK is checked for
# the engine library and the JNI surface symbols before it is handed out.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="$ROOT/android/compose"
OUT="$PROJECT/out"
KEYSTORE="$ROOT/android/debug.keystore"
API="${API:-28}"
ABIS="${ABIS:-x86_64 arm64-v8a}"
PROFILE="${PROFILE:-release}"
SERIAL="${SERIAL:-emulator-5554}"
STRIP="${STRIP:-1}"
BUILD_RUBY="${BUILD_RUBY:-1}"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$OUT/target}"
SIGNING="${SIGNING:-debug}"
WASM="${WASM:-1}"
case "$WASM" in
  0 | 1) ;;
  *)
    echo "WASM=$WASM: use 0 or 1" >&2
    exit 2
    ;;
esac
# The native engine is a development comparison, never a packaged fallback.
if [ "$WASM" = 0 ] && [ "$PROFILE" != debug ]; then
  echo "WASM=0 is the development comparison build: use PROFILE=debug (the standard APK embeds the WASI guest, WASM=1)" >&2
  exit 2
fi
case "$SIGNING" in
  debug | release) ;;
  *)
    echo "SIGNING=$SIGNING: use debug or release" >&2
    exit 2
    ;;
esac
BUILD_TOOLS="$ANDROID_HOME/build-tools/35.0.0"
APK="$OUT/susanoo-compose.apk"
MODE="build"
case "${1:-}" in
  "") ;;
  --install) MODE="install" ;;
  *)
    echo "usage: $0 [--install]" >&2
    exit 2
    ;;
esac

say() { printf '==> %s\n' "$*"; }
fail() {
  printf 'build-apk: %s\n' "$*" >&2
  exit 1
}

# --- prerequisites -----------------------------------------------------------

: "${ANDROID_HOME:?run inside 'nix develop .#default' (or the android devshell)}"
: "${ANDROID_NDK_HOME:?run inside 'nix develop .#default'}"
: "${JAVA_HOME:?run inside 'nix develop .#default'}"
[ -x "$BUILD_TOOLS/aapt2" ] || fail "no build-tools 35.0.0 at $BUILD_TOOLS (run in 'nix develop .#default')"
[ -x "$BUILD_TOOLS/apksigner" ] || fail "no apksigner in $BUILD_TOOLS"
command -v gradle >/dev/null || fail "no gradle in PATH: run inside 'nix develop .#default'"
command -v cargo >/dev/null || fail "no cargo in PATH: run inside 'nix develop .#default'"
command -v cargo-ndk >/dev/null || fail "no cargo-ndk in PATH: run inside 'nix develop .#default'"
: "${SUSANOO_SOUNDFONT:?run inside 'nix develop .#default' (or set SUSANOO_SOUNDFONT to a .sf2)}"
[ -f "$SUSANOO_SOUNDFONT" ] || fail "no SoundFont at: $SUSANOO_SOUNDFONT"
SOUNDFONT_LICENCE="$ROOT/crates/susanoo-app/assets/soundfonts/LICENSE-GeneralUser-GS.txt"
[ -f "$SOUNDFONT_LICENCE" ] || fail "missing SoundFont licence: $SOUNDFONT_LICENCE"

say "toolchain"
printf '    gradle   %s\n' "$(gradle --version 2>/dev/null | sed -n 's/^Gradle //p' | head -1)"
printf '    jdk      %s\n' "$("$JAVA_HOME/bin/java" -version 2>&1 | head -1)"
printf '    ndk      %s\n' "${ANDROID_NDK_HOME##*/}"
printf '    cargo    %s\n' "$(cargo ndk --version 2>/dev/null | head -1)"
printf '    sdk      %s (build-tools 35.0.0, platform 35)\n' "${ANDROID_HOME##*/}"
printf '    profile  %s, abis: %s, api %s\n' "$PROFILE" "$ABIS" "$API"

# --- Ruby (host + target) ----------------------------------------------------

HOST_RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
if [ ! -x "$HOST_RUBY" ]; then
  [ "$BUILD_RUBY" = 1 ] ||
    fail "no host Ruby at $HOST_RUBY: run 'runtime/ruby-host/build.sh all' (or BUILD_RUBY=1)"
  say "host Ruby missing: runtime/ruby-host/build.sh all"
  (cd "$ROOT" && ./runtime/ruby-host/build.sh all)
fi
printf '    host ruby %s\n' "$("$HOST_RUBY" --version)"

ruby_rbconfig() {
  ls "$ROOT"/runtime/ruby-android/install/"$1"/lib/ruby/3.1.0/*/rbconfig.rb 2>/dev/null | head -1
}

for abi in $ABIS; do
  if [ -z "$(ruby_rbconfig "$abi")" ] ||
    [ ! -f "$ROOT/runtime/ruby-android/install/$abi/lib/libruby-static.a" ]; then
    [ "$BUILD_RUBY" = 1 ] ||
      fail "no Ruby for $abi: run 'ABI=$abi runtime/ruby-android/build.sh all' (or BUILD_RUBY=1)"
    say "Ruby for $abi missing: ABI=$abi runtime/ruby-android/build.sh all"
    (cd "$ROOT" && ABI="$abi" ./runtime/ruby-android/build.sh all)
  fi
done

# The target's own rbconfig is the source of truth for the cross build: rb-sys
# reads it through the RUBY wrapper, and its cross-compilation decision needs
# the target_os to be the *target's*, not the host's. The wrapper alone answers
# RbConfig from the target directory; RBCONFIG_target_os states it explicitly.
ruby_target_os() {
  local rbconfig="$1"
  sed -n 's/^ *CONFIG\["target_os"\] = "\([^"]*\)".*/\1/p' "$rbconfig" | head -1
}

for abi in $ABIS; do
  rbconfig="$(ruby_rbconfig "$abi")"
  target_os="$(ruby_target_os "$rbconfig")"
  [ -n "$target_os" ] || fail "cannot read target_os from $rbconfig"
  printf '    ruby %s: %s (target_os %s)\n' "$abi" "$("$HOST_RUBY" --version | cut -d' ' -f1-2)" "$target_os"
done

# --- WASI guest (WASM=1) -----------------------------------------------------

# One guest build for every ABI; each ABI gets its own AOT module and the stdlib
# is shared. The tool prints tagged lines on stdout: artifact<TAB>abi<TAB>triple
# <TAB>aot<TAB>stdlib (crates/susanoo-guest/build-artifacts.sh).
wasm_artifacts=""
if [ "$WASM" = 1 ]; then
  say "WASI guest (WASM=1): $ABIS"
  export GUEST_ROOT="${GUEST_ROOT:-$ROOT/target/wasm-guest}"
  export GUEST_OUT="${GUEST_OUT:-$GUEST_ROOT/out}"
  wasm_artifacts="$("$ROOT/crates/susanoo-guest/build-artifacts.sh" $ABIS)"
fi

# --- native build ------------------------------------------------------------

rust_triple() {
  case "$1" in
    arm64-v8a) echo aarch64-linux-android ;;
    x86_64) echo x86_64-linux-android ;;
    *) fail "unsupported ABI: $1 (supported: arm64-v8a x86_64)" ;;
  esac
}

rm -rf "$OUT/lib" "$OUT/assets"
mkdir -p "$OUT/lib" "$OUT/assets/soundfonts"
cp "$SOUNDFONT_LICENCE" "$OUT/assets/soundfonts/"

READELF="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf"
NM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm"
STRIPPER="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip"
for tool in "$READELF" "$NM"; do [ -x "$tool" ] || fail "missing NDK tool: $tool"; done

profile_flag=()
[ "$PROFILE" = release ] && profile_flag=(--release)
# With SYMBOLS_DIR the engine keeps its symbols and line tables (the release
# profile strips them); the copy packed into the APK is stripped below either way.
if [ -n "${SYMBOLS_DIR:-}" ]; then
  export CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
fi

for abi in $ABIS; do
  triple="$(rust_triple "$abi")"
  rbconfig="$(ruby_rbconfig "$abi")"
  target_os="$(ruby_target_os "$rbconfig")"
  wrapper="$OUT/ruby-$abi"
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

  # WASM=1: the guest's AOT module and stdlib for this ABI are embedded by
  # susanoo-app's build.rs (the `wasm-host` feature); WASM=0 changes nothing.
  wasm_flag=()
  wasm_env=()
  aot=""
  stdlib=""
  if [ "$WASM" = 1 ]; then
    IFS=$'\t' read -r _ _ _ aot stdlib < <(awk -F'\t' -v abi="$abi" '$1 == "artifact" && $2 == abi' <<<"$wasm_artifacts")
    [ -s "$aot" ] && [ -s "$stdlib" ] || fail "no WASI guest artifacts for $abi (see build-artifacts.sh)"
    wasm_flag=(--features wasm-host)
    wasm_env=("SUSANOO_GUEST_AOT=$aot" "SUSANOO_GUEST_STDLIB=$stdlib")
  fi
  say "engine ($abi, $PROFILE${wasm_flag:+, WASI guest})"
  (cd "$ROOT" && \
    env ${wasm_env[@]+"${wasm_env[@]}"} \
    RUBY="$wrapper" \
    RBCONFIG_target_os="$target_os" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR" \
    cargo ndk -t "$abi" -P "$API" build -p susanoo-app "${profile_flag[@]}" ${wasm_flag[@]+"${wasm_flag[@]}"})

  built="$CARGO_TARGET_DIR/$triple/$PROFILE/libsusanoo.so"
  [ -f "$built" ] || fail "cargo produced no $built"
  # The native engine needs mkxp-z's statically linked Ruby (its encodings and
  # extensions); a build that can run it must carry them. The standard release
  # APK runs the WASI guest and has no native engine: the linker drops CRuby
  # with the unreachable engine, and shipping it again would mean a native game
  # runtime came back. Both directions are checked, so neither can regress
  # quietly.
  if [ "$WASM" = 1 ] && [ "$PROFILE" = release ]; then
    if grep -aq 'cgi/escape.so' "$built"; then
      fail "$built carries the native CRuby; a release APK runs games in the WASI guest only (engine_jni/backend.rs)"
    fi
    printf '    %s: guest only; no native engine or CRuby in the library\n' "$abi"
  elif grep -aq 'cgi/escape.so' "$built"; then
    printf '    %s: native engine linked (CRuby extensions inside)\n' "$abi"
  else
    fail "$built has no statically linked Ruby extensions: run runtime/ruby-android/build.sh static"
  fi
  dest="$OUT/lib/$abi"
  mkdir -p "$dest"
  cp "$built" "$dest/libsusanoo.so"

  # An embedding app must not have to ship another native library. Only
  # public Android system libraries may appear in the engine's DT_NEEDED.
  needed="$("$READELF" -d "$dest/libsusanoo.so" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')"
  for lib in $needed; do
    case "$lib" in
      libc.so|libm.so|libdl.so|liblog.so|libandroid.so|libaaudio.so|libz.so) ;;
      *) fail "$abi libsusanoo.so has an unexpected shared dependency: $lib" ;;
    esac
  done
  if [ "$WASM" = 1 ]; then
    # The guest is embedded bytes, not a file the app reads: its AOT module and
    # stdlib must both be inside the library, byte for byte.
    if ! python3 - "$dest/libsusanoo.so" "$aot" "$stdlib" <<'PY'; then
import sys

library = open(sys.argv[1], "rb").read()
for name, path in (("AOT module", sys.argv[2]), ("stdlib", sys.argv[3])):
    data = open(path, "rb").read()
    if not data or data not in library:
        sys.exit(f"the {name} is not embedded in {sys.argv[1]}")
PY
      fail "$dest/libsusanoo.so does not embed the WASI guest (was the wasm-host feature built?)"
    fi
    printf '    %s: WASI guest embedded (AOT %s MiB, stdlib %s MiB)\n' "$abi" \
      "$(( $(stat -c %s "$aot") / 1048576 ))" "$(( $(stat -c %s "$stdlib") / 1048576 ))"
  fi
  if [ -n "${SYMBOLS_DIR:-}" ]; then
    mkdir -p "$SYMBOLS_DIR/$abi"
    cp "$dest/libsusanoo.so" "$SYMBOLS_DIR/$abi/"
  fi
  if [ "$STRIP" != 0 ]; then
    chmod u+w "$dest/libsusanoo.so"
    "$STRIPPER" --strip-unneeded "$dest/libsusanoo.so"
  fi
  # The JNI entry points are what make this APK the engine's APK and not the
  # engine-less smoke one: refuse to package a library without them. The names
  # are half the ABI; the parameter types are frozen by EngineBridgeAbiTest.
  jni_class="Java_dev_susanoo_app_engine_EngineBridge"
  symbols="$("$NM" -D --defined-only "$dest/libsusanoo.so")"
  for symbol in nativeCreate nativeStart nativeStop nativeDestroy nativePause nativeResume \
    nativeFocus nativeResize nativeSurface nativeSurfaceGone nativeSetGamePaused \
    nativeSetSpeed nativeKey nativeText nativeTouch nativeBack nativePadButton nativePadAxis \
    nativeScancode nativeGameDataDir nativePadAdded nativePadRemoved nativeState nativeStage \
    nativeStageText nativeExitCode nativeTakeError nativeFirstFramePresented nativePollIme \
    nativePollKeepScreenOn nativePollFullscreen nativePollCompanion nativeMessageDismissed; do
    grep -q " ${jni_class}_${symbol}$" <<<"$symbols" ||
      fail "$dest/libsusanoo.so does not export ${jni_class}_${symbol}"
  done
  printf '    %s: %s EngineBridge JNI symbols\n' "$abi" "$(grep -c " ${jni_class}_" <<<"$symbols")"
  printf '    %s: %s libraries, %s\n' "$abi" "$(ls "$dest" | wc -l)" "$(du -sh "$dest" | cut -f1)"
done

# --- package -----------------------------------------------------------------

# The project's debug key, created exactly as build-smoke.sh creates it (a
# fresh checkout, such as CI's, has none; Gradle's configuration needs it).
if [ ! -f "$KEYSTORE" ]; then
  say "creating the project debug keystore"
  keytool -genkeypair -v -keystore "$KEYSTORE" \
    -storepass android -keypass android -alias androiddebugkey \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
fi

if [ "$SIGNING" = release ]; then
  : "${SUSANOO_RELEASE_KEYSTORE:?SIGNING=release needs SUSANOO_RELEASE_KEYSTORE}"
  [ -f "$SUSANOO_RELEASE_KEYSTORE" ] || fail "no release keystore at $SUSANOO_RELEASE_KEYSTORE"
  : "${SUSANOO_RELEASE_STORE_PASSWORD:?SIGNING=release needs SUSANOO_RELEASE_STORE_PASSWORD}"
  : "${SUSANOO_RELEASE_KEY_ALIAS:?SIGNING=release needs SUSANOO_RELEASE_KEY_ALIAS}"
  : "${SUSANOO_RELEASE_KEY_PASSWORD:?SIGNING=release needs SUSANOO_RELEASE_KEY_PASSWORD}"
  variant=release
else
  variant=debug
fi
version_args=()
[ -n "${VERSION_NAME:-}" ] && version_args+=("-Psusanoo.versionName=$VERSION_NAME")
[ -n "${VERSION_CODE:-}" ] && version_args+=("-Psusanoo.versionCode=$VERSION_CODE")

say "gradle assemble${variant^} (jniLibs from $OUT/lib)"
(cd "$ROOT" && gradle --project-dir "$PROJECT" --no-daemon --console=plain \
  -Psusanoo.jniLibsDir="$OUT/lib" \
  -Psusanoo.assetsDir="$OUT/assets" \
  "${version_args[@]}" \
  ":app:assemble${variant^}")

BUILT_APK="$PROJECT/app/build/outputs/apk/$variant/app-$variant.apk"
[ -f "$BUILT_APK" ] || fail "Gradle produced no $BUILT_APK"
cp "$BUILT_APK" "$APK"

# --- verify ------------------------------------------------------------------

say "verifying $APK"
"$BUILD_TOOLS/apksigner" verify --print-certs "$APK" >"$OUT/certs.txt" ||
  fail "the APK's signature does not verify"
signer="$(sed -n 's/.*SHA-256 digest: //p' "$OUT/certs.txt" | head -1 | tr -d ':A-F' | tr 'a-f' 'A-F')"
if [ "$SIGNING" = release ]; then
  expected="$(keytool -list -v -keystore "$SUSANOO_RELEASE_KEYSTORE" -storepass "$SUSANOO_RELEASE_STORE_PASSWORD" \
    -alias "$SUSANOO_RELEASE_KEY_ALIAS" 2>/dev/null | sed -n 's/.*SHA256: //p' | tr -d ':' | tr 'a-f' 'A-F')"
  [ "$signer" = "$expected" ] || fail "signer $signer is not the release key's ($expected)"
  printf '    signed by the release key (%s)\n' "${signer:0:16}"
else
  expected="$(keytool -list -v -keystore "$KEYSTORE" -storepass android -alias androiddebugkey 2>/dev/null |
    sed -n 's/.*SHA256: //p' | tr -d ':' | tr 'a-f' 'A-F')"
  [ "$signer" = "$expected" ] || fail "signer $signer is not android/debug.keystore's ($expected)"
  printf '    signed by android/debug.keystore (%s)\n' "${signer:0:16}"
fi

badging="$("$BUILD_TOOLS/aapt2" dump badging "$APK")"
echo "$badging" >"$OUT/badging.txt"
echo "$badging" | sed -n '1p'
grep -q "^package: name='dev.susanoo.app'" <<<"$badging" || fail "the APK is not dev.susanoo.app"
grep -q "launchable-activity: name='dev.susanoo.app.launcher.LauncherActivity'" <<<"$badging" ||
  fail "the launcher icon is not the Compose launcher"

libs="$(python3 -c '
import sys, zipfile

names = zipfile.ZipFile(sys.argv[1]).namelist()
print("\n".join(sorted(n for n in names if n.startswith("lib/"))))
' "$APK")"
for abi in $ABIS; do
  grep -q "^lib/$abi/libsusanoo.so$" <<<"$libs" || fail "the APK has no lib/$abi/libsusanoo.so"
done
if grep -Eq '^lib/[^/]+/(libruby[^/]*\.so[^/]*|libc\+\+_shared\.so)$' <<<"$libs"; then
  fail "the APK contains an unexpected companion library for the engine"
fi
assets="$(python3 -c '
import sys, zipfile

print("\n".join(zipfile.ZipFile(sys.argv[1]).namelist()))
' "$APK")"
grep -Fxq 'assets/soundfonts/LICENSE-GeneralUser-GS.txt' <<<"$assets" ||
  fail "the APK has no SoundFont licence"
if grep -Fxq 'assets/soundfonts/GeneralUser-GS.sf2' <<<"$assets"; then
  fail "the SoundFont is embedded in the engine; do not package a separate asset"
fi
echo "    native: $(tr '\n' ' ' <<<"$libs")"
printf '    sha256 %s\n' "$(sha256sum "$APK" | cut -d' ' -f1)"

if [ "$MODE" = build ]; then
  say "$APK"
  exit 0
fi

# --- install -----------------------------------------------------------------

case "$SERIAL" in
  emulator-*) ;;
  *) fail "SERIAL=$SERIAL is not an emulator; this build is only installed on emulator-5554" ;;
esac
adb -s "$SERIAL" get-state >/dev/null 2>&1 || fail "$SERIAL is not available: start it with android/emulator.sh start"

say "install on $SERIAL"
adb -s "$SERIAL" install -r -t "$APK" || fail "install failed (a different signing key? see docs/android.md)"
# The library reads shared storage; this is what ALLOW ACCESS grants.
adb -s "$SERIAL" shell appops set --uid dev.susanoo.app MANAGE_EXTERNAL_STORAGE allow >/dev/null 2>&1 || true
say "installed: $(adb -s "$SERIAL" shell dumpsys package dev.susanoo.app | grep -m1 versionCode | tr -d '\r')"
