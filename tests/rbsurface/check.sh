#!/usr/bin/env bash
# Runs the Ruby surface dump and compares it with the baseline: the bindings are
# moving from C++ to Rust, and a port must not change what a script sees.
#
#   nix develop .#default -c tests/rbsurface/check.sh              # wasm (default)
#   SURFACE_HOST=native nix develop .#default -c tests/rbsurface/check.sh
#   nix develop .#default -c tests/rbsurface/check.sh --strict     # wasm, no allowance
#
# Two comparisons, and the difference between them is written down:
#
# - native (SURFACE_HOST=native): the dump must equal the baseline, line for
#   line, after the normalisation below. Nothing else is allowed.
#
# - wasm (the default): the WASI guest runs the same fixture on Ruby 3.4 with no
#   /tmp, no FFI, no network and no user database (tests/rbsurface/README.md,
#   "The WASI guest"). The differences that are that contract are listed in
#   wasm-contract.txt, one line each with its category. The verdict is: the
#   difference is exactly that list. A new difference fails, and so does a listed
#   one that disappears (the list would be stale). `--strict` gives the raw
#   difference with the list included, and fails while the list is not empty.
#
# Exits non-zero and prints the diff when the surface changed. Pass --update to
# accept the new surface as the baseline (only when the change is intended, and
# say why in the commit message).
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
ROOT="$PWD"
version="${RGSS_VERSION:-1}"
host="${SURFACE_HOST:-wasm}"
baseline="tests/rbsurface/baseline${version:+-$version}.txt"
[[ "$version" == 1 ]] && baseline="tests/rbsurface/baseline.txt"
contract="tests/rbsurface/wasm-contract.txt"
update=false
strict=false
for arg in "$@"; do
  case "$arg" in
    --update) update=true ;;
    --strict) strict=true ;;
    *) echo "check.sh: unknown argument '$arg'" >&2; exit 2 ;;
  esac
done
after="$(mktemp)"
trap 'rm -f "$after"' EXIT

RGSS_VERSION="$version" tests/rbsurface/dump.sh "$after" || exit 1

if $update; then
  cp "$after" "$baseline"
  echo "baseline updated: $baseline ($(wc -l < "$baseline") lines)"
  exit 0
fi

# Ruby's own messages carry object addresses ("for #<Font:0x00007f...>"), which
# differ every run; they are not part of the surface.
# ...nor the git hash the engine reports as System::VERSION.
# ...nor the values that belong to the machine (its CPU count, its memory, the
# user's name and language). Only the value's presence is kept, so a machine
# that answers "" where another answers a name is still a difference; a memory
# of 0 is kept as 0 (a host that cannot tell is not the same as one that can).
norm() {
  sed -E \
    -e 's/0x[0-9a-f][0-9a-f]*/0xADDR/g' \
    -e 's#([0-9]+\.[0-9]+\.[0-9]+)/[0-9a-f]{6,}#\1/HASH#g' \
    -e 's/^(SURFACE: probe System\.(nproc|memory) Integer )[1-9][0-9]*( *)$/\1<n>\3/' \
    -e 's/^(SURFACE: probe System\.(user_name|user_language) String )"[^"]+"( *)$/\1"<value>"\3/' \
    "$1"
}

if [[ $host != wasm && $host != native ]]; then
  echo "check.sh: SURFACE_HOST must be wasm or native, not '$host'" >&2
  exit 2
fi

if [[ $host == native ]] || $strict; then
  if diff -u <(norm "$baseline") <(norm "$after"); then
    echo "the Ruby surface is unchanged ($(wc -l < "$after") lines, $host)"
    exit 0
  fi
  echo
  echo "the Ruby surface changed on $host: a ported class must behave exactly as the C++ one did"
  exit 1
fi

# wasm, against the contract: the changed lines must be exactly the listed ones.
changed="$(diff <(norm "$baseline") <(norm "$after") | grep -E '^[<>] ' | sort)"
listed="$(grep -E '^[<>] ' "$contract" | sort)"
if [[ "$changed" == "$listed" ]]; then
  echo "the WASM guest's Ruby surface is unchanged except the $(grep -cE '^[<>] ' "$contract") lines of its contract ($(wc -l < "$after") lines)"
  exit 0
fi
echo "the WASM guest's Ruby surface differs from its contract (tests/rbsurface/wasm-contract.txt):"
diff <(printf '%s\n' "$listed") <(printf '%s\n' "$changed") | sed -e 's/^</listed only:/' -e 's/^>/changed only:/' || true
echo
echo "a new difference is a regression or a new contract line (say which in the commit); a gone one makes the list stale"
exit 1
