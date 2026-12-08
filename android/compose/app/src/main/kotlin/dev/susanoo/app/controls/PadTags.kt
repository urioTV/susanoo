package dev.susanoo.app.controls

/**
 * The pad's own stable test tags.
 *
 * The overlay's tags (`game-controls-root`, `game-controls-pad`, …) live with
 * the game screen in `GameControlsTags`; these belong to the pad itself, which
 * the game screen, the second screen's panel and the editor's preview all draw.
 * Renaming one is a breaking change for the harness.
 */
object PadTags {
    /**
     * One D-pad direction's node: `game-controls-dpad-up`, `-down`, `-left`,
     * `-right`.
     *
     * The pad's hit region for a direction is a wedge, so the node's bounds are
     * the stable square that states that direction truthfully (its centre lies
     * on the direction's axis and resolves to it); see
     * [FreePad.dpadDirectionNodes].
     */
    fun dpadDirection(name: String): String = "game-controls-dpad-$name"
}

/** [PadTags.dpadDirection], for the pad's composables. */
fun dpadDirectionTag(name: String): String = PadTags.dpadDirection(name)

/**
 * The pad editor's stable test tags.
 *
 * The editor's controls are the launcher's pixel widgets, which take a tag; the
 * parity harness reads these, so renaming one is a breaking change.
 */
object PadEditorTags {
    /** The whole editor screen. */
    const val SCREEN = "pad-editor"

    /** The inline settings section (the legacy settings' ON-SCREEN GAMEPAD block). */
    const val SETTINGS_SECTION = "pad-settings-section"

    /** The section's framed miniature. */
    const val SETTINGS_PREVIEW = "pad-settings-preview"

    /** The section's `EDIT LAYOUT`, which opens the editor. */
    const val EDIT_LAYOUT = "pad-settings-edit-layout"

    /** The header's DONE, present when the host can close the screen. */
    const val DONE = "pad-editor-done"

    /** The framed miniature of the phone the pad is edited on. */
    const val PREVIEW = "pad-editor-preview"

    /** The preset stepper and its reset. */
    const val PRESET_PREVIOUS = "pad-editor-preset-previous"
    const val PRESET_NEXT = "pad-editor-preset-next"
    const val PRESET_RESET = "pad-editor-preset-reset"

    /** Which layout the preview shows and the editor edits. */
    fun orientation(name: String): String = "pad-editor-layout-$name"

    /** The D-pad style chips. */
    fun style(name: String): String = "pad-editor-style-$name"

    /** The two sliders. */
    const val SCALE = "pad-editor-scale"
    const val OPACITY = "pad-editor-opacity"

    /** The toggles. */
    const val HAPTICS = "pad-editor-haptics"
    const val HIDE_ON_PAD = "pad-editor-hide-on-pad"

    /** The editing toolbar. */
    const val EDIT = "pad-editor-edit"
    const val ADD = "pad-editor-add"
    const val REMOVE = "pad-editor-remove"
    const val UNDO = "pad-editor-undo"
    const val COPY = "pad-editor-copy"
    const val PASTE = "pad-editor-paste"

    /** The selected button's key button, and save/revert. */
    const val KEY = "pad-editor-key"
    const val SAVE = "pad-editor-save"
    const val REVERT = "pad-editor-revert"
}
