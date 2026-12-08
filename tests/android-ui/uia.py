#!/usr/bin/env python3
"""Query a uiautomator window dump for the Compose launcher's test tags.

The launcher exposes its stable test tags as accessibility resource ids
(`Modifier.semantics { testTagsAsResourceId = true }` in `LauncherApp`, the
names in `LauncherTags.kt`), so `uiautomator dump` is the screen: these
subcommands turn that XML into answers a shell test can assert on, without a
pixel coordinate anywhere.

    uia.py stable-id PATH                 the game id the launcher would use
    uia.py ids XML                        every resource id on the screen
    uia.py find XML --tag TAG [--text S]  matching nodes, TSV, one per line
    uia.py find XML --text-exact S        a node by its exact text, its own or its
                                          children's (a Compose button draws its label
                                          in a child TextView)
    uia.py find XML --desc-exact S        a node by its exact content description
                                          (the pad's and the bar's accessible
                                          labels, e.g. ">>", "Key D")
    uia.py center XML --tag TAG           "x y" of the node's bounds
    uia.py center XML --text-exact S      the same, found by its text
    uia.py center XML --desc-exact S      the same, found by its content description
    uia.py text XML --tag TAG [--subtree] the node's text
    uia.py count XML --prefix PREFIX      number of ids starting with PREFIX
    uia.py attr XML --tag TAG --name N    one attribute of a node ("true"/"false")
    uia.py contract --kotlin K --script S check every tag S uses is declared in K

Exit codes are part of the interface: 0 found, 2 bad usage or unreadable file,
3 not found. Failures print one line to stderr, so a script can put it in its
report as it is.

A node's text is what `uiautomator` reports as `text`; for a tagged container
(the search field, a card) the interesting text can sit on the children, and
`--subtree` joins them.
"""

import argparse
import re
import sys
import xml.etree.ElementTree as ET

BOUNDS = re.compile(r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]")
WHITESPACE = re.compile(r"\s+")

EXIT_NOT_FOUND = 3


def flat(text):
    """One line: uiautomator text can hold newlines, a TSV consumer cannot."""
    return WHITESPACE.sub(" ", text or "").strip()


def load(path):
    try:
        return ET.parse(path).getroot()
    except OSError as error:
        sys.exit(f"uia: cannot read {path}: {error}")
    except ET.ParseError as error:
        sys.exit(f"uia: {path} is not a uiautomator dump: {error}")


def nodes(root):
    yield from root.iter("node")


def bounds(node):
    match = BOUNDS.search(node.get("bounds", ""))
    if match is None:
        return None
    return tuple(int(value) for value in match.groups())


def node_text(node, subtree):
    if not subtree:
        return flat(node.get("text"))
    texts = [flat(node.get("text"))]
    texts += [flat(child.get("text")) for child in node.iter("node")]
    return " ".join(text for text in texts if text)


def find(root, tag=None, contains=None, exact=None, desc=None, desc_contains=None):
    """Nodes by resource id, exact text, or (part of) a content description."""
    for node in nodes(root):
        if tag is not None and node.get("resource-id") != tag:
            continue
        # A Compose button draws its label in a child TextView: the visible text is
        # the node's own text or, when that is empty, its children's.
        if exact is not None and flat(node.get("text")) != exact and node_text(node, subtree=True) != exact:
            continue
        if desc is not None and flat(node.get("content-desc")) != desc:
            continue
        if desc_contains and desc_contains not in flat(node.get("content-desc")):
            continue
        if contains and contains not in node_text(node, subtree=True):
            continue
        yield node


def cmd_ids(root, _args):
    seen = sorted({node.get("resource-id") for node in nodes(root) if node.get("resource-id")})
    for identifier in seen:
        print(identifier)
    return 0


def described(args):
    parts = []
    if args.tag is not None:
        parts.append(f"resource-id={args.tag!r}")
    if args.exact_text is not None:
        parts.append(f"text={args.exact_text!r}")
    if getattr(args, "exact_desc", None) is not None:
        parts.append(f"content-desc={args.exact_desc!r}")
    if getattr(args, "desc_contains", None) is not None:
        parts.append(f"content-desc containing {args.desc_contains!r}")
    if getattr(args, "text", None) is not None:
        parts.append(f"text containing {args.text!r}")
    return " and ".join(parts) or "any node"


