package dev.susanoo.app.controls

import kotlin.math.abs
import kotlin.math.floor

/**
 * Snapping and overlap rules for the pad editor.
 *
 * Port of `susanoo_core::pad_snap`. A dragged centre snaps to the nearest useful
 * guide (the D-pad, the surface centre, another control's axis) and, failing
 * that, to a coarse grid. A control is never left on top of another one: the
 * snapped position is nudged in grid steps to free room, and a drag whose
 * result still overlaps is refused by the caller.
 *
 * Positions are fractions of the surface, the units a layout stores.
 */
object PadSnap {
    /** Grid step: a control snaps to 1/24 of the surface unless a guide is nearer. */
    const val GRID = 1f / 24f

    /** How close (in surface fractions) a position must be to a guide. */
    const val SNAP = 0.02f

    /** Controls keep a small margin from the edges. */
    const val MARGIN = 0.03f

    /** Grid steps tried when nudging off a neighbour. */
    internal const val SEPARATE_STEPS = 12
}

/** A point or a size as fractions of the surface (x, y). */
data class Fraction(val x: Float, val y: Float)

/**
 * Another item a dragged control must not sit on top of. [radius] is half the
 * drawn size per axis, as surface fractions (a fraction of the width is not a
 * fraction of the height).
 */
data class Occupant(val centre: Fraction, val radius: Fraction)

/** Snaps one axis: a nearby guide wins, otherwise the grid; then the margin. */
private fun snapAxis(value: Float, guides: List<Float>): Float {
    val guide = guides
        .filter { abs(it - value) <= PadSnap.SNAP }
        .minByOrNull { abs(it - value) }
    val snapped = guide ?: (floor(value / PadSnap.GRID + 0.5f) * PadSnap.GRID)
    return snapped.coerceIn(PadSnap.MARGIN, 1f - PadSnap.MARGIN)
}

/** Whether a circle of [radius] centred at [at] overlaps [other] (with the gap). */
fun collides(at: Fraction, radius: Fraction, other: Occupant): Boolean {
    // The summed radii, with a 10 % gap so buttons do not touch.
    val reachX = maxOf(radius.x + other.radius.x, 1e-4f) * 1.1f
    val reachY = maxOf(radius.y + other.radius.y, 1e-4f) * 1.1f
    val dx = (at.x - other.centre.x) / reachX
    val dy = (at.y - other.centre.y) / reachY
    return dx * dx + dy * dy < 1f
}

/** Clamps a centre to the margins, so the control stays on the surface. */
fun clampToMargin(at: Fraction): Fraction = Fraction(
    at.x.coerceIn(PadSnap.MARGIN, 1f - PadSnap.MARGIN),
    at.y.coerceIn(PadSnap.MARGIN, 1f - PadSnap.MARGIN),
)

/**
 * Moves a snapped centre off its neighbours, in grid steps. Horizontal nudges
 * are tried first (a row of buttons is the common case), then vertical ones.
 * Best effort: a surface packed too tightly keeps the snapped position.
 */
private fun separate(position: Fraction, radius: Fraction, others: List<Occupant>): Fraction {
    fun overlaps(at: Fraction) = others.any { collides(at, radius, it) }
    if (!overlaps(position)) return position
    for (axis in 0..1) {
        for (step in 1..PadSnap.SEPARATE_STEPS) {
            val offset = step * PadSnap.GRID
            for (direction in listOf(1f, -1f)) {
                val candidate = if (axis == 0) {
                    val x = (position.x + direction * offset).coerceIn(PadSnap.MARGIN, 1f - PadSnap.MARGIN)
                    if (x == position.x) continue
                    Fraction(x, position.y)
                } else {
                    val y = (position.y + direction * offset).coerceIn(PadSnap.MARGIN, 1f - PadSnap.MARGIN)
                    if (y == position.y) continue
                    Fraction(position.x, y)
                }
                if (!overlaps(candidate)) return candidate
            }
        }
    }
    return position
}

/**
 * Snaps a dragged centre. [others] are the other items (the dragged one is not
 * among them); [dpad] is the guide for the right-hand cluster; [radius] is the
 * dragged item's half size.
 */
fun snapPosition(
    position: Fraction,
    others: List<Occupant>,
    dpad: Fraction,
    radius: Fraction,
): Fraction {
    val xGuides = listOf(dpad.x, 0.5f) + others.map { it.centre.x }
    val yGuides = listOf(dpad.y, 0.5f) + others.map { it.centre.y }
    val snapped = Fraction(snapAxis(position.x, xGuides), snapAxis(position.y, yGuides))
    return separate(snapped, radius, others)
}
