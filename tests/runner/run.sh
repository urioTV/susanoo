#!/usr/bin/env bash
# Runs one script-runner fixture through the host's start-up and writes its
# RUNNER dump to the file named on the command line.
#
#   nix develop .#default --option builders '' -c tests/runner/run.sh order /tmp/order.txt
#
# The runner (crates/susanoo-ruby/src/runner.rs: Scripts.rxdata, the
# preload/postload/custom scripts, the Reset loop, the backtrace) was the C++
# binding/ruby-bootstrap.cpp's; the dumps in baseline/ were taken from it, and
# the Rust runner must leave the diff empty.
#
# What the run may use:
#   - its own `mktemp -d` directory, which holds the fixture game, the engine's
#     data directory and the raw log; it is removed on exit. No other path is
#     created or deleted, and no game folder is ever passed in: a game folder is
#     always built here, because `run.sh` has no business deleting one.
#   - no window at all: the engine is headless on the host (the host application
#     owns the window on Android), so a run needs no display server.
#
# Exit status: the engine's own, and non-zero for every other failure: a missing
# case, a fixture that does not build, a run that times out (unless the case
# declares `# expect-hang:`), a sentinel the run never reached. Nothing here
# succeeds because a failure was expected.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
ROOT="$PWD"
name="${1:?case name}"
out="${2:?output file}"

die() { echo "run.sh: $*" >&2; exit 1; }

case_file="$ROOT/tests/runner/cases/$name.rb"
[[ -f $case_file ]] || die "no case at $case_file"
ruby_bin="$ROOT/runtime/ruby-host/install/bin/ruby"
[[ -x $ruby_bin ]] || ruby_bin=ruby
command -v "$ruby_bin" >/dev/null || die "no ruby to build the fixture with"

# The case's own declarations, read before anything runs so that a broken case
# file fails before an engine is started.
sentinel="$(sed -n 's/^# sentinel: //p' "$case_file" | head -1)"
hang="$(sed -n 's/^# expect-hang: //p' "$case_file" | head -1)"
# `# wasm-error: <message>`: a section raises. The native run shows the box and
# exits 0; the WASI guest hands the exception to its stepping host (Game::step,
# which owns the UI and the exit status), so that run must end with status 1 and
# the guest's own `Error: guest step: the script runner: <message>` line. The
# dump is checked against the baseline either way.
wasm_error="$(sed -n 's/^# wasm-error: //p' "$case_file" | head -1)"
limit="${RUNNER_TIMEOUT:-30}"
[[ -n $hang ]] && limit="${RUNNER_TIMEOUT:-10}"

work="$(mktemp -d "${TMPDIR:-/tmp}/susanoo-runner.XXXXXX")" || die "mktemp failed"
engine_pid=
watcher=
cleanup() {
  [[ -n $engine_pid ]] && kill -KILL "$engine_pid" 2>/dev/null
  [[ -n $watcher ]] && kill "$watcher" 2>/dev/null
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

game="$work/game"
mkdir -p "$game/Data" "$game/Audio/BGM" "$game/Audio/BGS" "$game/Audio/ME" \
  "$game/Audio/SE" "$game/Movies" "$game/Graphics/Pictures" \
  "$game/Graphics/Transitions" || die "cannot build the fixture folder"
printf '%s\n' '[Game]' 'Library=RGSS104E.dll' 'Scripts=Data\Scripts.rxdata' \
  "Title=Susanoo Runner $name" 'RTP1=' > "$game/Game.ini" || die "cannot write Game.ini"
"$ruby_bin" "$ROOT/tests/runner/make.rb" "$case_file" "$game" \
  || die "cannot build the fixture for $name"

# A fresh data directory per run: the engine reads <data dir>/mkxp.json, and a
# cache left from an earlier run answers for files that have since changed.
export XDG_DATA_HOME="$work/data"
mkdir -p "$XDG_DATA_HOME"

# RUNNER_HOST picks the engine that runs the fixture: `wasm` (the default) is
# the shared WASI guest, booted the way the libretro core boots it
# (run_guest's `run` form: Artifact, EngineConfig, Session); `native` is the
# native engine (run_engine), kept as the reference for comparisons.
host="${RUNNER_HOST:-wasm}"
case "$host" in
  wasm)
    example="$ROOT/target/debug/examples/run_guest"
    [[ -x $example ]] || die "no $example: cargo build -p susanoo-app --example run_guest --features wasm-compiler"
    aot="${SUSANOO_GUEST_AOT:-$ROOT/target/wasm-guest/out/aot/x86_64-unknown-linux-gnu/susanoo.cwasm}"
    stdlib="${SUSANOO_GUEST_STDLIB:-$ROOT/target/wasm-guest/out/stdlib.tar.gz}"
    [[ -f $aot && -f $stdlib ]] \
      || die "no WASI bundle ($aot, $stdlib): crates/susanoo-guest/build-artifacts.sh x86_64-unknown-linux-gnu"
    marker="guest exited with status 0"
    ;;
  native)
    example="$ROOT/target/debug/examples/run_engine"
    [[ -x $example ]] || die "no $example: cargo build -p susanoo-app --example run_engine"
    marker="engine exited with status 0"
    ;;
  *) die "RUNNER_HOST must be wasm or native, not '$host'" ;;
