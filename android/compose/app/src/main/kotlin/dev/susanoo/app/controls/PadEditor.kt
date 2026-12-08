package dev.susanoo.app.controls

import kotlin.math.min

/**
 * The pad editor's state, as pure values: every change is a function from one
 * [PadEditorState] to the next, so the rules are tested on the JVM and the
 * Compose screen only draws and forwards gestures.
 *
 * It mirrors the Rust editor (`susanoo-ui/src/app.rs`, `pad_controls`): preset
 * step and reset, D-pad style, scale, opacity, haptics, edit mode with add,
 * remove, undo (20 steps), copy and paste, a key picker for the selected button,
 * and dragging to move. Snapping and overlap refusal come from [PadSnap].
 *
 * Two additions: the D-pad can be moved as well as the buttons, and the hide
 * rule ([PadPresets.hideOnPhysicalPad]) is a setting here.
 */

/** Undo steps kept, as the Rust editor keeps. */
const val EDITOR_UNDO_DEPTH = 20

/** Size of a button the editor adds, in dp (the Rust editor's default). */
const val NEW_CONTROL_SIZE_DP = 58f

/** Surface fraction a new button starts at, before snapping. */
private const val NEW_CONTROL_START = 0.55f

/** One earlier layout of a slot, for undo. */
data class PadEdit(val slot: Int, val layout: FreePad)

/** The whole editor: the draft, what is saved, and the screen's transient state. */
data class PadEditorState(
    /** The draft the screen edits. */
    val presets: PadPresets,
    /** What the file holds (or held at the last successful save). */
    val saved: PadPresets,
    val orientation: Orientation = Orientation.LANDSCAPE,
    /**
     * Whether the player chose the layout orientation. Until they do, the editor
     * follows the device: opened held portrait it shows the portrait layout, as
     * the legacy editor did, instead of a landscape preview that no longer
     * resembles the phone in their hand.
     */
    val orientationChosen: Boolean = false,
    /** Edit mode: layout buttons can be selected, moved, added and removed. */
    val editing: Boolean = false,
    val selected: PadHit? = null,
    val clipboard: FreePad? = null,
    val history: List<PadEdit> = emptyList(),
    /** A short, polite message: "Saved", "No room there: it would touch A". */
    val notice: String? = null,
    /** A persist or read failure. It stays until the next successful save. */
    val error: String? = null,
    /**
     * False when the file could not be read: nothing is written, so a corrupt or
     * newer file is never overwritten by the defaults shown here.
     */
    val writable: Boolean = true,
) {
    /** Whether the draft differs from what is saved. */
    val dirty: Boolean get() = presets != saved

    /** The layout the player sees for the orientation. */
    val layout: FreePad get() = presets.layoutFor(orientation)

    /** Whether undo has anything to restore. */
    val canUndo: Boolean get() = history.isNotEmpty()
}

/** Pure transitions of [PadEditorState]. */
object PadEditing {
    /** A fresh editor over a loaded (or default) document. */
    fun open(presets: PadPresets, writable: Boolean = true, error: String? = null): PadEditorState =
        PadEditorState(presets = presets, saved = presets, writable = writable, error = error)

    fun selectSlot(state: PadEditorState, index: Int): PadEditorState =
        state.copy(presets = state.presets.select(index), selected = null, notice = null)

    fun stepSlot(state: PadEditorState, forward: Boolean): PadEditorState =
        state.copy(
            presets = if (forward) state.presets.next() else state.presets.previous(),
            selected = null,
            notice = null,
        )

    /** The built-in layout of the active slot. Recorded for undo. */
    fun resetSlot(state: PadEditorState): PadEditorState =
        recordEdit(state, state.copy(presets = state.presets.resetCurrent(), selected = null))

    /** Copies the layout the player sees (for the current orientation). */
    fun copySlot(state: PadEditorState): PadEditorState =
        state.copy(clipboard = state.layout, notice = "Copied")

    fun pasteSlot(state: PadEditorState): PadEditorState {
        val clip = state.clipboard ?: return state.copy(notice = "Nothing copied yet")
        return recordEdit(state, state.copy(presets = state.presets.withCurrentLayout(clip), selected = null))
    }

    /**
     * The player picked the layout orientation: from here on the editor keeps it,
     * whatever the device is turned to.
     */
    fun setOrientation(state: PadEditorState, orientation: Orientation): PadEditorState =
        state.copy(orientation = orientation, orientationChosen = true, selected = null)

    /**
     * The device's orientation is what the editor shows until the player picks one
     * ([adoptDeviceOrientation] is called on open and on a rotation). A layout the
     * player selected is never overridden.
     */
    fun adoptDeviceOrientation(state: PadEditorState, orientation: Orientation): PadEditorState =
        if (state.orientationChosen || state.orientation == orientation) state else state.copy(orientation = orientation)

