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
host="${RUNNER_HOST:-wasm}"

# The WASI guest's dump differs from the C++ baseline in the frames around a
# section and in Ruby 3.4's backtrace text, and nowhere else (see the README,
# "The WASI guest host"). This is the only place those are normalised, and only
# for the wasm host: the dump run.sh writes is never changed, and the native
# host is compared as it is. Each rule names the frame it removes, so a frame
# the runner really produces stays in the comparison.
#   - the guest's own stepper frames: `Susanoo::Guest.__run_scripts` (a method
#     the guest defines, reached from a Fiber started by an eval string) and the
#     Fiber's eval frame under the section. Native runs the section from C with
#     none of them. Lines: the backtrace's `from` lines and `caller(0).first`.
#   - the section's own label: a section evaluated inside that Fiber is
#     `block in <main>`, from C it is `<main>` (the same Ruby 3.1 binary shows
#     both, depending on the call site: tests/runner/README.md).
#   - Ruby 3.4 quotes a label as 'name' and prints the owner (Kernel#eval);
#     Ruby 3.1 prints `name' and no owner.
#   - the message box's text: the native host's event keeps 32 bytes
#     (MkxpzEvent::text), so only the first 31 bytes of `Script '<name>' line
#     <n>: ...` reach the log; the WASI host logs the whole text. Both lines
#     begin the same way and the 31 bytes are the ones the engine guarantees.
guest_normalize() {
  sed -E \
    -e "/^[[:space:]]+from \(eval at eval:12\):1:in '(Kernel#eval|Susanoo::Guest\.__run_scripts)'/d" \
    -e "s/^RUNNER: names\.caller \"\(eval at eval:12\):1:in 'Kernel#eval'\"\$/RUNNER: names.caller nil/" \
    -e "s/in 'block in <main>'/in '<main>'/" \
    -e "s/in '([A-Za-z_:]+[#.])?([^']*)'/in \`\2'/g" \
    "$1" \
  | LC_ALL=C awk '{ if (index($0, "Script '"'"'") == 1) $0 = substr($0, 1, 31); print }' \
  | sed -e 's/[[:space:]]*$//'
}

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
  elif [[ $host == wasm ]]; then
    # The raw difference is reported (RUNNER_REPORT, when set) and the verdict
    # is the normalised one.
    if [[ -n ${RUNNER_REPORT:-} ]]; then
      { echo "== $name (raw)"; diff -u "$baseline_dir/$name.txt" "$after"; } >>"$RUNNER_REPORT"
    fi
    if ! diff -u <(guest_normalize "$baseline_dir/$name.txt") <(guest_normalize "$after"); then
      changed+=("$name")
    fi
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
