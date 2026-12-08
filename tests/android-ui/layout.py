#!/usr/bin/env python3
"""Layout rules for the on-screen game pad, read from a uiautomator dump.

The pad's buttons are drawn circles. In the Compose pad (`controls/
OnScreenControls.kt`, agent/controls 71b182f) each button's semantics box is
exactly its drawn circle: a square of side `2 r`, centred on the button, so its
bounds are the circle's bounding square and the circle is the inscribed one.
A D-pad is one box (its drawn cross fits that square; its four directions are
accessibility actions, not nodes) unless the tree carries per-direction nodes
(`game-controls-dpad-up|down|left|right`, when they are requested and drawn).

    layout.py overlap XML [--root TAG] [--margin PX] [--screen WxH] [--preset NAME]
    layout.py hit    XML [--root TAG] [--screen WxH]

`overlap` checks the rules, each on its own report line:

  direction the centre of each D-pad direction node (game-controls-dpad-up|down|
            left|right, squares that state the direction) lies in no other
            direction node. The squares may meet at their corners.
  overlap   two drawn shapes share area. Two circles overlap when their centres
            are nearer than the sum of their radii (touching is not overlap); a
            circle and a rectangle, when the circle reaches into the rectangle;
            two rectangles, when they share area. A shape inside another (a
            D-pad's direction nodes inside the D-pad) is nested, not an overlap.
  subzone   a D-pad direction node must lie inside its D-pad.
  margin    every button's bounds lie at least `--margin` pixels inside the
            screen on every side (the safe area).
  screen    every button has bounds, and they lie on the screen.
  preset    with `--preset NAME`, every D-pad's content description ends in
            `, NAME`. Without it the preset is only reported.

`hit` is the tree's z-order: uiautomator lists nodes in drawing order, later
ones on top. For each button, the points at its centre and at half its radius
in eight directions must be hit first by that button; a point where a shape
listed later covers it is reported as occluded. This is a model of the tree,
not of the touch path: the pad's real touch zones are grown (48 dp, drawn
button first, then the grown zone, then the D-pad), and only the emulator run
(tests/pad/LAYOUT-PROTOCOL.md) shows what a tap at a point really reaches.

Exit codes: 0 every rule holds, 1 a rule is broken (each violation printed),
2 bad usage or unreadable file, 3 the root tag is not on the screen.
"""

import argparse
import math
import re
import sys
import xml.etree.ElementTree as ET

BOUNDS = re.compile(r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]")
DPAD_PREFIX = "Directional pad"
# The SHOW PAD affordance: the one control with its own 24 dp minimum (see --affordance-margin).
AFFORDANCE_PREFIX = "Show the on-screen pad"
DPAD_DIRECTION = re.compile(r"^game-controls-dpad-(up|down|left|right)$")
SQUARE_TOLERANCE = 2  # px: a bounding box this close to square is a circle
EPSILON = 0.5  # px: rounding in uiautomator's integer bounds
DIRECTIONS = 8
EXIT_OK, EXIT_BROKEN, EXIT_USAGE, EXIT_NOT_FOUND = 0, 1, 2, 3


def rect_of(node):
    match = BOUNDS.search(node.get("bounds", ""))
    if match is None:
        return None
    return tuple(int(value) for value in match.groups())


def area(rect):
    x1, y1, x2, y2 = rect
    return max(0, x2 - x1) * max(0, y2 - y1)


def inside(inner, outer):
    return inner[0] >= outer[0] and inner[1] >= outer[1] and inner[2] <= outer[2] and inner[3] <= outer[3]


def label(node):
    desc = " ".join((node.get("content-desc") or "").split())
    text = " ".join((node.get("text") or "").split())
    return desc or text or node.get("resource-id") or node.get("class", "node")


def parse_screen(text):
    match = re.fullmatch(r"(\d+)x(\d+)", text or "")
    if not match:
        raise argparse.ArgumentTypeError(f"--screen wants WIDTHxHEIGHT, got {text!r}")
    return int(match.group(1)), int(match.group(2))


