package dev.susanoo.app.controls

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.foundation.focusable
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import dev.susanoo.app.launcher.LargeTouch
import dev.susanoo.app.launcher.LauncherTheme
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.PixelButton
import dev.susanoo.app.launcher.PixelChip
import dev.susanoo.app.launcher.PixelSeparator
import dev.susanoo.app.launcher.PixelToggleRow
import dev.susanoo.app.launcher.Touch
import dev.susanoo.app.launcher.pixelPanel
import kotlin.math.roundToInt

/**
 * The pad editor: preset, style, scale, opacity, feedback and the layout
 * itself, in the pre-Compose look.
 *
 * The screen follows the legacy editor (`EDIT PAD`, `/tmp/susanoo-ui-reference`
 * 06 and 14): a title header with DONE, the preview as a framed miniature of a
 * phone screen, then single rows — the preset stepper, the D-pad style, the
 * sliders, the toggles, the edit buttons — in the launcher's pixel theme
 * (`launcher/PixelTheme.kt`: the old palette, Terminus, square 2 dp borders,
 * hard shadows, dark navy and amber). The Kotlin-only rows (layout orientation,
 * the hide rule, save/revert) use the same widgets rather than a second style.
 *
 * Everything the screen does is the same as before: the editor's state is the
 * pure [PadEditing] transitions, a drag records one undo step at its end, and a
 * drop that would overlap is refused with a notice. Save and Revert are the
 * only writes; a file that cannot be read makes the screen read-only.
 */
