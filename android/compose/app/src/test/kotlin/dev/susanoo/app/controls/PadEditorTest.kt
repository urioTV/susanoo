package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PadEditorTest {
    private val surface = PadSurface(914f, 411f)

    private fun editing(presets: PadPresets = PadPresets.defaults()): PadEditorState =
        PadEditing.toggleEditing(PadEditing.open(presets))

    private fun indexOfLabel(state: PadEditorState, label: String): Int =
        state.layout.controls.indexOfFirst { it.label == label }

    @Test
    fun aFreshEditorIsClean() {
        val state = PadEditing.open(PadPresets.defaults())
        assertFalse(state.dirty)
        assertFalse(state.canUndo)
        assertTrue(state.writable)
    }

    @Test
    fun slotsStepAndWrapAndResetRestoresTheBuiltIn() {
        var state = PadEditing.open(PadPresets.defaults())
        state = PadEditing.stepSlot(state, forward = false)
        assertEquals(PRESET_COUNT - 1, state.presets.current)
        state = PadEditing.stepSlot(state, forward = true)
        assertEquals(0, state.presets.current)
        state = PadEditing.selectSlot(state, 4)
        assertEquals(4, state.presets.current)

        state = PadEditing.resetSlot(PadEditing.setScale(state, 0.5f))
        assertEquals(FreePad.defaultLandscape(), state.presets.current())
        assertTrue(state.dirty)
    }

    @Test
    fun scaleOpacityStyleHapticsAndTheHideRuleAreClamped() {
        var state = PadEditing.open(PadPresets.defaults())
        state = PadEditing.setScale(state, 9f)
        assertEquals(MAX_PAD_SCALE, state.presets.scale, 0f)
        state = PadEditing.setOpacity(state, -3f)
        assertEquals(0f, state.presets.opacity, 0f)
        state = PadEditing.setStyle(state, DpadStyle.STICK)
        assertEquals(DpadStyle.STICK, state.presets.dpadStyle)
        state = PadEditing.setHaptics(state, false)
        assertFalse(state.presets.haptics)
        state = PadEditing.setHideOnPhysicalPad(state, false)
        assertFalse(state.presets.hideOnPhysicalPad)
    }

    @Test
    fun copyAndPasteCarryTheLayoutToAnotherSlot() {
        var state = PadEditing.open(PadPresets.defaults())
        assertEquals("Nothing copied yet", PadEditing.pasteSlot(state).notice)
        state = PadEditing.copySlot(state) // the built-in landscape layout of slot 0
        state = PadEditing.selectSlot(state, 5)
        // Slot 5 differs from the clipboard first, so the paste is a change and can be undone.
        state = PadEditing.setKey(state, 0, PadKey.Key(AndroidKeyCode.DIGIT_0))
        state = PadEditing.pasteSlot(state)
        assertEquals(FreePad.defaultLandscape(), state.presets.current())
        assertTrue(state.canUndo)
        assertEquals(5, state.history.last().slot)
    }

    @Test
    fun selectionOnlyExistsInEditMode() {
        val state = PadEditing.open(PadPresets.defaults())
        assertNull(PadEditing.select(state, PadHit.Dpad).selected)
        assertEquals(PadHit.Dpad, PadEditing.select(editing(), PadHit.Dpad).selected)
    }

    @Test
    fun addingABtnSelectsItAndPutsItClearOfTheOthers() {
        val state = PadEditing.addControl(editing(), surface, 1f)
        assertEquals(10, state.layout.controls.size)
        val added = state.layout.controls.last()
        assertEquals(PadKey.Key(AndroidKeyCode.A), added.key)
        assertEquals(NEW_CONTROL_SIZE_DP, added.sizeDp, 0f)
        assertEquals(PadHit.Control(9), state.selected)
        assertTrue(state.canUndo)
    }

    @Test
    fun addingIsRefusedWhenThereIsNoRoom() {
        val tiny = PadSurface(60f, 60f)
        val state = PadEditing.addControl(editing(), tiny, 1f)
        assertEquals(9, state.layout.controls.size)
        assertTrue(state.notice!!.startsWith("No free room"))
    }

    @Test
    fun aDropOntoTheDpadIsNudgedClearOfIt() {
        var state = editing()
        val a = indexOfLabel(state, "A")
        state = PadEditing.select(state, PadHit.Control(a))
        val dpadCentre = Fraction(state.layout.dpadX, state.layout.dpadY)
        val moved = PadEditing.moveSelected(state, dpadCentre, snap = true, surface = surface, scale = 1f)
        assertNull(moved.notice)
        val at = moved.layout.controls[a]
        assertFalse("still on the D-pad", at.x == dpadCentre.x && at.y == dpadCentre.y)
        val radius = Fraction(at.sizeDp / 2f / surface.width, at.sizeDp / 2f / surface.height)
        val dpad = Occupant(dpadCentre, Fraction(70f / surface.width, 70f / surface.height))
        assertFalse(collides(Fraction(at.x, at.y), radius, dpad))

        // A free spot on the grid moves it exactly.
        val free = PadEditing.moveSelected(state, Fraction(0.5f, 0.25f), snap = true, surface = surface, scale = 1f)
        assertNull(free.notice)
        assertEquals(0.5f, free.layout.controls[a].x, 0f)
    }

    @Test
    fun aMoveIsRefusedWhenNothingFitsAndTheDocumentIsUnchanged() {
        val cramped = PadSurface(120f, 120f)
        val state = PadEditing.select(editing(), PadHit.Control(indexOfLabel(editing(), "A")))
        val refused = PadEditing.moveSelected(state, Fraction(0.5f, 0.5f), snap = true, surface = cramped, scale = 1f)
        assertTrue(refused.notice!!.startsWith("No room there"))
        assertEquals(state.presets, refused.presets)
    }

    @Test
    fun theDpadMovesToo() {
        var state = PadEditing.select(editing(), PadHit.Dpad)
        state = PadEditing.moveSelected(state, Fraction(0.3f, 0.5f), snap = false, surface = surface, scale = 1f)
        assertEquals(0.3f, state.layout.dpadX, 1e-6f)
        assertEquals(0.5f, state.layout.dpadY, 1e-6f)
    }

    @Test
    fun aMoveWithoutSelectionOrOutsideEditModeChangesNothing() {
        val viewing = PadEditing.open(PadPresets.defaults())
        assertEquals(viewing, PadEditing.moveSelected(viewing, Fraction(0.5f, 0.5f), true, surface, 1f))
        val noSelection = editing()
        assertEquals(noSelection, PadEditing.moveSelected(noSelection, Fraction(0.5f, 0.5f), true, surface, 1f))
    }

    @Test
    fun keyboardNudgesMoveAndAreUndoable() {
        var state = PadEditing.select(editing(), PadHit.Control(indexOfLabel(editing(), "A")))
        val before = state.layout.controls[indexOfLabel(state, "A")]
        // A coarse step is snapped, so it lands on a grid line or a neighbour's line.
        state = PadEditing.nudgeSelected(state, 1, 0, fine = false, surface = surface, scale = 1f)
        val coarse = state.layout.controls[indexOfLabel(state, "A")]
        assertNotEquals(before.x, coarse.x, 0f)
        assertTrue(state.canUndo)
        state = PadEditing.undo(state)
        assertEquals(before, state.layout.controls[indexOfLabel(state, "A")])
    }

    @Test
    fun aFineKeyboardStepIsExact() {
        val state = PadEditing.select(editing(), PadHit.Dpad)
        val nudged = PadEditing.nudgeSelected(state, 1, 0, fine = true, surface = surface, scale = 1f)
        assertEquals(state.layout.dpadX + PadSnap.GRID / 4f, nudged.layout.dpadX, 1e-5f)
    }

    @Test
    fun aFineNudgeIsNotSnapped() {
        val state = PadEditing.select(editing(), PadHit.Dpad)
        val nudged = PadEditing.nudgeSelected(state, 0, 1, fine = true, surface = surface, scale = 1f)
        assertEquals(state.layout.dpadY + PadSnap.GRID / 4f, nudged.layout.dpadY, 1e-5f)
    }

    @Test
    fun removingDeletesTheButtonButNeverTheDpad() {
        var state = PadEditing.select(editing(), PadHit.Control(0))
        state = PadEditing.removeSelected(state)
        assertEquals(8, state.layout.controls.size)
        assertNull(state.selected)
        val dpad = PadEditing.select(state, PadHit.Dpad)
        assertEquals(dpad, PadEditing.removeSelected(dpad))
    }

    @Test
    fun aNewKeyBringsItsOwnLabel() {
        val state = PadEditing.setKey(editing(), 0, PadKey.Key(AndroidKeyCode.DIGIT_0 + 3))
        assertEquals("3", state.layout.controls[0].label)
        assertTrue(state.canUndo)
    }

    @Test
    fun undoKeepsTwentySteps() {
        // The D-pad moves up and down a quarter step at a time: every move is a change.
        var state = PadEditing.select(editing(), PadHit.Dpad)
        repeat(25) { step ->
            state = PadEditing.nudgeSelected(state, 0, if (step % 2 == 0) 1 else -1, fine = true, surface = surface, scale = 1f)
        }
        assertEquals(EDITOR_UNDO_DEPTH, state.history.size)
    }

    @Test
    fun aBuiltInEditedInOneOrientationIsUsedAsEditedInBoth() {
        var state = PadEditing.select(editing(), PadHit.Dpad)
        state = PadEditing.moveSelected(state, Fraction(0.3f, 0.5f), snap = false, surface = surface, scale = 1f)
        state = PadEditing.setOrientation(state, Orientation.PORTRAIT)
        assertEquals(0.3f, state.layout.dpadX, 1e-6f)
    }

    @Test
    fun aDragRecordsOneUndoStepAtItsEnd() {
        val start = editing()
        var state = PadEditing.select(start, PadHit.Dpad)
        repeat(5) { step ->
            state = PadEditing.moveSelected(state, Fraction(0.2f + step * 0.01f, 0.5f), snap = false, surface = surface, scale = 1f)
        }
        assertFalse(state.canUndo)
        state = PadEditing.recordEdit(start, state)
        assertEquals(1, state.history.size)
        assertEquals(start.presets.current(), state.history[0].layout)
    }

    @Test
    fun saveAndRevertFollowTheSavedDocument() {
        val saved = PadEditing.saved(PadEditing.setScale(PadEditing.open(PadPresets.defaults()), 0.5f), PadPresets.defaults().withScale(0.5f))
        assertFalse(saved.dirty)
        assertEquals("Saved", saved.notice)
        val dirty = PadEditing.setOpacity(saved, 0.1f)
        assertTrue(dirty.dirty)
        val failed = PadEditing.saveFailed(dirty, "disk full")
        assertEquals("disk full", failed.error)
        assertTrue("the draft stays", failed.dirty)
        assertNull(PadEditing.revert(failed).error)
        assertFalse(PadEditing.revert(failed).dirty)
    }
}
