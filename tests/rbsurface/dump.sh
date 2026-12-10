#!/usr/bin/env bash
# Runs tests/game/rbsurface.rb through the host's start-up and writes the Ruby
# surface dump to the file named on the command line.
#
#   nix develop .#default -c tests/rbsurface/dump.sh before.txt
#
# The Ruby bindings move from C++ to Rust one class at a time; the dump is the
# referee. Capture it before a port and after it: `diff` must be empty. Every
# class name, ancestor, constant, arity, exact error message and Marshal byte
# a script can observe is in it.
#
# Runs headless: the engine needs no window on the host (the host application
# owns one on Android), the game is a folder built here from
# tests/game/rbsurface.rb, and the dump comes back on stdout. No device, no
# launcher, no scanning.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
ROOT="$PWD"
out="${1:?output file}"
# RGSS_VERSION=3 packages the same script as a VX Ace game (RGSS301), whose
# classes differ from XP's; keep one baseline per version.
rgss="${RGSS_VERSION:-1}"

game="${SURFACE_GAME:-/tmp/susanoo-surface/game}"
ruby_bin="$ROOT/runtime/ruby-host/install/bin/ruby"
[[ -x "$ruby_bin" ]] || ruby_bin=ruby
rm -rf "$(dirname "$game")"
mkdir -p "$game/Data" "$game/Audio/BGM" "$game/Audio/BGS" "$game/Audio/ME" \
  "$game/Audio/SE" "$game/Movies" "$game/Graphics/Pictures" "$game/Graphics/Transitions"
if [[ "$rgss" == 3 ]]; then
  library='System\\RGSS301.dll'; scripts='Data\\Scripts.rvdata2'; script_file=Data/Scripts.rvdata2
  { echo '[Game]'; echo "Library=$library"; echo "Scripts=$scripts"
    echo 'Title=Susanoo Surface'; echo 'RTP='; } > "$game/Game.ini"
else
  library='RGSS104E.dll'; scripts='Data\\Scripts.rxdata'; script_file=Data/Scripts.rxdata
  { echo '[Game]'; echo "Library=$library"; echo "Scripts=$scripts"
    echo 'Title=Susanoo Surface'; echo 'RTP1='; } > "$game/Game.ini"
fi
"$ruby_bin" -e 'require "zlib"; code = File.binread(ARGV[0]);
  File.binwrite(ARGV[1], Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]]))' \
  "$ROOT/tests/game/rbsurface.rb" "$game/$script_file"

# A fresh data directory per run: the engine's path cache lives there, and a
# cache left from an earlier run answers for files that have since changed.
XDG="$(mktemp -d)"
trap 'rm -rf "$XDG"' EXIT

# SURFACE_HOST picks the engine: `wasm` (the default) is the shared WASI guest,
# booted through run_guest's `run` form (the libretro core's own bundle and
# session); `native` is the native engine (run_engine), the reference kept for
# comparisons. Both print the same SURFACE lines.
host="${SURFACE_HOST:-wasm}"
case "$host" in
  wasm)
    timeout 600 cargo build -q -p susanoo-app --example run_guest --features wasm-compiler \
      || { echo "dump.sh: cannot build run_guest" >&2; exit 1; }
    aot="${SUSANOO_GUEST_AOT:-$ROOT/target/wasm-guest/out/aot/x86_64-unknown-linux-gnu/susanoo.cwasm}"
    stdlib="${SUSANOO_GUEST_STDLIB:-$ROOT/target/wasm-guest/out/stdlib.tar.gz}"
    [[ -f $aot && -f $stdlib ]] \
      || { echo "dump.sh: no WASI bundle ($aot, $stdlib): crates/susanoo-guest/build-artifacts.sh x86_64-unknown-linux-gnu" >&2; exit 1; }
    engine_cmd=(timeout 180 "$ROOT/target/debug/examples/run_guest" run "$aot" "$stdlib" "$game" "$XDG/data")
    ;;
  native)
    engine_cmd=(timeout 180 cargo run -q -p susanoo-app --example run_engine -- "$game")
    ;;
  *) echo "dump.sh: SURFACE_HOST must be wasm or native, not '$host'" >&2; exit 1 ;;
esac

XDG_DATA_HOME="$XDG" SUSANOO_RENDER="${SUSANOO_RENDER:-shadow}" \
  "${engine_cmd[@]}" >"$out.raw" 2>&1

grep -oE "SURFACE: .*" "$out.raw" | sed 's/\r$//' > "$out"
lines=$(wc -l < "$out")
if ! grep -q "SURFACE: end" "$out"; then
  echo "the dump did not finish ($lines lines): tail of $out.raw" >&2
  tail -20 "$out.raw" >&2
  exit 1
fi
echo "$lines lines -> $out"
