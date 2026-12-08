package dev.susanoo.app.controls

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The rendering geometry, pinned to the pre-Compose renderer
 * (`crates/susanoo-ui/src/gamepad.rs` at c68799d). The numbers are that
 * renderer's: a change here is a visual change and has to be deliberate.
 */
class PadRenderTest {
    @Test
    fun aControlIsDrawnInsideItsAuthoredDiameter() {
        // GamepadButton.drawTransparentCircularControl: the oval is inset by 4 %
        // of the diameter, so the stroke sits inside the authored size.
        assertEquals(46f, drawnRadius(100f, 1f), 1e-4f)
        assertEquals(24.84f, drawnRadius(54f, 1f), 1e-4f)
        assertEquals(18.4f, drawnRadius(40f, 1f), 1e-4f)
        // At 30 % the stroke floor (never below 1 dp) is what insets the circle.
        assertEquals(40f * 0.3f / 2f - 0.75f, drawnRadius(40f, 0.3f), 1e-4f)
        // Never nothing: a control on a tiny surface still draws a dot.
        assertEquals(1f, drawnRadius(1f, 0.1f), 1e-4f)
    }

    @Test
    fun theStrokesAreDpAndTheDrawingConvertsThem() {
        // The legacy renderer stroked in points (= dp). A DrawScope measures in
        // pixels, so every stroke must be converted at draw time; leaving one in
        // raw pixels makes the ring 2.4x thinner at 390 dpi, which the device
        // side-by-side saw as roughly half the legacy pad's ink.
        val density = Density(2.4375f)
        assertEquals(1f, controlStroke(1f), 1e-4f)
        assertEquals(2.4375f, with(density) { controlStroke(1f).dp.toPx() }, 1e-3f)
        assertEquals(2.4375f * 0.8f, with(density) { DPAD_STROKE_DP.dp.toPx() }, 1e-3f)
        assertEquals(2.4375f * 1.2f, with(density) { GRID_STROKE_DP.dp.toPx() }, 1e-3f)
        // The measured legacy Control ring: 2 to 3 px at 390 dpi, full brightness.
        assertTrue(with(density) { controlStroke(1f).dp.toPx() } in 2f..3f)
    }

    @Test
    fun theOutlineIsThinnerThanADpAndNeverInvisible() {
        assertEquals(1f, controlStroke(1f), 1e-4f)
        assertEquals(1f, controlStroke(0.3f), 1e-4f)
        assertEquals(1f, controlStroke(1f, pressed = true), 1e-4f)
        assertEquals(1.35f * 0.9f, controlStroke(1.35f, pressed = true), 1e-4f)
        assertEquals(1.35f * 0.75f, controlStroke(1.35f), 1e-4f)
    }

    @Test
    fun aLabelFillsAboutAThirdOfItsCircle() {
        // The Rust renderer: min(30 % of the diameter, diameter / (0.55 * length)),
        // never below 8 dp.
        assertEquals(30f, controlLabelSizeDp(100f, "Enter"), 1e-4f)
        assertEquals(54f * 0.30f, controlLabelSizeDp(54f, "Back"), 1e-4f)
        assertEquals(54f * 0.30f, controlLabelSizeDp(54f, "Shift"), 1e-4f)
        // A long label is what shrinks below the ratio: "Backspace" on 54 dp.
        assertEquals(54f / (9 * 0.55f), controlLabelSizeDp(54f, "Backspace"), 1e-4f)
        // A long label on a small button shrinks, but not below 8 dp.
        assertEquals(8f, controlLabelSizeDp(20f, "Backspace"), 1e-4f)
    }

    @Test
    fun theRoundedCrossFitsTheDpadsBox() {
        val side = 140f
        val centre = Offset(side / 2f, side / 2f)
        val points = roundedCross(
            centre,
            arm = side * CROSS_ARM_RATIO,
            halfWidth = side * CROSS_WIDTH_RATIO,
            outer = side * CROSS_OUTER_RATIO,
            inner = side * CROSS_INNER_RATIO,
        )
        // The start point, then a corner and four curve points twelve times.
        assertEquals(61, points.size)
        for (point in points) {
            assertTrue("$point is outside the box", point.x >= 0f && point.x <= side)
            assertTrue("$point is outside the box", point.y >= 0f && point.y <= side)
        }
        // The arms reach the drawn extent, and the cross is centred and symmetric.
        assertEquals(centre.x + side * CROSS_ARM_RATIO, points.maxOf { it.x }, 1e-3f)
        assertEquals(centre.x - side * CROSS_ARM_RATIO, points.minOf { it.x }, 1e-3f)
        assertEquals(centre.y + side * CROSS_ARM_RATIO, points.maxOf { it.y }, 1e-3f)
        assertEquals(centre.y - side * CROSS_ARM_RATIO, points.minOf { it.y }, 1e-3f)
        // The middle of the cross is hollow: no point sits at the centre.
        assertTrue(points.none { it.x == centre.x && it.y == centre.y })
        // Each arm is half the width of the cross on the other axis.
        val onVertical = points.filter { kotlin.math.abs(it.x - centre.x) <= side * CROSS_WIDTH_RATIO + 1e-3f }
        assertTrue("the vertical arm has no outline", onVertical.isNotEmpty())
    }

    @Test
    fun eachChevronPointsWhereItsDirectionDoes() {
        val centre = Offset(50f, 50f)
        val size = 5f
        for (direction in listOf(DIR_UP, DIR_DOWN, DIR_LEFT, DIR_RIGHT)) {
            val points = chevronPoints(centre, size, direction)
            assertEquals(3, points.size)
        }
        // The apex is the middle point: up means above the ends, and so on.
        val up = chevronPoints(centre, size, DIR_UP)
        assertTrue(up[1].y < up[0].y && up[1].y < up[2].y)
        val down = chevronPoints(centre, size, DIR_DOWN)
        assertTrue(down[1].y > down[0].y && down[1].y > down[2].y)
        val left = chevronPoints(centre, size, DIR_LEFT)
        assertTrue(left[1].x < left[0].x && left[1].x < left[2].x)
        val right = chevronPoints(centre, size, DIR_RIGHT)
        assertTrue(right[1].x > right[0].x && right[1].x > right[2].x)
    }

    @Test
    fun theChevronsSitInsideTheCrossArms() {
        // drawFreeDPad: chevron size = side / 25 at offset side / 3, so all four
        // chevrons are inside the cross's arms.
        val side = 140f
        val centre = Offset(side / 2f, side / 2f)
        val offset = side * CHEVRON_OFFSET_RATIO
        val size = side * CHEVRON_SIZE_RATIO
        val arm = side * CROSS_ARM_RATIO
        val halfWidth = side * CROSS_WIDTH_RATIO
        for ((delta, direction) in listOf(
            Offset(0f, -offset) to DIR_UP,
            Offset(offset, 0f) to DIR_RIGHT,
            Offset(0f, offset) to DIR_DOWN,
            Offset(-offset, 0f) to DIR_LEFT,
        )) {
            for (point in chevronPoints(centre + delta, size, direction)) {
                val inside = (point.x - centre.x) * (point.x - centre.x) <= (halfWidth + 0.1f) * (halfWidth + 0.1f) ||
                    (point.y - centre.y) * (point.y - centre.y) <= (arm + 0.1f) * (arm + 0.1f)
                assertTrue("$point is outside the cross", inside)
            }
        }
    }
}
