package dev.susanoo.app.controls

import kotlin.math.abs
import kotlin.math.sqrt

/**
 * The free-form pad's geometry: where each control is, how big it is drawn,
 * how big its touch zone is, and which control a finger lands on.
 *
 * Port of `susanoo_core::gamepad` (`FreePad`, `FreeControl`, the hit tests).
 * Every length here is in dp, and positions are fractions of the surface, the
 * units the stored layouts use, so one layout fits every screen.
 */

/** Default D-pad diameter in dp. */
const val DEFAULT_DPAD_SIZE_DP = 140f

/** Smallest touch target diameter in dp, whatever the user's scale. */
const val MIN_TOUCH_DP = 48f

/** Width of a control's visible outline at 100 %, in dp (the old renderer's idle stroke). */
const val CONTROL_STROKE_DP = 0.75f

/** Width of a control's visible outline at 100 % while it is pressed. */
const val CONTROL_STROKE_PRESSED_DP = 0.9f

/**
 * How far a control's visible outline sits inside its authored diameter.
 *
 * A circular control insets its stroked oval by
 * `max(diameter * 0.04, 0.75 * stroke)`, so the outline is drawn *inside* the
 * authored size instead of straddling it: two circles exactly one diameter
 * apart read as separate. The Rust renderer (`susanoo-ui/src/gamepad.rs`)
 * keeps the same rule, and so does the Compose one.
 */
const val CONTROL_INSET_RATIO = 0.04f

/** The D-pad's name in messages about a layout (the editor's notices use it too). */
const val DPAD_NAME = "the D-pad"

/**
 * Two drawn items closer than this (in dp) count as touching, not overlapping:
 * a layout that is exactly one diameter apart still fits, and float rounding
 * cannot report a pair that is 1e-6 dp apart as an overlap.
 */
const val DRAWN_GAP_EPS_DP = 0.01f

/**
 * The gap the fit leaves between two circles it had to separate (in dp): a
 * fitted layout is drawn just clear, not tangent, so the outlines do not read as
 * one shape. A layout that already fits as authored keeps its own spacing.
 */
const val FIT_GAP_DP = 2f

/** How far past its touch radius a held pointer may wander before it lets go. */
const val HOLD_SLACK = 1.35f

/** Dead zone (fraction of the D-pad radius) before a direction starts. */
const val DIRECTION_THRESHOLD = 0.12f

/** Dead zone once a direction is held: keeps it from flickering at the centre. */
const val DIRECTION_HYSTERESIS = 0.10f

/** How much one axis must lead the other before a held direction changes axis. */
const val DIRECTION_AXIS_MARGIN = 0.08f

/** Screen orientation a layout was authored for. */
enum class Orientation { LANDSCAPE, PORTRAIT }

/** A pad surface's size in dp. */
data class PadSurface(val width: Float, val height: Float)

/** One free-positioned control. */
data class FreeControl(
    /** What it sends. */
    val key: PadKey,
    /** Label drawn inside the circle. */
    val label: String,
    /** Horizontal centre as a fraction of the surface width. */
    val x: Float,
    /** Vertical centre as a fraction of the surface height. */
    val y: Float,
    /** Diameter in dp. */
    val sizeDp: Float,
) {
    companion object {
        /** A control named as the layout files name keys; the label defaults to the key's. */
        fun named(name: String, label: String?, x: Float, y: Float, sizeDp: Float): FreeControl {
            val key = PadKey.fromName(name)
            return FreeControl(key, label ?: key.defaultLabel, x, y, sizeDp)
        }
    }
}

