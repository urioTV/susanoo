package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The editor's preview, pinned to the legacy editor's miniature model
 * (`susanoo-ui/src/app.rs`, `pad_preview` at c68799d).
 *
 * The legacy numbers are checked against the two captures: the portrait box
 * was 280x623 dp inside a 443x986 dp window, and the drawn circles came out at
 * 0.67 of their in-game size, which is `min(280/415, 623/923)`.
 */
class PadPreviewGeometryTest {
    /** The reported device: 1080x2404 px at 390 dpi. */
    private val phone = PadSurface(1080f / 2.4375f, 2404f / 2.4375f)

    @Test
    fun theVirtualPhoneIsTheLegacyOne() {
        assertEquals(PadSurface(415f, 923f), PadPreviewGeometry.virtualSurface(Orientation.PORTRAIT))
        assertEquals(PadSurface(923f, 415f), PadPreviewGeometry.virtualSurface(Orientation.LANDSCAPE))
    }

    @Test
    fun theScreenIsReadInTheOrientationBeingEdited() {
        assertEquals(phone, PadPreviewGeometry.screenSurface(phone, Orientation.PORTRAIT))
        assertEquals(
            PadSurface(phone.height, phone.width),
            PadPreviewGeometry.screenSurface(phone, Orientation.LANDSCAPE),
        )
        // A landscape phone asked for its portrait layout is turned, not squeezed.
        val landscape = PadSurface(phone.height, phone.width)
        assertEquals(phone, PadPreviewGeometry.screenSurface(landscape, Orientation.PORTRAIT))
    }

    @Test
    fun theAreaTakesTheLegacyShareOfTheScreen() {
        // 986 dp tall portrait: 0.62 of it, and the capture's preview area was
        // the rest of the screen under the header.
        assertEquals(phone.height * 0.62f, PadPreviewGeometry.areaHeight(phone, Orientation.PORTRAIT), 0.5f)
        assertEquals(phone.width * 0.36f, PadPreviewGeometry.areaHeight(phone, Orientation.LANDSCAPE), 0.5f)
        // Never smaller than the legacy minimum.
        val tiny = PadSurface(200f, 200f)
        assertTrue(PadPreviewGeometry.areaHeight(tiny, Orientation.PORTRAIT) >= PadPreviewGeometry.MIN_AREA_HEIGHT_DP)
    }

    @Test
    fun theBoxKeepsTheScreensAspect() {
        val screen = PadPreviewGeometry.screenSurface(phone, Orientation.PORTRAIT)
        val aspect = screen.width / screen.height
        val area = PadSurface(
            phone.width - 32f,
            PadPreviewGeometry.areaHeight(phone, Orientation.PORTRAIT),
        )
        val box = PadPreviewGeometry.letterbox(area, aspect)
        assertEquals(aspect, box.width / box.height, 1e-3f)
        assertTrue("the box fills one axis", box.width == area.width || box.height == area.height)
        assertTrue(box.width <= area.width + 1e-3f && box.height <= area.height + 1e-3f)
        // Degenerate areas are empty, never negative.
        assertEquals(PadSurface(0f, 0f), PadPreviewGeometry.letterbox(PadSurface(0f, 0f), aspect))
        assertEquals(PadSurface(0f, 0f), PadPreviewGeometry.letterbox(area, 0f))
    }

    @Test
    fun theFitIsTheSmallestOfTheTwoSidesAgainstTheVirtualPhone() {
        val box = PadSurface(280f, 623f)
        assertEquals(minOf(280f / 415f, 623f / 923f), PadPreviewGeometry.fit(box, Orientation.PORTRAIT), 1e-5f)
        // The landscape box of the second capture: 354x158 dp.
        val landscape = PadSurface(354f, 158f)
        assertEquals(minOf(354f / 923f, 158f / 415f), PadPreviewGeometry.fit(landscape, Orientation.LANDSCAPE), 1e-5f)
    }

    @Test
    fun thePortraitCaptureIsReproduced() {
        // The capture's preview box, measured from the image: 683x1520 px at
        // 2.4375 px/dp.
        val box = PadSurface(683f / 2.4375f, 1520f / 2.4375f)
        val pad = FreePad.defaultPortrait()
        val geometry = PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 1f)
        val fit = PadPreviewGeometry.fit(box, Orientation.PORTRAIT)

        assertEquals("the box is where the preview geometry is measured", box, geometry.surface)
        assertEquals(fit, geometry.drawnScale, 1e-5f)
        assertEquals("the preview has no overlap fit of its own", 1f, geometry.fit, 0f)