@Composable
fun ControlsSettingsScreen(
    controller: PadEditorController,
    modifier: Modifier = Modifier,
    onDone: (() -> Unit)? = null,
) {
    // The way the phone is held: what the editor shows until the player picks a
    // layout by hand (the legacy editor opened on the device's own orientation).
    val device = deviceOrientation()
    LaunchedEffect(controller, device) {
        controller.update { PadEditing.adoptDeviceOrientation(it, device) }
    }
    val state = controller.state
    // The effective orientation, so the first frame is already the phone's own
    // (the effect above writes the same value into the state) and a chosen one
    // is never overridden.
    val orientation = if (state.orientationChosen) state.orientation else device
    val presets = state.presets
    var keyPickerOpen by remember { mutableStateOf(false) }
    // The geometry the preview laid out, so Add uses the same surface and scale.
    val preview = remember { PadPreviewHandle() }

    // The launcher's theme supplies the palette, Terminus and the Material
    // fallbacks the editor's own bits (the key picker) inherit; the editor is
    // opened from the launcher, but wrapping again is free and keeps the screen
    // right when a host composes it on its own.
    LauncherTheme {
        // One Box: the key picker is an overlay of this screen, not a window.
        Box(modifier = modifier.fillMaxSize()) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .testTag(PadEditorTags.SCREEN),
            ) {
                // The legacy header: the title on the left, DONE on the right, a 2 dp rule.
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth().height(LargeTouch).padding(horizontal = EditorMargin),
                ) {
                    Text(
                        "EDIT PAD",
                        style = MaterialTheme.typography.titleLarge,
                        color = Pixel.Text,
                        modifier = Modifier.weight(1f),
                    )
                    if (onDone != null) {
                        PixelButton(
                            label = "DONE",
                            tag = PadEditorTags.DONE,
                            onClick = onDone,
                            primary = true,
                            shadow = true,
                            height = Touch,
                        )
                    }
                }
                PixelSeparator()

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = EditorMargin, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    StatusLines(error = state.error, notice = state.notice, dirty = state.dirty, writable = state.writable)

                    // The preview is the screen's subject: it comes first, as in the
                    // legacy editor, and it is a miniature of the phone it is played on.
                    PadPreview(controller = controller, orientation = orientation, handle = preview)

                    SlotRow(controller)
                    OrientationRow(controller, orientation)
                    StyleRow(controller)

                    PadSlider(
                        name = "scale",
                        value = presets.scale,
                        range = MIN_PAD_SCALE..MAX_PAD_SCALE,
                        onChange = { value -> controller.update { PadEditing.setScale(it, value) } },
                        tag = PadEditorTags.SCALE,
                    )
                    PadSlider(
                        name = "opacity",
                        value = presets.opacity,
                        range = 0f..1f,
                        onChange = { value -> controller.update { PadEditing.setOpacity(it, value) } },
                        tag = PadEditorTags.OPACITY,
                    )

                    PixelToggleRow(
                        title = "Haptic feedback",
                        hint = "Touch feedback follows Android's system setting.",
                        checked = presets.haptics,
                        enabled = true,
                        tag = PadEditorTags.HAPTICS,
                        onChange = { on -> controller.update { PadEditing.setHaptics(it, on) } },
                    )
                    PixelToggleRow(
                        title = "Hide away when a controller is used",
                        hint = "The pad comes back when the controller disconnects, or on SHOW PAD.",
                        checked = presets.hideOnPhysicalPad,
                        enabled = true,
                        tag = PadEditorTags.HIDE_ON_PAD,
                        onChange = { on -> controller.update { PadEditing.setHideOnPhysicalPad(it, on) } },
                    )

                    PixelSeparator(Modifier.padding(vertical = 4.dp))
                    EditRow(controller, preview, orientation)

                    val selected = state.selected
                    if (state.editing && selected is PadHit.Control) {
                        val control = state.layout.controls.getOrNull(selected.index)
                        if (control != null) {
                            PixelButton(
                                label = "KEY ${control.key.defaultLabel}",
                                tag = PadEditorTags.KEY,
                                onClick = { keyPickerOpen = true },
                                shadow = true,
                                contentDescription = "Choose the key for the selected button",
                            )
                        }
                    }

                    PixelSeparator(Modifier.padding(vertical = 4.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        PixelButton(
                            label = "SAVE",
                            tag = PadEditorTags.SAVE,
                            primary = true,
                            shadow = true,
                            enabled = state.dirty && state.writable,
                            onClick = { controller.save() },
                            contentDescription = "Save the pad settings",
                        )
                        PixelButton(
                            label = "REVERT",
                            tag = PadEditorTags.REVERT,
                            shadow = true,
                            enabled = state.dirty,
                            onClick = { controller.revert() },
                            contentDescription = "Discard changes and show the saved settings",
                        )
                    }
                    Text(
                        text = if (state.editing) {
                            "Drag a button to move it; tap a button, then pick its key."
                        } else {
                            "Tap a button to select it; EDIT LAYOUT moves and adds them."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = Pixel.TextFaint,
                    )
                }
            }

            // The key picker is an overlay of this screen: no platform window.
            if (keyPickerOpen) {
                val index = (state.selected as? PadHit.Control)?.index
                KeyPickerOverlay(
                    onPick = { key ->
                        if (index != null) controller.update { PadEditing.setKey(it, index, key) }
                        keyPickerOpen = false
                    },
                    onDismiss = { keyPickerOpen = false },
                )
            }
        }
    }
}

/**
 * The height of a compact row's control: the legacy editor's 30 dp button plus its
 * 3 dp shadow, rounded up. The window is the touch target a finger gets, not a
 * Material 48 dp button; the preset row's arrows keep 48 dp of width.
 */
private val RowButtonHeight = 33.dp

/** The width a compact row's square buttons keep, for a finger. */
private val RowButtonWidth = 48.dp

/** The screen's margin, the launcher's settings margin (14 dp). */
private val EditorMargin = 14.dp

/**
 * The way the window is held, for a preview that should look like the phone in
 * the player's hand. The window is the truth in split-screen; the screen size is
 * the fallback when the container is not measured yet.
 */
@Composable
internal fun deviceOrientation(): Orientation {
    val density = LocalDensity.current.density
    val window = LocalWindowInfo.current.containerSize
    return if (window.width >= window.height) Orientation.LANDSCAPE else Orientation.PORTRAIT
}

