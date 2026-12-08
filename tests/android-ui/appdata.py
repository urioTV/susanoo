#!/usr/bin/env python3
"""Read the launcher's own data files for the UI acceptance test.

The test asserts what the screens show through the accessibility tree, and
what the UI *saved* through these readers: the fixture only exists as a scan
result if `game-library.json` holds it, and a favourite/settings toggle only
counts if the file changed. The files are read from the device with `run-as`
by the caller; this tool only answers questions about them.

    appdata.py get FILE DOTTED          a JSON value, e.g. launch.debug
    appdata.py entry FILE PATH          the library entry for a folder
    appdata.py count FILE [--prefix P]  the number of games in the library

`entry` prints `id<TAB>title<TAB>engine<TAB>favorite`; the game id is the same
FNV-1a 64 the launcher uses (`uia.py stable-id`). Exit codes: 0 found, 2 bad
usage or unreadable file, 3 not found.
"""

import argparse
import json
import sys

EXIT_NOT_FOUND = 3


def load(path):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as error:
        sys.exit(f"appdata: cannot read {path}: {error}")
    except json.JSONDecodeError as error:
        sys.exit(f"appdata: {path} is not JSON: {error}")


def stable_id(path):
    # GameEntry.kt / susanoo_core::entry::stable_id: FNV-1a 64, `\\` as `/`.
    value = 0xCBF29CE484222325
    for byte in path.replace("\\", "/").encode("utf-8"):
        value ^= byte
        value = (value * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{value:016x}"


def dotted(document, key):
    value = document
    for part in key.split("."):
        if isinstance(value, list):
            try:
                value = value[int(part)]
                continue
            except (ValueError, IndexError):
                print(f"appdata: no key {key!r}", file=sys.stderr)
                sys.exit(EXIT_NOT_FOUND)
        if not isinstance(value, dict) or part not in value:
            print(f"appdata: no key {key!r}", file=sys.stderr)
            sys.exit(EXIT_NOT_FOUND)
        value = value[part]
    if isinstance(value, (dict, list)):
        print(json.dumps(value))
    elif isinstance(value, bool):
        print("true" if value else "false")
    elif value is None:
        print("null")
    else:
        print(value)


def entry(document, path):
    for game in document.get("games", []):
        if game.get("path") != path:
            continue
        print(
            "\t".join(
                [
                    game.get("id", ""),
                    game.get("title", ""),
                    game.get("engine", ""),
                    "true" if game.get("favorite") else "false",
                ]
            )
        )
        return 0
    print(f"appdata: the library has no game at {path!r}", file=sys.stderr)
    return EXIT_NOT_FOUND


def main(argv):
    parser = argparse.ArgumentParser(prog="appdata.py", description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    command = sub.add_parser("get", help="a JSON value by dotted key")
    command.add_argument("file")
    command.add_argument("key")

    command = sub.add_parser("entry", help="the library entry for a folder")
    command.add_argument("file")
    command.add_argument("path")

    command = sub.add_parser("count", help="how many games the library holds")
    command.add_argument("file")

    args = parser.parse_args(argv)
    document = load(args.file)
    if args.command == "get":
        dotted(document, args.key)
        return 0
    if args.command == "entry":
        return entry(document, args.path)
    print(len(document.get("games", [])))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
