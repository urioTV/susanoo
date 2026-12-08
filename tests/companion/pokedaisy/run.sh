#!/usr/bin/env bash
# Checks the recommended PokeDaisy preload change (pokedaisy-channel.patch) against Susanoo's channel contract. Applies the
# patch to a copy of PokeDaisy's preload (nothing in PokeDaisy is touched), then:
#   - syntax-checks it and runs the stubbed checks in channel and legacy modes (test.rb);
#   - checks the legacy mailbox is byte-identical to the unpatched file's;
#   - drives each supported engine variant (variants.rb: generic, reborn, classic) through the real battle hook, menu
#     wrappers and snapshot code, and compares the fight menu's snapshot with the committed fixture.
#
#   POKEDAISY_PRELOAD=/path/to/pokedaisy/linux/pc_games/pokedaisy_companion.rb ./run.sh
#   UPDATE=1 ./run.sh      regenerates fixtures/ (review the diff before committing)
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
mkdir -p "$WORK/orig" "$WORK/patched/linux/pc_games" "$WORK/fixtures"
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

for variant in generic reborn classic; do
  "$RUBY" "$HERE/variants.rb" "$PATCHED" "$variant" "$WORK/fixtures/$variant.json"
  if [ -n "${UPDATE:-}" ]; then
    mkdir -p "$HERE/fixtures"
    cp "$WORK/fixtures/$variant.json" "$HERE/fixtures/$variant.json"
    echo "updated fixtures/$variant.json"
  elif ! cmp -s "$WORK/fixtures/$variant.json" "$HERE/fixtures/$variant.json"; then
    echo "FAIL: fixtures/$variant.json differs from what the patched preload emits (UPDATE=1 to regenerate)" >&2
    exit 1
  fi
done
echo "ok   the fixtures match the patched preload on every variant"
