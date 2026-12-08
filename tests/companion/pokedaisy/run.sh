#!/usr/bin/env bash
# Checks PokeDaisy's preload (linux/pc_games/pokedaisy_companion.rb) against Susanoo's channel contract, on the checkout
# the runner points at (nothing in PokeDaisy is touched):
#   - syntax-checks it and runs the stubbed checks in channel and legacy modes (test.rb);
#   - checks the legacy mailbox is byte-identical to the base preload's (the mailbox must not change when the channel
#     does);
#   - drives each supported engine variant (variants.rb: generic, reborn, classic) through the real battle hook, menu
#     wrappers and snapshot code, and compares the fight menu's snapshot with the committed fixture.
#
# Two kinds of checkout are accepted:
#   integrated  PokeDaisy 03bb72d4 or later already carries the channel (the device-verified 5ef81675 adds the quick
#               menu's repel field, the in-flight 93f2804 the bike's state); it is used as it is, and the base preload
#               is the last revision before the channel, taken from the checkout's git history (or POKEDAISY_PRISTINE).
#               Fixtures are pinned to the preload they were generated from; a preload that predates a snapshot field
#               (5ef81675 has repel but not bike) is compared without that field, since it cannot emit it.
#   historical  a pre-channel preload (at most 2b8a9c04) gets pokedaisy-channel.patch applied to a copy: the historical
#               recipe, kept so an old checkout can still be checked. Its snapshot predates repel and bike, so the
#               fixture comparison leaves those two fields out.
#
#   POKEDAISY_PRELOAD=/path/to/pokedaisy/linux/pc_games/pokedaisy_companion.rb ./run.sh
#   POKEDAISY_PRISTINE=/path/to/a/pre-channel/pokedaisy_companion.rb ./run.sh   (when git history is not there)
#   UPDATE=1 ./run.sh      regenerates fixtures/ from the integrated preload (review the diff before committing)
#
# Exit 0 when all pass; 77 (skipped) when no PokeDaisy checkout is found.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
RUBY="${RUBY:-$ROOT/runtime/ruby-host/install/bin/ruby}"
[ -x "$RUBY" ] || RUBY=ruby

SRC="${POKEDAISY_PRELOAD:-$HOME/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb}"
if [ ! -f "$SRC" ]; then
  echo "skipped: no PokeDaisy preload at $SRC (set POKEDAISY_PRELOAD)"
  exit 77
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/orig" "$WORK/patched/linux/pc_games" "$WORK/fixtures"

