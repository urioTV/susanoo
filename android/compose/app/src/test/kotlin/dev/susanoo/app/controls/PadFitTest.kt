package dev.susanoo.app.controls

import kotlin.math.hypot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The pad's geometry on real screens: the surfaces the game, the editor and the
 * second screen measure it on, the sizes a built-in layout must stay clear at,
 * and the rule for a stored layout that no longer fits.
 *
 * The reported bug (a screenshot from a 1080x2404 px screen: Enter, Z, S and
 * Back drawn on top of each other) came from measuring the stored fractions on
 * the strip below the picture instead of the whole gameplay surface; the first
 * test pins both halves of that story.
 */
class PadFitTest {
    /** The screen the overlap was reported on: 1080x2404 px at 2.625 px/dp. */
    private val phone = PadSurface(1080f / 2.625f, 2404f / 2.625f)

    /** The pad box that screen used to measure: everything below the 4:3 picture. */
    private val phoneBelowPicture = PadSurface(phone.width, phone.height - phone.width * 3f / 4f)

    /** Sizes a built-in layout must fit: phones, tablets, the panel, the preview. */
    private val screens = listOf(
        "narrow portrait" to PadSurface(360f, 740f),
        "phone portrait" to phone,
        "tall portrait" to PadSurface(384f, 854f),
        "wide portrait" to PadSurface(600f, 960f),
        "tablet portrait" to PadSurface(800f, 1280f),
        "narrow landscape" to PadSurface(640f, 360f),
        "phone landscape" to PadSurface(915f, 411f),
        "wide landscape" to PadSurface(997f, 448f),
        "tablet landscape" to PadSurface(1280f, 800f),
        "second screen" to PadSurface(400f, 250f),
        "tiny second screen" to PadSurface(300f, 200f),
        "editor preview" to PadSurface(360f, 260f),
    )

    /** Every layout the game can draw from the built-in presets. */
    private fun builtInLayouts(): List<Pair<String, FreePad>> = listOf(
        "built-in landscape" to FreePad.defaultLandscape(),
        "built-in portrait" to FreePad.defaultPortrait(),
        "full landscape" to FreePad.rgssFullLandscape(),
        "full portrait" to FreePad.rgssFullPortrait(),
    )

    private fun distance(a: Pair<Float, Float>, b: Pair<Float, Float>): Float =
        hypot(a.first - b.first, a.second - b.second)


    @Test
    fun theReportedClusterOverlappedBecauseThePadWasMeasuredBelowThePicture() {
        val pad = FreePad.defaultPortrait()

        // The bug: on the strip below the picture (606 dp instead of 916 dp) the
        // fixed diameters do not shrink with the surface, so the cluster collides.
        val broken = pad.overlappingPairs(phoneBelowPicture)
        val brokenNames = broken.map { setOf(it.first, it.second) }.toSet()
        assertTrue("Enter/Z should collide on the strip: $broken", brokenNames.contains(setOf("Enter", "Z")))
        assertTrue("S/Enter should collide on the strip: $broken", brokenNames.contains(setOf("S", "Enter")))
        assertTrue("Enter/Back should collide on the strip: $broken", brokenNames.contains(setOf("Enter", "Back")))
        assertTrue("the D-pad should collide too: $broken", brokenNames.contains(setOf("Alt", DPAD_NAME)))
        val enterZ = broken.first { setOf(it.first, it.second) == setOf("Enter", "Z") }.third
        assertTrue("Enter/Z overlapped by $enterZ dp; the screenshot shows about 25", enterZ > 15f)

        // The fix: the same layout on the whole gameplay surface, where its
        // fractions were authored, fits as it is: no shrink, the old look.
        assertTrue("${pad.overlappingPairs(phone)}", pad.overlappingPairs(phone).isEmpty())
        val geometry = PadGeometry(pad, phone, 1f)
        assertEquals(1f, geometry.fit, 1e-4f)
        assertEquals(1f, geometry.drawnScale, 1e-4f)
    }

