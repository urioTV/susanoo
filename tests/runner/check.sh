#!/usr/bin/env bash
# Runs every script-runner case and compares the dumps with the baselines.
#
#   nix develop .#default --option builders '' -c tests/runner/check.sh
#
# The runner is crates/susanoo-ruby/src/runner.rs now (docs/cpp-free.md, step 3),
# and the C++ baseline in baseline/ is the referee. Exits non-zero and prints the
# diff when a case
# changed, and just as non-zero when a case did not run at all (missing
# example, crashed run, timeout). Pass --update to accept the current dumps as baselines,
# and say why in the commit message.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
baseline_dir="tests/runner/baseline"
update=false
[[ "${1:-}" == "--update" ]] && update=true

[[ -d $baseline_dir ]] || { echo "check.sh: no $baseline_dir" >&2; exit 1; }
work="$(mktemp -d "${TMPDIR:-/tmp}/susanoo-runner-check.XXXXXX")" || exit 1
trap 'rm -rf "$work"' EXIT

broken=()
changed=()
for case_file in tests/runner/cases/*.rb; do
  name="$(basename "$case_file" .rb)"
  after="$work/$name.txt"
  if ! tests/runner/run.sh "$name" "$after"; then
    broken+=("$name")
    continue
  fi
  if [[ ! -f "$baseline_dir/$name.txt" ]]; then
    echo "check.sh: no baseline for $name" >&2
    broken+=("$name")
    continue
  fi
  if $update; then
    cp "$after" "$baseline_dir/$name.txt"
  elif ! diff -u "$baseline_dir/$name.txt" "$after"; then
    changed+=("$name")
  fi
done

cases="$(ls tests/runner/cases/*.rb | wc -l)"
if ((${#broken[@]} || ${#changed[@]})); then
  if ((${#changed[@]})); then
    echo >&2
    echo "the script runner changed in: ${changed[*]}" >&2
    echo "a ported runner must behave exactly as the C++ one did" >&2
  fi
  ((${#broken[@]})) && echo "these cases did not run: ${broken[*]}" >&2
  exit 1
fi
if $update; then
  echo "baselines updated in $baseline_dir ($cases cases)"
  exit 0
fi
echo "the script runner is unchanged ($cases cases)"