/**
 * The preview's frame, exactly as `pad_preview` painted it: the near-black fill
 * and a **1 dp** `BORDER` stroke, inside the edge, and no shadow (the legacy
 * preview drew no panel shadow, and the captures' border is 2 px at 390 dpi).
 */
private fun Modifier.previewFrame(): Modifier = this
    .background(PreviewFill)
    .border(1.dp, Pixel.Border)

/**
 * The preview's fill: the legacy editor painted its miniature on
 * `Color32::from_rgb(0x06, 0x08, 0x0C)` (`pad_preview` in app.rs), a black-red
 * neutral that stands in for the game surface. The launcher's palette has no
 * name for it because no launcher screen uses it.
 */
private val PreviewFill = androidx.compose.ui.graphics.Color(0xFF06080C)

/** The preset stepper: `<`, `Preset 1 / 13`, `>`, RESET (`pad_controls`'s first row). */
@Composable
private fun SlotRow(controller: PadEditorController) {
    val state = controller.state
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        PixelButton(
            label = "<",
            tag = PadEditorTags.PRESET_PREVIOUS,
            onClick = { controller.update { PadEditing.stepSlot(it, forward = false) } },
            height = RowButtonHeight,
            minWidth = RowButtonWidth,
            contentDescription = "Previous preset",
        )
        Text(
            text = "Preset ${state.presets.current + 1} / $PRESET_COUNT",
            style = MaterialTheme.typography.bodyMedium,
            color = Pixel.Text,
            modifier = Modifier.semantics {
                stateDescription = "Preset ${state.presets.current + 1} of $PRESET_COUNT"
            },
        )
        PixelButton(
            label = ">",
            tag = PadEditorTags.PRESET_NEXT,
            onClick = { controller.update { PadEditing.stepSlot(it, forward = true) } },
            height = RowButtonHeight,
            minWidth = RowButtonWidth,
            contentDescription = "Next preset",
        )
        PixelButton(
            label = "RESET",
            tag = PadEditorTags.PRESET_RESET,
            onClick = { controller.update { PadEditing.resetSlot(it) } },
            shadow = true,
            height = RowButtonHeight,
            contentDescription = "Reset this preset to its built-in layout",
        )
    }
}

/** Which layout the preview shows and the editor edits (Kotlin-only row). */
@Composable
private fun OrientationRow(controller: PadEditorController, current: Orientation) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Layout", style = MaterialTheme.typography.bodyMedium, color = Pixel.TextDim)
        for (orientation in Orientation.entries) {
            val label = if (orientation == Orientation.LANDSCAPE) "LANDSCAPE" else "PORTRAIT"
            PixelChip(
                label = label,
                tag = PadEditorTags.orientation(label.lowercase()),
                selected = current == orientation,
                height = RowButtonHeight,
                onClick = { controller.update { PadEditing.setOrientation(it, orientation) } },
            )
        }
    }
}

/** The D-pad style row (`D-pad` + CROSS / GRID / STICK). */
@Composable
private fun StyleRow(controller: PadEditorController) {
    val presets = controller.state.presets
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("D-pad", style = MaterialTheme.typography.bodyMedium, color = Pixel.TextDim)
        for (style in DpadStyle.entries) {
            PixelChip(
                label = style.label.uppercase(),
                tag = PadEditorTags.style(style.key),
                selected = presets.dpadStyle == style,
                height = RowButtonHeight,
                onClick = { controller.update { PadEditing.setStyle(it, style) } },
            )
        }
    }
}

/**
 * The editing toolbar: `EDIT LAYOUT` (primary while it is off, as the legacy's
 * *Edit layout* button was), then ADD / REMOVE / UNDO / COPY / PASTE.
 *
 * Add and the drags work in the preview's geometry, so a new button is the same
 * size on the screen as the ones drawn there.
 */
