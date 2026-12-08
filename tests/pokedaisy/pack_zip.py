#!/usr/bin/env python3
"""Packs the fixture folder into a ZIP the way a game's website hands one out: one top folder named after the
game's folder, Game.ini inside it. Entries are sorted and carry a fixed timestamp, so the same folder always gives
the same bytes (the ZIP's SHA-256 is printed for the record).

usage: pack_zip.py FOLDER ZIP_PATH
"""
import hashlib
import os
import sys
import zipfile

FIXED_TIME = (1980, 1, 1, 0, 0, 0)


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    folder, zip_path = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    top = os.path.basename(folder.rstrip(os.sep))
    files = []
    for dirpath, _dirnames, filenames in os.walk(folder):
        for name in filenames:
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, folder).replace(os.sep, "/")
            files.append((f"{top}/{rel}", full))
    files.sort()
    if not any(arc == f"{top}/Game.ini" for arc, _ in files):
        print("no Game.ini at the top of the folder", file=sys.stderr)
        return 1
    if os.path.exists(zip_path):
        os.remove(zip_path)
    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for arc, full in files:
            info = zipfile.ZipInfo(arc, date_time=FIXED_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            with open(full, "rb") as fh:
                zf.writestr(info, fh.read(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    with open(zip_path, "rb") as fh:
        digest = hashlib.sha256(fh.read()).hexdigest()
    print(f"packed {len(files)} files -> {zip_path} sha256={digest}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
