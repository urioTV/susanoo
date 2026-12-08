package dev.susanoo.app.controls

import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import kotlin.math.sqrt

/**
 * The pad's drawing, ported from the pre-Compose renderer
 * (`crates/susanoo-ui/src/gamepad.rs`, at c68799d), which reproduces the
 * `transparent` control style: outlined circles over the game, and a stroked
 * rounded-cross D-pad with outlined chevrons.
 *
 * The pure geometry ([roundedCross], [chevronPoints], [controlLabelSizeDp]) is
 * Kt code with no Compose in it, so the JVM tests can pin the numbers; the
 * `DrawScope` functions only paint what those functions return.
 *
 * Everything here is in **dp**, not in pixels: the caller sizes its box in dp,
 * so a `DrawScope` size is already dp on the pixel grid Compose gives it (the
 * density is applied by the layout, not here).
 */

/** Stroke width of a D-pad chevron relative to the chevron's size. */
const val CHEVRON_STROKE_RATIO = 0.17f

/** Chevron half-size relative to the D-pad size (`drawFreeDPad`: `size / 25`). */
const val CHEVRON_SIZE_RATIO = 1f / 25f

/** Chevron offset from the D-pad centre (`drawFreeDPad`: `size / 3`). */
const val CHEVRON_OFFSET_RATIO = 1f / 3f

/** Cross arm half-length (`drawFreeDPad`: `size * 0.48`). */
const val CROSS_ARM_RATIO = 0.48f

/** Cross arm half-width (`drawFreeDPad`: `size * 0.15`). */
const val CROSS_WIDTH_RATIO = 0.15f

/** Corner radius (division of the size) of the cross's outer corner (`size / 36`). */
const val CROSS_OUTER_RATIO = 1f / 36f

/** Corner radius (division of the size) of the cross's inner corners (`size / 45`). */
const val CROSS_INNER_RATIO = 1f / 45f

/**
 * D-pad outline width at 100 %, in dp (`drawFreeDPad`: `0.8 * scale`).
 *
 * The legacy renderer stroked in *points*, which are dp; a `DrawScope` measures
 * in pixels, so every stroke here is converted with `dp.toPx()` at draw time. A
 * stroke left in raw pixels is 2.4 times thinner at 390 dpi, which reads as a
 * dimmer, thinner ring than the legacy captures show.
 */
const val DPAD_STROKE_DP = 0.8f

/** Grid cell size relative to the D-pad size (`drawGridDPad`: `size * 0.42`). */
const val GRID_CELL_RATIO = 0.42f

/** Grid cell corner radius relative to the cell (`cell * 0.22`). */
const val GRID_CORNER_RATIO = 0.22f

/** Grid outline width at 100 %, in dp. */
const val GRID_STROKE_DP = 1.2f

/** The stick's thumb radius relative to its own radius (`drawJoystick`: `0.32`). */
const val STICK_THUMB_RATIO = 0.32f

/** How far the stick's thumb travels, as a fraction of its radius (`0.45`). */
const val STICK_TRAVEL_RATIO = 0.45f

/**
 * The label size inside a control of [diameterDp], in dp.
 *
 * The old renderer takes `min(30 % of the diameter, diameter / (0.55 * the
 * label's length, at least two characters))`, never below 8 dp: the label fills
 * roughly a third of the circle, and a long one shrinks to stay inside the
 * outline.
 */
fun controlLabelSizeDp(diameterDp: Float, label: String): Float {
    val byRatio = diameterDp * 0.30f
    val byLabel = diameterDp / (label.length.coerceAtLeast(2) * 0.55f)
    return minOf(byRatio, byLabel).coerceAtLeast(8f)
}

/**
 * The rounded cross outline: a plus
 * sign whose corners are rounded, concave on the inside.
 *
 * The two corner radii are drawn as quarter circles of four points each, so the
 * path is a closed polyline like the Rust one; the caller strokes it.
 */
