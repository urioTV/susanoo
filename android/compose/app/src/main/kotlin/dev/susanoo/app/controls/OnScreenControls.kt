package dev.susanoo.app.controls

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback

import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.invisibleToUser
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.input.pointer.changedToDownIgnoreConsumed
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.platform.testTag
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner

/**
 * The margin the SHOW PAD button keeps from the bottom-right corner of the safe
 * area, in dp.
 *
 * It is a touch margin, not a stray pixel: 24 dp is a finger's width away from
 * a system gesture area, the same on every density (`dp x density` px), and the
 * harness may compute the expected pixels from the density it reports.
 */
const val SHOW_PAD_INSET_DP = 24f

/** The SHOW PAD button's content description, which the harness taps by. */
const val SHOW_PAD_DESCRIPTION = "Show the on-screen pad"

/**
 * The on-screen pad, drawn with Compose and driven by [ControlsSession].
 *
 * Compose draws it and collects the pointers; the session decides what each
 * touch means. Every [ControlsEvent] the session returns goes to [onEvents], so
 * the host forwards the keys to the engine. A haptic tap is played here and
 * never reaches the host.
 *
 * Lifecycle: the pad lets go of everything it holds when the activity pauses or
 * stops, when a pointer is cancelled (its coroutine is cancelled), and when the
 * composable leaves the composition. A key left down would stay down in the game.
 *
 * Layout: the surface is the box the modifier gives. Landscape when it is wider
 * than tall; the pad's stored layout for that orientation is used when untouched.
 *
 * Accessibility: each control is a button with its label, a pressed/released
 * state and a "press" action; the D-pad has four direction actions. The Extra
 * Keys bar has the same. Accessibility presses use the same session path as a
 * finger.
 */
@Composable
fun OnScreenControls(
    session: ControlsSession,
    onEvents: (List<ControlsEvent>) -> Unit,
    modifier: Modifier = Modifier,
    /**
     * Whether the pad is put away, read by the caller at its own composition. The
     * session is plain state: a change in it is seen here only when this parameter
     * changes, so a caller that may hide the pad passes the value it has just read.
     * The default is the session's value at the call.
     */
    padHidden: Boolean = session.padHidden,
    /** Called after SHOW PAD showed the pad, so a caller that passes [padHidden] can read it again. */
    onPadShown: () -> Unit = {},
    /**
     * Whether the pad is drawn but inactive: the pause overlay keeps it on the
     * screen (dimmed, as the legacy captures show it) and owns every touch.
     *
     * An inert pad claims no touch and is hidden from accessibility: a screen
     * reader must not reach controls that cannot be pressed, and a test must not
     * take an inactive pad's nodes for the live ones. It is only ever shown by
     * the host while the pause overlay is up.
     */
    inert: Boolean = false,
    /**
     * Whether [inert] also fades the pad (the picture of the controls). A host
     * that already dims it with a scrim (the pause overlay) passes `false`, so
     * the pad is dimmed once, at the legacy capture's strength.
     */
    dimWhileInert: Boolean = true,
) {
    // Bumped after every session call: the composition reads it, so the drawing
    // is redone with the session's new state.
    var revision by remember { mutableIntStateOf(0) }
    val haptic = LocalHapticFeedback.current
    val latestOnEvents by rememberUpdatedState(onEvents)

    val dispatch: (List<ControlsEvent>) -> Unit = { events ->
        if (events.isNotEmpty()) {
            val forHost = events.filter { it !is ControlsEvent.Haptic }
            if (events.any { it is ControlsEvent.Haptic }) {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
            }
            if (forHost.isNotEmpty()) latestOnEvents(forHost)
        }
        revision += 1
    }

    // Pause, stop and leaving the composition let go of everything.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, session) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP) {
                dispatch(session.releaseAll())
            }
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            dispatch(session.releaseAll())
        }
    }

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        // Read so that a revision bump redraws everything below.
        @Suppress("UNUSED_VARIABLE")
        val seen = revision

        val orientation = if (maxWidth >= maxHeight) Orientation.LANDSCAPE else Orientation.PORTRAIT
        val surface = PadSurface(maxWidth.value, maxHeight.value)
        val geometry = session.geometry(orientation, surface)
        val density = LocalDensity.current

        if (!padHidden) {
            PadCanvasLayer(
                session = session,
                geometry = geometry,
                dispatch = dispatch,
                density = density.density,
                inert = inert,
                dimWhileInert = dimWhileInert,
            )
        } else {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomEnd) {
                // The button keeps a real touch margin from the bottom-right corner,
                // in dp so it is the same finger's width on every density (the legacy
                // screens held the same inset from the safe area's edges).
                TextButton(
                    onClick = {
                        session.showPad()
                        revision += 1
                        onPadShown()
                    },
                    modifier = Modifier
                        .padding(SHOW_PAD_INSET_DP.dp)
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics { contentDescription = SHOW_PAD_DESCRIPTION },
                ) {
                    Text("SHOW PAD")
                }
            }
        }
    }
}