class Shape:
    """A drawn button: a circle when its bounds are square, else a rectangle."""

    def __init__(self, node, rect, parent, order):
        self.node = node
        self.rect = rect
        self.parent = parent
        self.order = order  # drawing order: the document order, later is on top
        self.name = label(node)
        self.direction = bool(DPAD_DIRECTION.match(node.get("resource-id") or ""))
        x1, y1, x2, y2 = rect
        width, height = x2 - x1, y2 - y1
        # A direction node is a square that states its direction (its centre is
        # on the axis, see PadTags.dpadDirection), not a drawn circle: a rectangle.
        self.circle = abs(width - height) <= SQUARE_TOLERANCE and not self.direction
        self.cx = (x1 + x2) / 2.0
        self.cy = (y1 + y2) / 2.0
        self.radius = min(width, height) / 2.0

    def contains(self, x, y):
        if self.circle:
            return math.hypot(x - self.cx, y - self.cy) <= self.radius
        x1, y1, x2, y2 = self.rect
        return x1 <= x < x2 and y1 <= y < y2


def overlaps(a, b):
    if a.circle and b.circle:
        return math.hypot(a.cx - b.cx, a.cy - b.cy) + EPSILON < a.radius + b.radius
    if a.circle or b.circle:
        circle, box = (a, b) if a.circle else (b, a)
        x1, y1, x2, y2 = box.rect
        nearest_x = min(max(circle.cx, x1), x2)
        nearest_y = min(max(circle.cy, y1), y2)
        return math.hypot(circle.cx - nearest_x, circle.cy - nearest_y) + EPSILON < circle.radius
    return area(intersection(a.rect, b.rect)) > 0


def intersection(a, b):
    return (max(a[0], b[0]), max(a[1], b[1]), min(a[2], b[2]), min(a[3], b[3]))


def find_root(root, tag):
    for node in root.iter("node"):
        if node.get("resource-id") == tag:
            return node
    return None


def collect(root_node):
    """The pad's shapes in drawing order, with their parent nodes."""
    parents = {child: parent for parent in root_node.iter() for child in parent}
    shapes = []
    order = 0
    for node in root_node.iter("node"):
        if node is root_node:
            continue
        rect = rect_of(node)
        desc = node.get("content-desc") or ""
        rid = node.get("resource-id") or ""
        is_button = node.get("clickable") == "true" or desc.startswith(DPAD_PREFIX) or DPAD_DIRECTION.match(rid)
        if not is_button or not label(node) or label(node) == node.get("class"):
            order += 1
            continue
        shapes.append(Shape(node, rect, parents.get(node), order))
        order += 1
    return shapes, parents


def is_ancestor(candidate, node, parents):
    current = parents.get(node)
    while current is not None:
        if current is candidate:
            return True
        current = parents.get(current)
    return False


def screen_of(root, given):
    if given is not None:
        return given
    top = root.find("node")
    rect = rect_of(top) if top is not None else None
    if rect is None:
        return None
    return rect[2], rect[3]


def check(root, root_tag, margin, screen, preset, safe=(0, 0, 0, 0), affordance_margin=0):
    """Return (violations, notes) for the pad under `root_tag`."""
    violations, notes = [], []
    root_node = find_root(root, root_tag)
    width_height = screen_of(root, screen)
    if width_height is None:
        return ["screen: the dump has no bounds for the screen"], notes
    width, height = width_height
    shapes, parents = collect(root_node)

    usable = []
    for shape in shapes:
        rect = shape.rect
        if rect is None or area(rect) == 0:
            violations.append(f"screen: {shape.name!r} has no bounds")
            continue
        if rect[0] < 0 or rect[1] < 0 or rect[2] > width or rect[3] > height:
            violations.append(f"screen: {shape.name!r} {rect} is not on the {width}x{height} screen")
            continue
        # The control's own margin: none by default (a control may sit at the edge,
        # as the legacy pad does). SHOW PAD keeps its own 24 dp minimum.
        left, top, right, bottom = safe
        if shape.name.startswith(AFFORDANCE_PREFIX):
            margin_here = max(affordance_margin, 0)
        else:
            margin_here = margin
        if (rect[0] < left + margin_here or rect[1] < top + margin_here or
                rect[2] > width - right - margin_here or rect[3] > height - bottom - margin_here):
            violations.append(f"margin: {shape.name!r} {rect} is inside the {margin_here}px margin of the safe region")
        usable.append(shape)

    for shape in usable:
        parent = shape.parent
        if parent is not None and (parent.get("content-desc") or "").startswith(DPAD_PREFIX):
            parent_rect = rect_of(parent)
            if parent_rect is not None and not inside(shape.rect, parent_rect):
                violations.append(f"subzone: {shape.name!r} {shape.rect} lies outside its D-pad {parent_rect}")

    circles = sum(1 for shape in usable if shape.circle)
    directions = [shape for shape in usable if shape.direction]
    # The direction squares may meet at their corners; what must hold is that each
    # direction's centre resolves to that direction, so no other square covers it.
    for shape in directions:
        for other in directions:
            if other is not shape and other.contains(shape.cx, shape.cy):
                violations.append(f"direction: the centre of {shape.name!r} is inside {other.name!r}")
    for i, a in enumerate(usable):
        for b in usable[i + 1:]:
            if a.direction and b.direction:
                continue
            if is_ancestor(a.node, b.node, parents) or is_ancestor(b.node, a.node, parents):
                continue
            if overlaps(a, b):
                violations.append(f"overlap: {a.name!r} {a.rect} and {b.name!r} {b.rect} share drawn area")

    dpads = [shape for shape in usable if (shape.node.get("content-desc") or "").startswith(DPAD_PREFIX)]
    presets = [shape.name.rsplit(",", 1)[1].strip() if "," in shape.name else "" for shape in dpads]
    if preset is not None:
        for shape, name in zip(dpads, presets):
            if name != preset:
                violations.append(f"preset: {shape.name!r} is not the preset {preset!r}")
        if not dpads:
            violations.append(f"preset: no D-pad on the screen to show the preset {preset!r}")
    notes.append(f"{len(usable)} button(s) on {width}x{height}: {circles} circle(s), margin {margin}px, root {root_tag}")
    notes.append(f"D-pad preset: {', '.join(p or '?' for p in presets) if presets else 'no D-pad'}")
    return violations, notes