    fun setStyle(state: PadEditorState, style: DpadStyle): PadEditorState =
        state.copy(presets = state.presets.copy(dpadStyle = style))

    fun setScale(state: PadEditorState, scale: Float): PadEditorState =
        state.copy(presets = state.presets.withScale(scale))

    fun setOpacity(state: PadEditorState, opacity: Float): PadEditorState =
        state.copy(presets = state.presets.withOpacity(opacity))

    fun setHaptics(state: PadEditorState, on: Boolean): PadEditorState =
        state.copy(presets = state.presets.copy(haptics = on))

    fun setHideOnPhysicalPad(state: PadEditorState, on: Boolean): PadEditorState =
        state.copy(presets = state.presets.copy(hideOnPhysicalPad = on))

    fun toggleEditing(state: PadEditorState): PadEditorState =
        state.copy(editing = !state.editing, selected = null, notice = null)

    /** Selects a button or the D-pad (edit mode only); `null` clears the selection. */
    fun select(state: PadEditorState, hit: PadHit?): PadEditorState =
        if (state.editing) state.copy(selected = hit, notice = null) else state

    /**
     * Adds a button at the Rust editor's default spot, snapped and moved clear of
     * its neighbours. Refused when there is no room.
     */
    fun addControl(state: PadEditorState, surface: PadSurface, scale: Float): PadEditorState {
        if (!state.editing) return state
        val base = state.layout
        val index = base.controls.size
        val offset = (index % 4) * 0.06f
        val start = Fraction(min(NEW_CONTROL_START + offset, 0.95f), min(NEW_CONTROL_START + offset, 0.95f))
        val radius = radiusOf(NEW_CONTROL_SIZE_DP, surface, scale)
        val others = occupantsExcept(base, null, surface, scale)
        val at = snapPosition(start, others.map { it.occupant }, dpadFraction(base), radius)
        if (others.any { collides(at, radius, it.occupant) }) {
            return state.copy(notice = "No free room for a new button; move one first")
        }
        val control = FreeControl(PadKey.Key(AndroidKeyCode.A), "A", at.x, at.y, NEW_CONTROL_SIZE_DP)
        return recordEdit(
            state,
            state.copy(
                presets = state.presets.withCurrentLayout(base.copy(controls = base.controls + control)),
                selected = PadHit.Control(index),
                notice = null,
            ),
        )
    }

    /** Removes the selected button. The D-pad cannot be removed. */
    fun removeSelected(state: PadEditorState): PadEditorState {
        val hit = state.selected as? PadHit.Control ?: return state
        val base = state.layout
        if (hit.index !in base.controls.indices) return state
        return recordEdit(
            state,
            state.copy(
                presets = state.presets.withCurrentLayout(
                    base.copy(controls = base.controls.filterIndexed { i, _ -> i != hit.index }),
                ),
                selected = null,
            ),
        )
    }

    /** Gives a button another key; its label follows the key, as the Rust picker does. */
    fun setKey(state: PadEditorState, index: Int, key: PadKey): PadEditorState {
        val base = state.layout
        if (index !in base.controls.indices) return state
        val control = base.controls[index].copy(key = key, label = key.defaultLabel)
        val controls = base.controls.toMutableList().also { it[index] = control }
        return recordEdit(state, state.copy(presets = state.presets.withCurrentLayout(base.copy(controls = controls))))
    }

    /**
     * Moves the selected button (or the D-pad) so that its centre is at [target],
     * snapped when [snap] is set, and kept clear of the other items. A position
     * that would overlap another item is refused with a notice. Does not record
     * undo: a drag records once, at its end, with [recordEdit].
     */
    fun moveSelected(
        state: PadEditorState,
        target: Fraction,
        snap: Boolean,
        surface: PadSurface,
        scale: Float,
    ): PadEditorState {
        if (!state.editing) return state
        val hit = state.selected ?: return state
        val base = state.layout
        val radius = radiusOf(hit, base, surface, scale) ?: return state
        val others = occupantsExcept(base, hit, surface, scale)
        val candidate = if (snap) {
            // The D-pad guide is the D-pad itself, except when the D-pad is what moves.
            val guide = if (hit is PadHit.Dpad) Fraction(0.5f, 0.5f) else dpadFraction(base)
            snapPosition(target, others.map { it.occupant }, guide, radius)
        } else {
            clampToMargin(target)
        }
        val blocker = others.firstOrNull { collides(candidate, radius, it.occupant) }
        if (blocker != null) {
            return state.copy(notice = "No room there: it would touch ${blocker.label}")
        }
        val moved = when (hit) {
            is PadHit.Control -> base.copy(
                controls = base.controls.mapIndexed { i, control ->
                    if (i == hit.index) control.copy(x = candidate.x, y = candidate.y) else control
                },
            )
            PadHit.Dpad -> base.copy(dpadX = candidate.x, dpadY = candidate.y)
        }
        return state.copy(presets = state.presets.withCurrentLayout(moved), notice = null)
    }