fun roundedCross(centre: Offset, arm: Float, halfWidth: Float, outer: Float, inner: Float): List<Offset> {
    val cx = centre.x
    val cy = centre.y

    val left = cx - halfWidth
    val right = cx + halfWidth
    val top = cy - arm
    val bottom = cy + arm
    val upper = cy - halfWidth
    val lower = cy + halfWidth
    val farLeft = cx - arm
    val farRight = cx + arm

    val points = mutableListOf<Offset>()
    points += Offset(left + outer, top)

    points += Offset(right - outer, top)
    quad(points, right - outer, top, right, top + outer)

    points += Offset(right, upper - inner)
    quad(points, right, upper - inner, right + inner, upper)

    points += Offset(farRight - outer, upper)
    quad(points, farRight - outer, upper, farRight, upper + outer)

    points += Offset(farRight, lower - outer)
    quad(points, farRight, lower - outer, farRight - outer, lower)

    points += Offset(right + inner, lower)
    quad(points, right + inner, lower, right, lower + inner)

    points += Offset(right, bottom - outer)
    quad(points, right, bottom - outer, right - outer, bottom)

    points += Offset(left + outer, bottom)
    quad(points, left + outer, bottom, left, bottom - outer)

    points += Offset(left, lower + inner)
    quad(points, left, lower + inner, left - inner, lower)

    points += Offset(farLeft + outer, lower)
    quad(points, farLeft + outer, lower, farLeft, lower - outer)

    points += Offset(farLeft, upper + outer)
    quad(points, farLeft, upper + outer, farLeft + outer, upper)

    points += Offset(left - inner, upper)
    quad(points, left - inner, upper, left, upper - inner)

    points += Offset(left, top + outer)
    quad(points, left, top + outer, left + outer, top)
    return points
}

/**
 * Appends an approximated quadratic Bézier from ([fromX], [fromY]) to
 * ([toX], [toY]) whose control point is the corner the two edges meet at: the
 * four points per corner the Rust renderer emits (`quad`).
 */
private fun quad(points: MutableList<Offset>, fromX: Float, fromY: Float, toX: Float, toY: Float) {
    val horizontal = kotlin.math.abs(fromX - toX) > kotlin.math.abs(fromY - toY)
    val controlX = if (horizontal) fromX else toX
    val controlY = if (horizontal) toY else fromY
    val start = Offset(fromX, fromY)
    val end = Offset(toX, toY)

    val steps = 4
    for (step in 1..steps) {
        val t = step.toFloat() / steps
        val inverse = 1f - t
        points += Offset(
            inverse * inverse * start.x + 2f * inverse * t * controlX + t * t * end.x,
            inverse * inverse * start.y + 2f * inverse * t * controlY + t * t * end.y,
        )
    }
}

/**
 * A chevron pointing [direction] (the pad's direction bits), centred at
 * [centre], with [size] as its half-size: the three points of
 * `drawOutlineChevron`.
 */
fun chevronPoints(centre: Offset, size: Float, direction: Int): List<Offset> {
    val k = 0.55f * size
    return when (direction) {
        DIR_UP -> listOf(
            Offset(centre.x - size, centre.y + k),
            Offset(centre.x, centre.y - k),
            Offset(centre.x + size, centre.y + k),
        )
        DIR_DOWN -> listOf(
            Offset(centre.x - size, centre.y - k),
            Offset(centre.x, centre.y + k),
            Offset(centre.x + size, centre.y - k),
        )
        DIR_LEFT -> listOf(
            Offset(centre.x + k, centre.y - size),
            Offset(centre.x - k, centre.y),
            Offset(centre.x + k, centre.y + size),
        )
        else -> listOf(
            Offset(centre.x - k, centre.y - size),
            Offset(centre.x + k, centre.y),
            Offset(centre.x - k, centre.y + size),
        )
    }
}

/** A closed polyline as a [Path]: stroked for an outline, filled when lit. */
private fun List<Offset>.closedPath(): Path = Path().apply {
    if (isEmpty()) return@apply
    moveTo(first().x, first().y)
    for (index in 1 until size) lineTo(this@closedPath[index].x, this@closedPath[index].y)
    close()
}

/** Direction unit vector for a mask, zero when idle (the stick's thumb). */
private fun directionVector(directions: Int): Offset {
    val x = (if (directions and DIR_RIGHT != 0) 1 else 0) - (if (directions and DIR_LEFT != 0) 1 else 0)
    val y = (if (directions and DIR_DOWN != 0) 1 else 0) - (if (directions and DIR_UP != 0) 1 else 0)
    val length = sqrt((x * x + y * y).toFloat())
    return if (length == 0f) Offset.Zero else Offset(x / length, y / length)
}

/**
 * Draws the D-pad in [style] inside this box (which is exactly the D-pad's
 * size), lit where a direction is held.
 *
 * [scale] is the scale the pad is drawn at (the fitted one): strokes get
 * thinner as the pad shrinks, like the old renderer's `max(stroke * scale, 1)`.
 */
fun DrawScope.drawDpad(
    mask: Int,
    style: DpadStyle,
    outline: Color,
    opacity: Float,
    scale: Float = 1f,
) {
    when (style) {
        DpadStyle.CROSS -> drawCrossDpad(mask, outline, opacity, scale)
        DpadStyle.GRID -> drawGridDpad(mask, outline, opacity, scale)
        DpadStyle.STICK -> drawStickDpad(mask, outline, opacity, scale)
    }
}

/** The pad's ink at this opacity: white, as the old renderer draws its outlines. */
fun padInk(opacity: Float, strength: Float = 1f): Color =
    Color.White.copy(alpha = (opacity * strength).coerceIn(0f, 1f))