@Composable
private fun EditRow(controller: PadEditorController, preview: PadPreviewHandle, orientation: Orientation) {
    val state = controller.state
    Row(
        modifier = Modifier.horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        PixelButton(
            label = if (state.editing) "DONE EDITING" else "EDIT LAYOUT",
            tag = PadEditorTags.EDIT,
            primary = !state.editing,
            shadow = true,
            height = RowButtonHeight,
            onClick = { controller.update { PadEditing.toggleEditing(it) } },
            contentDescription = if (state.editing) "Leave edit mode" else "Move, add and remove buttons",
        )
        if (state.editing) {
            PixelButton(
                label = "ADD",
                tag = PadEditorTags.ADD,
                shadow = true,
                height = RowButtonHeight,
                onClick = {
                    val geometry = preview.geometry ?: PadPreviewGeometry.geometry(
                        state.presets.layoutFor(orientation),
                        PadPreviewGeometry.virtualSurface(orientation),
                        orientation,
                        state.presets.scale,
                    )
                    controller.update { editor -> PadEditing.addControl(editor, geometry.surface, geometry.drawnScale) }
                },
                contentDescription = "Add a button",
            )
            PixelButton(
                label = "REMOVE",
                tag = PadEditorTags.REMOVE,
                shadow = true,
                height = RowButtonHeight,
                enabled = state.selected is PadHit.Control,
                onClick = { controller.update { PadEditing.removeSelected(it) } },
                contentDescription = "Remove the selected button",
            )
            PixelButton(
                label = "UNDO",
                tag = PadEditorTags.UNDO,
                shadow = true,
                height = RowButtonHeight,
                enabled = state.canUndo,
                onClick = { controller.update { PadEditing.undo(it) } },
                contentDescription = "Undo the last layout change",
            )
        }
        PixelButton(
            label = "COPY",
            tag = PadEditorTags.COPY,
            shadow = true,
            height = RowButtonHeight,
            onClick = { controller.update { PadEditing.copySlot(it) } },
            contentDescription = "Copy this layout",
        )
        PixelButton(
            label = "PASTE",
            tag = PadEditorTags.PASTE,
            shadow = true,
            height = RowButtonHeight,
            enabled = state.clipboard != null,
            onClick = { controller.update { PadEditing.pasteSlot(it) } },
            contentDescription = "Paste the copied layout here",
        )
    }
}

/**
 * The geometry the preview laid out for the rows that need it (Add). Kept as a
 * plain holder: the preview sets it while it composes, the toolbar reads it
 * when a button is pressed.
 */
class PadPreviewHandle {
    var geometry: PadGeometry? = null
}

/**
 * The pad as it will look on a phone, in the orientation being edited: a framed
 * miniature of the whole screen, with the pad in the place it will occupy.
 *
 * The miniature is the legacy editor's (`susanoo-ui/src/app.rs`, `pad_preview`):
 * a virtual 415x923 dp phone (923x415 in landscape), the box letterboxed to
 * that screen's aspect, and the whole pad scaled by `min(box / virtual)` — so a
 * button is the same relative size here as in the game, instead of being drawn
 * at the box's own dp size.
 *
 * In edit mode a tap selects a button (the D-pad included) and a drag moves it,
 * snapped, with an overlapping drop refused by a notice. Keyboard: the arrows
 * nudge by one grid step (Shift: fine, no snap), Delete removes, Escape clears.
 */
