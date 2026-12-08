package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The editor opens on the way the phone is held, and the pad is explicitly
 * inactive (dimmed, claiming nothing) while it is drawn under the pause overlay.
 *
 * Both are the fixes the device side-by-side asked for: the legacy editor's
 * capture is a portrait miniature on a portrait phone, and the pad under the
 * pause window is a picture, not controls.
 */
class PadEditorOrientationTest {
    private fun open(): PadEditorState = PadEditing.open(PadPresets.defaults())

    @Test
    fun aFreshEditorOpensOnTheDevicesOrientation() {
        val portrait = PadEditing.adoptDeviceOrientation(open(), Orientation.PORTRAIT)
        assertEquals(Orientation.PORTRAIT, portrait.orientation)
        assertEquals(FreePad.defaultPortrait(), portrait.layout)
        // The legacy editor's capture: held portrait, the portrait miniature.
        assertFalse(portrait.orientationChosen)

        val landscape = PadEditing.adoptDeviceOrientation(open(), Orientation.LANDSCAPE)
        assertEquals(Orientation.LANDSCAPE, landscape.orientation)
    }

    @Test
    fun turningThePhoneMovesAPreviewThePlayerHasNotChosen() {
        val started = PadEditing.adoptDeviceOrientation(open(), Orientation.PORTRAIT)
        val turned = PadEditing.adoptDeviceOrientation(started, Orientation.LANDSCAPE)
        assertEquals(Orientation.LANDSCAPE, turned.orientation)
        assertEquals(FreePad.defaultLandscape(), turned.layout)
    }

    @Test
    fun aChosenLayoutIsNeverOverriddenByTheDevice() {
        val chosen = PadEditing.setOrientation(open(), Orientation.LANDSCAPE)
        assertTrue(chosen.orientationChosen)
        val portraitDevice = PadEditing.adoptDeviceOrientation(chosen, Orientation.PORTRAIT)
        assertEquals("the player's choice stays", Orientation.LANDSCAPE, portraitDevice.orientation)
        assertEquals(chosen, portraitDevice)
    }

    @Test
    fun choosingTheOrientationRecordsNothingElse() {
        val state = PadEditing.select(PadEditing.toggleEditing(open()), PadHit.Control(0))
        val rotated = PadEditing.setOrientation(state, Orientation.PORTRAIT)
        assertEquals(Orientation.PORTRAIT, rotated.orientation)
        assertTrue("choosing a layout is not an edit", rotated.editing)
        assertFalse(rotated.dirty)
        assertNull("a selection from the other layout is dropped", rotated.selected)
    }

    @Test
    fun anInertPadClaimsNoTouchAndAHiddenOneClaimedNothingBefore() {
        // The rule the pad, the overlay and the pause host share.
        assertTrue(padClaimsTouch(padHidden = false, inert = false, onZone = true))
        assertFalse("inert: no claim", padClaimsTouch(padHidden = false, inert = true, onZone = true))
        assertFalse("hidden: no claim", padClaimsTouch(padHidden = true, inert = false, onZone = true))
        assertFalse("off zone: no claim", padClaimsTouch(padHidden = false, inert = false, onZone = false))
    }

    @Test
    fun anInertPadIsDrawnWellBelowThePlayersOpacity() {
        assertEquals(0.8f, padDrawnOpacity(0.8f, inert = false), 1e-6f)
        val dimmed = padDrawnOpacity(0.8f, inert = true)
        assertTrue("dimmed: $dimmed", dimmed < 0.5f)
        assertEquals(0.8f * INERT_OPACITY, dimmed, 1e-6f)
        // The player's own dimming still applies on top of the inert one.
        assertTrue(padDrawnOpacity(0.3f, inert = true) < padDrawnOpacity(0.8f, inert = true))
    }

    @Test
    fun theSettingsSectionPreviewsByItsBoxesShape() {
        // refs 05/12: the settings preview is `pad_preview(ui, 210.0, false)`, so the
        // box is the screen: a wide box shows the landscape pad, a tall one portrait.
        val wide = PadSurface(379f, 210f)
        val tall = PadSurface(210f, 379f)
        assertEquals(Orientation.LANDSCAPE, orientationOf(wide))
        assertEquals(Orientation.PORTRAIT, orientationOf(tall))
        val settings = PadPreviewGeometry.geometry(FreePad.defaultLandscape(), wide, Orientation.LANDSCAPE, 1f)
        val editor = PadPreviewGeometry.geometry(FreePad.defaultPortrait(), tall, Orientation.PORTRAIT, 1f)
        assertTrue(settings.drawnScale > 0f)
        assertTrue(editor.drawnScale > 0f)
        // The settings miniature keeps the pad clear of its frame, as the editor's does.
        assertTrue(FreePad.defaultLandscape().overlappingPairs(wide, settings.drawnScale).isEmpty())
        assertTrue(FreePad.defaultPortrait().overlappingPairs(tall, editor.drawnScale).isEmpty())
    }

    /** The rule the settings preview uses to pick the virtual phone. */
    private fun orientationOf(box: PadSurface): Orientation =
        if (box.width >= box.height) Orientation.LANDSCAPE else Orientation.PORTRAIT
}