/** A free-form pad: positional controls plus the D-pad. */
data class FreePad(
    /** Positional controls, in draw order. */
    val controls: List<FreeControl>,
    /** D-pad centre as a fraction of the surface width. */
    val dpadX: Float,
    /** D-pad centre as a fraction of the surface height. */
    val dpadY: Float,
    /** D-pad diameter in dp. */
    val dpadSizeDp: Float,
) {
    /** Centre of a control in dp, or `null` for an index the layout does not have. */
    fun controlCentre(index: Int, surface: PadSurface): Pair<Float, Float>? =
        controls.getOrNull(index)?.let { it.x * surface.width to it.y * surface.height }

    /** Radius a control is drawn with, in dp: its outline, inside the authored size. */
    fun controlDrawRadius(index: Int, scale: Float): Float =
        controls.getOrNull(index)?.let { drawnRadius(it.sizeDp, scale) } ?: 0f

    /** D-pad centre in dp. */
    fun dpadCentre(surface: PadSurface): Pair<Float, Float> =
        dpadX * surface.width to dpadY * surface.height

    /** Radius the D-pad is drawn with, in dp (its box; the cross sits inside it). */
    fun dpadDrawRadius(scale: Float): Float = dpadSizeDp * scale / 2f

    /**
     * Distance from a control's centre to the nearest drawn edge of any other
     * control or the D-pad: the room its touch zone may grow into.
     */
    private fun controlClearance(index: Int, surface: PadSurface, scale: Float): Float {
        val centre = controlCentre(index, surface) ?: return 0f
        var clearance = Float.POSITIVE_INFINITY
        controls.forEachIndexed { other, control ->
            if (other == index) return@forEachIndexed
            val otherCentre = control.x * surface.width to control.y * surface.height
            val otherRadius = control.sizeDp * scale / 2f
            clearance = minOf(clearance, distance(centre, otherCentre) - otherRadius)
        }
        val dpad = dpadCentre(surface)
        return minOf(clearance, distance(centre, dpad) - dpadDrawRadius(scale))
    }

    /**
     * Radius of a control's touch zone in dp: at least [MIN_TOUCH_DP] across
     * where the neighbours leave room, never narrower than the drawing.
     */
    fun controlTouchRadius(index: Int, surface: PadSurface, scale: Float): Float {
        val draw = controlDrawRadius(index, scale)
        val clearance = controlClearance(index, surface, scale)
        return maxOf(draw, minOf(clearance, MIN_TOUCH_DP / 2f))
    }

    /** The D-pad's touch radius: the same rule as a control's. */
    fun dpadTouchRadius(surface: PadSurface, scale: Float): Float {
        val draw = dpadDrawRadius(scale)
        val centre = dpadCentre(surface)
        var clearance = Float.POSITIVE_INFINITY
        for (control in controls) {
            val otherCentre = control.x * surface.width to control.y * surface.height
            val otherRadius = control.sizeDp * scale / 2f
            clearance = minOf(clearance, distance(centre, otherCentre) - otherRadius)
        }
        return maxOf(draw, minOf(clearance, MIN_TOUCH_DP / 2f))
    }

    /**
     * Index of the control whose drawn circle contains the point. The nearest
     * centre wins; equal distances go to the lower index.
     */
    fun controlIndexAt(x: Float, y: Float, surface: PadSurface, scale: Float): Int? {
        var best: Pair<Float, Int>? = null
        controls.forEachIndexed { index, control ->
            val centre = control.x * surface.width to control.y * surface.height
            val radius = control.sizeDp * scale / 2f
            val reach = distance(x to y, centre)
            if (reach > radius) return@forEachIndexed
            val current = best
            if (current == null || reach < current.first || (reach == current.first && index < current.second)) {
                best = reach to index
            }
        }
        return best?.second
    }

    /** Index of the control whose *touch* zone contains the point. */
    fun touchControlIndexAt(x: Float, y: Float, surface: PadSurface, scale: Float): Int? {
        var best: Pair<Float, Int>? = null
        for (index in controls.indices) {
            val centre = controlCentre(index, surface) ?: continue
            val radius = controlTouchRadius(index, surface, scale).coerceAtLeast(1f)
            val reach = distance(x to y, centre)
            if (reach > radius) continue
            val fraction = reach / radius
            val current = best
            if (current == null || fraction < current.first || (fraction == current.first && index < current.second)) {
                best = fraction to index
            }
        }
        return best?.second
    }

    /** Whether the point falls inside the drawn D-pad circle. */
    fun dpadContains(x: Float, y: Float, surface: PadSurface, scale: Float): Boolean =
        distance(x to y, dpadCentre(surface)) <= dpadDrawRadius(scale)

    /** Whether the point falls inside the D-pad's touch zone. */
    fun dpadHit(x: Float, y: Float, surface: PadSurface, scale: Float): Boolean =
        distance(x to y, dpadCentre(surface)) <= dpadTouchRadius(surface, scale)

    /**
     * What a fresh touch at the point lands on. A drawn control wins over
     * everything, then grown zones, then the D-pad.
     */
    fun hit(x: Float, y: Float, surface: PadSurface, scale: Float): PadHit? {
        controlIndexAt(x, y, surface, scale)?.let { return PadHit.Control(it) }
        touchControlIndexAt(x, y, surface, scale)?.let { return PadHit.Control(it) }
        if (dpadHit(x, y, surface, scale)) return PadHit.Dpad
        return null
    }

    /**
     * Whether a held pointer may stay on [hit] at this point. The release zone
     * is [HOLD_SLACK] times the entry zone: a finger on an edge does not tap.
     */
    fun holds(hit: PadHit, x: Float, y: Float, surface: PadSurface, scale: Float): Boolean = when (hit) {
        is PadHit.Control -> {
            val centre = controlCentre(hit.index, surface)
            centre != null &&
                distance(x to y, centre) <= controlTouchRadius(hit.index, surface, scale) * HOLD_SLACK
        }
        PadHit.Dpad -> distance(x to y, dpadCentre(surface)) <=
            dpadTouchRadius(surface, scale) * HOLD_SLACK
    }

    companion object {
        /** The landscape layout a fresh preset starts with. */
        fun defaultLandscape(): FreePad = FreePad(
            dpadX = 0.155f,
            dpadY = 0.77f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
            controls = listOf(
                FreeControl.named("\$toggleFastForward", ">>", 0.913_929f, 0.435_607f, 40f),
                FreeControl.named("\$susanooKeyboard", "KEY", 0.913_929f, 0.300_607f, 40f),
                FreeControl.named("KeyA", null, 0.773_679f, 0.563_107f, 40f),
                FreeControl.named("KeyS", null, 0.833_179f, 0.563_107f, 40f),
                FreeControl.named("KeyD", null, 0.892_679f, 0.648_107f, 40f),
                FreeControl.named("Enter", null, 0.773_679f, 0.767_107f, 100f),
                FreeControl.named("KeyX", "Back", 0.879_929f, 0.826_607f, 84f),
                FreeControl.named("KeyZ", null, 0.692_929f, 0.856_357f, 54f),
                FreeControl.named("AltLeft", null, 0.079f, 0.553f, 40f),
            ),
        )

        /** The portrait layout. */
        fun defaultPortrait(): FreePad = FreePad(
            dpadX = 0.212f,
            dpadY = 0.827f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
            controls = listOf(
                FreeControl.named("\$toggleFastForward", ">>", 0.904_75f, 0.673_5f, 40f),
                FreeControl.named("\$susanooKeyboard", "KEY", 0.904_75f, 0.560_5f, 40f),
                FreeControl.named("KeyZ", null, 0.688f, 0.699f, 54f),
                FreeControl.named("KeyS", null, 0.811_25f, 0.737_25f, 40f),
                FreeControl.named("Enter", null, 0.688f, 0.784f, 100f),
                FreeControl.named("KeyX", "Back", 0.858f, 0.856_25f, 84f),
                FreeControl.named("AltLeft", null, 0.085f, 0.72f, 40f),
            ),
        )

        /** Susanoo's own layout: every key RGSS binds, in landscape. Preset slot 12. */
        fun rgssFullLandscape(): FreePad = FreePad(
            dpadX = 0.155f,
            dpadY = 0.77f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
            controls = listOf(
                FreeControl.named("ShiftLeft", "Shift", 0.615f, 0.42f, 54f),
                FreeControl.named("KeyQ", null, 0.715f, 0.42f, 54f),
                FreeControl.named("KeyW", null, 0.815f, 0.42f, 54f),
                FreeControl.named("\$susanooKeyboard", "KEY", 0.915f, 0.42f, 54f),
                FreeControl.named("KeyA", null, 0.615f, 0.60f, 54f),
                FreeControl.named("KeyS", null, 0.715f, 0.60f, 54f),
                FreeControl.named("KeyD", null, 0.815f, 0.60f, 54f),
                FreeControl.named("\$toggleFastForward", ">>", 0.915f, 0.60f, 54f),
                FreeControl.named("KeyZ", null, 0.615f, 0.78f, 54f),
                FreeControl.named("KeyX", "Back", 0.715f, 0.78f, 54f),
                FreeControl.named("Enter", null, 0.815f, 0.78f, 54f),
            ),
        )

        /** Susanoo's own layout in portrait: the same eleven keys in three columns. */
        fun rgssFullPortrait(): FreePad = FreePad(
            dpadX = 0.212f,
            dpadY = 0.827f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
            controls = listOf(
                FreeControl.named("ShiftLeft", "Shift", 0.555f, 0.54f, 54f),
                FreeControl.named("KeyQ", null, 0.7165f, 0.54f, 54f),
                FreeControl.named("KeyW", null, 0.878f, 0.54f, 54f),
                FreeControl.named("KeyA", null, 0.555f, 0.66f, 54f),
                FreeControl.named("KeyS", null, 0.7165f, 0.66f, 54f),
                FreeControl.named("KeyD", null, 0.878f, 0.66f, 54f),
                FreeControl.named("KeyZ", null, 0.555f, 0.78f, 54f),
                FreeControl.named("KeyX", "Back", 0.7165f, 0.78f, 54f),
                FreeControl.named("Enter", null, 0.878f, 0.78f, 54f),
                FreeControl.named("\$toggleFastForward", ">>", 0.555f, 0.90f, 54f),
                FreeControl.named("\$susanooKeyboard", "KEY", 0.7165f, 0.90f, 54f),
            ),
        )

        /** The layout for an orientation: the built-in pair of a slot. */
        fun forOrientation(orientation: Orientation): FreePad = when (orientation) {
            Orientation.LANDSCAPE -> defaultLandscape()
            Orientation.PORTRAIT -> defaultPortrait()
        }

        /** Susanoo's full layout for an orientation. */
        fun rgssFull(orientation: Orientation): FreePad = when (orientation) {
            Orientation.LANDSCAPE -> rgssFullLandscape()
            Orientation.PORTRAIT -> rgssFullPortrait()
        }
    }
}

