#!/usr/bin/env bash
# Host-only checks of the PokeDaisy fixture. Builds it, checks the ZIP's structure and its determinism, compiles the
# scripts, then runs the scene on the host against a stand-in for RGSS (host/rgss_mock.rb): a run with PokeDaisy's
# companion preload (its snapshots checked), a second run on the same save folder (the reload across runs), a run on a
# fresh folder, a run whose battle is driven by the companion's picks, a run whose companion asks the game to save itself
# (SAVE NOW), and a run that queues every field action on the field and off it - the channel's requests, with
# host/channel_stub.rb standing in for the core's SusanooCompanionChannel.
# No device, no emulator, no adb, no app: the engine is not run here.
#
#   tests/pokedaisy/verify.sh
#   POKEDAISY_PRELOAD=/path/to/pokedaisy_companion.rb tests/pokedaisy/verify.sh   (default: the PokeDaisy checkout's)
#
# Exit 0 when every check passes. Without a preload the companion checks are skipped (printed as such).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${FIXTURE_OUT:-/tmp/pokedaisy-fixture/PokeDaisyFixture}"
PRELOAD="${POKEDAISY_PRELOAD:-$HOME/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb}"
WORK="${FIXTURE_WORK:-/tmp/pokedaisy-fixture/verify}"  # kept: the run logs and snapshots are the evidence
rm -rf "$WORK"; mkdir -p "$WORK"

echo "== build"
"$HERE/make.sh" "$OUT"
sha_zip="$(sha256sum "$OUT.zip" | cut -d' ' -f1)"

echo "== determinism: a second build gives the same bytes"
"$HERE/make.sh" "$WORK/again/PokeDaisyFixture" >/dev/null
sha_again="$(sha256sum "$WORK/again/PokeDaisyFixture.zip" | cut -d' ' -f1)"
if [ "$sha_zip" = "$sha_again" ]; then echo "ok   ZIP identical on rebuild ($sha_zip)"; else echo "FAIL ZIP differs on rebuild"; exit 1; fi

echo "== ZIP structure (python: the archive as PcLibrary.import unpacks it)"
nix shell nixpkgs#python3 --option builders '' -c python3 - "$OUT.zip" "$WORK/game" <<'PY'
import os, sys, zipfile
zip_path, dest = sys.argv[1], sys.argv[2]
ok = True
def check(name, cond, detail=""):
    global ok
    print(("ok   " if cond else "FAIL ") + name + (" " + detail if detail else ""))
    ok = ok and cond
with zipfile.ZipFile(zip_path) as zf:
    names = zf.namelist()
    check("zip: one top folder", len({n.split("/")[0] for n in names}) == 1, names[0].split("/")[0])
    required = {"Game.ini", "Data/Scripts.rxdata", "Graphics/Pictures/pkfix_block.png",
                "Graphics/Icons/pkfix_mon.png", "Audio/BGM/pkfix_theme.mid", "Audio/SE/pkfix_blip.wav"}
    rel = {n.split("/", 1)[1] for n in names if "/" in n}
    check("zip: required files present", required <= rel, f"{len(rel)} files")
    forbidden = (".ogg", ".mp3", ".ogv", ".rgssad", ".rgss3a", ".dll", ".so", ".exe", ".wav.ogg")
    bad = [n for n in names if n.lower().endswith(forbidden)]
    check("zip: no proprietary or binary-only payloads (no ogg/mp3/ogv/rgssad/dll)", not bad, str(bad))
    size = sum(i.file_size for i in zf.infolist())
    check("zip: small (under 256 KB unpacked)", size < 256 * 1024, f"{size} bytes")
    check("zip: stored names are plain (no .. or absolute)", all(".." not in n and not n.startswith("/") for n in names))
    zf.extractall(dest)
    ini = open(os.path.join(dest, names[0].split("/")[0], "Game.ini"), encoding="utf-8").read()
    check("zip: Game.ini names RGSS1 and the script file",
          "Library=RGSS104E.dll" in ini and "Scripts=Data\\Scripts.rxdata" in ini)
    check("zip: Game.ini title", "Title=PokeDaisy Fixture" in ini)
print("RESULT " + ("ok" if ok else "FAIL"))
sys.exit(0 if ok else 1)
PY
GAME="$WORK/game/PokeDaisyFixture"

echo "== scripts (packaged bytes = sources, compile)"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/check_scripts.rb" "$HERE" "$GAME"

echo "== the game's own save routine (Game.save, the one a SAVE NOW request calls)"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/check_save.rb" "$HERE" "$WORK/data-save"

echo "== the game's own field routines (HEAL, PC, FLY, FLASH, REPEL, BIKE, ROD) and the state they act on"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/check_field.rb" "$HERE"