esac

# `run_engine` returns SUCCESS whatever the engine's status, so the status is
# read from its own line in the log as well as from this process.
#
# The limit is our own: a watcher kills the engine, so that the run is bounded
# without relying on the engine listening to SIGTERM (it does not - the Ruby
# thread blocks signals, so `timeout` alone needs SIGKILL anyway). The marker
# file says the death was ours, not the engine's.
raw="$work/raw.log"
timed_out="$work/timed-out"
engine_pid=
watcher=
# The renderer's shadow device is what a Bitmap's pixels need (bitmap_host's
# GPU work there), so the Vulkan loader must find the host's driver, as
# `rs-test-gpu` does. The validation layer is off for the run: the one in this
# devshell (vulkan-validation-layers 1.4.363) crashes while it parses the bitmap
# blend pipeline's SPIR-V, which is the layer's bug and not something a runner
# case tests. A caller can still turn it back on with WGPU_VALIDATION=1.
if [[ $host == wasm ]]; then
  engine_cmd=("$example" run "$aot" "$stdlib" "$game" "$XDG_DATA_HOME")
else
  engine_cmd=("$example" "$game")
fi
SUSANOO_RENDER="${SUSANOO_RENDER:-shadow}" \
  LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}/run/opengl-driver/lib" \
  WGPU_VALIDATION="${WGPU_VALIDATION:-0}" \
  "${engine_cmd[@]}" >"$raw" 2>&1 &
engine_pid=$!
( sleep "$limit"; : >"$timed_out"; kill -KILL "$engine_pid" 2>/dev/null ) &
watcher=$!
status=0
wait "$engine_pid" 2>/dev/null || status=$?
engine_pid=
kill "$watcher" 2>/dev/null
wait "$watcher" 2>/dev/null

if [[ -n ${RUNNER_KEEP_RAW:-} ]]; then cp "$raw" "$out.raw"; fi

# What comes back: the fixture's own lines, the backtrace line the runner prints
# with Debug() when a section raises, and the beginning of the message it puts in
# the box (whose text is cut at 31 bytes, MkxpzEvent::text being char[32]).
# The backtrace line is quoted `name' by Ruby 3.1 (the native engine) and 'name'
# by Ruby 3.4 (the WASI guest): both are the Debug() line, and both are kept.
grep -oE "RUNNER: .*|Script '[^']*' line [0-9]+.*|^[^ ].*:[0-9]+:in [\`'].*|^[[:space:]]+from .*" "$raw" \
  | sed -e 's/\r$//' -e 's/[[:space:]]*$//' > "$out"
dumped=$?

# The engine hangs when it has to show a message box: EventThread::showMessageBox
# waits on msgBoxDone, which nothing sets. A case that expects that declares it;
# every other run must end on its own, and a timeout is a failure, not a result.
if [[ $host == wasm && -n $wasm_error ]]; then
  [[ -e $timed_out ]] && die "$name did not finish within ${limit}s (see $raw)"
  [[ $status -ne 0 ]] \
    || die "$name: expected the guest to end with its script error, it exited with 0"
  grep -qxF "Error: guest step: the script runner: $wasm_error" "$raw" \
    || { echo "run.sh: $name: the guest did not report '$wasm_error'; tail of the log:" >&2
         tail -25 "$raw" >&2; exit 1; }
elif [[ -n $hang ]]; then
  [[ -e $timed_out ]] \
    || die "$name: expected the run to end in the message box, it exited with $status instead (see $raw)"
else
  if [[ -e $timed_out ]]; then
    echo "run.sh: $name did not finish within ${limit}s; tail of the log:" >&2
    tail -25 "$raw" >&2
    exit 1
  fi
  if [[ $status -ne 0 ]]; then
    echo "run.sh: $name exited with $status; tail of the log:" >&2
    tail -25 "$raw" >&2
    exit 1
  fi
  grep -qx "$marker" "$raw" \
    || { echo "run.sh: $name: the engine did not exit cleanly ($marker); tail of the log:" >&2
         tail -25 "$raw" >&2; exit 1; }
fi

(( dumped == 0 )) || { echo "run.sh: $name wrote no dump lines" >&2; exit 1; }

if [[ -n $sentinel ]]; then
  if ! grep -qxF "$sentinel" "$out"; then
    echo "run.sh: $name did not reach '$sentinel' ($(wc -l < "$out") lines); tail of the log:" >&2
    tail -25 "$raw" >&2
    exit 1
  fi
fi

echo "$(wc -l < "$out") lines -> $out"
