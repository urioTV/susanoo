#!/usr/bin/env python3
"""Compare a launcher screenshot with a reference, side by side, tolerantly.

The visual acceptance does not ask for pixel identity: text is rasterised by
the platform's font stack, so two correct renderings of the same label differ
at the glyph edges. The comparison therefore works on block averages (the
picture is reduced by `--factor`, so glyph edges melt into their block), and it
accepts a screen when

  * the mean absolute difference over all channels is at most `--max-mean`
    (0-255 scale), and
  * at most `--max-bad` of the blocks differ by more than `--tol` in any
    channel.

Both images must have the same size. The size is the orientation: a reference
captured in portrait and a screen in landscape are not compared, and the
reason is printed (the reference's orientation is part of what is preserved).

    visual.py info PNG
    visual.py compare REF ACTUAL [--sbs OUT.png] [--factor N] [--tol N]
                      [--max-mean X] [--max-bad F] [--ignore x1,y1,x2,y2]...

Exit codes: 0 the screens match, 1 they differ, 2 they cannot be compared
(unreadable, not a PNG, another size, an unsupported PNG layout).

Only the standard library: the PNG reader handles 8-bit RGB and RGBA, not
interlaced, which is what `adb exec-out screencap -p` writes and what the
reference captures are made of.
"""

import argparse
import struct
import sys
import zlib

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
CHANNELS = {2: 3, 6: 4}
EXIT_MATCH, EXIT_DIFFER, EXIT_CANNOT = 0, 1, 2


class CannotCompare(Exception):
    pass


def read_png(path):
    """Return (width, height, channels, rows) with rows as bytearrays, unfiltered."""
    try:
        with open(path, "rb") as handle:
            data = handle.read()
    except OSError as error:
        raise CannotCompare(f"cannot read {path}: {error}")
    if not data.startswith(PNG_SIGNATURE):
        raise CannotCompare(f"{path} is not a PNG")
    pos = len(PNG_SIGNATURE)
    header = None
    idat = []
    while pos + 8 <= len(data):
        length, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    if header is None:
        raise CannotCompare(f"{path} has no IHDR")
    width, height, depth, colour, _compression, _filter, interlace = header
    if depth != 8 or colour not in CHANNELS or interlace != 0:
        raise CannotCompare(
            f"{path}: unsupported PNG layout (bit depth {depth}, colour type {colour}, interlace {interlace})"
        )
    channels = CHANNELS[colour]
    stride = width * channels
    raw = zlib.decompress(b"".join(idat))
    rows = []
    previous = bytearray(stride)
    offset = 0
    for _ in range(height):
        kind = raw[offset]
        line = bytearray(raw[offset + 1:offset + 1 + stride])
        offset += 1 + stride
        if kind == 1:  # Sub
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif kind == 2:  # Up
            for i in range(stride):
                line[i] = (line[i] + previous[i]) & 0xFF
        elif kind == 3:  # Average
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + previous[i]) >> 1)) & 0xFF
        elif kind == 4:  # Paeth
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = previous[i]
                c = previous[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                predictor = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + predictor) & 0xFF
        elif kind != 0:
            raise CannotCompare(f"{path}: unknown PNG filter {kind}")
        rows.append(line)
        previous = line
    return width, height, channels, rows


def write_png(path, width, height, rgb_rows):
    """Write 8-bit RGB rows (each a bytes-like of width*3) as a PNG."""
    raw = bytearray()
    for row in rgb_rows:
        raw.append(0)
        raw += row

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    payload = PNG_SIGNATURE
    payload += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    payload += chunk(b"IDAT", zlib.compress(bytes(raw), 6))
    payload += chunk(b"IEND", b"")
    with open(path, "wb") as handle:
        handle.write(payload)


def rgb_of(rows, channels):
    """The RGB rows of an image, alpha dropped."""
    if channels == 3:
        return rows
    out = []
    for row in rows:
        out.append(bytearray(row[i] for i in range(len(row)) if i % 4 != 3))
    return out


