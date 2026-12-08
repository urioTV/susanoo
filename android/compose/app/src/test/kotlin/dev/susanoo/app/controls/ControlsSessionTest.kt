package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlsSessionTest {
    private val surface = PadSurface(914f, 411f)
    private val profile = ShortcutProfile(listOf(Shortcut(scancode = 7, padButton = PhysicalPadButtons.A, touch = true)))

    private fun session(presets: PadPresets = PadPresets.defaults(), shortcuts: ShortcutProfile = profile) =
        ControlsSession(presets, shortcuts)

    private fun geometry(session: ControlsSession) = session.geometry(Orientation.LANDSCAPE, surface)

    private fun centre(session: ControlsSession, label: String): PadPoint {
        val pad = geometry(session).pad
        val (x, y) = pad.controlCentre(pad.controls.indexOfFirst { it.label == label }, surface)!!
        return PadPoint(x, y)
    }

    private val a = PadEvent.Down(PadKey.Key(29))
    private val aUp = PadEvent.Up(PadKey.Key(29))

    @Test
    fun aTouchOnAButtonForwardsItsAndroidKeyAndAHapticTap() {
        val session = session()
        val events = session.touchDown(1, centre(session, "A"), geometry(session))
        assertEquals(listOf(ControlsEvent.Pad(a), ControlsEvent.Haptic), events)
        assertEquals(listOf(ControlsEvent.Pad(aUp)), session.touchUp(1))
    }

    @Test
    fun hapticsCanBeTurnedOff() {
        val session = session(PadPresets.defaults().copy(haptics = false))
        assertEquals(listOf(ControlsEvent.Pad(a)), session.touchDown(1, centre(session, "A"), geometry(session)))
    }

    @Test
    fun aPhysicalButtonSendsItsShortcutInsteadOfItsOwnAction() {
        val session = session()
        assertTrue(session.ownsButton(AndroidKeyCode.BUTTON_A))
        assertFalse(session.ownsButton(AndroidKeyCode.BUTTON_B))

        assertEquals(
            listOf(ControlsEvent.Shortcut(7, true)),
            session.physicalButton(device = 4, androidKeyCode = AndroidKeyCode.BUTTON_A, down = true),
        )
        assertEquals(
            listOf(ControlsEvent.Shortcut(7, false)),
            session.physicalButton(device = 4, androidKeyCode = AndroidKeyCode.BUTTON_A, down = false),
        )
    }

    @Test
    fun aRepeatedPadButtonIsOneShortcutPress() {
        val session = session()
        session.physicalButton(4, AndroidKeyCode.BUTTON_A, true)
        assertEquals(emptyList<ControlsEvent>(), session.physicalButton(4, AndroidKeyCode.BUTTON_A, true))
    }

    @Test
    fun aBarFingerAndAPadButtonShareOneKeyPress() {
        val session = session()
        assertEquals(listOf(ControlsEvent.Shortcut(7, true)), session.barDown(7))
        assertEquals(emptyList<ControlsEvent>(), session.physicalButton(4, AndroidKeyCode.BUTTON_A, true))
        // The bar lets go; the pad still holds the key, so nothing is sent.
        assertEquals(emptyList<ControlsEvent>(), session.barUp(7))
        assertEquals(listOf(ControlsEvent.Shortcut(7, false)), session.physicalButton(4, AndroidKeyCode.BUTTON_A, false))
    }

    @Test
    fun bothScreensCanHoldTheSameShortcutWithoutReleasingEachOther() {
        val session = session()
        assertEquals(listOf(ControlsEvent.Shortcut(7, true)), session.panelBar(7, true))
        assertEquals(emptyList<ControlsEvent>(), session.barDown(7))
        assertEquals(emptyList<ControlsEvent>(), session.panelBar(7, false))
        assertEquals(listOf(ControlsEvent.Shortcut(7, false)), session.barUp(7))
        assertEquals(listOf(ControlsEvent.Shortcut(7, true)), session.panelBar(7, true))
        assertEquals(listOf(ControlsEvent.Shortcut(7, false)), session.releaseAll())
        assertEquals(emptyList<ControlsEvent>(), session.panelBar(7, false))
    }

    @Test
    fun aCancelledBarPressIsStillReleased() {
        val session = session()
        session.barDown(7)
        assertEquals(listOf(ControlsEvent.Shortcut(7, false)), session.barUp(7))
        assertEquals(emptyList<ControlsEvent>(), session.barUp(7))
    }

    @Test
    fun aPhysicalPadHidesTheOnScreenPadAndLetsGoOfItsTouches() {
        val session = session()
        session.touchDown(1, centre(session, "Enter"), geometry(session))
        val events = session.physicalButton(4, AndroidKeyCode.BUTTON_A, true)
        assertTrue(session.padHidden)
        assertTrue(events.contains(ControlsEvent.Pad(PadEvent.Up(PadKey.Key(66)))))
        // Hidden: a new touch does nothing; its release is still accepted.
        assertEquals(emptyList<ControlsEvent>(), session.touchDown(2, centre(session, "A"), geometry(session)))
        assertEquals(emptyList<ControlsEvent>(), session.touchUp(1))
    }

    @Test
    fun aRepeatOrDriftIsNotAUseButAStickPushIs() {
        val session = session()
        session.physicalAxis(4, 0.1f, 0.1f)
        assertFalse(session.padHidden)
        session.physicalAxis(4, 0.9f, 0f)
        assertTrue(session.padHidden)
    }

    @Test
    fun thePlayerCanShowThePadAgainAndTheNextUseHidesItAgain() {
        val session = session()
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        assertTrue(session.padHidden)
        session.showPad()
        assertFalse(session.padHidden)
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, false)
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        assertTrue(session.padHidden)
    }

    @Test
    fun theLastPhysicalPadDisconnectingShowsThePadAgain() {
        val session = session()
        session.padDeviceAdded(4)
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        assertTrue(session.padHidden)
        session.padDeviceRemoved(4)
        assertFalse(session.padHidden)
    }

    @Test
    fun withTwoPadsTheOnScreenPadWaitsForTheLastOne() {
        val session = session()
        session.padDeviceAdded(4)
        session.padDeviceAdded(5)
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        session.padDeviceRemoved(4)
        assertTrue(session.padHidden)
        session.padDeviceRemoved(5)
        assertFalse(session.padHidden)
    }

    @Test
    fun aDisconnectReleasesWhatThePadHeld() {
        val session = session()
        session.padDeviceAdded(4)
        session.physicalButton(4, AndroidKeyCode.BUTTON_A, true)
        assertEquals(listOf(ControlsEvent.Shortcut(7, false)), session.padDeviceRemoved(4))
    }

    @Test
    fun turningTheRuleOffKeepsThePadUpForAPhysicalPad() {
        val session = session(PadPresets.defaults().copy(hideOnPhysicalPad = false))
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        assertFalse(session.padHidden)
    }

    @Test
    fun pauseLetsGoOfEverything() {
        val session = session()
        session.touchDown(1, centre(session, "S"), geometry(session))
        session.barDown(8)
        val events = session.releaseAll()
        assertTrue(events.contains(ControlsEvent.Pad(PadEvent.Up(PadKey.Key(47)))))
        assertTrue(events.contains(ControlsEvent.Shortcut(8, false)))
        assertEquals(emptyList<ControlsEvent>(), session.releaseAll())
        assertEquals(emptyList<ControlsEvent>(), session.barUp(8))
    }

    @Test
    fun aNewGameStartsWithThePadUpAndNothingHeld() {
        val session = session()
        session.physicalButton(4, AndroidKeyCode.BUTTON_B, true)
        assertTrue(session.padHidden)
        session.startGame()
        assertFalse(session.padHidden)
    }

    @Test
    fun aDpadDirectionIsAPadKeyWithItsAndroidCode() {
        val session = session()
        val pad = geometry(session).pad
        val (cx, cy) = pad.dpadCentre(surface)
        val radius = pad.dpadDrawRadius(1f)
        val events = session.touchDown(9, PadPoint(cx, cy - radius * 0.6f), geometry(session))
        assertTrue(events.contains(ControlsEvent.Pad(PadEvent.Down(PadKey.Key(AndroidKeyCode.DPAD_UP)))))
        assertEquals(DIR_UP, session.directions())
    }

    @Test
    fun aLayoutChangeReleasesWhatWasHeldBeforeTheShapeChanged() {
        val session = session()
        session.touchDown(1, centre(session, "A"), geometry(session))
        val portrait = session.geometry(Orientation.PORTRAIT, PadSurface(384f, 854f))
        val events = session.touchDown(2, PadPoint(10f, 10f), portrait)
        assertTrue(events.contains(ControlsEvent.Pad(aUp)))
    }

    @Test
    fun updatingTheProfileChangesWhatAButtonSends() {
        val session = session()
        session.updateProfile(ShortcutProfile(listOf(Shortcut(8, PhysicalPadButtons.B))))
        assertEquals(listOf(ControlsEvent.Shortcut(8, true)), session.physicalButton(4, AndroidKeyCode.BUTTON_B, true))
        assertEquals(emptyList<ControlsEvent>(), session.physicalButton(4, AndroidKeyCode.BUTTON_A, true))
    }
}