    @Test
    fun theOverlapMatchesThePixelsOfTheReportedScreenshot() {
        // Measured from the screenshot: Enter's centre sat at (743, 2059) px and Z's
        // at (743, 1923) px, 136 px apart, while their radii added up to 202 px.
        // That is the strip-measured surface: 810 px of picture + 0.784 and 0.699
        // of the remaining 1594 px.
        val density = 2.625f
        val pad = FreePad.defaultPortrait()
        val enter = pad.controls.indexOfFirst { it.label == "Enter" }
        val z = pad.controls.indexOfFirst { it.label == "Z" }

        val strip = phoneBelowPicture
        val enterStrip = pad.controlCentre(enter, strip)!!
        val zStrip = pad.controlCentre(z, strip)!!
        assertEquals(743f, enterStrip.first * density, 2f)
        assertEquals(2059f, 810f + enterStrip.second * density, 2f)
        assertEquals(1923f, 810f + zStrip.second * density, 2f)
        val drawnReach = drawnRadius(pad.controls[enter].sizeDp, 1f) + drawnRadius(pad.controls[z].sizeDp, 1f)
        assertTrue(
            "strip: centres ${distance(enterStrip, zStrip) * density} px, radii ${drawnReach * density} px",
            distance(enterStrip, zStrip) < drawnReach,
        )

        // Whole surface: the same two centres are 205 px apart and the radii add up
        // to 186 px, so the circles are apart — what the old build showed.
        val enterWhole = pad.controlCentre(enter, phone)!!
        val zWhole = pad.controlCentre(z, phone)!!
        assertEquals(1885f, enterWhole.second * density, 2f)
        assertEquals(1680f, zWhole.second * density, 2f)
        assertTrue(
            "whole: centres ${distance(enterWhole, zWhole) * density} px, radii ${drawnReach * density} px",
            distance(enterWhole, zWhole) > drawnReach,
        )
    }

    @Test
    fun noBuiltInPresetDrawsTwoOverlappingItemsOnAnyScreen() {
        for ((name, surface) in screens) {
            for ((layoutName, layout) in builtInLayouts()) {
                val geometry = PadGeometry(layout, surface, 1f)
                assertTrue("$name $layoutName: fit ${geometry.fit}", geometry.fit > 0f)
                assertTrue("$name $layoutName: fit ${geometry.fit}", geometry.fit <= 1f)
                val overlaps = layout.overlappingPairs(surface, geometry.drawnScale)
                assertTrue("$name $layoutName: $overlaps", overlaps.isEmpty())
            }
        }
    }

    @Test
    fun aBuiltInLayoutKeepsItsAuthoredSizeWhereItFits() {
        // The reported screen and the common landscape phones: no shrink at all, so
        // the pad looks exactly as authored (the pre-Compose rendering).
        val pairs = listOf(
            FreePad.defaultLandscape() to PadSurface(915f, 411f),
            FreePad.defaultLandscape() to PadSurface(997f, 448f),
            FreePad.defaultPortrait() to phone,
            FreePad.defaultPortrait() to PadSurface(600f, 960f),
            FreePad.rgssFullLandscape() to PadSurface(915f, 411f),
            FreePad.rgssFullPortrait() to phone,
        )
        for ((pad, surface) in pairs) {
            assertEquals(surface.toString(), 1f, PadGeometry(pad, surface, 1f).fit, 1e-4f)
        }
    }

    @Test
    fun aSmallSurfaceShrinksTheLayoutInsteadOfLettingItOverlap() {
        // A second screen is small and often square-ish: the same layout is drawn
        // uniformly smaller, never moved and never overlapping.
        val pad = FreePad.defaultPortrait()
        val panel = PadSurface(400f, 250f)
        val geometry = PadGeometry(pad, panel, 1f)
        assertTrue("fit ${geometry.fit}", geometry.fit < 0.8f)
        assertTrue(pad.overlappingPairs(panel, geometry.drawnScale).isEmpty())

        // Uniform: the drawn sizes keep the layout's proportions, so the relative
        // sizes are the layout's own, only smaller.
        val big = pad.controls[4].sizeDp
        val smallBig = pad.controlDrawRadius(4, geometry.drawnScale) * 2f
        val smallSmall = pad.controlDrawRadius(2, geometry.drawnScale) * 2f
        assertTrue("$smallBig < $big", smallBig < big)
        assertEquals(
            (pad.controls[2].sizeDp / pad.controls[4].sizeDp),
            smallSmall / smallBig,
            0.15f,
        )
    }

