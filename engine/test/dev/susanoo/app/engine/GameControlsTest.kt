package dev.susanoo.app.engine

import dev.susanoo.app.controls.AndroidKeyCode
import dev.susanoo.app.controls.ControlsSession
import dev.susanoo.app.controls.Orientation
import dev.susanoo.app.controls.PadPoint
import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.PadSurface
import dev.susanoo.app.controls.PhysicalPadButtons
import dev.susanoo.app.controls.Shortcut
import dev.susanoo.app.controls.ShortcutProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Every engine call the router makes, in order. */
private class RecordingSink : ControlsSink {
    val calls = mutableListOf<String>()

    override fun keyEvent(keyCode: Int, pressed: Boolean, repeat: Boolean, metaState: Int) {
        calls += "key $keyCode ${pressed.up()}" + (if (repeat) " repeat" else "") + (if (metaState != 0) " meta=$metaState" else "")
    }

    override fun scancode(scancode: Int, pressed: Boolean) {
        calls += "scancode $scancode ${pressed.up()}"
    }

    override fun padButton(deviceId: Int, keyCode: Int, pressed: Boolean) {
        calls += "pad $deviceId button $keyCode ${pressed.up()}"
    }

    override fun padAxis(deviceId: Int, axis: Int, value: Float) {
        calls += "pad $deviceId axis $axis $value"
    }

    override fun padAdded(deviceId: Int, name: String, sources: Int) {
        calls += "added $deviceId $name $sources"
    }

    override fun padRemoved(deviceId: Int) {
        calls += "removed $deviceId"
    }

    override fun setSpeed(multiplier: Float) {
        calls += "speed $multiplier"
    }

    private fun Boolean.up() = if (this) "down" else "up"
}

class GameControlsTest {
    private val surface = PadSurface(914f, 411f)
    private val profile = ShortcutProfile(listOf(Shortcut(scancode = 7, padButton = PhysicalPadButtons.A, touch = true)))
    private val gamepad = 0x401

    private var clock = 0L
    private val sink = RecordingSink()
    private val session = ControlsSession(PadPresets.defaults(), profile)
    private val controls = GameControls(session, sink, now = { clock })

    private fun centre(label: String): PadPoint {
        val geometry = session.geometry(Orientation.LANDSCAPE, surface)
        val (x, y) = geometry.pad.controlCentre(geometry.pad.controls.indexOfFirst { it.label == label }, surface)!!
        return PadPoint(x, y)
    }

    private fun geometry() = session.geometry(Orientation.LANDSCAPE, surface)

    private fun touch(pointer: Int, label: String) {
        controls.onScreenEvents(session.touchDown(pointer, centre(label), geometry()))
    }

    private fun lift(pointer: Int) {
        controls.onScreenEvents(session.touchUp(pointer))
    }

    @Test
    fun theEngineReadsPadSourcesAsAndroidDoes() {
        assertEquals(0x401, SourceMask.SOURCE_GAMEPAD)
        assertTrue(SourceMask.isPad(gamepad))
        assertTrue(SourceMask.isPad(SourceMask.SOURCE_JOYSTICK))
        assertTrue(SourceMask.isPad(SourceMask.SOURCE_DPAD))
        assertFalse("a keyboard is not a pad", SourceMask.isPad(SourceMask.SOURCE_KEYBOARD))
        assertFalse("the virtual keyboard keeps its arrows", SourceMask.isPad(SourceMask.SOURCE_KEYBOARD or SourceMask.SOURCE_DPAD))
        assertFalse("a touchscreen is not a pad", SourceMask.isPad(0x1002))
    }

    @Test
    fun anOnScreenKeyGoesDownAndUpThroughTheKeyboardPath() {
        touch(1, "A")
        lift(1)
        assertEquals(listOf("key 29 down", "key 29 up"), sink.calls)
    }