def hit_points(shape):
    """The centre and eight points at half the radius (circle) or the centre of each side."""
    points = [(shape.cx, shape.cy)]
    if shape.circle:
        for k in range(DIRECTIONS):
            angle = 2 * math.pi * k / DIRECTIONS
            points.append((shape.cx + math.cos(angle) * shape.radius / 2,
                           shape.cy + math.sin(angle) * shape.radius / 2))
    else:
        x1, y1, x2, y2 = shape.rect
        points += [((x1 + x2) / 2, y1 + 1), ((x1 + x2) / 2, y2 - 1), (x1 + 1, (y1 + y2) / 2), (x2 - 1, (y1 + y2) / 2)]
    return points


def occlusions(root, root_tag, screen):
    root_node = find_root(root, root_tag)
    shapes, _ = collect(root_node)
    problems, checked = [], 0
    for shape in shapes:
        if shape.rect is None or area(shape.rect) == 0:
            continue
        for x, y in hit_points(shape):
            checked += 1
            # Drawing order: the last shape that covers the point is the one on top.
            covering = [other for other in shapes if other.rect and area(other.rect) and other.contains(x, y)]
            if not covering:
                continue
            top = max(covering, key=lambda other: other.order)
            if top is not shape and not (top.parent is shape.node):
                problems.append(
                    f"occluded: {shape.name!r} at ({x:.0f},{y:.0f}) is hit first by {top.name!r}"
                )
                break
    return problems, checked


def cover_rects(cover_root, prefix):
    """The rectangles that cover the pad: the window's own content.

    The window's root (the node whose resource id is `prefix`, e.g. engine-pause)
    is drawn over the whole screen, so it is not the cover: its descendants are,
    each smaller than the screen. A node that is not under the root, or is as big
    as the screen, is left out.
    """
    if cover_root is None or not prefix:
        return []
    screen = screen_of(cover_root, None)
    if screen is None:
        return []
    screen_area = screen[0] * screen[1]
    rects = []
    for root_node in cover_root.iter("node"):
        if not (root_node.get("resource-id") or "").startswith(prefix):
            continue
        for node in root_node.iter("node"):
            if node is root_node:
                continue
            rect = rect_of(node)
            if rect is not None and 0 < area(rect) < 0.9 * screen_area:
                rects.append(rect)
    return rects


def circles(root, root_tag, avoid_root=None, avoid_prefix=None, avoid_margin=0):
    """The drawn circles of the pad's buttons: cx, cy, r (pixels), as "cx,cy,r" lines.

    The D-pad (a cross, not a circle) and the direction squares are left out. A
    circle that lies under the pause window (the content under the `avoid_prefix`
    root on `avoid_root`, inflated by `avoid_margin` pixels: the window's panel
    padding) is left out too: the window is drawn over the pad, and its pixels are
    not the pad's.
    """
    root_node = find_root(root, root_tag)
    if root_node is None:
        return None
    shapes, _ = collect(root_node)
    avoid = cover_rects(avoid_root, avoid_prefix)
    out = []
    for shape in shapes:
        if shape.direction or (shape.node.get("content-desc") or "").startswith(DPAD_PREFIX):
            continue
        if not shape.circle or shape.rect is None:
            continue
        x1, y1, x2, y2 = shape.rect
        under_window = any(
            x1 < ax2 + avoid_margin and x2 > ax1 - avoid_margin and y1 < ay2 + avoid_margin and y2 > ay1 - avoid_margin
            for ax1, ay1, ax2, ay2 in avoid
        )
        if under_window:
            continue
        out.append(f"{shape.cx:.1f},{shape.cy:.1f},{shape.radius:.1f}")
    return out