    @Test
    fun theFitIsTheLargestFactorThatClearsTheLayout() {
        // Small enough that nothing overlaps, as large as that allows: the layout is
        // shrunk only as far as it must be, never to some arbitrary safe size.
        val pad = FreePad.defaultPortrait()
        val narrow = PadSurface(360f, 740f)
        val geometry = PadGeometry(pad, narrow, 1f)
        assertTrue("fit ${geometry.fit}", geometry.fit < 1f)
        assertTrue(pad.overlappingPairs(narrow, geometry.drawnScale).isEmpty())
        assertTrue(
            "a bigger pad must collide again",
            pad.overlappingPairs(narrow, geometry.drawnScale * 1.5f).isNotEmpty(),
        )
    }

    @Test
    fun theFitNeverFightsTheScaleSlider() {
        // The factor is computed at 100 %, so a player who asks for bigger buttons
        // gets bigger buttons (and may overlap, as the old build did): the slider
        // is not silently capped.
        val pad = FreePad.defaultPortrait()
        assertEquals(1f, PadGeometry(pad, phone, MAX_PAD_SCALE).fit, 1e-4f)
        assertEquals(MAX_PAD_SCALE, PadGeometry(pad, phone, MAX_PAD_SCALE).drawnScale, 1e-4f)
        val panel = PadSurface(400f, 250f)
        assertEquals(
            PadGeometry(pad, panel, 1f).fit,
            PadGeometry(pad, panel, MAX_PAD_SCALE).fit,
            1e-6f,
        )
    }

    @Test
    fun aStoredLayoutThatNoLongerFitsIsDrawnReducedAndNeverRewritten() {
        // Hand-edited, or authored on a bigger screen: two buttons close together.
        val crowded = FreePad(
            controls = listOf(
                FreeControl.named("KeyA", null, 0.60f, 0.50f, 54f),
                FreeControl.named("KeyB", null, 0.62f, 0.50f, 54f),
            ),
            dpadX = 0.2f,
            dpadY = 0.2f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
        )
        val presets = PadPresets.defaults().withCurrentLayout(crowded)
        val surface = PadSurface(400f, 250f)

        val geometry = PadGeometry(presets.layoutFor(Orientation.LANDSCAPE), surface, 1f)
        assertTrue("fit ${geometry.fit}", geometry.fit < 0.5f)
        assertSame("the layout is handed back untouched", presets.current(), presets.layoutFor(Orientation.LANDSCAPE))
        assertEquals("positions are the player's", crowded.controls, geometry.pad.controls)
        assertTrue(geometry.pad.overlappingPairs(surface, geometry.drawnScale).isEmpty())
        assertEquals("the authored sizes are what is stored", listOf(54f, 54f), presets.current().controls.map { it.sizeDp })
    }

    @Test
    fun aTouchInAGapHitsOneItemDeterministically() {
        val pad = FreePad.defaultPortrait()
        val surface = phone
        val enter = pad.controls.indexOfFirst { it.label == "Enter" }
        val z = pad.controls.indexOfFirst { it.label == "Z" }
        val enterCentre = pad.controlCentre(enter, surface)!!
        val zCentre = pad.controlCentre(z, surface)!!
        val drawnScale = PadGeometry(pad, surface, 1f).drawnScale

        // A point a third of the way from Z to Enter is nearer Z, so Z takes it:
        // one winner, never two buttons at once.
        val nearZ = PadPoint(
            zCentre.first + (enterCentre.first - zCentre.first) / 3f,
            zCentre.second + (enterCentre.second - zCentre.second) / 3f,
        )
        assertEquals(PadHit.Control(z), pad.hit(nearZ.x, nearZ.y, surface, drawnScale))

        // Empty space at the top of the screen is nobody's: the game gets it.
        assertNull(pad.hit(surface.width * 0.5f, surface.height * 0.05f, surface, drawnScale))
    }

