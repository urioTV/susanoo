#!/usr/bin/env python3
"""Checks one host run of the fixture (host/run.rb): its PKFIX markers and, when given, the companion's snapshots and
requests.

usage: check_run.py LOG --expect-load {none,found} [--reload-from OTHER_LOG] [--snapshots NDJSON]
                        [--picks {none,channel}] [--channel-log NDJSON] [--requests NDJSON] [--field-actions NDJSON]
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

# The request codes, and the marker each one's own routine logs when it runs (a field action's marker means the whole path
# ran: answered 0, then the game's routine). SAVE's marker is the one the SAVE NOW run checks too.
FIELD_NAMES = {1: "SAVE", 2: "HEAL", 3: "PC", 4: "FLY", 5: "FLASH", 6: "REPEL", 7: "BIKE", 8: "ROD"}
FIELD_MARKERS = {
    1: ["PKFIX: SAVE request ok bytes="],
    2: ["PKFIX: FIELD HEAL ok"],
    3: ["PKFIX: FIELD PC ok"],
    4: ["PKFIX: FIELD FLY ok pick=", "PKFIX: FIELD FLY ok mon="],  # the map's pick, then the hidden move's use
    5: ["PKFIX: FIELD FLASH ok"],
    6: ["PKFIX: FIELD REPEL ok", "PKFIX: FIELD REPEL bag"],  # the routine, then the item used up
    7: ["PKFIX: FIELD BIKE ok"],
    8: ["PKFIX: FIELD ROD ok"],
}
OFF_FIELD = ("menu open", "in battle")
ON_FIELD = "on the field"

failures = []


def _snapshot_bodies(path):
    if not path:
        return []
    with open(path, encoding="utf-8") as fh:
        return [json.loads(line)["json"] for line in fh if line.strip()]


def _snapshot_frames(path):
    """The snapshots as (frame, decoded JSON): the preload's own view of the field at that frame."""
    if not path:
        return []
    out = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            if not line.strip():
                continue
            entry = json.loads(line)
            try:
                out.append((entry["frame"], json.loads(entry["json"])))
            except (KeyError, ValueError):
                continue
    return sorted(out)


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
    ap.add_argument("--picks", choices=["none", "channel"], default="none")
    ap.add_argument("--channel-log")
    ap.add_argument("--requests")
    ap.add_argument("--field-actions")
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

    bat = next((l for l in pk if l.startswith("PKFIX: BATTLE turn")), "")
    path = next((l for l in pk if l.startswith("PKFIX: BATTLE pick_path=")), "")
    picks = [l for l in pk if l.startswith("PKFIX: PICK ")]
    if args.picks == "none":
        check("picks: none consumed (Input drove the battle)", not picks, f"{len(picks)} PICK lines")
        check("picks: pick_path=input", path == "PKFIX: BATTLE pick_path=input", path)
    else:
        wanted = ["PKFIX: PICK kind=action index=0 menu=command",
                  "PKFIX: PICK kind=back index=nil menu=fight",
                  "PKFIX: PICK kind=action index=0 menu=command",
                  "PKFIX: PICK kind=fight index=1 menu=fight"]
        check("picks: the four picks, in the script's order", picks == wanted, str(picks))
        check("picks: pick_path=channel", path == "PKFIX: BATTLE pick_path=channel", path)
        check("picks: the picked move is the turn's move", "command=0 move=1" in bat, bat)
        check("picks: no pick was ignored", not any(l.startswith("PKFIX: INFO pick ignored") for l in pk))

    if args.channel_log:
        events = [json.loads(l) for l in open(args.channel_log, encoding="utf-8") if l.strip()]
        shows = [e for e in events if e["event"] == "publish"]
        menus_shown = [e for e in shows if e["menu"]]  # the ones published with a battle menu waiting
        served = [e for e in events if e["event"] == "serve"]
        refused = [e for e in events if e["event"] == "refused"]
        check("channel: the preload published from the fixture", len(shows) >= 4, f"{len(shows)} publishes")
        menus = [e["menu"] for e in shows]
        check("channel: a command snapshot, then a fight one",
              "command" in menus and "fight" in menus and menus.index("command") < menus.index("fight"),
              str(sorted(set(menus))))
        check("channel: every in-menu publish names the battle and its battler",
              len(menus_shown) >= 4 and all(e["battle_id"] is not None and e["battler"] == 0 for e in menus_shown),
              f"{len(menus_shown)} in-menu publishes")
        ids = [e["menu_id"] for e in menus_shown]
        check("channel: each menu entry is its own context (menu ids rise)",
              ids == sorted(set(ids)) and len(ids) >= 4, str(ids))
        check("channel: no pick asked for with a context never shown", not refused,
              str([(e["menu"], e["menu_id"], e["presented"]) for e in refused[:2]]))
        check("channel: the script's four picks were served", len(served) == 4,
              str([(e["kind"], e["index"], e["menu"]) for e in served]))
        check("channel: the party's moves travel in the snapshot",
              any('"moves"' in s and "Nudge" in s for s in _snapshot_bodies(args.snapshots)))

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

    if args.requests:
        events = [json.loads(l) for l in open(args.requests, encoding="utf-8") if l.strip()]
        asked = [e for e in events if e["event"] == "request"]
        answers = [e for e in events if e["event"] == "answer"]
        refused = [e for e in events if e["event"] == "answer_refused"]
        check("requests: the host queued three SAVE requests where it meant to",
              [e["request"] for e in asked] == [1, 1, 1]
              and [e["state"] for e in asked] == ["menu open", "in battle", "on the field"],
              str([(e["frame"], e["state"]) for e in asked]))
        check("requests: each was answered once, for the id it was taken with",
              len(answers) == 3 and not refused,
              f"{len(answers)} answers, {len(refused)} refused")
        codes = {e["state"]: e["code"] for e in answers}
        check("requests: the menu (not free): -1 NOT_NOW", codes.get("menu open") == -1, str(codes))
        check("requests: the battle (not free): -1 NOT_NOW", codes.get("in battle") == -1, str(codes))
        check("requests: the field (free): 0 OK", codes.get("on the field") == 0, str(codes))
        check("requests: nothing was written by a refused request",
              all(not e["save"] for e in answers if e["code"] != 0),
              str([(e["state"], [f.get("file") for f in e["save"]]) for e in answers if e["code"] != 0]))
        saved = next((e["save"] for e in answers if e["code"] == 0), [])
        files = [f.get("file") for f in saved]
        check("requests: the answered save wrote the fixture's one save file",
              files == ["pkfix/save.rxdata"], str(files))
        answer_marker = next((l for l in pk if l.startswith("PKFIX: SAVE request")), "")
        m = re.match(r"PKFIX: SAVE request ok bytes=(\d+)$", answer_marker)
        check("requests: the game's own routine ran and said it saved", m is not None, answer_marker)
        check("requests: the file the routine wrote is the one the answer found",
              m is not None and bool(saved) and int(m.group(1)) == saved[0]["bytes"],
              f"marker={m.group(1) if m else None} file={saved[0]['bytes'] if saved else None}")
        state = saved[0].get("state", {}) if saved else {}
        reload_line = next((l for l in pk if l.startswith("PKFIX: OK reload")), "")
        r = re.search(r"x=(\d+) y=(\d+) money=(\d+) party=([\w,]+)", reload_line)
        check("requests: it holds the field's state (the A key's reload writes the same)",
              bool(r) and (state.get("x"), state.get("y"), state.get("money")) == tuple(int(g) for g in r.groups()[:3])
              and state.get("party") == r.group(4).split(","),
              f"request={(state.get('x'), state.get('y'), state.get('money'), state.get('party'))} "
              f"reload={r.groups()[:3] + (r.group(4).split(','),) if r else None}")

    if args.field_actions:
        # The field-action run: every request code queued three times (menu open, in battle, on the field). Off the field
        # the preload refuses each with -1 NOT_NOW and nothing runs; on it each answers 0 OK and the game's own routine
        # logs its marker. The codes' markers are counted in the whole log, so one that ran off the field would show.
        events = [json.loads(l) for l in open(args.field_actions, encoding="utf-8") if l.strip()]
        asked = [e for e in events if e["event"] == "request"]
        answers = [e for e in events if e["event"] == "answer"]
        refused = [e for e in events if e["event"] == "answer_refused"]
        want = [(state, code) for state in OFF_FIELD + (ON_FIELD,) for code in sorted(FIELD_NAMES)]
        check("field: the host queued every request (eight codes x three states)",
              [(e["state"], e["request"]) for e in asked] == want, f"{len(asked)} requests")
        check("field: each was answered once, for the id it was taken with",
              len(answers) == len(want) and not refused, f"{len(answers)} answers, {len(refused)} refused")
        codes = {(e["state"], e["request"]): e["code"] for e in answers}
        off = [codes.get((state, code)) for state in OFF_FIELD for code in sorted(FIELD_NAMES)]
        on = [codes.get((ON_FIELD, code)) for code in sorted(FIELD_NAMES)]
        check("field: off the field (menu open, in battle) every code is -1 NOT_NOW",
              len(off) == 16 and all(code == -1 for code in off), str(off))
        check("field: on the field every code is 0 OK", len(on) == 8 and all(code == 0 for code in on), str(on))
        for code, markers in sorted(FIELD_MARKERS.items()):
            for marker in markers:
                seen = sum(1 for line in pk if line.startswith(marker))
                check(f"field: {FIELD_NAMES[code]} ran once, and only on the field: {marker}", seen == 1, f"{seen} lines")

        def line_with(marker):
            return next((line for line in pk if line.startswith(marker)), "")

        check("field: HEAL restored the party's HP (Pip was hurt)",
              "party=2" in line_with("PKFIX: FIELD HEAL ok") and "Pip 52/52" in line_with("PKFIX: FIELD HEAL ok")
              and "wounded" not in line_with("PKFIX: FIELD HEAL ok"), line_with("PKFIX: FIELD HEAL ok"))
        check("field: PC opened the game's own PC screen", "mode=storage" in line_with("PKFIX: FIELD PC ok"),
              line_with("PKFIX: FIELD PC ok"))
        check("field: FLY's own map picked a destination", "pick=2,4,8" in line_with("PKFIX: FIELD FLY ok pick="),
              line_with("PKFIX: FIELD FLY ok pick="))
        check("field: FLY used the hidden move to that destination",
              "mon=Moss dest=2,4,8" in line_with("PKFIX: FIELD FLY ok mon="), line_with("PKFIX: FIELD FLY ok mon="))
        check("field: FLASH lit the dark map", "dark=true->false" in line_with("PKFIX: FIELD FLASH ok"),
              line_with("PKFIX: FIELD FLASH ok"))
        check("field: REPEL set the repel's steps", "item=REPEL steps=100" in line_with("PKFIX: FIELD REPEL ok"),
              line_with("PKFIX: FIELD REPEL ok"))
        check("field: REPEL used the item up", "qty=1->0" in line_with("PKFIX: FIELD REPEL bag"),
              line_with("PKFIX: FIELD REPEL bag"))
        check("field: BIKE mounted on the map that allows it",
              "state=mounted" in line_with("PKFIX: FIELD BIKE ok"), line_with("PKFIX: FIELD BIKE ok"))
        rod = line_with("PKFIX: FIELD ROD ok")
        check("field: ROD fished the water in front", "rod=SUPERROD" in rod and "water=true" in rod, rod)

        if args.snapshots:
            # The preload's own field_free?, from its snapshots, not the stub's label: the field was not free when the
            # requests were refused, and free when they were answered.
            snaps = _snapshot_frames(args.snapshots)

            def field_at(frame):
                shown = None
                for when, data in snaps:
                    if when > frame:
                        break
                    shown = data.get("field")
                return shown

            not_now = [e for e in answers if e["code"] == -1]
            okay = [e for e in answers if e["code"] == 0]
            check("field: the preload's snapshots say the field was not free at the refusals",
                  len(not_now) == 16 and all(field_at(e["answer_frame"]) is False for e in not_now),
                  str([(e["state"], e["answer_frame"], field_at(e["answer_frame"])) for e in not_now[:3]]))
            check("field: ... and free at the answers on the field",
                  len(okay) == 8 and all(field_at(e["answer_frame"]) is True for e in okay),
                  str([(e["request"], e["answer_frame"], field_at(e["answer_frame"])) for e in okay]))

    if failures:
        print(f"RESULT FAIL {len(failures)}: {', '.join(failures)}")
        return 1
    print("RESULT ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
