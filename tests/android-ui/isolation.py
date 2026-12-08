#!/usr/bin/env python3
"""Check that a device run touched only the package it was asked to test.

    isolation.py CALLS-LOG SELECTED-PACKAGE

CALLS-LOG is the stub's record of adb calls (one call per line, arguments
joined by spaces). The rules:

  * the run names the selected package;
  * it never names the other allowlisted package as an application id;
  * it never clears, installs or uninstalls anything.

An application id is a bare "dev.susanoo.app" token: followed by a space, a
quote, a slash or the end of the line. A class name (dev.susanoo.app.launcher...)
keeps the namespace and is not a token, and the clone's package
dev.susanoo.app.parity is a token of its own.

Exit codes: 0 the rules hold, 1 a rule is broken (named on stderr), 2 bad usage.
"""

import re
import sys

ALLOWED = ("dev.susanoo.app", "dev.susanoo.app.parity")
TOKEN = re.compile(r"(?<![\w.])dev\.susanoo\.app(?=[\s'\"/]|$)", re.MULTILINE)
WIPE = re.compile(r"\bpm (clear|uninstall|install)\b|\buninstall\b", re.MULTILINE)


def check(calls, selected):
    """Return a list of broken rules (empty when the run is isolated)."""
    problems = []
    if selected not in ALLOWED:
        return [f"{selected} is not an allowlisted package"]
    if selected not in calls:
        problems.append(f"the run never named {selected}")
    if selected != "dev.susanoo.app" and TOKEN.search(calls):
        problems.append("the run named the default package dev.susanoo.app as an application id")
    if selected == "dev.susanoo.app" and "dev.susanoo.app.parity" in calls:
        problems.append("the run named the clone dev.susanoo.app.parity")
    wipe = WIPE.search(calls)
    if wipe:
        problems.append(f"the run changed installs or data: {wipe.group(0)!r}")
    return problems


def main(argv):
    if len(argv) != 2:
        print("usage: isolation.py CALLS-LOG SELECTED-PACKAGE", file=sys.stderr)
        return 2
    try:
        with open(argv[0], encoding="utf-8") as handle:
            calls = handle.read()
    except OSError as error:
        print(f"isolation: cannot read {argv[0]}: {error}", file=sys.stderr)
        return 2
    problems = check(calls, argv[1])
    for problem in problems:
        print(f"isolation: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
