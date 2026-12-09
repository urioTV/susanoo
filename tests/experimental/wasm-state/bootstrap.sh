#!/usr/bin/env bash
# Shared bootstrap for the wasm-state spikes: Node, the pinned upstream
# ruby.wasm build and the JS glue. Everything lands in $SPIKE_ROOT (default
# /tmp/susanoo-wasm-state) and nothing is written into the repository.
#
# Sourced by run.sh (the state probe) and run-frames.sh (the frame-yield probe).
# Both share one cache, so the download happens once.

SPIKE_ROOT=${SPIKE_ROOT:-/tmp/susanoo-wasm-state}
SPIKE_PKG_DIR="$SPIKE_ROOT/pkg"
SPIKE_APP_DIR="$SPIKE_ROOT/app"
SPIKE_FIXTURES=${SPIKE_FIXTURES:-$SPIKE_ROOT/fixtures}
RUBY_PKG=@ruby/3.4-wasm-wasi
RUBY_VER=2.10.1
GLUE_PKG=@ruby/wasm-wasi@${RUBY_VER}
WASI_PKG=@bjorn3/browser_wasi_shim@0.4.2

# Node is only in the devshells; borrow it from nixpkgs when it is missing.
spike_require_node() {
  if ! command -v node >/dev/null 2>&1; then
    exec nix shell nixpkgs#nodejs --option builders '' --command "$0" "$@"
  fi
}

spike_prepare_runtime() {
  mkdir -p "$SPIKE_PKG_DIR" "$SPIKE_APP_DIR" "$SPIKE_ROOT/out"

  if [ ! -f "$SPIKE_ROOT/ruby+stdlib.wasm" ]; then
    echo "[run] fetching ${RUBY_PKG}@${RUBY_VER} (about 30 MB) into $SPIKE_PKG_DIR"
    (
      cd "$SPIKE_PKG_DIR" &&
        npm pack --silent "${RUBY_PKG}@${RUBY_VER}" >/dev/null &&
        tar xzf "ruby-3.4-wasm-wasi-${RUBY_VER}.tgz" &&
        cp package/dist/ruby+stdlib.wasm "$SPIKE_ROOT/ruby+stdlib.wasm"
    )
  fi

  if [ ! -d "$SPIKE_APP_DIR/node_modules/@ruby/wasm-wasi" ]; then
    echo "[run] installing the JS glue (${GLUE_PKG}) into $SPIKE_APP_DIR"
    (
      cd "$SPIKE_APP_DIR" &&
        printf '{"type":"module"}\n' >package.json &&
        npm install --silent --no-audit --no-fund "$GLUE_PKG" "$WASI_PKG" >/dev/null
    )
  fi

  export RUBY_WASM="$SPIKE_ROOT/ruby+stdlib.wasm"
}
