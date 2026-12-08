package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ShortcutsEditorTest {
    private fun opened(profile: ShortcutProfile = ShortcutProfile()) = ShortcutsEditing.open(profile)

    @Test
    fun addingAKeyAddsARowOnceAndSaysSoWhenItIsThere() {
        var state = ShortcutsEditing.addKey(opened(), 7)
        assertEquals(listOf(7), state.profile.shortcuts.map { it.scancode })
        assertTrue(state.dirty)
        state = ShortcutsEditing.addKey(state, 7)
        assertEquals(1, state.profile.shortcuts.size)
        assertEquals("D is already in the list", state.notice)
    }

    @Test
    fun theEighthKeyIsTheLastAndTheNinthIsRefused() {
        var state = opened()
        for (choice in KEY_CHOICES.take(MAX_SHORTCUTS)) state = ShortcutsEditing.addKey(state, choice.scancode)
        assertEquals(MAX_SHORTCUTS, state.profile.shortcuts.size)
        state = ShortcutsEditing.addKey(state, KEY_CHOICES[MAX_SHORTCUTS].scancode)
        assertEquals(MAX_SHORTCUTS, state.profile.shortcuts.size)
        assertEquals("At most 8 keys: remove one first", state.notice)
    }

    @Test
    fun aKeyMovedOntoAnotherRowRemovesThatRowAndSaysSo() {
        val state = ShortcutsEditing.setKey(opened(ShortcutProfile(listOf(Shortcut(7), Shortcut(8)))), 0, 8)
        assertEquals(listOf(Shortcut(8)), state.profile.shortcuts)
        assertEquals("E was already on another row, which was removed", state.notice)
    }

    @Test
    fun aPadButtonTakenFromAnotherRowSaysWhereItWent() {
        val start = ShortcutProfile(listOf(Shortcut(7, PhysicalPadButtons.A), Shortcut(8)))
        val state = ShortcutsEditing.setPadButton(opened(start), 1, PhysicalPadButtons.A)
        assertEquals(null, state.profile.shortcuts[0].padButton)
        assertEquals(PhysicalPadButtons.A, state.profile.shortcuts[1].padButton)
        assertEquals("A moved from D", state.notice)
    }

    @Test
    fun removeTouchAndClearAreWholeOperations() {
        var state = opened(ShortcutProfile(listOf(Shortcut(7), Shortcut(8))))
        state = ShortcutsEditing.setTouch(state, 1, false)
        assertFalse(state.profile.shortcuts[1].touch)
        state = ShortcutsEditing.remove(state, 0)
        assertEquals(listOf(Shortcut(8, touch = false)), state.profile.shortcuts)
        state = ShortcutsEditing.restoreDefaults(state)
        assertTrue(state.profile.shortcuts.isEmpty())
        assertEquals("Shortcuts cleared", state.notice)
    }

    @Test
    fun clearingKeepsTheRowsThisVersionDoesNotShow() {
        val kept = ShortcutProfile(listOf(Shortcut(7)), kept = listOf("""{"key":"FUTURE"}"""))
        val state = ShortcutsEditing.restoreDefaults(opened(kept))
        assertEquals(listOf("""{"key":"FUTURE"}"""), state.profile.kept)
    }

    @Test
    fun saveAndRevertAndFailuresFollowTheDocument() {
        val saved = ShortcutsEditing.saved(ShortcutsEditing.addKey(opened(), 7), ShortcutProfile(listOf(Shortcut(7))))
        assertFalse(saved.dirty)
        assertEquals("Saved", saved.notice)
        val changed = ShortcutsEditing.addKey(saved, 8)
        val failed = ShortcutsEditing.saveFailed(changed, "disk full")
        assertEquals("disk full", failed.error)
        assertTrue(failed.dirty)
        val reverted = ShortcutsEditing.revert(failed)
        assertNull(reverted.error)
        assertEquals(listOf(7), reverted.profile.shortcuts.map { it.scancode })
    }

    @Test
    fun theExtraKeysBarIsTheRowsWithTouchOn() {
        val profile = ShortcutProfile(listOf(Shortcut(7), Shortcut(8, touch = false), Shortcut(9)))
        assertEquals(listOf("D", "F"), profile.touchRows().map { it.label })
    }
}