/**
 * The radius a circle [sizeDp] across is *drawn* with at [scale], in dp.
 *
 * The outline is inset ([CONTROL_INSET_RATIO]) and never thinner than a pixel,
 * so a control always draws something, however small the surface or the scale.
 * Hit testing keeps using the authored diameter, so a press never has to hit
 * the visible line exactly.
 */
fun drawnRadius(sizeDp: Float, scale: Float, pressed: Boolean = false): Float {
    val diameter = sizeDp * scale
    val inset = maxOf(diameter * CONTROL_INSET_RATIO, 0.75f * controlStroke(scale, pressed))
    return maxOf(diameter / 2f - inset, 1f)
}

/** Width of a control's outline in dp: thinner at small scales, never below a pixel. */
fun controlStroke(scale: Float, pressed: Boolean = false): Float =
    maxOf((if (pressed) CONTROL_STROKE_PRESSED_DP else CONTROL_STROKE_DP) * scale, 1f)

/** One item the pad draws, as the size fit sees it: a centre in dp and a 100 % radius. */
data class PadDrawItem(val name: String, val x: Float, val y: Float, val radius: Float)

/**
 * Every item the pad draws on [surface], with the radius each would have at
 * 100 %: the controls and the D-pad, in draw order.
 */
fun FreePad.drawItems(surface: PadSurface): List<PadDrawItem> = buildList {
    controls.forEachIndexed { index, control ->
        val centre = controlCentre(index, surface) ?: return@forEachIndexed
        add(PadDrawItem(control.label, centre.first, centre.second, drawnRadius(control.sizeDp, 1f)))
    }
    val dpad = dpadCentre(surface)
    add(PadDrawItem(DPAD_NAME, dpad.first, dpad.second, dpadDrawRadius(1f)))
}