    /**
     * Keyboard movement of the selected item by [dx], [dy] grid steps (a fine
     * step, a quarter of one, with [fine]). Snapped unless fine. Recorded for undo
     * when it moved.
     */
    fun nudgeSelected(
        state: PadEditorState,
        dx: Int,
        dy: Int,
        fine: Boolean,
        surface: PadSurface,
        scale: Float,
    ): PadEditorState {
        val hit = state.selected ?: return state
        val centre = centreOf(state.layout, hit, surface)
        val step = if (fine) PadSnap.GRID / 4f else PadSnap.GRID
        val target = Fraction(centre.x + dx * step, centre.y + dy * step)
        val moved = moveSelected(state, target, snap = !fine, surface = surface, scale = scale)
        return if (moved.presets == state.presets) moved else recordEdit(state, moved)
    }

    /** Restores the layout from before the last edit. */
    fun undo(state: PadEditorState): PadEditorState {
        val last = state.history.lastOrNull() ?: return state
        return state.copy(
            presets = state.presets.withLayoutAt(last.slot, last.layout),
            history = state.history.dropLast(1),
            selected = null,
            notice = "Undone",
        )
    }

    /** Throws the draft away and shows what is saved. */
    fun revert(state: PadEditorState): PadEditorState =
        state.copy(presets = state.saved, selected = null, history = emptyList(), error = null, notice = "Discarded")

    /**
     * Records undo for a change from [before] to [after]: the active slot's layout
     * before the change goes on the history. Nothing is recorded for no change.
     */
    fun recordEdit(before: PadEditorState, after: PadEditorState): PadEditorState {
        if (after.presets == before.presets) return after
        val entry = PadEdit(before.presets.current, before.presets.current())
        return after.copy(history = (before.history + entry).takeLast(EDITOR_UNDO_DEPTH), notice = null)
    }

    /** Records a successful save: the draft is what is on disk now. */
    fun saved(state: PadEditorState, presets: PadPresets): PadEditorState =
        state.copy(saved = presets, presets = presets, error = null, notice = "Saved")

    /** Records a failed save: the draft stays, and the failure is shown. */
    fun saveFailed(state: PadEditorState, message: String): PadEditorState =
        state.copy(error = message, notice = null)

    // --- geometry helpers -------------------------------------------------

    private data class Blocker(val label: String, val occupant: Occupant)

    /** Every drawn item except [except], as occupants with a name for the notice. */
    private fun occupantsExcept(layout: FreePad, except: PadHit?, surface: PadSurface, scale: Float): List<Blocker> {
        val items = mutableListOf<Blocker>()
        layout.controls.forEachIndexed { index, control ->
            if (except == PadHit.Control(index)) return@forEachIndexed
            items += Blocker(
                control.label,
                Occupant(
                    Fraction(control.x, control.y),
                    radiusOf(control.sizeDp, surface, scale),
                ),
            )
        }
        if (except != PadHit.Dpad) {
            items += Blocker("the D-pad", Occupant(dpadFraction(layout), radiusOf(layout.dpadSizeDp, surface, scale)))
        }
        return items
    }

    private fun radiusOf(sizeDp: Float, surface: PadSurface, scale: Float): Fraction =
        Fraction(sizeDp * scale / 2f / surface.width, sizeDp * scale / 2f / surface.height)

    private fun radiusOf(hit: PadHit, layout: FreePad, surface: PadSurface, scale: Float): Fraction? = when (hit) {
        is PadHit.Control -> layout.controls.getOrNull(hit.index)?.let { radiusOf(it.sizeDp, surface, scale) }
        PadHit.Dpad -> radiusOf(layout.dpadSizeDp, surface, scale)
    }

    private fun dpadFraction(layout: FreePad): Fraction = Fraction(layout.dpadX, layout.dpadY)

    /** Centre of a button or the D-pad, as surface fractions. */
    fun centreOf(layout: FreePad, hit: PadHit, surface: PadSurface): Fraction = when (hit) {
        is PadHit.Control -> layout.controls.getOrNull(hit.index)?.let { Fraction(it.x, it.y) } ?: Fraction(0f, 0f)
        PadHit.Dpad -> dpadFraction(layout)
    }
}