def parse_safe(text):
    try:
        values = tuple(int(part) for part in text.split(","))
    except ValueError:
        values = ()
    if len(values) != 4 or any(value < 0 for value in values):
        raise argparse.ArgumentTypeError(f"--safe wants L,T,R,B (four non-negative pixel insets), got {text!r}")
    return values


def main(argv):
    parser = argparse.ArgumentParser(prog="layout.py", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    circle_cmd = sub.add_parser("circles", help="the pad's drawn circles, cx,cy,r per line")
    circle_cmd.add_argument("xml", help="the pad's dump (taken while the pad is drawn)")
    circle_cmd.add_argument("--root", default="game-controls-root")
    circle_cmd.add_argument("--avoid-xml", help="a dump of the screen that covers part of the pad (the pause)")
    circle_cmd.add_argument("--avoid-prefix", help="the covering nodes' resource-id prefix, e.g. engine-pause")
    circle_cmd.add_argument("--avoid-margin", type=int, default=0,
                            help="pixels the window's panel extends beyond its content (default 0)")
    for name in ("overlap", "hit"):
        command = sub.add_parser(name)
        command.add_argument("xml")
        command.add_argument("--root", default="game-controls-root", help="the pad's root resource id")
        command.add_argument("--screen", type=parse_screen, help="WIDTHxHEIGHT (default: the dump's root)")
        if name == "overlap":
            command.add_argument("--margin", type=int, default=0,
                                 help="margin every control keeps from the safe region's edge, in pixels (default 0: "
                                      "a control may sit at the edge, as the legacy pad does)")
            command.add_argument("--affordance-margin", type=int, default=0,
                                 help="the margin of the SHOW PAD affordance alone, in pixels (the app's 24 dp "
                                      "minimum at the device's density; default 0)")
            command.add_argument("--safe", default="0,0,0,0",
                                 help="the safe region's insets L,T,R,B in pixels (default 0,0,0,0: the whole screen)")
            command.add_argument("--preset", help="the D-pad preset every D-pad must carry")
    args = parser.parse_args(argv)
    try:
        root = ET.parse(args.xml).getroot()
    except OSError as error:
        print(f"layout: cannot read {args.xml}: {error}", file=sys.stderr)
        return EXIT_USAGE
    except ET.ParseError as error:
        print(f"layout: {args.xml} is not a uiautomator dump: {error}", file=sys.stderr)
        return EXIT_USAGE
    if args.command == "circles":
        avoid_root = None
        if args.avoid_xml:
            try:
                avoid_root = ET.parse(args.avoid_xml).getroot()
            except (OSError, ET.ParseError) as error:
                print(f"layout: cannot read {args.avoid_xml}: {error}", file=sys.stderr)
                return EXIT_USAGE
        found = circles(root, args.root, avoid_root, args.avoid_prefix, args.avoid_margin)
        if found is None:
            print(f"layout: no node with resource-id={args.root!r}", file=sys.stderr)
            return EXIT_NOT_FOUND
        if not found:
            print("layout: no drawn circle is clear of the cover", file=sys.stderr)
            return EXIT_NOT_FOUND
        for line in found:
            print(line)
        return EXIT_OK
    if find_root(root, args.root) is None:
        print(f"layout: no node with resource-id={args.root!r}", file=sys.stderr)
        return EXIT_NOT_FOUND
    if args.command == "hit":
        problems, checked = occlusions(root, args.root, args.screen)
        for problem in problems:
            print(f"layout: {problem}")
        print(f"layout: {checked} point(s) tested against the drawing order")
        if problems:
            print(f"layout: {len(problems)} button(s) occluded")
            return EXIT_BROKEN
        print("layout: no button is occluded in the tree")
        return EXIT_OK
    safe = parse_safe(args.safe)
    violations, notes = check(root, args.root, args.margin, args.screen, args.preset, safe, args.affordance_margin)
    for note in notes:
        print(f"layout: {note}")
    for violation in violations:
        print(f"layout: {violation}")
    if violations:
        print(f"layout: {len(violations)} rule(s) broken")
        return EXIT_BROKEN
    print("layout: every rule holds")
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
