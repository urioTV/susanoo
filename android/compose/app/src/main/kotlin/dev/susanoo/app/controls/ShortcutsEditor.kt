package dev.susanoo.app.controls

/**
 * The shortcut editor's state and transitions, as pure values (see [PadEditing]
 * for the same pattern). The Rust editor is `susanoo-ui/src/shortcuts.rs`:
 * add a key from the list, a pad button per row, the Extra Keys switch, remove,
 * restore defaults.
 */
data class ShortcutsEditorState(
    /** The draft profile the screen edits. */
    val profile: ShortcutProfile,
    /** What the game's file holds (or held at the last successful save). */
    val saved: ShortcutProfile,
    val notice: String? = null,
    /** A persist or read failure; it stays until the next successful save. */
    val error: String? = null,
    /** False when the file could not be read: nothing is written over it. */
    val writable: Boolean = true,
) {
    /** Whether the draft differs from what is saved. */
    val dirty: Boolean get() = profile != saved
}

/** Pure transitions of [ShortcutsEditorState]. */
object ShortcutsEditing {
    fun open(profile: ShortcutProfile, writable: Boolean = true, error: String? = null): ShortcutsEditorState =
        ShortcutsEditorState(profile = profile, saved = profile, writable = writable, error = error)

    /** Adds a key as a new row (or does nothing when it has one already). */
    fun addKey(state: ShortcutsEditorState, scancode: Int): ShortcutsEditorState {
        if (state.profile.indexOf(scancode) != null) {
            return state.copy(notice = "${shortcutLabel(scancode)} is already in the list")
        }
        val (next, index) = state.profile.add(scancode)
        if (index == null) {
            return state.copy(notice = "At most $MAX_SHORTCUTS keys: remove one first")
        }
        return state.copy(profile = next, notice = null)
    }

    fun remove(state: ShortcutsEditorState, index: Int): ShortcutsEditorState =
        state.copy(profile = state.profile.remove(index), notice = null)

    /** Gives a row another key; a row that already sends that key is removed, and the notice says so. */
    fun setKey(state: ShortcutsEditorState, index: Int, scancode: Int): ShortcutsEditorState {
        val other = state.profile.indexOf(scancode)
        val notice = if (other != null && other != index) {
            "${shortcutLabel(scancode)} was already on another row, which was removed"
        } else {
            null
        }
        return state.copy(profile = state.profile.setKey(index, scancode), notice = notice)
    }

    /** Gives a row a pad button (or none). A button another row held moves here. */
    fun setPadButton(state: ShortcutsEditorState, index: Int, button: Int?): ShortcutsEditorState {
        val holder = button?.let { holderOf(state.profile, it) }
        val notice = if (holder != null && holder != index) {
            "${buttonLabel(button)} moved from ${shortcutLabel(state.profile.shortcuts[holder].scancode)}"
        } else {
            null
        }
        return state.copy(profile = state.profile.setPadButton(index, button), notice = notice)
    }

    fun setTouch(state: ShortcutsEditorState, index: Int, touch: Boolean): ShortcutsEditorState =
        state.copy(profile = state.profile.setTouch(index, touch), notice = null)

    /** Removes every editable row. Rows this version keeps unchanged stay. */
    fun restoreDefaults(state: ShortcutsEditorState): ShortcutsEditorState =
        state.copy(profile = state.profile.restoreDefaults(), notice = "Shortcuts cleared")

    fun revert(state: ShortcutsEditorState): ShortcutsEditorState =
        state.copy(profile = state.saved, error = null, notice = "Discarded")

    fun saved(state: ShortcutsEditorState, profile: ShortcutProfile): ShortcutsEditorState =
        state.copy(saved = profile, profile = profile, error = null, notice = "Saved")

    fun saveFailed(state: ShortcutsEditorState, message: String): ShortcutsEditorState =
        state.copy(error = message, notice = null)

    /** The index of the row that holds a pad button, if any. */
    private fun holderOf(profile: ShortcutProfile, button: Int): Int? =
        profile.shortcuts.indexOfFirst { it.padButton == button }.takeIf { it >= 0 }
}