# The base preload for the legacy byte check: the file before the channel was added. An old checkout is its own base;
# an integrated one takes the last pre-channel revision from git (PokeDaisy applied the change in 03bb72d4), unless a
# file is named explicitly.
pristine_preload() {
  local out="$1" dir repo rel commit
  if [ -n "${POKEDAISY_PRISTINE:-}" ]; then
    if [ ! -f "$POKEDAISY_PRISTINE" ]; then
      echo "warning: POKEDAISY_PRISTINE=$POKEDAISY_PRISTINE is not a file" >&2
      return 1
    fi
    cp "$POKEDAISY_PRISTINE" "$out"
    return 0
  fi
  dir="$(dirname "$SRC")"
  repo="$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null)" || return 1
  rel="$(realpath --relative-to="$repo" "$SRC")"
  case "$rel" in ../*) return 1 ;; esac
  while IFS= read -r commit; do
    git -C "$repo" show "$commit:$rel" > "$out" 2>/dev/null || continue
    if ! grep -q 'SusanooCompanionChannel' "$out"; then
      echo "     base: $commit (the last pre-channel revision of $rel)"
      return 0
    fi
  done < <(git -C "$repo" rev-list HEAD -- "$rel")
  return 1
}

# Compares a generated fixture with the committed one, leaving out the snapshot fields a preload cannot emit (an older
# one: 5ef81675 has repel but not bike, the historical patched preload neither).
compare_fixture() {
  "$RUBY" -rjson -e '
    drop = ARGV.shift.split(",").reject(&:empty?)
    fixtures = ARGV.map { |path| JSON.parse(File.read(path)) }
    fixtures.each do |fixture|
      snapshot = JSON.parse(fixture.fetch("publish").fetch("json"))
      drop.each { |field| snapshot.delete(field) }
      fixture["publish"]["json"] = snapshot
    end
    exit(fixtures[0] == fixtures[1] ? 0 : 1)
  ' "$DROP" "$1" "$2"
}

cp "$SRC" "$WORK/orig/pokedaisy_companion.rb"

if grep -q 'SusanooCompanionChannel' "$SRC"; then
  INTEGRATED=1
  TARGET="$SRC"
  echo "ok   the preload is the integrated one (it carries SusanooCompanionChannel; no patch applied)"
else
  INTEGRATED=0
  cp "$SRC" "$WORK/patched/linux/pc_games/pokedaisy_companion.rb"
  if ! patch -d "$WORK/patched" -p1 --no-backup-if-mismatch < "$HERE/pokedaisy-channel.patch" >/dev/null; then
    echo "FAIL: the historical patch does not apply to $SRC (and it carries no channel of its own)" >&2
    exit 1
  fi
  TARGET="$WORK/patched/linux/pc_games/pokedaisy_companion.rb"
  echo "ok   the historical patch applies to a copy of the pre-channel preload"
fi

"$RUBY" -c "$TARGET" >/dev/null
REPEL_FIELD=0
if grep -q 'out\["repel"\]' "$TARGET"; then REPEL_FIELD=1; fi
BIKE_FIELD=0
if grep -q 'out\["bike"\]' "$TARGET"; then BIKE_FIELD=1; fi
DROP=""
[ "$REPEL_FIELD" = 1 ] || DROP="$DROP,repel"
[ "$BIKE_FIELD" = 1 ] || DROP="$DROP,bike"
DROP="${DROP#,}"
if [ -n "${UPDATE:-}" ] && [ -n "$DROP" ]; then
  echo "skip UPDATE: this preload predates the fixtures' fields ($DROP); regenerate with the current one"
fi
"$RUBY" "$HERE/test.rb" "$TARGET" channel
"$RUBY" "$HERE/test.rb" "$TARGET" legacy

if [ "$INTEGRATED" = 1 ]; then
  BASE="$WORK/orig/base.rb"
  if ! pristine_preload "$BASE"; then
    BASE=""
    echo "skip the legacy mailbox comparison: no pre-channel revision in git history (set POKEDAISY_PRISTINE)"
  fi
else
  BASE="$WORK/orig/pokedaisy_companion.rb"
fi

if [ -n "$BASE" ]; then
  base_hash="$("$RUBY" "$HERE/test.rb" "$BASE" legacy-dump)"
  target_hash="$("$RUBY" "$HERE/test.rb" "$TARGET" legacy-dump)"
  if [ "$base_hash" != "$target_hash" ]; then
    echo "FAIL: the legacy mailbox differs from the base preload (channel changes must not touch it)" >&2
    exit 1
  fi
  echo "ok   the legacy mailbox is byte-identical to the base preload ($target_hash)"
fi

for variant in generic reborn classic; do
  "$RUBY" "$HERE/variants.rb" "$TARGET" "$variant" "$WORK/fixtures/$variant.json"
  if [ -n "${UPDATE:-}" ] && [ "$REPEL_FIELD" = 1 ] && [ "$BIKE_FIELD" = 1 ]; then
    mkdir -p "$HERE/fixtures"
    cp "$WORK/fixtures/$variant.json" "$HERE/fixtures/$variant.json"
    echo "updated fixtures/$variant.json"
  elif [ -z "$DROP" ] && cmp -s "$WORK/fixtures/$variant.json" "$HERE/fixtures/$variant.json"; then
    :
  elif [ -n "$DROP" ] && compare_fixture "$HERE/fixtures/$variant.json" "$WORK/fixtures/$variant.json"; then
    :
  else
    echo "FAIL: fixtures/$variant.json differs from what the preload emits (UPDATE=1 to regenerate)" >&2
    echo "      the committed fixtures were generated from PokeDaisy 93f2804 (repel and bike); the fields" >&2
    echo "      this preload cannot emit (${DROP:-none}) are left out of the comparison" >&2
    exit 1
  fi
done
echo "ok   the fixtures match the preload on every variant"
