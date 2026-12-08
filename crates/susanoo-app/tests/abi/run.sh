#!/usr/bin/env bash
# Builds libsusanoo (the cdylib) and the C check of the companion channel's header
# against it. Run inside `nix develop .#rust --option builders ''`.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../.." && pwd)"
INCLUDE="$ROOT/crates/susanoo-app/include"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT

cargo build -p susanoo-app --lib --quiet
LIB="$ROOT/target/debug/libsusanoo.so"

# The header and the exported symbols must agree.
for symbol in susanoo_companion_protocol susanoo_companion_read susanoo_companion_context susanoo_companion_submit susanoo_companion_game_publish susanoo_companion_game_take; do
  nm -D --defined-only "$LIB" | grep -q " T $symbol\$" || { echo "missing export: $symbol" >&2; exit 1; }
done

cc -std=c11 -Wall -Wextra -Werror -I "$INCLUDE" "$HERE/companion_abi_test.c" \
  -L "$ROOT/target/debug" -lsusanoo -Wl,-rpath,"$ROOT/target/debug" -o "$OUT/companion_abi_test"
"$OUT/companion_abi_test"