/**
 * The uniform factor the layout's sizes are multiplied by so that no two drawn
 * items overlap on [surface]: 1 when the layout fits as authored, smaller when
 * it does not.
 *
 * The factor is computed at 100 % from the **drawn** radii, so it does not
 * fight the player's scale slider, and it never moves a centre: positions are
 * the layout's own (a player's layout is drawn, never rewritten). Distances and
 * radii are linear in the factor, so one pass is exact. A layout that fits as
 * authored is not touched at all: the fit is only computed for a pair that
 * overlaps, and it then leaves [FIT_GAP_DP] of room.
 */
fun FreePad.fitFactor(surface: PadSurface): Float {
    val items = drawItems(surface)
    var fit = 1f
    for (first in items.indices) {
        for (second in first + 1 until items.size) {
            val a = items[first]
            val b = items[second]
            val reach = a.radius + b.radius
            if (reach <= 0f) continue
            val apart = distance(a.x to a.y, b.x to b.y)
            if (apart < reach - DRAWN_GAP_EPS_DP) {
                fit = minOf(fit, (apart / (reach + FIT_GAP_DP)).coerceAtLeast(0f))
            }
        }
    }
    return fit
}

/**
 * The drawn items that overlap each other at [scale], as name pairs and by how
 * much (in dp, positive). Empty for a layout that fits.
 *
 * The editor reports an authored layout this way; the pad itself draws such a
 * layout at its [fitFactor] instead, so a stored layout never has to be
 * rewritten to be usable.
 */