@Composable
fun PadPreview(
    controller: PadEditorController,
    orientation: Orientation,
    modifier: Modifier = Modifier,
    handle: PadPreviewHandle? = null,
) {
    // The window the editor is drawn in, in dp: the legacy editor letterboxed the
    // preview to the real screen, and a window query also tells the truth in
    // split-screen or freeform where the configuration's screen size does not.
    val density = LocalDensity.current.density
    val window = LocalWindowInfo.current.containerSize
    val screen = PadSurface(window.width / density, window.height / density)
    val screenForOrientation = PadPreviewGeometry.screenSurface(screen, orientation)
    val areaHeight = PadPreviewGeometry.areaHeight(screen, orientation)
    val aspect = if (screenForOrientation.height > 0f) {
        screenForOrientation.width / screenForOrientation.height
    } else {
        1f
    }

    BoxWithConstraints(modifier.fillMaxWidth().height(areaHeight.dp), contentAlignment = Alignment.Center) {
        val area = PadSurface(maxWidth.value, maxHeight.value)
        val box = PadPreviewGeometry.letterbox(area, aspect)
        if (box.width <= 0f || box.height <= 0f) return@BoxWithConstraints
        Box(
            Modifier
                .size(box.width.dp, box.height.dp)
                .previewFrame(),
        ) {
            PadPreviewCanvas(controller = controller, orientation = orientation, box = box, handle = handle)
        }
    }
}

/** The preview's inside: the pad, its hit handling and its selection. */
@Composable
private fun PadPreviewCanvas(
    controller: PadEditorController,
    orientation: Orientation,
    box: PadSurface,
    handle: PadPreviewHandle?,
) {
    val state = controller.state
    val density = LocalDensity.current.density
    val layout = state.layout
    val geometry = PadPreviewGeometry.geometry(layout, box, orientation, state.presets.scale)
    handle?.geometry = geometry
    val scale = geometry.drawnScale
    val currentBox by rememberUpdatedState(box)

    Box(
        modifier = Modifier
            .fillMaxSize()
            .focusable()
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                val step = { dx: Int, dy: Int ->
                    controller.update {
                        PadEditing.nudgeSelected(
                            it,
                            dx,
                            dy,
                            fine = event.isShiftPressed,
                            surface = currentBox,
                            scale = PadPreviewGeometry.geometry(it.layout, currentBox, orientation, it.presets.scale).drawnScale,
                        )
                    }
                    true
                }
                when (event.key) {
                    Key.DirectionLeft -> step(-1, 0)
                    Key.DirectionRight -> step(1, 0)
                    Key.DirectionUp -> step(0, -1)
                    Key.DirectionDown -> step(0, 1)
                    Key.Delete, Key.Backspace -> {
                        controller.update { PadEditing.removeSelected(it) }
                        true
                    }
                    Key.Escape -> {
                        controller.update { PadEditing.select(it, null) }
                        true
                    }
                    else -> false
                }
            },
    ) {
        // Tap to select; a drag moves the selected item, snapped.
        Box(
            Modifier
                .fillMaxSize()
                .pointerInput(orientation, box) {
                    detectTapGestures { offset ->
                        val hit = hitAt(offset.x / density, offset.y / density, currentBox, layoutOf(controller, currentBox, orientation))
                        controller.update { PadEditing.select(it, hit) }
                    }
                },
        )
        Box(
            Modifier
                .fillMaxSize()
                .pointerInput(orientation, box) {
                    var before: PadEditorState? = null
                    var startDp = androidx.compose.ui.geometry.Offset.Zero
                    var movedPx = androidx.compose.ui.geometry.Offset.Zero
                    detectDragGestures(
                        onDragStart = { offset ->
                            val s = controller.state
                            if (!s.editing) return@detectDragGestures
                            val hit = hitAt(offset.x / density, offset.y / density, currentBox, layoutOf(controller, currentBox, orientation))
                            controller.update { PadEditing.select(it, hit) }
                            if (hit == null) return@detectDragGestures
                            before = s
                            val centre = PadEditing.centreOf(s.layout, hit, currentBox)
                            startDp = androidx.compose.ui.geometry.Offset(centre.x * currentBox.width, centre.y * currentBox.height)
                            movedPx = androidx.compose.ui.geometry.Offset.Zero
                        },
                        onDrag = { change, amount ->
                            change.consume()
                            if (before == null) return@detectDragGestures
                            movedPx += amount
                            val target = Fraction(
                                (startDp.x + movedPx.x / density) / currentBox.width.coerceAtLeast(1f),
                                (startDp.y + movedPx.y / density) / currentBox.height.coerceAtLeast(1f),
                            )
                            controller.update {
                                PadEditing.moveSelected(
                                    it,
                                    target,
                                    snap = true,
                                    surface = currentBox,
                                    scale = PadPreviewGeometry.geometry(it.layout, currentBox, orientation, it.presets.scale).drawnScale,
                                )
                            }
                        },
                        onDragEnd = {
                            before?.let { start -> controller.update { PadEditing.recordEdit(start, it) } }
                            before = null
                        },
                        onDragCancel = {
                            before?.let { start -> controller.update { PadEditing.recordEdit(start, it) } }
                            before = null
                        },
                    )
                },
        )

        // The D-pad, in the chosen style, with its selection and its actions.
        val selectedDpad = state.selected == PadHit.Dpad
        PadDpad(
            centre = layout.dpadCentre(box),
            radiusDp = layout.dpadDrawRadius(scale),
            directions = 0,
            style = state.presets.dpadStyle,
            opacity = state.presets.opacity,
            scale = scale,
            selected = selectedDpad,
            modifier = Modifier.semantics {
                role = Role.Button
                contentDescription = "D-pad, ${state.presets.dpadStyle.label}"
                stateDescription = if (selectedDpad) "Selected" else "Not selected"
                onClick(label = "Select the D-pad") {
                    controller.update { PadEditing.select(it, PadHit.Dpad) }
                    true
                }
                customActions = moveActions(controller, currentBox, orientation)
            },
        )

        // Every button of the layout, labelled, with the same actions.
        layout.controls.forEachIndexed { index, control ->
            val centre = layout.controlCentre(index, box) ?: return@forEachIndexed
            val isSelected = state.selected == PadHit.Control(index)
            PadButton(
                centre = centre,
                radiusDp = layout.controlDrawRadius(index, scale),
                label = control.label,
                labelSizeDp = controlLabelSizeDp(control.sizeDp * scale, control.label),
                held = false,
                opacity = state.presets.opacity,
                scale = scale,
                selected = isSelected,
                modifier = Modifier.semantics {
                    role = Role.Button
                    contentDescription = "Button ${control.label}"
                    stateDescription = if (isSelected) {
                        "Selected, ${percent(centre.first, box.width)} across, ${percent(centre.second, box.height)} down"
                    } else {
                        "${percent(centre.first, box.width)} across, ${percent(centre.second, box.height)} down"
                    }
                    onClick(label = "Select ${control.label}") {
                        controller.update { PadEditing.select(it, PadHit.Control(index)) }
                        true
                    }
                    customActions = moveActions(controller, currentBox, orientation) +
                        CustomAccessibilityAction("Remove") {
                            controller.update { PadEditing.removeSelected(PadEditing.select(it, PadHit.Control(index))) }
                            true
                        }
                },
            )
        }
    }
}