def cmd_find(root, args):
    matches = list(find(root, args.tag, args.text, args.exact_text, args.exact_desc, args.desc_contains))
    if not matches:
        print(f"uia: no node with {described(args)}", file=sys.stderr)
        return EXIT_NOT_FOUND
    for node in matches:
        area = bounds(node)
        where = ",".join(str(value) for value in area) if area else ""
        print(f"{node.get('resource-id')}\t{node_text(node, subtree=True)}\t{where}")
    return 0


def cmd_center(root, args):
    matches = list(find(root, args.tag, None, args.exact_text, args.exact_desc, args.desc_contains))
    if not matches:
        print(f"uia: no node with {described(args)}", file=sys.stderr)
        return EXIT_NOT_FOUND
    area = bounds(matches[0])
    if area is None:
        print(f"uia: the node ({described(args)}) has no bounds", file=sys.stderr)
        return EXIT_NOT_FOUND
    x1, y1, x2, y2 = area
    if x2 <= x1 or y2 <= y1:
        print(f"uia: the node ({described(args)}) has empty bounds {area}", file=sys.stderr)
        return EXIT_NOT_FOUND
    print(f"{(x1 + x2) // 2} {(y1 + y2) // 2}")
    return 0


def cmd_text(root, args):
    matches = list(find(root, args.tag, None))
    if not matches:
        print(f"uia: no node with resource-id={args.tag!r}", file=sys.stderr)
        return EXIT_NOT_FOUND
    # A tagged container whose text is on its children (the search field) has
    # an empty `text` of its own; --subtree is how a caller asks for that.
    print(node_text(matches[0], args.subtree))
    return 0


def cmd_attr(root, args):
    matches = list(find(root, args.tag))
    if not matches:
        print(f"uia: no node with resource-id={args.tag!r}", file=sys.stderr)
        return EXIT_NOT_FOUND
    value = matches[0].get(args.name)
    if value is None:
        print(f"uia: node {args.tag!r} has no {args.name!r} attribute", file=sys.stderr)
        return EXIT_NOT_FOUND
    print(flat(value) or "false")
    return 0


def cmd_count(root, args):
    if args.prefix:
        count = sum(1 for node in nodes(root) if (node.get("resource-id") or "").startswith(args.prefix))
    else:
        count = sum(1 for node in nodes(root) if node.get("resource-id") == args.tag)
    print(count)
    return 0


