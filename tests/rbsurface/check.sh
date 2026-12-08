#!/usr/bin/env bash
# Runs the Ruby surface dump and compares it with the baseline: the bindings are
# moving from C++ to Rust, and a port must not change what a script sees.
#
#   nix develop .#default -c tests/rbsurface/check.sh
#
# Exits non-zero and prints the diff when the surface changed. Pass --update to
# accept the new surface as the baseline (only when the change is intended, and
# say why in the commit message).
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
ROOT="$PWD"
version="${RGSS_VERSION:-1}"
baseline="tests/rbsurface/baseline${version:+-$version}.txt"
[[ "$version" == 1 ]] && baseline="tests/rbsurface/baseline.txt"
after="$(mktemp)"

RGSS_VERSION="$version" tests/rbsurface/dump.sh "$after" || exit 1

if [[ "${1:-}" == "--update" ]]; then
  cp "$after" "$baseline"
  echo "baseline updated: $baseline ($(wc -l < "$baseline") lines)"
  exit 0
fi

# Ruby's own messages carry object addresses ("for #<Font:0x00007f...>"), which
# differ every run; they are not part of the surface.
# ...nor the git hash the engine reports as System::VERSION.
norm() { sed -e 's/0x[0-9a-f][0-9a-f]*/0xADDR/g' -e 's#\([0-9]\+\.[0-9]\+\.[0-9]\+\)/[0-9a-f]\{6,\}#\1/HASH#g' "$1"; }

if diff -u <(norm "$baseline") <(norm "$after"); then
  echo "the Ruby surface is unchanged ($(wc -l < "$after") lines)"
  exit 0
fi

echo
echo "the Ruby surface changed: a ported class must behave exactly as the C++ one did"
exit 1