/** Accessibility actions that move the selected item one grid step. */
private fun moveActions(
    controller: PadEditorController,
    surface: PadSurface,
    orientation: Orientation,
): List<CustomAccessibilityAction> =
    listOf(
        "Move left" to (-1 to 0),
        "Move right" to (1 to 0),
        "Move up" to (0 to -1),
        "Move down" to (0 to 1),
    ).map { (label, step) ->
        CustomAccessibilityAction(label) {
            controller.update {
                PadEditing.nudgeSelected(
                    it,
                    step.first,
                    step.second,
                    fine = false,
                    surface = surface,
                    scale = PadPreviewGeometry.geometry(it.layout, surface, orientation, it.presets.scale).drawnScale,
                )
            }
            true
        }
    }

/** The button or D-pad under a point in dp, using the drawn circles. */
private fun hitAt(x: Float, y: Float, surface: PadSurface, geometry: PadGeometry): PadHit? {
    geometry.pad.controlIndexAt(x, y, surface, geometry.drawnScale)?.let { return PadHit.Control(it) }
    if (geometry.pad.dpadContains(x, y, surface, geometry.drawnScale)) return PadHit.Dpad
    return null
}

/** The preview's geometry for the current state and box. */
private fun layoutOf(controller: PadEditorController, box: PadSurface, orientation: Orientation): PadGeometry {
    val state = controller.state
    return PadPreviewGeometry.geometry(state.layout, box, orientation, state.presets.scale)
}

