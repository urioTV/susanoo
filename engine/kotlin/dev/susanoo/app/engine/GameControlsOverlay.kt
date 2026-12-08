package dev.susanoo.app.engine

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.susanoo.app.controls.ExtraKeysBar
import dev.susanoo.app.controls.OnScreenControls
import dev.susanoo.app.controls.dpadDirectionTag
import dev.susanoo.app.controls.ShortcutsEditorController
import dev.susanoo.app.controls.ShortcutsEditorScreen
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.PixelButton
import dev.susanoo.app.launcher.pixelPanel

/**
 * The game's stable test tags, exposed as resource ids by the screens that use
 * them (the harness reads these; renaming one is a breaking change for it).
 * Labels are the controls' own content descriptions: `Directional pad, …`,
 * each button's label, `Key <label>` on the Extra Keys bar, `Show the on-screen
 * pad`. The pause menu's are [EngineTags].
 */
object GameControlsTags {
    /** The overlay's root: no pointer input, so the picture under it is never blocked. */
    const val ROOT = "game-controls-root"

    /** The on-screen pad's area. */
    const val PAD = "game-controls-pad"

    /**
     * One D-pad direction's node: `game-controls-dpad-up`, `-down`, `-left`,
     * `-right`.
     *
     * The pad's hit region for a direction is a wedge, so each node carries the
     * stable square that states it truthfully: its centre lies on the direction's
     * axis, so a tap there resolves to exactly that direction (see
     * `FreePad.dpadDirectionNodes` in `controls/PadLayout.kt`). The nodes take no
     * pointer input of their own: they are semantics for a harness or a screen
     * reader, never a second touch consumer.
     */
    fun dpadDirection(name: String): String = dpadDirectionTag(name)

    /** The Extra Keys bar's area. */
    const val EXTRA_KEYS = "game-controls-extra-keys"

    /** The fast-forward picker (modal) and its parts. */
    const val PICKER = "game-controls-speed-picker"
    const val PICKER_CANCEL = "game-controls-speed-picker-cancel"

    /** One picker choice: `game-controls-speed-picker-2x` … `-5x`. */
    fun pickerOption(multiplier: Int): String = "game-controls-speed-picker-${multiplier}x"

    /** The second screen's speed row: `1x`, then the policy's options (filtered, never out of list). */
    const val PANEL_SPEEDS = "game-controls-panel-speeds"

    /** One panel speed: `game-controls-panel-speed-1x` … `-5x`. */
    fun panelSpeed(multiplier: Int): String = "game-controls-panel-speed-${multiplier}x"

    /** The panel's keyboard toggle. */
    const val PANEL_KEYBOARD = "game-controls-panel-keyboard"

    /** The on-screen pad when it is on the second screen. */
    const val PANEL_PAD = "game-controls-panel-pad"

    /** The panel's page tabs, and one tab by its label (`GAME`, `PARTY`, ...). */
    const val PANEL_TABS = "game-controls-panel-tabs"

    fun panelTab(label: String): String = "game-controls-panel-tab-${label.lowercase()}"

    /** One party row on the panel, by slot, and its icon by the Pokémon's name. */
    fun panelParty(index: Int): String = "game-controls-panel-party-$index"

    fun panelPartyIcon(name: String): String = "game-controls-panel-party-icon-$name"

    /** A battle command on the panel (`FIGHT`, `BAG`, ...), by its slot. */
    fun panelBattleCommand(index: Int): String = "game-controls-panel-battle-command-$index"

    /** A move of the active Pokémon on the panel, by its slot. */
    fun panelBattleMove(index: Int): String = "game-controls-panel-battle-move-$index"

    /** Back to the command menu, and the mega-evolution toggle. */
    const val PANEL_BATTLE_BACK = "game-controls-panel-battle-back"
    const val PANEL_BATTLE_MEGA = "game-controls-panel-battle-mega"

    /** The shortcut editor's area (the pause menu's `SHORTCUTS`). */
    const val SHORTCUTS_EDITOR = "engine-shortcuts"
}

/**
 * The on-screen pad and the Extra Keys bar, placed by [GameControlsLayout].
 *
 * The root takes no pointer input. Each control is a child box sized to its
 * region, so a touch outside the pad's and the bar's areas is never theirs.
 * Inside the pad's area only a finger that starts on a drawn zone is claimed
 * (the pad consumes only those), so the game's own touches still pass.
 *
 * The pad is measured on the whole safe area ([GameControlsLayout]: its layouts
 * are fractions of the gameplay surface), and the bar is composed after it, so
 * the bar's strip takes its own touches first.
 *
 * [revision] is read here so that a change in the controls redraws the overlay.
 */