    @Test
    fun aMappedPhysicalButtonSendsItsShortcutNotItsOwnButton() {
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = true)
        controls.physicalButton(4, AndroidKeyCode.BUTTON_A, down = false)
        assertEquals(listOf("scancode 7 down", "scancode 7 up"), sink.calls)
    }

    @Test
    fun anUnmappedPhysicalButtonPassesThroughAndIsReleased() {
        controls.physicalButton(4, 96 + 6, down = true) // not a shortcut: passes through as its own button
        controls.physicalButton(4, 96 + 6, down = true) // a repeat is not a second press
        controls.physicalButton(4, 96 + 6, down = false)
        controls.physicalButton(4, 96 + 6, down = false) // nothing left to release
        assertEquals(listOf("pad 4 button 102 down", "pad 4 button 102 up"), sink.calls)
    }

    @Test
    fun aReleaseGoesWhereThePressWentEvenIfTheProfileChangedMeanwhile() {
        controls.physicalButton(4, 102, down = true)
        session.updateProfile(profile.copy(shortcuts = listOf(Shortcut(7, padButton = PhysicalPadButtons.LEFT_SHOULDER))))
        controls.physicalButton(4, 102, down = false)
        assertEquals(listOf("pad 4 button 102 down", "pad 4 button 102 up"), sink.calls)
    }

    @Test
    fun thePhysicalStickIsForwardedAsItsRealAxes() {
        controls.physicalAxis(4, 0.5f, -1f)
        assertEquals(listOf("pad 4 axis 0 0.5", "pad 4 axis 1 -1.0"), sink.calls)
    }

    @Test
    fun aPadIsAnnouncedOnlyIfItIsAPadAndLeavesOnce() {
        controls.padAdded(9, "keyboard", SourceMask.SOURCE_KEYBOARD)
        controls.padAdded(4, "Thor pad", gamepad)
        controls.padRemoved(9)
        controls.padRemoved(4)
        controls.padRemoved(4)
        assertEquals(listOf("added 4 Thor pad $gamepad", "removed 4"), sink.calls)
    }

    @Test
    fun aDisconnectForgetsWhatThePadHeldAndTheEngineIsToldOnce() {
        controls.padAdded(4, "Thor pad", gamepad)
        controls.physicalButton(4, 102, down = true)
        controls.padRemoved(4)
        // The engine releases what the device held when it is told the device left.
        assertEquals(listOf("added 4 Thor pad $gamepad", "pad 4 button 102 down", "removed 4"), sink.calls)
    }

    @Test
    fun pausingOrLosingFocusLetsGoOfEverything() {
        touch(1, "A")
        sink.calls.clear()
        controls.pauseChanged(paused = true)
        assertEquals(listOf("key 29 up"), sink.calls)
        sink.calls.clear()
        controls.focusLost()
        assertEquals(emptyList<String>(), sink.calls)
    }

    @Test
    fun aStickPastTheDeadZoneSendsArrowKeysAndNoPadDevice() {
        assertEquals(listOf(21 to true), StickDirections.of(-1000, 0).changesFrom(StickDirections.NONE))
        assertEquals(StickDirections(false, false, true, false), StickDirections.of(-1000, 0))
        assertEquals(StickDirections.NONE, StickDirections.of(499, -499))
        assertFalse(sink.calls.any { it.startsWith("added") })
    }

    @Test
    fun aTapOnFastForwardTogglesBetweenNormalAndTheRememberedSpeed() {
        touch(1, ">>")
        clock += 100
        lift(1)
        assertEquals(listOf("speed 3.0"), sink.calls)
        sink.calls.clear()
        touch(2, ">>")
        clock += 100
        lift(2)
        assertEquals(listOf("speed 1.0"), sink.calls)
    }

    @Test
    fun aLongPressOpensThePickerOnceAndTheReleaseChangesNothing() {
        touch(1, ">>")
        clock += 499
        controls.tick()
        assertFalse(controls.pickerOpen)
        clock += 1
        controls.tick()
        assertTrue(controls.pickerOpen)
        controls.tick()
        lift(1)
        assertTrue("the release does not close or toggle", controls.pickerOpen)
        assertEquals(emptyList<String>(), sink.calls.filter { it.startsWith("speed") })
    }

    @Test
    fun whileThePickerIsUpNoKeyReachesTheGame() {
        touch(1, ">>")
        clock += 600
        controls.tick()
        sink.calls.clear()
        touch(2, "A")
        assertEquals(emptyList<String>(), sink.calls)
        lift(2)
        controls.dismissPicker()
        assertFalse(controls.pickerOpen)
    }

    @Test
    fun aPickerChoiceRemembersTheMultiplierAndTurnsFastForwardOn() {
        touch(1, ">>")
        clock += 600
        controls.tick()
        lift(1)
        controls.choosePicker(5)
        assertFalse(controls.pickerOpen)
        assertEquals(listOf("speed 5.0"), sink.calls)
        assertEquals(5f, controls.speed, 0f)
    }

    @Test
    fun aNewGameStartsAtNormalSpeedWithThePadUp() {
        controls.choosePicker(2) // not open: a no-op
        assertEquals(emptyList<String>(), sink.calls)
        controls.startGame()
        assertEquals(listOf("speed 1.0"), sink.calls)
        assertEquals(1f, controls.speed, 0f)
    }

    @Test
    fun theSpeedKeepsOnlyItsMultiplierAcrossGames() {
        val fastForward = FastForward()
        assertEquals(3f, fastForward.choose(3), 0f)
        fastForward.reset()
        assertEquals(1f, fastForward.multiplier(), 0f)
        assertEquals(3f, fastForward.toggle(), 0f)
    }

    @Test
    fun aPauseMenuChipSetsTheSpeedAndTheRouterKnowsIt() {
        controls.selectSpeed(2f)
        assertEquals(listOf("speed 2.0"), sink.calls)
        assertEquals(2f, controls.speed, 0f)
        controls.selectSpeed(1f)
        assertEquals(1f, controls.speed, 0f)
    }

    @Test
    fun thePanelsSpeedRowTurnsFastForwardOffAtOneAndOnAtItsMultiplier() {
        controls.panelSpeed(4)
        assertEquals(4f, controls.speed, 0f)
        controls.panelSpeed(1)
        assertEquals(1f, controls.speed, 0f)
        assertEquals(listOf("speed 4.0", "speed 1.0"), sink.calls)
    }

    @Test
    fun panelKeysTapWithoutReleasingAnotherKeyboardOrPassingThroughThePicker() {
        controls.panelTapKey(59) // Android SHIFT_LEFT
        controls.rawKey(12, 45, pressed = true, repeat = false, metaState = 0) // Q
        controls.panelTapKey(45)
        controls.rawKey(12, 45, pressed = false, repeat = false, metaState = 0)
        touch(1, ">>")
        clock += 600
        controls.tick()
        assertTrue(controls.pickerOpen)
        controls.panelTapKey(51) // W
        assertEquals(listOf("key 59 down", "key 59 up", "key 45 down", "key 45 up"), sink.calls)
    }

    @Test
    fun aSavedProfileReplacesTheOneInUse() {
        assertTrue(session.ownsButton(AndroidKeyCode.BUTTON_A))
        controls.updateProfile(ShortcutProfile())
        assertFalse(session.ownsButton(AndroidKeyCode.BUTTON_A))
    }

    @Test
    fun theInputGateIsTheModalPickerAndOnlyItsDownsAreDropped() {
        touch(1, ">>")
        clock += 600
        controls.tick()
        assertTrue(controls.inputGated)
        lift(1)
        controls.dismissPicker()
        assertFalse(controls.inputGated)
    }

    // ---- raw keyboard: every key the engine has down is let go on every gate ----

    @Test
    fun aRawKeyPassesDownAndUpWithItsModifiersAndTheReleaseCarriesThePresssModifiers() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 1)
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 29 down meta=1", "key 29 up meta=1"), sink.calls)
    }

    @Test
    fun aHeldRawKeyIsReleasedOnceByReleaseAllAndAStaleUpSendsNothing() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        sink.calls.clear()
        controls.releaseAll()
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        controls.releaseAll()
        assertEquals(listOf("key 29 up"), sink.calls)
    }

    @Test
    fun aKeyHeldAcrossPauseAndFocusLossIsReleasedBeforeTheGateCloses() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        sink.calls.clear()
        controls.pauseChanged(paused = true)
        assertEquals(listOf("key 29 up"), sink.calls)
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals("the late up of a released key is not sent again", listOf("key 29 up"), sink.calls)

        controls.rawKey(4, 30, pressed = true, repeat = false, metaState = 0)
        sink.calls.clear()
        controls.focusLost()
        assertEquals(listOf("key 30 up"), sink.calls)
    }

    @Test
    fun aKeyHeldWhenThePickerOpensIsReleasedAndItsUpIsNotSentTwice() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        touch(1, ">>")
        clock += 600
        sink.calls.clear()
        controls.tick()
        assertEquals("the picker's opening releases the held key", listOf("key 29 up"), sink.calls.filter { it.startsWith("key") })
        sink.calls.clear()
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(emptyList<String>(), sink.calls)
    }

    @Test
    fun aPressWhilePickerIsUpIsDroppedAndNeverReleasedLater() {
        touch(1, ">>")
        clock += 600
        controls.tick()
        sink.calls.clear()
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(emptyList<String>(), sink.calls)
    }

    @Test
    fun twoKeyboardsPressingOneKeyAreOnePressAndOneRelease() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(5, 29, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 29 down"), sink.calls)
        controls.rawKey(5, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 29 down", "key 29 up"), sink.calls)
    }

    @Test
    fun theOnScreenPadAndAKeyboardAreTwoHoldersOfOneKey() {
        touch(1, "A")
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        lift(1)
        assertEquals(listOf("key 29 down"), sink.calls)
        controls.rawKey(4, 29, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 29 down", "key 29 up"), sink.calls)
    }

    @Test
    fun aRepeatIsForwardedOnlyFromTheHolderThatHoldsTheKey() {
        controls.rawKey(4, 29, pressed = true, repeat = true, metaState = 0)
        assertEquals("a repeat of a key nobody holds is not a press", emptyList<String>(), sink.calls)
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(4, 29, pressed = true, repeat = true, metaState = 0)
        assertEquals(listOf("key 29 down", "key 29 down repeat"), sink.calls)
    }

    @Test
    fun aKeyboardLeavingReleasesOnlyTheKeysItHeld() {
        controls.rawKey(4, 29, pressed = true, repeat = false, metaState = 0)
        controls.rawKey(5, 30, pressed = true, repeat = false, metaState = 0)
        sink.calls.clear()
        controls.inputDeviceRemoved(4)
        assertEquals(listOf("key 29 up"), sink.calls)
        controls.rawKey(5, 30, pressed = false, repeat = false, metaState = 0)
        assertEquals(listOf("key 29 up", "key 30 up"), sink.calls)
    }

    // ---- physical sticks: back to zero, once, for every device ----

    @Test
    fun releaseAllZeroesEveryActiveAxisOfEveryDeviceOnce() {
        controls.physicalAxis(4, 0.5f, 0f)
        controls.physicalAxis(5, 0f, -1f)
        controls.physicalAxis(6, 0f, 0f)
        sink.calls.clear()
        controls.releaseAll()
        assertEquals(listOf("pad 4 axis 0 0.0", "pad 5 axis 1 0.0"), sink.calls)
        sink.calls.clear()
        controls.releaseAll()
        assertEquals(emptyList<String>(), sink.calls)
    }

    @Test
    fun aRepeatedAxisValueIsSentOnceAndAReturnToCentreIsSent() {
        controls.physicalAxis(4, 0.5f, 0f)
        controls.physicalAxis(4, 0.5f, 0f)
        controls.physicalAxis(4, 0f, 0f)
        assertEquals(listOf("pad 4 axis 0 0.5", "pad 4 axis 0 0.0"), sink.calls)
    }

    @Test
    fun aPadLeavingForgetsItsAxesWithoutASecondRelease() {
        controls.padAdded(4, "Thor pad", gamepad)
        controls.physicalAxis(4, 0.5f, 0f)
        sink.calls.clear()
        controls.padRemoved(4)
        controls.releaseAll()
        assertEquals("the engine releases a removed device itself", listOf("removed 4"), sink.calls)
    }

    @Test
    fun whileThePickerIsUpOnlyAZeroAxisGoesIn() {
        controls.physicalAxis(4, 0.5f, 0f)
        touch(1, ">>")
        clock += 600
        controls.tick()
        sink.calls.clear()
        controls.physicalAxis(4, -1f, 0f)
        assertEquals(emptyList<String>(), sink.calls)
        controls.physicalAxis(4, 0f, 0f)
        assertEquals(emptyList<String>(), sink.calls)
    }

    // ---- speeds: the picker, the chips and the panel never offer or remember a value outside the list ----

    @Test
    fun thePanelSpeedsAreOneThenThePickerOptions() {
        assertEquals(listOf(1, 2, 3, 4, 5), controls.panelSpeeds)
        val narrow = GameControls(session, sink, FastForward(4, listOf(2, 4)), now = { clock })
        assertEquals(listOf(1, 2, 4), narrow.panelSpeeds)
    }

    @Test
    fun aPanelSpeedOutsideTheListIsIgnoredWithoutAnException() {
        val narrow = GameControls(session, sink, FastForward(4, listOf(2, 4)), now = { clock })
        narrow.panelSpeed(3)
        narrow.panelSpeed(9)
        assertEquals(emptyList<String>(), sink.calls)
        assertEquals(1f, narrow.speed, 0f)
    }

    @Test
    fun aPickerChoiceOutsideTheListIsIgnoredWithoutAnException() {
        touch(1, ">>")
        clock += 600
        controls.tick()
        controls.choosePicker(9)
        assertEquals(emptyList<String>(), sink.calls.filter { it.startsWith("speed") })
        assertFalse(controls.pickerOpen)
    }

    // ---- the shortcut contract, metadata only ----

    @Test
    fun aMappedPadButtonLogsWhatItSendsOnceAPressNotOnEachRepeat() {
        val lines = mutableListOf<String>()
        val logged = GameControls(session, sink, FastForward(), now = { clock }, log = lines::add)
        logged.physicalButton(4, AndroidKeyCode.BUTTON_A, down = true)
        logged.physicalButton(4, AndroidKeyCode.BUTTON_A, down = true)
        logged.physicalButton(4, AndroidKeyCode.BUTTON_A, down = false)
        logged.physicalButton(4, AndroidKeyCode.BUTTON_B, down = true)
        assertEquals(listOf("shortcuts: pad button 0 sends key 7"), lines)
    }

    @Test
    fun aPhysicalPressThatHidesThePadRedrawsTheOverlay() {
        var redraws = 0
        val drawn = GameControls(session, sink, now = { clock }, onChanged = { redraws += 1 })
        drawn.physicalButton(4, AndroidKeyCode.DPAD_UP, down = true)
        assertTrue("the press hid the on-screen pad", session.padHidden)
        assertTrue("the overlay must be redrawn to show SHOW PAD", redraws >= 1)
        val before = redraws
        drawn.physicalButton(4, AndroidKeyCode.DPAD_UP, down = false)
        assertEquals("a release that changes nothing does not redraw", before, redraws)
    }

    @Test
    fun aHatMovesTheDpadButtonsThroughThePadPath() {
        controls.physicalHat(4, -1f, 0f)
        controls.physicalHat(4, 0f, 0f)
        assertTrue(
            "a hat direction is a D-pad button, hiding the pad like a key does",
            session.padHidden,
        )
    }
}