    @Test
    fun theDpadZoneNeverBeatsADrawnButtonButStillTakesEmptySpace() {
        // The intentional exception: the D-pad's zone may cover a button's
        // surroundings, never the button itself.
        val near = FreePad(
            controls = listOf(FreeControl.named("KeyA", null, 0.2f, 0.50f, 54f)),
            dpadX = 0.2f,
            dpadY = 0.42f,
            dpadSizeDp = DEFAULT_DPAD_SIZE_DP,
        )
        val surface = PadSurface(400f, 800f)
        val geometry = PadGeometry(near, surface, 1f)
        val drawnScale = geometry.drawnScale
        assertTrue("the layout is drawn reduced, not moved: fit $drawnScale", drawnScale < 1f)
        val (cx, cy) = near.controlCentre(0, surface)!!
        assertEquals(PadHit.Control(0), near.hit(cx, cy, surface, drawnScale))
        assertEquals(
            PadHit.Dpad,
            near.hit(cx, cy - geometry.pad.dpadDrawRadius(drawnScale) * 0.8f, surface, drawnScale),
        )
    }

    @Test
    fun theGameAndTheEditorMeasureTheSameScale() {
        val presets = PadPresets.defaults().select(FULL_PRESET_INDEX).withScale(1.2f)
        val session = ControlsSession(presets, ShortcutProfile(emptyList()))
        for ((name, surface) in screens) {
            for (orientation in Orientation.entries) {
                val game = session.geometry(orientation, surface)
                val editor = PadGeometry(presets.layoutFor(orientation), surface, presets.scale)
                assertEquals(name, editor.drawnScale, game.drawnScale, 1e-6f)
                assertEquals(name, editor.fit, game.fit, 1e-6f)
            }
        }
    }

    @Test
    fun theBuiltInLayoutsAreStillRecognisedInAStoredFile() {
        // Existing files hold the built-in numbers verbatim. They must keep being
        // recognised as untouched, so they follow the orientation and get the fit
        // instead of being treated as a hand-made layout.
        val presets = PadPresets.defaults()
        for (slot in 0 until FULL_PRESET_INDEX) {
            assertEquals(slot, presets.select(slot).current)
            assertEquals(FreePad.defaultPortrait(), presets.select(slot).layoutFor(Orientation.PORTRAIT))
            assertEquals(FreePad.defaultLandscape(), presets.select(slot).layoutFor(Orientation.LANDSCAPE))
        }
        val full = presets.select(FULL_PRESET_INDEX)
        assertEquals(FreePad.rgssFullPortrait(), full.layoutFor(Orientation.PORTRAIT))
        assertEquals(FreePad.rgssFullLandscape(), full.layoutFor(Orientation.LANDSCAPE))
    }

    @Test
    fun aFitKeepsEveryPairApartEvenAtAnAwkwardAspect() {
        // Squares, slivers and huge screens: no layout draws an overlap once its
        // fit is applied (the invariant the game relies on).
        val layouts = builtInLayouts().map { it.second }
        for (width in listOf(200f, 360f, 900f, 1600f)) {
            for (height in listOf(200f, 360f, 900f, 1600f)) {
                val surface = PadSurface(width, height)
                for (layout in layouts) {
                    val geometry = PadGeometry(layout, surface, 1f)
                    val overlaps = layout.overlappingPairs(surface, geometry.drawnScale)
                    assertTrue("$width x $height: $overlaps", overlaps.isEmpty())
                }
            }
        }
    }

    @Test
    fun everyDrawnItemStaysOnThePhoneAndBelowThePortraitPicture() {
        // The portrait layouts were authored for the whole surface with the game on
        // top: measured there, every item is inside the window and under the 4:3
        // picture, so the pad never covers the game in portrait.
        val pad = FreePad.defaultPortrait()
        val geometry = PadGeometry(pad, phone, 1f)
        val pictureBottom = phone.width * 3f / 4f
        for (item in pad.drawItems(geometry.surface)) {
            val radius = item.radius * geometry.drawnScale
            assertTrue("${item.name} leaves the screen", item.x - radius >= 0f)
            assertTrue("${item.name} leaves the screen", item.x + radius <= phone.width)
            assertTrue("${item.name} leaves the screen", item.y - radius >= 0f)
            assertTrue("${item.name} leaves the screen", item.y + radius <= phone.height)
            assertTrue("${item.name} at ${item.y} dp is on the picture ($pictureBottom)", item.y - radius >= pictureBottom - 1f)
        }
    }
}
