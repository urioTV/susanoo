package dev.susanoo.app.controls

import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PadLayoutTest {
    private val landscapes = listOf(PadSurface(997f, 448f), PadSurface(914f, 411f))
    private val portraits = listOf(PadSurface(448f, 997f), PadSurface(384f, 854f))

    private fun fullPads(): List<Pair<FreePad, PadSurface>> =
        landscapes.map { FreePad.rgssFullLandscape() to it } + portraits.map { FreePad.rgssFullPortrait() to it }

    private fun reach(a: Pair<Float, Float>, b: Pair<Float, Float>): Float {
        val dx = a.first - b.first
        val dy = a.second - b.second
        return sqrt(dx * dx + dy * dy)
    }

    @Test
    fun builtInDefaultsKeepTheirShape() {
        val land = FreePad.defaultLandscape()
        assertEquals(9, land.controls.size)
        assertEquals(listOf(">>", "KEY", "A", "S", "D", "Enter", "Back", "Z", "Alt"), land.controls.map { it.label })
        assertEquals(0.155f, land.dpadX, 1e-6f)
        assertEquals(0.77f, land.dpadY, 1e-6f)
        assertEquals(140f, land.dpadSizeDp, 0f)

        val port = FreePad.defaultPortrait()
        assertEquals(7, port.controls.size)
        assertEquals(0.212f, port.dpadX, 1e-6f)
        assertEquals(0.827f, port.dpadY, 1e-6f)
    }

    @Test
    fun fullLayoutHasEveryRgssKeyAtTouchSize() {
        for ((pad, surface) in fullPads()) {
            val keys = pad.controls.map { it.key }
            for (code in listOf(59, 45, 51, 29, 47, 32, 54, 52, 66)) {
                assertTrue("$surface misses key $code", keys.contains(PadKey.Key(code)))
            }
            for (control in pad.controls) assertTrue(control.sizeDp >= MIN_TOUCH_DP)
        }
    }

    @Test
    fun fullLayoutKeepsItsButtonsApartAndOnScreen() {
        for ((pad, surface) in fullPads()) {
            pad.controls.forEachIndexed { index, control ->
                val centre = pad.controlCentre(index, surface)!!
                val radius = pad.controlDrawRadius(index, 1f)
                assertTrue("${control.label} leaves the surface", centre.first - radius >= 0 &&
                    centre.second - radius >= 0 && centre.first + radius <= surface.width &&
                    centre.second + radius <= surface.height)
                pad.controls.forEachIndexed { other, neighbour ->
                    if (other <= index) return@forEachIndexed
                    val gap = reach(centre, pad.controlCentre(other, surface)!!) -
                        radius - pad.controlDrawRadius(other, 1f)
                    assertTrue("${control.label} and ${neighbour.label} are $gap dp apart", gap >= 8f)
                }
                val dpadGap = reach(centre, pad.dpadCentre(surface)) - radius - pad.dpadDrawRadius(1f)
                assertTrue("${control.label} is $dpadGap dp from the D-pad", dpadGap >= 8f)
            }
        }
    }

    @Test
    fun aTouchInTheMiddleHitsTheControlUnderIt() {
        for ((pad, surface) in fullPads()) {
            for (index in pad.controls.indices) {
                val (x, y) = pad.controlCentre(index, surface)!!
                assertEquals(PadHit.Control(index), pad.hit(x, y, surface, 1f))
            }
        }
    }

    @Test
    fun aGrownZoneNeverTakesAPressAimedAtANeighbour() {
        for (scale in listOf(1f, 0.3f)) {
            for ((pad, surface) in fullPads()) {
                for (index in pad.controls.indices) {
                    val (cx, cy) = pad.controlCentre(index, surface)!!
                    val radius = pad.controlDrawRadius(index, scale)
                    if (radius <= 0.5f) continue
                    for (step in 0 until 12) {
                        val angle = 2.0 * Math.PI * step / 12
                        val x = cx + (cos(angle) * radius * 0.95).toFloat()
                        val y = cy + (sin(angle) * radius * 0.95).toFloat()
                        assertEquals(index, pad.controlIndexAt(x, y, surface, scale))
                        assertEquals(PadHit.Control(index), pad.hit(x, y, surface, scale))
                    }
                }
            }
        }
    }

    @Test
    fun touchZoneIsAtLeast48dpWhereThereIsRoom() {
        val pad = FreePad.defaultLandscape()
        val surface = PadSurface(914f, 411f)
        val a = pad.controls.indexOfFirst { it.key == PadKey.Key(29) }
        val touch = pad.controlTouchRadius(a, surface, 0.3f)
        assertTrue("touch radius $touch", touch >= MIN_TOUCH_DP / 2 - 1e-4f)
        // The outline is inset by 4 % of the diameter, and never by less than 0.75 dp.
        assertEquals(40f * 0.3f / 2 - 0.75f, pad.controlDrawRadius(a, 0.3f), 1e-4f)
    }

    @Test
    fun aZoneStopsAtANeighboursDrawnEdge() {
        val pad = FreePad.defaultPortrait()
        val surface = PadSurface(448f, 997f)
        val s = pad.controls.indexOfFirst { it.key == PadKey.Key(47) }
        val enter = pad.controls.indexOfFirst { it.key == PadKey.Key(66) }
        val clearance = reach(pad.controlCentre(s, surface)!!, pad.controlCentre(enter, surface)!!) -
            pad.controlDrawRadius(enter, 1f)
        val touch = pad.controlTouchRadius(s, surface, 1f)
        assertTrue(touch <= clearance + 1e-4f)
        assertTrue(touch >= pad.controlDrawRadius(s, 1f))
    }

    @Test
    fun overlappingDrawnCirclesPickTheNearestCentreWhateverTheOrder() {
        val surface = PadSurface(1000f, 1000f)
        val one = FreeControl.named("KeyA", null, 0.50f, 0.5f, 40f)
        val two = FreeControl.named("KeyB", null, 0.52f, 0.5f, 40f)
        for (controls in listOf(listOf(one, two), listOf(two, one))) {
            val pad = FreePad(controls, 0.1f, 0.1f, 140f)
            val index = pad.controlIndexAt(520f, 500f, surface, 1f)!!
            assertEquals("B", pad.controls[index].label)
        }
    }

    @Test
    fun dpadZoneGrowsWithoutSwallowingButtons() {
        val pad = FreePad.defaultLandscape()
        val surface = PadSurface(914f, 411f)
        val touch = pad.dpadTouchRadius(surface, 0.3f)
        assertTrue(touch >= MIN_TOUCH_DP / 2 - 1e-4f)
        for (control in pad.controls) {
            val clearance = reach(pad.dpadCentre(surface), control.x * surface.width to control.y * surface.height) -
                control.sizeDp * 0.3f / 2
            assertTrue("${control.label} is swallowed", touch <= clearance + 1e-4f)
        }
    }

    @Test
    fun emptySpaceHitsNothing() {
        val pad = FreePad.defaultLandscape()
        val surface = PadSurface(1000f, 1000f)
        assertNull(pad.hit(500f, 200f, surface, 1f))
        assertNotNull(pad.hit(pad.dpadX * surface.width, pad.dpadY * surface.height, surface, 1f))
    }

    @Test
    fun directionsFollowTheDominantAxisAndTheHysteresis() {
        assertNull(directionAt(0f, 0f))
        assertEquals(DIR_LEFT, directionAt(-0.5f, 0.1f))
        assertEquals(DIR_UP, directionAt(0.1f, -0.5f))
        assertEquals(DIR_RIGHT, directionAt(0.6f, 0.4f))

        assertEquals(DIR_RIGHT, directionAtHeld(0.11f, 0f, DIR_RIGHT))
        assertNull(directionAtHeld(0.11f, 0f, 0))
        assertEquals(DIR_LEFT, directionAtHeld(-0.2f, 0f, DIR_RIGHT))
        assertEquals(DIR_RIGHT, directionAtHeld(0.3f, 0.35f, DIR_RIGHT))
        assertEquals(DIR_DOWN, directionAtHeld(0.3f, 0.45f, DIR_RIGHT))
        assertNull(directionAtHeld(0.05f, 0.05f, DIR_UP))
    }
}