fun FreePad.overlappingPairs(surface: PadSurface, scale: Float = 1f): List<Triple<String, String, Float>> {
    val items = controls.mapIndexedNotNull { index, control ->
        controlCentre(index, surface)?.let {
            PadDrawItem(control.label, it.first, it.second, drawnRadius(control.sizeDp, scale))
        }
    } + dpadCentre(surface).let {
        PadDrawItem(DPAD_NAME, it.first, it.second, dpadDrawRadius(scale))
    }
    val pairs = mutableListOf<Triple<String, String, Float>>()
    for (first in items.indices) {
        for (second in first + 1 until items.size) {
            val a = items[first]
            val b = items[second]
            val overlap = a.radius + b.radius - distance(a.x to a.y, b.x to b.y)
            if (overlap > DRAWN_GAP_EPS_DP) pairs += Triple(a.name, b.name, overlap)
        }
    }
    return pairs
}

/** What a touch on the pad surface lands on. */
sealed class PadHit {
    /** A control, by index in [FreePad.controls]. */
    data class Control(val index: Int) : PadHit()

    /** The D-pad. */
    data object Dpad : PadHit()
}

/**
 * Everything the pad needs to draw and hit-test one frame: the layout, the
 * surface and the player's scale.
 *
 * [scale] is what the slider stores. What is drawn and touched is
 * [drawnScale]: the stored scale times [fit], the uniform reduction that keeps
 * a layout that is too large for its surface from drawing overlapping circles.
 * Both screens and the editor's preview go through this one value, so a
 * preview and the game agree.
 *
 * [fit] is normally the surface's own ([FreePad.fitFactor]). The editor's
 * preview passes 1: it draws a miniature of a phone surface (see
 * [PadPreviewGeometry]) on a box that is not the surface the layout has to fit,
 * and it sizes the whole pad by that surface's factor instead.
 */
data class PadGeometry(
    val pad: FreePad,
    val surface: PadSurface,
    val scale: Float,
    /** How much the sizes are reduced so that no two drawn items overlap on [surface]. */
    val fit: Float = pad.fitFactor(surface),
) {

    /** The scale everything is drawn and hit-tested at: the player's scale, fitted. */
    val drawnScale: Float get() = scale * fit

    /** What a fresh touch at ([x], [y]) dp lands on. */
    fun hit(x: Float, y: Float): PadHit? = pad.hit(x, y, surface, drawnScale)

    /** Whether a held pointer may stay on [hit] at this point. */
    fun holds(hit: PadHit, x: Float, y: Float): Boolean = pad.holds(hit, x, y, surface, drawnScale)
}

/** D-pad direction bits, matching `GamepadDPad`. */
const val DIR_UP = 1
const val DIR_DOWN = 2
const val DIR_LEFT = 4
const val DIR_RIGHT = 8

/** Direction from an offset inside the D-pad (dominant axis wins; dead zone first). */
fun directionAt(dx: Float, dy: Float): Int? {
    if (maxOf(abs(dx), abs(dy)) < DIRECTION_THRESHOLD) return null
    return dominantDirection(dx, dy)
}

/** The quadrant a point is in, without a dead zone. */
private fun dominantDirection(dx: Float, dy: Float): Int =
    if (abs(dx) > abs(dy)) {
        if (dx < 0f) DIR_LEFT else DIR_RIGHT
    } else if (dy < 0f) {
        DIR_UP
    } else {
        DIR_DOWN
    }

/**
 * Direction for a pointer that already holds [held] (0 for none). A smaller
 * dead zone keeps the held direction from flickering, a sign change on the
 * held axis flips at once, and the other axis must lead by the margin first.
 */