def cmd_stable_id(args):
    # `stableId` in GameEntry.kt / `susanoo_core::entry::stable_id`: FNV-1a 64
    # over the path with `\` replaced by `/`, 16 lowercase hex digits.
    value = 0xCBF29CE484222325
    for byte in args.path.replace("\\", "/").encode("utf-8"):
        value ^= byte
        value = (value * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    print(f"{value:016x}")
    return 0


KOTLIN_VALUE = re.compile(r'^\s*const val\s+(\w+)\s*=\s*"([^"]*)"', re.MULTILINE)
KOTLIN_PREFIX = re.compile(
    r'fun\s+\w+\([^)]*\)(?:\s*:\s*[A-Za-z0-9_.]+)?\s*=\s*"([^"]*)\$[^"]*"'
)

# The tag namespaces the launcher owns, and the helpers whose first argument
# is a tag. Reading only those arguments keeps file names (`game-library.json`,
# `library-session.json`) and prose out of the contract.
TAG_IN_CALL = re.compile(
    r'ui_[a-z_]+\s+"?((?:engine|game|launcher|library|menu|setting|settings|storage|picker)-[a-z0-9-]*)"?'
)
# The scripts keep their handles in named constants (PAUSE_TAG=engine-pause,
# SPEED_TAG_PREFIX=engine-pause-speed-) and pass those to the helpers; a
# quoted assignment with a tag namespace is the same statement of intent as a
# literal argument.
TAG_ASSIGNMENT = re.compile(
    r'^\s*[A-Z][A-Z0-9_]*="((?:engine|game|launcher|library|menu|setting|settings|storage|picker)-[a-z0-9-]*)"',
    re.MULTILINE,
)


def declared_tag_words(kotlin_paths):
    values = set()
    prefixes = set()
    for kotlin_path in kotlin_paths:
        try:
            source = open(kotlin_path, encoding="utf-8").read()
        except OSError as error:
            print(f"uia: cannot read {kotlin_path}: {error}", file=sys.stderr)
            return None
        values |= {match.group(2) for match in KOTLIN_VALUE.finditer(source)}
        prefixes |= {match.group(1) for match in KOTLIN_PREFIX.finditer(source)}
    return values, prefixes


def cmd_contract(args):
    declared = declared_tag_words(args.kotlin)
    if declared is None:
        return 2
    values, prefixes = declared
    used = set()
    for script in args.script:
        try:
            source = open(script, encoding="utf-8").read()
        except OSError as error:
            print(f"uia: cannot read {script}: {error}", file=sys.stderr)
            return 2
        for match in TAG_IN_CALL.finditer(source):
            used.add(match.group(1))
        for match in TAG_ASSIGNMENT.finditer(source):
            used.add(match.group(1))
    unknown = sorted(
        tag
        for tag in used
        if tag not in values and tag not in args.by_function and not (tag.endswith("-") and tag in prefixes)
    )
    if unknown:
        for tag in unknown:
            print(
                f"uia: tag {tag!r} is used by {', '.join(args.script)} but not declared in "
                f"{', '.join(args.kotlin)}",
                file=sys.stderr,
            )
        return EXIT_NOT_FOUND
    print(f"{len(used)} tag(s) used, all declared in {', '.join(args.kotlin)}")
    return 0


def main(argv):
    parser = argparse.ArgumentParser(prog="uia.py", description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    def dump_command(name, handler, help_text):
        command = sub.add_parser(name, help=help_text)
        command.add_argument("xml")
        command.set_defaults(handler=handler)
        return command

    dump_command("ids", cmd_ids, "every resource id on the screen")

    command = dump_command("find", cmd_find, "matching nodes as TSV")
    command.add_argument("--tag")
    command.add_argument("--text", help="the node's text contains this")
    command.add_argument("--text-exact", dest="exact_text", help="the node's text is exactly this")
    command.add_argument("--desc-exact", dest="exact_desc", help="the node's content description is exactly this")
    command.add_argument("--desc-contains", dest="desc_contains", help="the node's content description contains this")

    command = dump_command("center", cmd_center, "the centre of a node's bounds")
    command.add_argument("--tag")
    command.add_argument("--text-exact", dest="exact_text", help="find the node by its exact text")
    command.add_argument("--desc-exact", dest="exact_desc", help="find the node by its exact content description")
    command.add_argument("--desc-contains", dest="desc_contains", help="find the node by part of its content description")

    command = dump_command("text", cmd_text, "a node's text")
    command.add_argument("--tag", required=True)
    command.add_argument("--subtree", action="store_true")

    command = dump_command("attr", cmd_attr, "one attribute of a tagged node")
    command.add_argument("--tag", required=True)
    command.add_argument("--name", required=True)

    command = dump_command("count", cmd_count, "how many nodes carry a tag or a prefix")
    command.add_argument("--tag")
    command.add_argument("--prefix")

    command = sub.add_parser("stable-id", help="the launcher's id for a game path")
    command.add_argument("path")
    command.set_defaults(handler=lambda _root, args: cmd_stable_id(args))

    command = sub.add_parser("contract", help="check a script's tags against the Kotlin tag declarations")
    command.add_argument("--kotlin", action="append", required=True)
    command.add_argument("--script", action="append", required=True)
    command.add_argument("--by-function", action="append", default=[], metavar="TAG",
                         help="a tag the code makes with a function (PadTags.dpadDirection), named exactly; "
                              "the caller checks its names against the code")
    command.set_defaults(handler=lambda _root, args: cmd_contract(args))

    args = parser.parse_args(argv)
    if args.command == "count" and not (args.tag or args.prefix):
        parser.error("count needs --tag or --prefix")
    if args.command in ("find", "center") and (
        args.tag is None
        and args.exact_text is None
        and getattr(args, "exact_desc", None) is None
        and getattr(args, "desc_contains", None) is None
    ):
        parser.error(f"{args.command} needs --tag, --text-exact, --desc-exact or --desc-contains")
    root = load(args.xml) if hasattr(args, "xml") else None
    return args.handler(root, args)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