private fun percent(value: Float, total: Float): Int =
    if (total <= 0f) 0 else (value / total * 100f).roundToInt()

/** The screen's own state, in the pixel theme: an error, a notice, and what is saved. */
@Composable
private fun StatusLines(error: String?, notice: String?, dirty: Boolean, writable: Boolean) {
    if (error != null) {
        Text(
            text = error,
            style = MaterialTheme.typography.bodySmall,
            color = Pixel.Danger,
            modifier = Modifier.semantics {
                liveRegion = LiveRegionMode.Assertive
                error(error)
            },
        )
    }
    if (notice != null) {
        Text(
            text = notice,
            style = MaterialTheme.typography.bodySmall,
            color = Pixel.Text,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
    val status = when {
        !writable -> "Read-only: the settings file could not be read"
        dirty -> "Unsaved changes"
        else -> "Saved"
    }
    Text(status, style = MaterialTheme.typography.bodySmall, color = Pixel.TextFaint)
}

/**
 * The key picker: one row per key the pad can send, as an overlay of the
 * editor's own (a panel over a scrim, not a platform dialog), so it keeps the
 * pixel look instead of the system window's rounded Material surface.
 */
@Composable
private fun KeyPickerOverlay(onPick: (PadKey) -> Unit, onDismiss: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.72f))
            .pointerInput(Unit) { detectTapGestures { onDismiss() } },
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .heightIn(max = 480.dp)
                .pixelPanel(Pixel.Panel, Pixel.Border, shadow = true)
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                "CHOOSE A KEY",
                style = MaterialTheme.typography.titleMedium,
                color = Pixel.Text,
            )
            PixelSeparator()
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                for (name in PAD_KEY_NAMES) {
                    val key = PadKey.fromName(name)
                    PixelButton(
                        label = if (key is PadKey.Action) "${key.defaultLabel}  (launcher action)" else key.defaultLabel,
                        tag = "pad-editor-key-${key.defaultLabel}",
                        onClick = { onPick(key) },
                        shadow = true,
                        modifier = Modifier.fillMaxWidth().padding(bottom = 4.dp),
                    )
                }
            }
            PixelButton(
                label = "CANCEL",
                tag = "pad-editor-key-cancel",
                onClick = onDismiss,
                shadow = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/**
 * The inline pad settings section: the legacy settings' ON-SCREEN GAMEPAD block
 * (`/tmp/susanoo-ui-reference` 05 and 12), for the launcher's settings list.
 *
 * It is the framed 210 dp miniature of the legacy settings preview plus the four
 * compact rows it had — preset stepper and reset, the D-pad style, scale,
 * opacity — and the `EDIT LAYOUT` button that opens [ControlsSettingsScreen].
 * The legacy capture's rows are exactly these; the hide rule and the edit
 * toolbar stay on the editor screen, and the section adds no title of its own
 * (the settings list supplies its `ON-SCREEN GAMEPAD` label).
 *
 * **No scrolling of its own**: the launcher's settings list scrolls, and a
 * nested vertical scroll would swallow its gestures. The section is a Column
 * that measures to its content.
 *
 * **Draft policy**: it edits the same [PadEditorController] state as the editor
 * and writes nothing itself. The integrating launcher may persist these inline
 * edits when the settings screen is left (`controller.save()`), while the editor
 * keeps its explicit SAVE/REVERT draft. `controller.state.dirty` says whether
 * there is anything to save, so a launcher can tell the two flows apart.
 *
 * The preview is the legacy settings variant: `keep_aspect = false`
 * (`app.rs::pad_preview`), so the box is the full width at 210 dp and the pad is
 * drawn as the miniature of a phone held the way the box is wide — landscape on
 * a wide settings screen, portrait on a tall one.
 */
@Composable
fun PadSettingsSection(
    controller: PadEditorController,
    onEditLayout: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = controller.state
    val presets = state.presets
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag(PadEditorTags.SETTINGS_SECTION),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SettingsPreview(controller = controller)

        SlotRow(controller)
        StyleRow(controller)
        PadSlider(
            name = "scale",
            value = presets.scale,
            range = MIN_PAD_SCALE..MAX_PAD_SCALE,
            onChange = { value -> controller.update { PadEditing.setScale(it, value) } },
            tag = PadEditorTags.SCALE,
            height = RowButtonHeight,
        )
        PadSlider(
            name = "opacity",
            value = presets.opacity,
            range = 0f..1f,
            onChange = { value -> controller.update { PadEditing.setOpacity(it, value) } },
            tag = PadEditorTags.OPACITY,
            height = RowButtonHeight,
        )
        PixelToggleRow(
            title = "Haptic feedback",
            hint = "Touch feedback follows Android's system setting.",
            checked = presets.haptics,
            enabled = true,
            tag = PadEditorTags.HAPTICS,
            onChange = { on -> controller.update { PadEditing.setHaptics(it, on) } },
        )
        PixelButton(
            label = "EDIT LAYOUT",
            tag = PadEditorTags.EDIT_LAYOUT,
            onClick = onEditLayout,
            primary = true,
            shadow = true,
            height = RowButtonHeight,
            contentDescription = "Open the pad editor",
        )
    }
}