@Composable
fun GameControlsOverlay(
    controls: GameControls,
    revision: Int,
    showPad: Boolean,
    modifier: Modifier = Modifier,
    /**
     * Whether the pad is drawn but inactive (the pause overlay is up): dimmed,
     * claiming no touch, hidden from accessibility. See
     * [dev.susanoo.app.controls.OnScreenControls].
     */
    inert: Boolean = false,
    /** Whether [inert] also fades the pad; `false` when the host's scrim dims it. */
    dimWhileInert: Boolean = true,
) {
    val session = controls.session
    val profileHasKeys = session.profile.touchRows().isNotEmpty()
    BoxWithConstraints(
        modifier =
            modifier
                .fillMaxSize()
                .testTag(GameControlsTags.ROOT)
                .windowInsetsPadding(WindowInsets.safeDrawing),
    ) {
        // Read so that a change of the controls redraws the overlay.
        @Suppress("UNUSED_VARIABLE")
        val seen = revision
        val regions = GameControlsLayout.compute(maxWidth.value, maxHeight.value, extraKeys = profileHasKeys)
        if (showPad) {
            Box(
                modifier =
                    Modifier
                        .offset(regions.pad.left.dp, regions.pad.top.dp)
                        .size(regions.pad.width.dp, regions.pad.height.dp)
                        .testTag(GameControlsTags.PAD),
            ) {
                // Passed, not only read by the pad: a physical press hides the pad in the
                // session, and the pad must recompose with the new value.
                OnScreenControls(
                    session = session,
                    onEvents = controls::onScreenEvents,
                    modifier = Modifier.fillMaxSize(),
                    padHidden = session.padHidden,
                    onPadShown = { controls.onChanged() },
                    inert = inert,
                    dimWhileInert = dimWhileInert,
                )
            }
        }
        // The bar is a system control: it stays when the physical pad hides the pad.
        regions.extraKeys?.let { bar ->
            if (showPad) {
                Box(
                    modifier =
                        Modifier
                            .offset(bar.left.dp, bar.top.dp)
                            .size(bar.width.dp, bar.height.dp)
                            .testTag(GameControlsTags.EXTRA_KEYS),
                ) {
                    ExtraKeysBar(session = session, onEvents = controls::onScreenEvents, modifier = Modifier.fillMaxSize())
                }
            }
        }
    }
}

/**
 * The fast-forward picker: `2x`..`5x` and a cancel. It is modal: it takes every
 * touch in its area, and the controls stop sending game input while it is up.
 */
@Composable
fun GameSpeedPicker(
    controls: GameControls,
    revision: Int,
    modifier: Modifier = Modifier,
) {
    @Suppress("UNUSED_VARIABLE")
    val seen = revision
    if (!controls.pickerOpen) return
    Box(modifier = modifier.fillMaxSize().testTag(GameControlsTags.PICKER)) {
        // The scrim is a sibling BEHIND the buttons: it takes only the touches no button
        // claimed, in the final pass, so it never eats the buttons' own presses.
        Box(
            modifier =
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.7f))
                    .takeUnclaimedTouches(),
        )
        Column(
            modifier = Modifier.align(Alignment.Center).pixelPanel(Pixel.Panel, Pixel.Border, shadow = true).padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text("FAST-FORWARD", color = Pixel.Accent, style = MaterialTheme.typography.titleLarge)
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                controls.pickerOptions.forEach { multiplier ->
                    PixelButton(
                        "${multiplier}x",
                        GameControlsTags.pickerOption(multiplier),
                        { controls.choosePicker(multiplier) },
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
            PixelButton("CANCEL", GameControlsTags.PICKER_CANCEL, controls::dismissPicker)
        }
    }
}

/** The shortcut editor, full screen, under the pause menu. */
@Composable
fun GameShortcutsEditor(
    controller: ShortcutsEditorController,
    onDone: () -> Unit,
) {
    Box(
        modifier =
            Modifier
                .fillMaxSize()
                .background(Color(0xFF0B0D12))
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(16.dp)
                .testTag(GameControlsTags.SHORTCUTS_EDITOR),
    ) {
        ShortcutsEditorScreen(controller = controller, onDone = onDone)
    }
}

/**
 * Takes the touches nothing else claimed, in the final pass. A child that
 * handles a press (a button) sees it first, in the main pass; an initial-pass
 * consumer would hide every press from its own children.
 */
private fun Modifier.takeUnclaimedTouches(): Modifier =
    this.pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent(PointerEventPass.Final).changes.forEach { if (!it.isConsumed) it.consume() }
            }
        }
    }