def block_means(rgb, width, height, factor, ignore):
    """Per-block RGB means, the block grid, and which blocks are not ignored.

    A block is ignored when its centre lies in one of the `ignore` rectangles.
    """
    blocks_x = (width + factor - 1) // factor
    blocks_y = (height + factor - 1) // factor
    means = []
    keep = []
    for by in range(blocks_y):
        y0, y1 = by * factor, min(height, by * factor + factor)
        cy = (y0 + y1) // 2
        for bx in range(blocks_x):
            x0, x1 = bx * factor, min(width, bx * factor + factor)
            cx = (x0 + x1) // 2
            ignored = any(a <= cx < c and b <= cy < d for a, b, c, d in ignore)
            keep.append(not ignored)
            sums = [0, 0, 0]
            count = 0
            for y in range(y0, y1):
                row = rgb[y]
                for x in range(x0, x1):
                    i = x * 3
                    sums[0] += row[i]
                    sums[1] += row[i + 1]
                    sums[2] += row[i + 2]
                    count += 1
            means.append(tuple(s // count for s in sums) if count else (0, 0, 0))
    return means, keep, blocks_x, blocks_y


def parse_ignore(text):
    values = [int(part) for part in text.split(",")]
    if len(values) != 4 or values[2] <= values[0] or values[3] <= values[1]:
        raise argparse.ArgumentTypeError(f"--ignore wants x1,y1,x2,y2 with x2>x1 and y2>y1, got {text!r}")
    return tuple(values)


def compare(reference, actual, factor, tol, max_mean, max_bad, ignore, sbs):
    ref_w, ref_h, ref_c, ref_rows = read_png(reference)
    act_w, act_h, act_c, act_rows = read_png(actual)
    if (ref_w, ref_h) != (act_w, act_h):
        orientation = "orientation" if (ref_w, ref_h) == (act_h, act_w) else "size"
        raise CannotCompare(
            f"the {orientation} differs: reference {ref_w}x{ref_h}, screen {act_w}x{act_h} "
            "(only the same size, in the same orientation, is compared)"
        )
    ref_rgb = rgb_of(ref_rows, ref_c)
    act_rgb = rgb_of(act_rows, act_c)
    ref_means, keep, blocks_x, blocks_y = block_means(ref_rgb, ref_w, ref_h, factor, ignore)
    act_means, _, _, _ = block_means(act_rgb, act_w, act_h, factor, ignore)
    total = 0
    bad = 0
    considered = 0
    for index, (r, a) in enumerate(zip(ref_means, act_means)):
        if not keep[index]:
            continue
        considered += 1
        diffs = [abs(r[k] - a[k]) for k in range(3)]
        total += sum(diffs)
        if max(diffs) > tol:
            bad += 1
    if considered == 0:
        raise CannotCompare("every block is ignored: nothing to compare")
    mean = total / (considered * 3)
    bad_fraction = bad / considered
    matched = mean <= max_mean and bad_fraction <= max_bad
    if sbs:
        write_side_by_side(sbs, ref_rgb, act_rgb, ref_w, ref_h)
    return matched, mean, bad_fraction, considered, len(ignore)


def write_side_by_side(path, ref_rgb, act_rgb, width, height, gap=16):
    rows = []
    for y in range(height):
        row = bytearray(ref_rgb[y])
        row += bytes([255, 0, 255]) * gap
        row += act_rgb[y]
        rows.append(row)
    write_png(path, width * 2 + gap, height, rows)


def luminance(rgb, x, y):
    row = rgb[y]
    i = x * 3
    return 0.299 * row[i] + 0.587 * row[i + 1] + 0.114 * row[i + 2]


def median(values):
    values = sorted(values)
    return values[len(values) // 2] if values else 0.0


def ring_at(width, height, cx, cy, radius, step_degrees, half_band, pixel):
    """Per angle: the peak luminance of the picture on the ring of `radius` (+- half_band).

    `pixel` maps (x, y) -> luminance; returns a list of one peak per angle (angles
    whose ring is off the image are dropped).
    """
    import math

    peaks = []
    for degrees in range(0, 360, step_degrees):
        angle = math.radians(degrees)
        values = []
        for offset in range(-half_band, half_band + 1):
            x = int(round(cx + math.cos(angle) * (radius + offset)))
            y = int(round(cy + math.sin(angle) * (radius + offset)))
            if 0 <= x < width and 0 <= y < height:
                values.append(pixel(x, y))
        if values:
            peaks.append(max(values))
    return peaks


def background_at(width, height, cx, cy, radius, step_degrees, outside_from, outside_to, pixel):
    """Per angle: the peak luminance in a band just outside the ring.

    The same statistic as the outline's peak, so a textured background is not
    judged brighter than a bare one: a noisy picture gives the same ratio on both
    sides of the comparison.
    """
    import math

    peaks = []
    for degrees in range(0, 360, step_degrees):
        angle = math.radians(degrees)
        values = []
        for offset in range(outside_from, outside_to + 1):
            x = int(round(cx + math.cos(angle) * (radius + offset)))
            y = int(round(cy + math.sin(angle) * (radius + offset)))
            if 0 <= x < width and 0 <= y < height:
                values.append(pixel(x, y))
        if values:
            peaks.append(max(values))
    return peaks


def outline_radius(width, height, cx, cy, drawn_radius, step_degrees, pre_pixel, low, high):
    """The radius (pixels) at which the picture's outline is drawn, searched in [low, high] x drawn_radius.

    The outline is drawn inside the drawn circle (the renderer's outline inset), so
    the search covers the inside of the semantics circle. The radius with the
    brightest median ring over all angles is the outline; a circle with no outline
    gives a flat profile, and the caller sees its contrast as about 1.
    """
    best_radius, best_value = None, -1.0
    start = int(drawn_radius * low)
    stop = int(drawn_radius * high)
    for candidate in range(max(start, 2), stop + 1):
        peaks = ring_at(width, height, cx, cy, candidate, step_degrees, 1, pre_pixel)
        if len(peaks) < 8:
            continue
        value = median(peaks)
        if value > best_value:
            best_radius, best_value = candidate, value
    return best_radius


def dimmed_metrics(pre_rgb, paused_rgb, width, height, circles, step, half_band=2,
                   low=0.5, high=1.05, outside_from=6, outside_to=10):
    """Per circle: (cx, cy, drawn radius, outline radius, paused/pre ratio, contrast before, contrast in the pause).

    The outline is found in the picture before the pause (outline_radius) and
    measured at that same radius in both pictures: its peak per angle, against the
    background just outside it. A stroke the scrim dims gives a ratio below 1 and
    keeps its contrast; a stroke that is gone keeps a contrast of about 1.
    """
    def pre_pixel(x, y):
        return luminance(pre_rgb, x, y)

    def paused_pixel(x, y):
        return luminance(paused_rgb, x, y)

    rows = []
    for cx, cy, drawn in circles:
        radius = outline_radius(width, height, cx, cy, drawn, step, pre_pixel, low, high)
        if radius is None:
            rows.append((cx, cy, drawn, None, None, None, None))
            continue
        pre_peaks = ring_at(width, height, cx, cy, radius, step, half_band, pre_pixel)
        paused_peaks = ring_at(width, height, cx, cy, radius, step, half_band, paused_pixel)
        pre_back = background_at(width, height, cx, cy, radius, step, outside_from, outside_to, pre_pixel)
        paused_back = background_at(width, height, cx, cy, radius, step, outside_from, outside_to, paused_pixel)
        if len(pre_peaks) < 8 or len(paused_peaks) < 8:
            rows.append((cx, cy, drawn, radius, None, None, None))
            continue
        pre_ring = median(pre_peaks)
        paused_ring = median(paused_peaks)
        ratio = paused_ring / pre_ring if pre_ring > 0 else None
        contrast_pre = pre_ring / max(median(pre_back), 1.0)
        contrast_paused = paused_ring / max(median(paused_back), 1.0)  # the same statistic on both sides
        rows.append((cx, cy, drawn, radius, ratio, contrast_pre, contrast_paused))
    return rows


def parse_circle(text):
    try:
        cx, cy, radius = (float(part) for part in text.split(","))
    except ValueError:
        raise argparse.ArgumentTypeError(f"--circle wants cx,cy,r, got {text!r}")
    if radius <= 0:
        raise argparse.ArgumentTypeError(f"--circle radius must be positive, got {text!r}")
    return cx, cy, radius


def dimmed_main(args):
    try:
        width, height, pre_channels, pre_rows = read_png(args.pre)
        pw, ph, paused_channels, paused_rows = read_png(args.paused)
    except CannotCompare as error:
        print(f"visual: cannot judge the dimming: {error}", file=sys.stderr)
        return EXIT_CANNOT
    if (width, height) != (pw, ph):
        print(f"visual: cannot judge the dimming: sizes differ ({width}x{height} and {pw}x{ph})", file=sys.stderr)
        return EXIT_CANNOT
    pre_rgb = rgb_of(pre_rows, pre_channels)
    paused_rgb = rgb_of(paused_rows, paused_channels)
    rows = dimmed_metrics(pre_rgb, paused_rgb, width, height, args.circle, args.step)
    judged = [row for row in rows if row[4] is not None]
    if not judged:
        print("visual: cannot judge the dimming: no circle is on the screen", file=sys.stderr)
        return EXIT_CANNOT
    cannot = []
    failed = []
    passed = []
    for cx, cy, drawn, found, ratio, contrast_pre, contrast_paused in rows:
        label = f"circle at ({cx:.0f},{cy:.0f}) r {drawn:.0f}"
        if ratio is None:
            failed.append(f"{label}: no outline found on the picture before the pause")
            continue
        if contrast_pre < args.contrast_min:
            cannot.append(f"{label}: its outline is not visible before the pause (contrast {contrast_pre:.2f})")
            continue
        line = (f"{label} (outline r {found:.0f}): paused/pre {ratio:.2f} "
                f"(band {args.dim_min}-{args.dim_max}), contrast {contrast_paused:.2f}")
        if (args.dim_min <= ratio <= args.dim_max) and contrast_paused >= args.contrast_min:
            passed.append(line)
        else:
            failed.append(line)
    # Every circle is judged, or the whole result is "cannot judge": a circle the
    # picture cannot show is never dropped from the verdict.
    if failed:
        for line in failed:
            print(f"visual: not dimmed {line}")
        return EXIT_DIFFER
    if cannot:
        for line in cannot:
            print(f"visual: cannot judge {line}", file=sys.stderr)
        return EXIT_CANNOT
    for line in passed:
        print(f"visual: dimmed {line}")
    print(f"visual: {len(passed)} of {len(rows)} outline(s) dimmed under the pause and still standing out")
    return EXIT_MATCH


def main(argv):
    parser = argparse.ArgumentParser(prog="visual.py", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    info = sub.add_parser("info", help="a PNG's size")
    info.add_argument("png")
    dim = sub.add_parser("dimmed", help="a pad drawn under a scrim: its outlines dimmed, not removed")
    dim.add_argument("pre", help="the screenshot before the pause")
    dim.add_argument("paused", help="the screenshot while paused")
    dim.add_argument("--circle", action="append", default=[], type=parse_circle, required=True,
                     help="a button's drawn circle cx,cy,r in screen pixels (from the pre-pause tree)")
    dim.add_argument("--step", type=int, default=10, help="degrees between outline samples (default 10)")

    dim.add_argument("--dim-min", dest="dim_min", type=float, default=0.2,
                     help="least paused/pre luminance ratio of an outline (default 0.2)")
    dim.add_argument("--dim-max", dest="dim_max", type=float, default=0.6,
                     help="largest paused/pre ratio: above it the pad was not dimmed (default 0.6)")
    dim.add_argument("--contrast-min", dest="contrast_min", type=float, default=1.25,
                     help="least outline/background contrast: below it the outline is not drawn (default 1.25)")
    cmp_ = sub.add_parser("compare", help="compare a reference with a screen")
    cmp_.add_argument("reference")
    cmp_.add_argument("actual")
    cmp_.add_argument("--sbs", help="write the reference and the screen side by side here")
    cmp_.add_argument("--factor", type=int, default=4, help="block size for the comparison (default 4)")
    cmp_.add_argument("--tol", type=int, default=24, help="per-channel block difference that counts as bad")
    cmp_.add_argument("--max-mean", type=float, default=6.0, help="largest accepted mean difference")
    cmp_.add_argument("--max-bad", type=float, default=0.02, help="largest accepted fraction of bad blocks")
    cmp_.add_argument("--ignore", action="append", default=[], type=parse_ignore,
                      help="a rectangle x1,y1,x2,y2 (screen pixels) left out, e.g. a live count")
    args = parser.parse_args(argv)
    try:
        if args.command == "info":
            width, height, channels, _ = read_png(args.png)
            print(f"{width}x{height} {'rgb' if channels == 3 else 'rgba'}")
            return EXIT_MATCH
        if args.command == "dimmed":
            return dimmed_main(args)
        if args.factor < 1:
            parser.error("--factor must be at least 1")
        matched, mean, bad_fraction, considered, ignored = compare(
            args.reference, args.actual, args.factor, args.tol,
            args.max_mean, args.max_bad, args.ignore, args.sbs,
        )
    except CannotCompare as error:
        print(f"visual: cannot compare: {error}", file=sys.stderr)
        return EXIT_CANNOT
    verdict = "match" if matched else "differ"
    print(
        f"visual: {verdict} mean {mean:.2f} (max {args.max_mean}) "
        f"bad {bad_fraction:.4f} (max {args.max_bad}) over {considered} blocks, "
        f"{ignored} ignored rectangle(s)"
    )
    if args.sbs:
        print(f"visual: side by side {args.sbs}")
    return EXIT_MATCH if matched else EXIT_DIFFER


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