/** The height of the legacy settings preview (`pad_preview(ui, 210.0, false)`). */
private val SettingsPreviewHeight = 210.dp

/**
 * The section's miniature: a framed 210 dp box of the full width, drawn as the
 * legacy settings drew it (no letterbox: the box *is* the screen it shows).
 */
@Composable
private fun SettingsPreview(controller: PadEditorController) {
    val state = controller.state
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxWidth()
            .height(SettingsPreviewHeight)
            .testTag(PadEditorTags.SETTINGS_PREVIEW)
            .semantics { contentDescription = "Pad preview" },
    ) {
        val box = PadSurface(maxWidth.value, maxHeight.value)
        if (box.width <= 0f || box.height <= 0f) return@BoxWithConstraints
        // The legacy settings preview chose the virtual phone by the box's own
        // shape, not by the layout the editor is on.
        val orientation = if (box.width >= box.height) Orientation.LANDSCAPE else Orientation.PORTRAIT
        val layout = state.presets.layoutFor(orientation)
        val geometry = PadPreviewGeometry.geometry(layout, box, orientation, state.presets.scale)
        Box(
            Modifier
                .fillMaxSize()
                .previewFrame(),
        ) {
            PadArtwork(
                layout = layout,
                surface = box,
                scale = geometry.drawnScale,
                opacity = state.presets.opacity,
                style = state.presets.dpadStyle,
            )
        }
    }
}

/**
 * The pad as a picture: the D-pad and every control, drawn exactly as the game
 * draws them, with no pointer input and no per-button semantics (a preview, not
 * a control).
 */
@Composable
private fun PadArtwork(
    layout: FreePad,
    surface: PadSurface,
    scale: Float,
    opacity: Float,
    style: DpadStyle,
) {
    PadDpad(
        centre = layout.dpadCentre(surface),
        radiusDp = layout.dpadDrawRadius(scale),
        directions = 0,
        style = style,
        opacity = opacity,
        scale = scale,
    )
    layout.controls.forEachIndexed { index, control ->
        val centre = layout.controlCentre(index, surface) ?: return@forEachIndexed
        PadButton(
            centre = centre,
            radiusDp = layout.controlDrawRadius(index, scale),
            label = control.label,
            labelSizeDp = controlLabelSizeDp(control.sizeDp * scale, control.label),
            held = false,
            opacity = opacity,
            scale = scale,
        )
    }
}