echo "== host run A: fresh save folder, with PokeDaisy's companion preload"
DATA_A="$WORK/data-a"
LOG_A="$WORK/run-a.log"; SNAP_A="$WORK/run-a.ndjson"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$DATA_A" "$SNAP_A" \
  $( [ -f "$PRELOAD" ] && echo "$PRELOAD" ) > "$LOG_A" 2>&1 || { cat "$LOG_A"; echo "FAIL run A exited non-zero"; exit 1; }
if [ -f "$PRELOAD" ]; then
  nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_A" --expect-load none --snapshots "$SNAP_A" --picks none
else
  echo "skip companion checks: no preload at $PRELOAD (set POKEDAISY_PRELOAD)"
  nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_A" --expect-load none
fi

echo "== host run B: the same save folder, no preload (the save of run A comes back)"
LOG_B="$WORK/run-b.log"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$DATA_A" "$WORK/run-b.ndjson" \
  > "$LOG_B" 2>&1 || { cat "$LOG_B"; echo "FAIL run B exited non-zero"; exit 1; }
nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_B" --expect-load found --reload-from "$LOG_A"

echo "== host run C: a fresh save folder, no preload"
LOG_C="$WORK/run-c.log"
nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$WORK/data-c" "$WORK/run-c.ndjson" \
  > "$LOG_C" 2>&1 || { cat "$LOG_C"; echo "FAIL run C exited non-zero"; exit 1; }
nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_C" --expect-load none

if [ -f "$PRELOAD" ]; then
  echo "== host run D: the battle driven by the companion's picks (synthetic channel)"
  LOG_D="$WORK/run-d.log"; CHAN_D="$WORK/run-d.channel.ndjson"; SNAP_D="$WORK/run-d.snapshots.ndjson"
  FIXTURE_CHANNEL_LOG="$CHAN_D" FIXTURE_SNAP="$SNAP_D" \
    nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$WORK/data-d" "$WORK/run-d.mailbox.ndjson" \
      "$PRELOAD" picks "$HERE/host/channel_stub.rb" > "$LOG_D" 2>&1 || { cat "$LOG_D"; echo "FAIL run D exited non-zero"; exit 1; }
  nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_D" --expect-load none \
    --snapshots "$SNAP_D" --picks channel --channel-log "$CHAN_D"
else
  echo "skip the picks run: no preload at $PRELOAD (set POKEDAISY_PRELOAD)"
fi

if [ -f "$PRELOAD" ]; then
  echo "== host run E: the companion asks the game to save itself (SAVE NOW)"
  DATA_E="$WORK/data-e"; LOG_E="$WORK/run-e.log"
  REQ_E="$WORK/run-e.requests.ndjson"
  FIXTURE_CHANNEL_PICKS=0 FIXTURE_REQUEST_LOG="$REQ_E" \
    nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$DATA_E" "$WORK/run-e.snapshots.ndjson" \
      "$PRELOAD" input "$HERE/host/channel_stub.rb" > "$LOG_E" 2>&1 || { cat "$LOG_E"; echo "FAIL run E exited non-zero"; exit 1; }
  nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_E" --expect-load none \
    --requests "$REQ_E"
  if [ -s "$DATA_E/pkfix/save.rxdata" ]; then
    echo "ok   requests: the save file is on disk ($(stat -c%s "$DATA_E/pkfix/save.rxdata") bytes, $DATA_E/pkfix/save.rxdata)"
  else
    echo "FAIL requests: no save file under the data folder"; exit 1
  fi
else
  echo "skip the request run: no preload at $PRELOAD (set POKEDAISY_PRELOAD)"
fi

if [ -f "$PRELOAD" ]; then
  echo "== host run F: every field action on the field, and each refused off it (HEAL, PC, FLY, FLASH, REPEL, BIKE, ROD)"
  DATA_F="$WORK/data-f"; LOG_F="$WORK/run-f.log"; REQ_F="$WORK/run-f.requests.ndjson"; SNAP_F="$WORK/run-f.snapshots.ndjson"
  FIXTURE_CHANNEL_PICKS=0 FIXTURE_REQUEST_SCRIPT=field FIXTURE_REQUEST_LOG="$REQ_F" FIXTURE_SNAP="$SNAP_F" \
    nix shell nixpkgs#ruby --option builders '' -c ruby "$HERE/host/run.rb" "$GAME" "$DATA_F" "$WORK/run-f.mailbox.ndjson" \
      "$PRELOAD" input "$HERE/host/channel_stub.rb" > "$LOG_F" 2>&1 || { cat "$LOG_F"; echo "FAIL run F exited non-zero"; exit 1; }
  nix shell nixpkgs#python3 --option builders '' -c python3 "$HERE/host/check_run.py" "$LOG_F" --expect-load none \
    --snapshots "$SNAP_F" --field-actions "$REQ_F"
else
  echo "skip the field-action run: no preload at $PRELOAD (set POKEDAISY_PRELOAD)"
fi

echo "== done: fixture at $OUT (ZIP $OUT.zip, sha256 $sha_zip)"