        // In-game on the virtual phone, Enter is 46 dp of radius (92 dp across), and
        // the capture shows about 0.67 of that in the preview.
        val enter = pad.controls.indexOfFirst { it.label == "Enter" }
        val drawn = pad.controlDrawRadius(enter, geometry.drawnScale) * 2f
        assertEquals(92f * fit, drawn, 1.0f)
        val px = drawn * 2.4375f
        assertTrue("Enter draws at $px px in the preview", px in 140f..160f)

        // Every item is inside the box: the miniature never overflows its frame.
        for (item in pad.drawItems(box)) {
            val radius = item.radius * geometry.drawnScale
            assertTrue("${item.name} leaves the preview", item.x - radius >= -0.5f)
            assertTrue("${item.name} leaves the preview", item.x + radius <= box.width + 0.5f)
            assertTrue("${item.name} leaves the preview", item.y - radius >= -0.5f)
            assertTrue("${item.name} leaves the preview", item.y + radius <= box.height + 0.5f)
        }
    }

    @Test
    fun theSameLayoutLooksTheSameInThePreviewAsOnTheVirtualPhone() {
        // A button's fraction of the screen is identical, and so is its size in
        // that fraction: the preview is a miniature, not a different layout.
        val pad = FreePad.defaultPortrait()
        val box = PadSurface(280f, 623f)
        val preview = PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 1f)
        val virtual = PadSurface(415f, 923f)
        val game = PadGeometry(pad, virtual, 1f)
        for (index in pad.controls.indices) {
            val (px, py) = pad.controlCentre(index, box)!!
            val (gx, gy) = pad.controlCentre(index, virtual)!!
            assertEquals(px / box.width, gx / virtual.width, 1e-5f)
            assertEquals(py / box.height, gy / virtual.height, 1e-5f)
            val previewRadius = pad.controlDrawRadius(index, preview.drawnScale) / box.height
            val gameRadius = pad.controlDrawRadius(index, game.drawnScale) / virtual.height
            assertEquals(gameRadius, previewRadius, 0.005f)
        }
    }

    @Test
    fun theScaleSliderCoversTheLegacyRange() {
        val pad = FreePad.defaultPortrait()
        val box = PadSurface(280f, 623f)
        val fit = PadPreviewGeometry.fit(box, Orientation.PORTRAIT)
        assertEquals(0.30f * fit, PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 0.30f).drawnScale, 1e-5f)
        assertEquals(1.35f * fit, PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 1.35f).drawnScale, 1e-5f)
        // At the top of the range the whole pad still stays inside the frame.
        val big = PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 1.35f)
        for (item in pad.drawItems(box)) {
            val radius = item.radius * big.drawnScale
            assertTrue("${item.name} leaves the preview", item.x + radius <= box.width + 0.5f)
            assertTrue("${item.name} leaves the preview", item.y + radius <= box.height + 0.5f)
        }
    }

    @Test
    fun theSliderValuesPrintLikeTheLegacyOnes() {
        assertEquals("1.00", padNumber(1f))
        assertEquals("0.80", padNumber(0.8f))
        assertEquals("1.35", padNumber(1.35f))
        assertEquals("0.30", padNumber(0.3f))
        assertEquals("0.00", padNumber(0f))
        // Always a dot, whatever the phone's locale is.
        assertTrue(padNumber(0.5f).contains('.'))
    }

    @Test
    fun thePreviewBoxIsAlwaysBigEnoughToHoldThePad() {
        // A phone, a tablet and the smallest sensible area: the miniature always
        // fits, because its fit is derived from the box itself.
        for (screen in listOf(phone, PadSurface(443f, 443f), PadSurface(1280f, 800f), PadSurface(320f, 480f))) {
            for (orientation in Orientation.entries) {
                val screenFor = PadPreviewGeometry.screenSurface(screen, orientation)
                val area = PadSurface(screenFor.width, PadPreviewGeometry.areaHeight(screen, orientation))
                val box = PadPreviewGeometry.letterbox(area, screenFor.width / screenFor.height)
                val layout = if (orientation == Orientation.PORTRAIT) FreePad.defaultPortrait() else FreePad.defaultLandscape()
                val geometry = PadPreviewGeometry.geometry(layout, box, orientation, 1f)
                assertNotNull(geometry)
                assertTrue("$screen $orientation: fit ${geometry.drawnScale}", geometry.drawnScale > 0f)
                assertTrue(
                    "$screen $orientation: no overlap",
                    layout.overlappingPairs(box, geometry.drawnScale).isEmpty(),
                )
            }
        }
    }
}
