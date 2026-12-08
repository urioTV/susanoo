#!/usr/bin/env bash
# The companion's own checks, without a device: the battle takeover against a
# fake Scene_Battle, and the snapshot against fake game objects.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RUBY="$ROOT/runtime/ruby-host/install/bin/ruby"
[ -x "$RUBY" ] || RUBY=ruby

"$RUBY" "$ROOT/tests/companion/battle_test.rb"