/**
 * The Extra Keys bar: the shortcut keys the profile puts on the touch row, one
 * button each. A finger holds its key while it is down; a cancelled touch lets
 * it go (`tryAwaitRelease` reports false, and the release is sent anyway).
 */
@Composable
fun ExtraKeysBar(
    session: ControlsSession,
    onEvents: (List<ControlsEvent>) -> Unit,
    modifier: Modifier = Modifier,
) {
    var revision by remember { mutableIntStateOf(0) }
    val latestOnEvents by rememberUpdatedState(onEvents)
    val rows = session.profile.touchRows()
    if (rows.isEmpty()) return

    val dispatch: (List<ControlsEvent>) -> Unit = { events ->
        if (events.isNotEmpty()) latestOnEvents(events)
        revision += 1
    }

    @Suppress("UNUSED_VARIABLE")
    val seen = revision

    Row(
        modifier = modifier
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (shortcut in rows) {
            val label = shortcut.label
            Box(
                modifier = Modifier
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(8.dp))
                    .pointerInput(session, shortcut.scancode) {
                        detectTapGestures(
                            onPress = {
                                dispatch(session.barDown(shortcut.scancode))
                                // A cancelled press (tryAwaitRelease false) is released too.
                                tryAwaitRelease()
                                dispatch(session.barUp(shortcut.scancode))
                            },
                        )
                    }
                    .semantics {
                        role = Role.Button
                        contentDescription = "Key $label"
                        onClick(label = "Press $label") {
                            dispatch(session.barDown(shortcut.scancode) + session.barUp(shortcut.scancode))
                            true
                        }
                    }
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(label, style = MaterialTheme.typography.labelLarge)
            }
        }
    }
}

/**
 * The pad's drawn layer and its pointer handling. Only a finger that starts on
 * a zone of the pad is claimed (consumed); the others pass through.
 */
