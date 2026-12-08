#!/usr/bin/env python3
"""Checks one host run of the fixture (host/run.rb): its PKFIX markers and, when given, the companion's snapshots.

usage: check_run.py LOG --expect-load {none,found} [--reload-from OTHER_LOG] [--snapshots NDJSON]
Exit 0 when every check passes; each check is printed as ok/FAIL.
"""
import argparse
import json
import re
import sys

EXPECTED_OK = 9  # bgm, asset_png, asset_icon, input_move, menu, battle, save_write, reload, save
ORDER = [
    "PKFIX: BOOT",
    "PKFIX: LOAD",
    "PKFIX: AUTO done",
    "PKFIX: KEY RIGHT down",
    "PKFIX: OK input_move",
    "PKFIX: MENU open",
    "PKFIX: MENU close",
    "PKFIX: BATTLE start",
    "PKFIX: BATTLE end",
    "PKFIX: OK save_write",
    "PKFIX: OK reload",
    "PKFIX: DONE",
]

failures = []


def check(name, ok, detail=""):
    print(f"{'ok  ' if ok else 'FAIL'} {name} {detail}".rstrip())
    if not ok:
        failures.append(name)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("log")
    ap.add_argument("--expect-load", choices=["none", "found"], required=True)
    ap.add_argument("--reload-from")
    ap.add_argument("--snapshots")
    args = ap.parse_args()

    lines = open(args.log, encoding="utf-8").read().splitlines()
    pk = [l for l in lines if l.startswith("PKFIX:")]

    check("log: no FAIL marker", not any(": FAIL" in l for l in pk), "")
    done = [l for l in pk if l.startswith("PKFIX: DONE")]
    check("log: DONE line", len(done) == 1, done[0] if done else "missing")
    check(f"log: {EXPECTED_OK} checks ok, 0 failed",
          bool(done) and f"DONE ok={EXPECTED_OK} fail=0 " in done[0] + " ", done[0] if done else "")
    check("log: host ran to the game's own exit", any(l.startswith("HOST: exit after frame") for l in lines))

    # The markers come in this order (the frame markers are free in between).
    pos = 0
    in_order = True
    for want in ORDER:
        idx = next((i for i in range(pos, len(pk)) if pk[i].startswith(want)), None)
        if idx is None:
            in_order = False
            check(f"log: marker in order: {want}", False, "missing")
            break
        pos = idx + 1
    if in_order:
        check("log: markers in order", True, f"{len(ORDER)} kinds")

    frames = [l for l in pk if l.startswith("PKFIX: FRAME")]
    check("log: frame markers every 120 frames", len(frames) >= 5, f"{len(frames)} lines")

    load = next((l for l in pk if l.startswith("PKFIX: LOAD")), "")
    if args.expect_load == "none":
        check("load: no save in a fresh data folder", load == "PKFIX: LOAD none", load)
    else:
        m = re.match(r"PKFIX: LOAD found x=(\d+) y=(\d+) money=(\d+)", load)
        check("load: the save of the earlier run is found", m is not None, load)
        if m and args.reload_from:
            with open(args.reload_from, encoding="utf-8") as fh:
                prev = [l for l in fh.read().splitlines() if l.startswith("PKFIX: OK reload")]
            r = re.search(r"x=(\d+) y=(\d+) money=(\d+)", prev[0]) if prev else None
            check("load: the earlier run's reload state comes back",
                  r is not None and r.groups() == m.groups(),
                  f"earlier={r.groups() if r else None} now={m.groups()}")

    if args.snapshots:
        snaps = []
        with open(args.snapshots, encoding="utf-8") as fh:
            for line in fh:
                snaps.append(json.loads(line)["json"])
        data = [json.loads(s) for s in snaps]
        check("companion: snapshots published", len(data) >= 10, f"{len(data)}")
        check("companion: no error snapshot", not any("error" in d for d in data))
        full = [d for d in data if d.get("party")]
        check("companion: party names", bool(full) and [m["name"] for m in full[-1]["party"]] == ["Pip", "Moss"],
              str([m["name"] for m in full[-1]["party"]]) if full else "none")
        check("companion: party species and moves",
              bool(full) and full[-1]["party"][0]["species"] == "Pebblet"
              and [mv["name"] for mv in full[-1]["party"][0]["moves"]] == ["Nudge", "Grow Moss"])
        check("companion: party icon file", bool(full) and full[-1]["party"][0]["icon"]["file"] == "Graphics/Icons/pkfix_mon")
        bags = [d["bag"] for d in full if d.get("bag")]
        check("companion: bag pockets",
              bool(bags) and [p["name"] for p in bags[-1]] == ["Items", "Medicine", "Key Items"]
              and bags[-1][0]["items"][0]["name"] == "Tonic" and bags[-1][0]["items"][0]["qty"] == 3)
        check("companion: map name", any(d.get("map", {}).get("name") == "Fixture Field" for d in data))
        check("companion: scene Scene_Map while playing", any(d.get("scene") == "Scene_Map" for d in data))
        check("companion: field (HUD) free while walking", any(d.get("field") is True for d in data))
        in_menu = [d for d in data if 400 <= d.get("frame", -1) < 460]
        check("companion: field not free while the menu is open (frames 400-460)",
              bool(in_menu) and all(d.get("field") is False for d in in_menu), f"{len(in_menu)} snapshots")
        battles = [d["battle"] for d in data if "battle" in d]
        menus = [b.get("menu") for b in battles]
        check("companion: battle snapshot during the battle", bool(battles), f"{len(battles)} snapshots")
        check("companion: battle menus command then fight", "command" in menus and "fight" in menus,
              str(sorted(set(str(m) for m in menus))))
        check("companion: battle player and foe",
              bool(battles) and len(battles[0].get("player", [])) == 1 and len(battles[0].get("foes", [])) == 1
              and battles[0]["foes"][0]["species"] == "Mossling")
        check("companion: money after the battle prize", any(d.get("trainer", {}).get("money") == 1100 for d in data))

    if failures:
        print(f"RESULT FAIL {len(failures)}: {', '.join(failures)}")
        return 1
    print("RESULT ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