fun directionAtHeld(dx: Float, dy: Float, held: Int): Int? {
    val threshold = if (held == 0) DIRECTION_THRESHOLD else DIRECTION_HYSTERESIS
    if (maxOf(abs(dx), abs(dy)) < threshold) return null
    val dominant = dominantDirection(dx, dy)
    if (held == 0 || held == dominant) return dominant
    val ax = abs(dx)
    val ay = abs(dy)
    val (ownAxis, sameSide) = when (held) {
        DIR_LEFT -> ax to (dx < 0f)
        DIR_RIGHT -> ax to (dx > 0f)
        DIR_UP -> ay to (dy < 0f)
        else -> ay to (dy > 0f)
    }
    // The finger crossed the centre on the held axis: follow it at once.
    if (!sameSide) return dominant
    val otherAxis = if (held == DIR_LEFT || held == DIR_RIGHT) ay else ax
    return if (ownAxis + DIRECTION_AXIS_MARGIN >= otherAxis) held else dominant
}

private fun distance(a: Pair<Float, Float>, b: Pair<Float, Float>): Float {
    val dx = a.first - b.first
    val dy = a.second - b.second
    return sqrt(dx * dx + dy * dy)
}

/**
 * A rectangle in dp on the pad's surface, from its top-left corner.
 *
 * Used for the semantic bounds of the D-pad's directions: a UI test (or an
 * accessibility service) needs a rectangle where the pad only has a wedge.
 */
data class PadRect(val left: Float, val top: Float, val width: Float, val height: Float) {
    val right: Float get() = left + width
    val bottom: Float get() = top + height
    val centreX: Float get() = left + width / 2f
    val centreY: Float get() = top + height / 2f
}

/** One D-pad direction as a node: what it sends, its name for tags, and its bounds in dp. */
data class DpadDirectionNode(val name: String, val bit: Int, val bounds: PadRect)

/** The D-pad directions' names, in a stable order (tags are made from them). */
val DPAD_DIRECTIONS: List<String> = listOf("up", "down", "left", "right")

/**
 * The bounds of the D-pad's four direction nodes, in dp.
 *
 * The pad's own hit region is a circle and a direction is the wedge the finger
 * points into, which a rectangle cannot describe. Each node is therefore the
 * smallest stable rect that states *this direction* truthfully: a square of
 * quarter the D-pad's diameter, centred half a radius out along its own axis.
 * Its centre is on the axis, so hit-testing it resolves to exactly that
 * direction, and the four rects do not overlap (they meet at their corners), so
 * no point belongs to two directions.
 *
 * The rects are computed from the D-pad's drawn box, so they follow the scale,
 * the surface and the [PadGeometry] fit like the drawing does.
 */
fun FreePad.dpadDirectionNodes(surface: PadSurface, scale: Float): List<DpadDirectionNode> {
    val (cx, cy) = dpadCentre(surface)
    val radius = dpadDrawRadius(scale)
    val half = radius * 0.25f
    val reach = radius * 0.5f
    return listOf(
        DpadDirectionNode("up", DIR_UP, nodeAt(cx, cy - reach, half)),
        DpadDirectionNode("down", DIR_DOWN, nodeAt(cx, cy + reach, half)),
        DpadDirectionNode("left", DIR_LEFT, nodeAt(cx - reach, cy, half)),
        DpadDirectionNode("right", DIR_RIGHT, nodeAt(cx + reach, cy, half)),
    )
}

private fun nodeAt(x: Float, y: Float, half: Float): PadRect =
    PadRect(x - half, y - half, half * 2f, half * 2f)

/**
 * Whether a fresh touch on the pad may be claimed.
 *
 * A hidden pad and an inert one (the pad still drawn under the pause window,
 * where the pause overlay owns every touch) claim nothing: the same rule the
 * host applies, stated once so the pad, the overlay and the tests cannot
 * disagree. [onZone] is what the hit test answered.
 */
fun padClaimsTouch(padHidden: Boolean, inert: Boolean, onZone: Boolean): Boolean =
    !padHidden && !inert && onZone

/**
 * How strongly the pad is drawn while it is inert: dimmed well below the
 * player's opacity, so the pad under the pause window reads as a picture of the
 * controls rather than controls that can be pressed.
 */
const val INERT_OPACITY = 0.4f

/** The opacity the pad is drawn at: the player's setting, dimmed while it is inert. */
fun padDrawnOpacity(opacity: Float, inert: Boolean): Float =
    if (inert) opacity * INERT_OPACITY else opacity