@Composable
private fun PadCanvasLayer(
    session: ControlsSession,
    geometry: PadGeometry,
    dispatch: (List<ControlsEvent>) -> Unit,
    density: Float,
    inert: Boolean = false,
    dimWhileInert: Boolean = true,
) {
    val pressed = session.pressed()
    val layout = geometry.pad
    // What is drawn and touched: the player's scale, fitted so nothing overlaps.
    val scale = geometry.drawnScale
    val opacity = padDrawnOpacity(session.presets.opacity, inert && dimWhileInert)
    val surface = geometry.surface
    val outline = MaterialTheme.colorScheme.onSurface

    Box(
        modifier = Modifier
            .fillMaxSize()
            // An inert pad is a picture of the controls: no pointer claims, and
            // hidden from accessibility, which is what the paused app shows.
            .then(
                if (inert) {
                    Modifier.semantics { invisibleToUser() }
                } else {
                    Modifier
                },
            )
            .pointerInput(session, geometry, inert) {
                // The pointers this pad claimed, by id: their moves and ups are the pad's too.
                val claimed = mutableSetOf<Long>()
                try {
                    awaitPointerEventScope {
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Main)
                            for (change in event.changes) {
                                handlePointer(
                                    change = change,
                                    claimed = claimed,
                                    session = session,
                                    geometry = geometry,
                                    density = density,
                                    inert = inert,
                                    dispatch = dispatch,
                                )
                            }
                        }
                    }
                } finally {
                    // Cancelled (a new layout, leaving the screen): lift every finger this pad held.
                    for (id in claimed.toList()) dispatch(session.touchUp(id.toInt()))
                    claimed.clear()
                }
            },
    ) {
        // The D-pad: a drawn cross, grid or stick, with four direction nodes.
        val dpadR = layout.dpadDrawRadius(scale)
        val (dpadX, dpadY) = layout.dpadCentre(surface)
        val directionNodes = layout.dpadDirectionNodes(surface, scale)
        PadDpad(
            centre = layout.dpadCentre(surface),
            radiusDp = dpadR,
            directions = session.directions(),
            style = session.presets.dpadStyle,
            opacity = opacity,
            scale = scale,
            modifier = Modifier.semantics {
                role = Role.Button
                contentDescription = "Directional pad, ${session.presets.dpadStyle.label}"
                stateDescription = directionsText(session.directions())
            },
        ) {
            // One node per direction: a stable rect whose centre resolves to that
            // direction (see `FreePad.dpadDirectionNodes`). They carry the press
            // action and the tag the parity harness reads, and take no pointer
            // input of their own, so a finger still goes through the pad layer
            // above and is never counted twice.
            directionNodes.forEach { node ->
                val mask = session.directions()
                Box(
                    modifier = Modifier
                        .offset(
                            x = (node.bounds.left - (dpadX - dpadR)).dp,
                            y = (node.bounds.top - (dpadY - dpadR)).dp,
                        )
                        .size(node.bounds.width.dp, node.bounds.height.dp)
                        .testTag(dpadDirectionTag(node.name))
                        .semantics {
                            role = Role.Button
                            contentDescription = "Direction ${node.name}"
                            stateDescription = if (mask and node.bit != 0) "Pressed" else "Released"
                            onClick(label = "Press $node.name") {
                                dispatch(
                                    session.touchDown(
                                        accessibilityPointer(directionIndex(node.bit)),
                                        PadPoint(node.bounds.centreX, node.bounds.centreY),
                                        geometry,
                                    ),
                                )
                                dispatch(session.touchUp(accessibilityPointer(directionIndex(node.bit))))
                                true
                            }
                        },
                )
            }
        }

        // The buttons: a drawn circle each, with its label, and a press action.
        layout.controls.forEachIndexed { index, control ->
            val (cx, cy) = layout.controlCentre(index, surface) ?: return@forEachIndexed
            val r = layout.controlDrawRadius(index, scale)
            val isDown = pressed.getOrElse(index) { false }
            val stateText = when {
                control.key is PadKey.Action && isDown -> "Latched"
                isDown -> "Pressed"
                else -> "Released"
            }
            // The old renderer's outline: white at 92 %, thicker and brighter while
            // pressed, with a faint fill; the label takes the same colour.
            PadButton(
                centre = cx to cy,
                radiusDp = r,
                label = control.label,
                labelSizeDp = controlLabelSizeDp(control.sizeDp * scale, control.label),
                held = isDown,
                opacity = opacity,
                scale = scale,
                modifier = Modifier.semantics {
                    role = Role.Button
                    contentDescription = control.label
                    stateDescription = stateText
                    onClick(label = "Press ${control.label}") {
                        dispatch(session.touchDown(accessibilityPointer(index), PadPoint(cx, cy), geometry))
                        dispatch(session.touchUp(accessibilityPointer(index)))
                        true
                    }
                },
            )
        }
    }
}

/** Handles one pointer change of the pad layer: claim, move, release. */
private fun handlePointer(
    change: PointerInputChange,
    claimed: MutableSet<Long>,
    session: ControlsSession,
    geometry: PadGeometry,
    density: Float,
    inert: Boolean,
    dispatch: (List<ControlsEvent>) -> Unit,
) {
    val id = change.id.value
    val at = PadPoint(change.position.x / density, change.position.y / density)
    when {
        change.changedToDownIgnoreConsumed() -> {
            // A down the Extra Keys bar (composed after the pad) already took is not the
            // pad's: two zones never both claim one finger. A hidden or inert pad
            // claims nothing at all.
            val onPad = !change.isConsumed &&
                padClaimsTouch(session.padHidden, inert, geometry.hit(at.x, at.y) != null)
            if (onPad) {
                claimed += id
                change.consume()
                dispatch(session.touchDown(id.toInt(), at, geometry))
            }
        }
        change.changedToUpIgnoreConsumed() -> {
            if (claimed.remove(id)) {
                change.consume()
                dispatch(session.touchUp(id.toInt()))
            }
        }
        id in claimed && change.positionChanged() -> {
            change.consume()
            dispatch(session.touchMove(id.toInt(), at, geometry))
        }
    }
}

/** The index a direction's accessibility press uses, from its bit (up, down, left, right). */
private fun directionIndex(bit: Int): Int = when (bit) {
    DIR_UP -> 0
    DIR_DOWN -> 1
    DIR_LEFT -> 2
    else -> 3
}

/** Accessibility presses use pointer ids no finger has (finger ids are small and positive). */
private fun accessibilityPointer(index: Int): Int = -1_000 - index

private fun directionsText(mask: Int): String {
    val names = buildList {
        if (mask and DIR_UP != 0) add("up")
        if (mask and DIR_DOWN != 0) add("down")
        if (mask and DIR_LEFT != 0) add("left")
        if (mask and DIR_RIGHT != 0) add("right")
    }
    return if (names.isEmpty()) "Centre" else names.joinToString(" ")
}