/** The rounded cross with outlined chevrons (`drawFreeDPad`). */
private fun DrawScope.drawCrossDpad(mask: Int, outline: Color, opacity: Float, scale: Float) {
    val centre = Offset(size.width / 2f, size.height / 2f)
    val side = size.minDimension

    val arm = side * CROSS_ARM_RATIO
    val halfWidth = side * CROSS_WIDTH_RATIO
    val outer = side * CROSS_OUTER_RATIO
    val inner = side * CROSS_INNER_RATIO
    val stroke = maxOf(DPAD_STROKE_DP * scale, 1f).dp.toPx()

    drawPath(
        roundedCross(centre, arm, halfWidth, outer, inner).closedPath(),
        outline.copy(alpha = (opacity * 0.92f).coerceIn(0f, 1f)),
        style = Stroke(width = stroke, cap = StrokeCap.Round),
    )

    val offset = side * CHEVRON_OFFSET_RATIO
    val chevron = side * CHEVRON_SIZE_RATIO
    // The legacy mixes points (its 1.5 dp floor) with pixels (the chevron ratio).
    val chevronStroke = maxOf(maxOf(1.5f * scale, 1f).dp.toPx(), chevron * CHEVRON_STROKE_RATIO)
    val directions = listOf(
        Offset(0f, -offset) to DIR_UP,
        Offset(offset, 0f) to DIR_RIGHT,
        Offset(0f, offset) to DIR_DOWN,
        Offset(-offset, 0f) to DIR_LEFT,
    )
    for ((delta, direction) in directions) {
        val lit = mask and direction != 0
        val strength = if (lit) 1f else 0.92f
        val colour = outline.copy(alpha = (opacity * strength).coerceIn(0f, 1f))
        drawPath(
            chevronPoints(centre + delta, chevron, direction).closedPath(),
            colour,
            style = Stroke(width = chevronStroke, cap = StrokeCap.Round),
        )
    }
}

/** Five rounded cells with chevrons (`drawGridDPad`); a held direction's chevron is filled. */
private fun DrawScope.drawGridDpad(mask: Int, outline: Color, opacity: Float, scale: Float) {
    val side = size.minDimension
    val centre = Offset(size.width / 2f, size.height / 2f)
    val cell = side * GRID_CELL_RATIO
    val corner = cell * GRID_CORNER_RATIO
    val stroke = maxOf(GRID_STROKE_DP * scale, 1f).dp.toPx()
    val line = outline.copy(alpha = (opacity * 0.92f).coerceIn(0f, 1f))

    for (delta in listOf(Offset.Zero, Offset(0f, -cell), Offset(cell, 0f), Offset(0f, cell), Offset(-cell, 0f))) {
        val at = centre + delta
        drawRoundRect(
            color = line,
            topLeft = Offset(at.x - cell / 2f, at.y - cell / 2f),
            size = Size(cell, cell),
            cornerRadius = CornerRadius(corner, corner),
            style = Stroke(width = stroke),
        )
    }

    val chevron = cell * 0.28f
    val gap = cell * 0.52f
    val directions = listOf(
        Offset(0f, -gap) to DIR_UP,
        Offset(gap, 0f) to DIR_RIGHT,
        Offset(0f, gap) to DIR_DOWN,
        Offset(-gap, 0f) to DIR_LEFT,
    )
    for ((delta, direction) in directions) {
        val points = chevronPoints(centre + delta, chevron, direction)
        if (mask and direction != 0) {
            drawPath(points.closedPath(), outline.copy(alpha = (opacity * 0.55f).coerceIn(0f, 1f)))
        } else {
            drawPath(points.closedPath(), line, style = Stroke(width = stroke))
        }
    }
}

/** A circle with a thumb (`drawJoystick`); the thumb follows the held direction. */
private fun DrawScope.drawStickDpad(mask: Int, outline: Color, opacity: Float, scale: Float) {
    val side = size.minDimension
    val centre = Offset(size.width / 2f, size.height / 2f)
    val radius = side / 2f
    val stroke = maxOf(GRID_STROKE_DP * scale, 1f).dp.toPx()
    val line = outline.copy(alpha = (opacity * 0.92f).coerceIn(0f, 1f))

    drawCircle(line, radius = radius, center = centre, style = Stroke(width = stroke))

    val thumb = centre + directionVector(mask) * (radius * STICK_TRAVEL_RATIO)
    val thumbRadius = radius * STICK_THUMB_RATIO
    drawCircle(Color.White.copy(alpha = (opacity * 0.35f).coerceIn(0f, 1f)), radius = thumbRadius, center = thumb)
    drawCircle(line, radius = thumbRadius, center = thumb, style = Stroke(width = stroke))
}
