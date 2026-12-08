package dev.susanoo.app.controls

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.IOException

/**
 * Holds the pad editor's state for a Compose screen and does the persisting.
 *
 * The state is observable (Compose redraws when it changes); the transitions
 * are [PadEditing]. [save] writes the draft through [PadPresetsStore], which
 * refuses a corrupt or newer file: the failure is kept in the state as
 * [PadEditorState.error] and the draft is not thrown away, so the player can
 * retry or revert.
 */
class PadEditorController private constructor(
    private val store: PadPresetsStore,
    initial: PadEditorState,
) {
    var state: PadEditorState by mutableStateOf(initial)
        private set

    /** Applies a transition from [PadEditing] (or a custom one) to the state. */
    fun update(transform: (PadEditorState) -> PadEditorState) {
        state = transform(state)
    }

    /**
     * Writes the draft. Returns whether it was written. On failure the state
     * carries the message; the draft is kept. Refused while the file is unreadable.
     */
    fun save(): Boolean {
        val draft = state.presets
        if (!state.writable) {
            state = PadEditing.saveFailed(state, "Not saved: the pad settings file could not be read, so nothing is written over it.")
            return false
        }
        return try {
            store.save(draft)
            state = PadEditing.saved(state, draft)
            true
        } catch (error: IOException) {
            state = PadEditing.saveFailed(state, "Not saved: ${describe(error)}. Your changes are still here.")
            false
        }
    }

    /** Throws the draft away and shows the saved settings. */
    fun revert() {
        state = PadEditing.revert(state)
    }

    companion object {
        /** Opens the editor over the stored settings; an unreadable file gives a read-only editor. */
        fun open(store: PadPresetsStore): PadEditorController = try {
            PadEditorController(store, PadEditing.open(store.load()))
        } catch (error: IOException) {
            PadEditorController(
                store,
                PadEditing.open(
                    PadPresets.defaults(),
                    writable = false,
                    error = "Could not read the pad settings: ${describe(error)}. Showing the defaults; nothing is written.",
                ),
            )
        }
    }
}

/** The shortcut editor's state for a Compose screen, with the persisting; see [PadEditorController]. */
class ShortcutsEditorController private constructor(
    private val store: ShortcutsStore,
    initial: ShortcutsEditorState,
) {
    var state: ShortcutsEditorState by mutableStateOf(initial)
        private set

    fun update(transform: (ShortcutsEditorState) -> ShortcutsEditorState) {
        state = transform(state)
    }

    /** Writes the draft to the game's shortcut file; see [PadEditorController.save]. */
    fun save(): Boolean {
        val draft = state.profile
        if (!state.writable) {
            state = ShortcutsEditing.saveFailed(state, "Not saved: the shortcut file could not be read, so nothing is written over it.")
            return false
        }
        return try {
            store.save(draft)
            state = ShortcutsEditing.saved(state, draft)
            true
        } catch (error: IOException) {
            state = ShortcutsEditing.saveFailed(state, "Not saved: ${describe(error)}. Your changes are still here.")
            false
        }
    }

    fun revert() {
        state = ShortcutsEditing.revert(state)
    }

    /** Where the profile is kept, for the screen to show. */
    val path: String get() = store.path.path

    companion object {
        fun open(store: ShortcutsStore): ShortcutsEditorController = try {
            ShortcutsEditorController(store, ShortcutsEditing.open(store.load()))
        } catch (error: IOException) {
            ShortcutsEditorController(
                store,
                ShortcutsEditing.open(
                    ShortcutProfile(),
                    writable = false,
                    error = "Could not read the shortcuts: ${describe(error)}. Showing none; nothing is written.",
                ),
            )
        }
    }
}

private fun describe(error: Throwable): String = error.message?.takeIf { it.isNotBlank() } ?: error::class.java.simpleName
