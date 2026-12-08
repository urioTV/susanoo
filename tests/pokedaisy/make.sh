#!/usr/bin/env bash
# Builds the PokeDaisy fixture: a synthetic RPG Maker XP game (Essentials-shaped stubs, no proprietary files) as a folder
# and as the ZIP PokeDaisy's library imports (PcLibrary.import). Needs nix (ruby, python3). Nothing runs on a device.
#
#   tests/pokedaisy/make.sh [FOLDER]     default /tmp/pokedaisy-fixture/PokeDaisyFixture
#                                        writes FOLDER and FOLDER.zip (here: /tmp/pokedaisy-fixture/PokeDaisyFixture.zip)
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_ARG="${1:-/tmp/pokedaisy-fixture/PokeDaisyFixture}"
if [[ "$OUT_ARG" = /* ]]; then OUT="$OUT_ARG"; else OUT="$PWD/$OUT_ARG"; fi

nix shell nixpkgs#ruby nixpkgs#python3 --option builders '' -c bash -euo pipefail -c '
  out="$1"; here="$2"
  ruby "$here/gen_assets.rb" "$out" "$here/scripts/essentials_stubs.rb" "$here/scripts/main.rb"
  python3 "$here/pack_zip.py" "$out" "$out.zip"
' _ "$OUT" "$HERE"
