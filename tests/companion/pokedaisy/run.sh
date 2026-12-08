#!/usr/bin/env bash
# Checks the recommended PokeDaisy preload change (pokedaisy-channel.patch) against Susanoo's channel contract:
# applies the patch to a copy of PokeDaisy's preload, syntax-checks it, runs the stubbed checks in channel and
# legacy modes, and compares the legacy mailbox with the unpatched file's. Nothing in PokeDaisy is touched.
#
#   POKEDAISY_PRELOAD=/path/to/pokedaisy/linux/pc_games/pokedaisy_companion.rb ./run.sh
#
# Exit 0 when all pass; 77 (skipped) when no PokeDaisy checkout is found.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[ -x "$RUBY" ] || RUBY=ruby

SRC="${POKEDAISY_PRELOAD:-$HOME/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb}"
if [ ! -f "$SRC" ]; then
  echo "skipped: no PokeDaisy preload at $SRC (set POKEDAISY_PRELOAD)"
  exit 77
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/orig" "$WORK/patched/linux/pc_games"
cp "$SRC" "$WORK/orig/pokedaisy_companion.rb"
cp "$SRC" "$WORK/patched/linux/pc_games/pokedaisy_companion.rb"

(cd "$WORK/patched" && patch -p1 --no-backup-if-mismatch < "$HERE/pokedaisy-channel.patch" >/dev/null)
PATCHED="$WORK/patched/linux/pc_games/pokedaisy_companion.rb"

"$RUBY" -c "$PATCHED" >/dev/null
"$RUBY" "$HERE/test.rb" "$PATCHED" channel
"$RUBY" "$HERE/test.rb" "$PATCHED" legacy

orig_hash="$("$RUBY" "$HERE/test.rb" "$WORK/orig/pokedaisy_companion.rb" legacy-dump)"
patched_hash="$("$RUBY" "$HERE/test.rb" "$PATCHED" legacy-dump)"
if [ "$orig_hash" != "$patched_hash" ]; then
  echo "FAIL: the legacy mailbox differs from the unpatched preload" >&2
  exit 1
fi
echo "ok   the legacy mailbox is byte-identical to the unpatched preload ($orig_hash)"
