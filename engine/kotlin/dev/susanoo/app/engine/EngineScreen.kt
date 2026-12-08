package dev.susanoo.app.engine

import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.BoxScope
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.pixelPanel

/**
 * The game screen's stable test tags, exposed as resource ids
 * (`testTagsAsResourceId`). The Android harness reads the screen through these
 * names, so renaming one is a breaking change for it (tests/android-ui,
 * tests/pause, tests/speed, tests/shortcuts, tests/pad).
 *
 * Visible labels, for reference: `SUSANOO`, the game title, `STARTING` (or the
 * engine's stage text) and `n s` while starting. The pause window: `Paused`, and
 * its rows `Continue` (CONTINUE), `Controls` (SHORTCUTS), `Hide pad` / `Show pad`
 * (TOGGLE_PAD) and `Back to library` (LEAVE), as the legacy captures show them.
 * `Controls` (SHORTCUTS) opens the Controls page: `Fast-forward`, the speed chips
 * (`1x`..`5x`, SPEEDS), `Edit shortcuts` (CONTROLS_SHORTCUTS) and `Back`
 * (CONTROLS_BACK). `THE GAME COULD NOT START`, the engine's message and `LEAVE`
 * on failure.
 */
object EngineTags {
    const val ROOT = "engine-root"
    const val SURFACE = "engine-surface"
    const val STARTING = "engine-starting"
    const val STARTING_STAGE = "engine-starting-stage"
    const val PAUSE = "engine-pause"
    const val CONTINUE = "engine-pause-continue"
    const val SPEEDS = "engine-pause-speeds"
    const val LEAVE = "engine-pause-leave"
    const val ERROR = "engine-error"
    const val ERROR_MESSAGE = "engine-error-message"
    const val ERROR_LEAVE = "engine-error-leave"
    const val IME = "engine-ime"
    const val SHORTCUTS = "engine-pause-shortcuts"
    const val TOGGLE_PAD = "engine-pause-toggle-pad"

    /** The Controls page of the pause (opened by `SHORTCUTS`, the Controls row). */
    const val CONTROLS = "engine-pause-controls"
    const val CONTROLS_SHORTCUTS = "engine-pause-controls-shortcuts"
    const val CONTROLS_BACK = "engine-pause-controls-back"

    /** One speed chip: `engine-pause-speed-1x`, `-2x`, ... */
    fun speed(label: String): String = "engine-pause-speed-$label"
}

/** How the game's surface reaches the host. Generations are the host's. */
class SurfaceCallbacks(
    /** A platform surface exists; returns the generation to pass back later. */
    val available: (Surface, Int, Int) -> Long,
    /** The same surface changed size. */
    val sizeChanged: (Long, Int, Int) -> Unit,
    /** The platform surface is gone; the generation must not be reused. */
    val destroyed: (Long) -> Unit,
    /** A touch on the game picture (not on a Compose overlay). */
    val touch: (MotionEvent) -> Boolean,
)

/**
 * The game screen: the engine's surface under a Compose overlay.
 *
 * The [SurfaceView] is the engine's only window; the overlay draws start-up,
 * pause and errors above it. Touches on the picture reach the engine through
 * [SurfaceCallbacks.touch], touches on an overlay are Compose's (and the host
 * drops game input while paused).
 *
 * `padSlot` is where the Kotlin pad and its editor will live: a later slice can
 * draw there using only [HostActions], without knowing the engine exists.
 */
@Composable
fun EngineScreen(
    ui: EngineUiState,
    actions: HostActions,
    callbacks: SurfaceCallbacks,
    modifier: Modifier = Modifier,
    padSlot: @Composable BoxScope.() -> Unit = {},
    editorSlot: @Composable BoxScope.() -> Unit = {},
    /** Whether the on-screen pad is put away (the pause window's row reads it). */
    padHidden: Boolean = false,
    /** Shows or hides the pad; null when there is no pad to toggle. */
    onTogglePad: (() -> Unit)? = null,
) {
    Box(modifier.fillMaxSize().background(Color.Black).semantics { testTagsAsResourceId = true }) {
        GameSurface(Modifier.fillMaxSize().testTag(EngineTags.SURFACE), callbacks)
        // While paused the pad is drawn under the window but takes no touch, and it is
        // hidden from accessibility too (no TalkBack or harness action reaches it).
        val blocked = PauseInput.blocksPicture(ui.phase)
        Box(
            Modifier
                .fillMaxSize()
                .then(if (blocked) Modifier.semantics { hideFromAccessibility() } else Modifier),
        ) { padSlot() }
        // The layer that takes the touches the window does not: it is hit first on the
        // picture and the pad, and the window's buttons sit above it.
        if (blocked) {
            Box(Modifier.fillMaxSize().pauseTouchBlock())
        }
        when (ui.phase) {
            EnginePhase.STARTING -> StartingOverlay(ui)
            EnginePhase.PAUSED -> PauseOverlay(ui, actions, padHidden, onTogglePad)
            EnginePhase.FAILED -> ErrorOverlay(ui, actions)
            EnginePhase.RUNNING, EnginePhase.ENDED -> Unit
        }
        // The shortcut editor is over the pause menu, and exists only while paused.
        if (ui.shortcutsOpen && ui.phase == EnginePhase.PAUSED) {
            Box(Modifier.fillMaxSize()) { editorSlot() }
        }
        ImeRelay(ui.imeWanted, ui.imePending, actions)
    }
}

/**
 * A pointer target that consumes nothing: hit by a touch, it keeps the touch
 * from the layers beneath it (Compose gives a hit to the topmost pointer target
 * only), so nothing under a paused game's window sees the finger.
 */
private fun Modifier.pauseTouchBlock(): Modifier =
    this.pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent()
            }
        }
    }

@Composable
private fun GameSurface(
    modifier: Modifier,
    callbacks: SurfaceCallbacks,
) {
    AndroidView(
        modifier = modifier,
        factory = { context ->
            SurfaceView(context).apply {
                // The picture is not a focus target: the keyboard belongs to the
                // overlay, and Android must not take the window's focus away.
                isFocusable = false
                isFocusableInTouchMode = false
                holder.addCallback(
                    object : SurfaceHolder.Callback {
                        private var generation = 0L

                        override fun surfaceCreated(holder: SurfaceHolder) = Unit

                        override fun surfaceChanged(
                            holder: SurfaceHolder,
                            format: Int,
                            width: Int,
                            height: Int,
                        ) {
                            if (width <= 0 || height <= 0) return
                            if (generation == 0L) {
                                generation = callbacks.available(holder.surface, width, height)
                            } else {
                                callbacks.sizeChanged(generation, width, height)
                            }
                        }

                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                            val gone = generation
                            generation = 0L
                            if (gone != 0L) callbacks.destroyed(gone)
                        }
                    },
                )
                setOnTouchListener { _, event -> callbacks.touch(event) }
            }
        },
    )
}

@Composable
private fun StartingOverlay(ui: EngineUiState) {
    OverlayScrim(Pixel.Bg) {
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .testTag(EngineTags.STARTING)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(32.dp),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                "SUSANOO",
                style = MaterialTheme.typography.labelLarge,
                color = Pixel.Accent,
            )
            if (ui.title.isNotEmpty()) {
                Text(
                    text = ui.title,
                    style = MaterialTheme.typography.titleLarge,
                    color = Pixel.Text,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.widthIn(max = 520.dp).padding(top = 8.dp),
                )
            }
            Spacer(Modifier.height(32.dp))
            ChromeIndicator(elapsedSeconds = ui.elapsedMs / 1000f)
            Spacer(Modifier.height(16.dp))
            Text(
                text = ui.stageText.ifEmpty { "STARTING" },
                style = MaterialTheme.typography.bodyMedium,
                color = Pixel.TextDim,
                textAlign = TextAlign.Center,
                modifier = Modifier.widthIn(max = 520.dp).testTag(EngineTags.STARTING_STAGE),
            )
            Text(
                text = "${ui.elapsedMs / 1000} s",
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextFaint,
                modifier = Modifier.padding(top = 4.dp),
            )
            Text(
                text = "Back is ignored until the first frame.",
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextFaint,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 24.dp),
            )
        }
    }
}

/** The gap between two rows of the pause window (`ChromeMetrics.RowGap`). */
private val PauseRowGap = ChromeMetrics.RowGap

/**
 * The Controls page: five fast-forward chips of the shared control's 48 dp minimum,
 * with 4 dp between them (256 dp), inside 22 dp of padding.
 */
private val ControlsWidth = 300.dp
private val ControlsRowWidth = 256.dp

@Composable
private fun PauseOverlay(
    ui: EngineUiState,
    actions: HostActions,
    padHidden: Boolean,
    onTogglePad: (() -> Unit)?,
) {
    // The page of the pause: the legacy four rows, or the Controls page. Leaving the
    // pause (the composition goes) brings the four rows back.
    var controlsPage by remember { mutableStateOf(false) }
    OverlayScrim(ChromeScrim) {
        Box(
            modifier =
                Modifier
                    .fillMaxSize()
                    .testTag(EngineTags.PAUSE)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(24.dp),
        ) {
            if (controlsPage) {
                ControlsPage(ui, actions, onBack = { controlsPage = false })
            } else {
                // The pause window, centred, at the legacy menu's size: "Paused" and four
                // rows of 200 x 48 dp with 14 dp between them; 316 dp high in both orientations.
                Column(
                    modifier =
                        Modifier
                            .align(Alignment.Center)
                            .width(ChromeMetrics.WindowWidth)
                            .pixelPanel(Pixel.Panel, Pixel.Border)
                            .padding(start = 22.dp, end = 22.dp, top = 8.dp, bottom = 26.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        "Paused",
                        style = MaterialTheme.typography.headlineMedium,
                        color = Pixel.Text,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(18.dp))
                    ChromeButton(
                        text = "Continue",
                        tag = EngineTags.CONTINUE,
                        onClick = actions::resumeGame,
                        primary = true,
                        modifier = Modifier.width(ChromeMetrics.ButtonWidth),
                    )
                    Spacer(Modifier.height(PauseRowGap))
                    ChromeButton(
                        text = "Controls",
                        tag = EngineTags.SHORTCUTS,
                        onClick = { controlsPage = true },
                        modifier = Modifier.width(ChromeMetrics.ButtonWidth),
                    )
                    Spacer(Modifier.height(PauseRowGap))
                    ChromeButton(
                        text = if (padHidden) "Show pad" else "Hide pad",
                        tag = EngineTags.TOGGLE_PAD,
                        onClick = { onTogglePad?.invoke() },
                        enabled = onTogglePad != null,
                        modifier = Modifier.width(ChromeMetrics.ButtonWidth),
                    )
                    Spacer(Modifier.height(PauseRowGap))
                    ChromeButton(
                        text = "Back to library",
                        tag = EngineTags.LEAVE,
                        onClick = actions::leaveGame,
                        modifier = Modifier.width(ChromeMetrics.ButtonWidth),
                    )
                }
            }
        }
    }
}

/**
 * The Controls page of the pause: the fast-forward chips (the pad's `>>` picker
 * stays the direct route while the game runs), the shortcut editor and a way back
 * to the four rows. It replaces the pause window, so it never hangs below it.
 */
@Composable
private fun BoxScope.ControlsPage(
    ui: EngineUiState,
    actions: HostActions,
    onBack: () -> Unit,
) {
    Column(
        modifier =
            Modifier
                .align(Alignment.Center)
                .width(ControlsWidth)
                .testTag(EngineTags.CONTROLS)
                .pixelPanel(Pixel.Panel, Pixel.Border)
                .padding(start = 22.dp, end = 22.dp, top = 8.dp, bottom = 26.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            "Controls",
            style = MaterialTheme.typography.headlineMedium,
            color = Pixel.Text,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(18.dp))
        Text("Fast-forward", style = MaterialTheme.typography.labelLarge, color = Pixel.TextDim)
        Spacer(Modifier.height(6.dp))
        Row(
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.width(ControlsRowWidth).testTag(EngineTags.SPEEDS),
        ) {
            ui.fastForward.forEach { option ->
                ChromeChip(
                    label = option.label,
                    selected = ui.speed == option.multiplier,
                    tag = EngineTags.speed(option.label),
                    onClick = { actions.setSpeed(option.multiplier) },
                    modifier = Modifier.weight(1f),
                )
            }
        }
        Spacer(Modifier.height(PauseRowGap))
        ChromeButton(
            text = "Edit shortcuts",
            tag = EngineTags.CONTROLS_SHORTCUTS,
            onClick = actions::openShortcuts,
            enabled = ui.shortcutsAvailable,
            modifier = Modifier.width(ControlsRowWidth),
        )
        Spacer(Modifier.height(PauseRowGap))
        ChromeButton(
            text = "Back",
            tag = EngineTags.CONTROLS_BACK,
            onClick = onBack,
            modifier = Modifier.width(ControlsRowWidth),
        )
    }
}

@Composable
private fun ErrorOverlay(
    ui: EngineUiState,
    actions: HostActions,
) {
    OverlayScrim(Pixel.Bg) {
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .testTag(EngineTags.ERROR)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(24.dp),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Column(
                modifier =
                    Modifier
                        .widthIn(max = 520.dp)
                        .pixelPanel(Pixel.Panel, Pixel.Border)
                        .padding(22.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = "THE GAME COULD NOT START",
                    style = MaterialTheme.typography.titleLarge,
                    color = Pixel.Danger,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(16.dp))
                Text(
                    text = ui.error ?: "The engine reported no reason.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = Pixel.Text,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.testTag(EngineTags.ERROR_MESSAGE),
                )
                Spacer(Modifier.height(24.dp))
                ChromeButton(
                    text = "LEAVE",
                    tag = EngineTags.ERROR_LEAVE,
                    onClick = actions::leaveGame,
                    primary = true,
                    modifier = Modifier.width(ChromeMetrics.ButtonWidth),
                )
            }
        }
    }
}

/**
 * The overlay's background. It does not consume touches: game input is dropped
 * by the host while an overlay is up ([EngineHost.setGamePaused]), so a
 * consumer here would only get in the way of the overlay's own buttons.
 *
 * The overlay's content is under [ChromeTheme], so no Material default (the
 * purple fallback scheme) reaches the start-up, pause or error screens.
 */
@Composable
private fun OverlayScrim(
    color: Color,
    content: @Composable BoxScope.() -> Unit,
) {
    ChromeTheme {
        // A Surface, not a bare Box: it also provides the content colour the
        // overlay's text draws with. The colour is explicit because the scrim is
        // not a theme colour, so contentColorFor() would keep the default one.
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = color,
            contentColor = Pixel.Text,
        ) {
            Box(Modifier.fillMaxSize(), content = content)
        }
    }
}

/**
 * The invisible field the IME types into. It exists only while the keyboard is
 * wanted ([wanted], from [SoftKeyboard]): an attached field owns an input
 * connection, and a physical key pressed with no keyboard wanted must reach the
 * game, not wake the IME. Taking it down (pause, focus loss, HIDE, Back) clears
 * the focus and hides the keyboard.
 *
 * [pending] is the request not yet carried out: SHOW shows, HIDE hides, NONE is
 * nothing to do. Every non-NONE request is reported back as consumed, once.
 */
@Composable
private fun ImeRelay(
    wanted: Boolean,
    pending: ImeRequest,
    actions: HostActions,
) {
    val focusRequester = remember { FocusRequester() }
    val focusManager = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val relay = remember { TextRelay() }
    var text by remember { mutableStateOf("") }

    LaunchedEffect(wanted) {
        if (wanted) {
            focusRequester.requestFocus()
            keyboard?.show()
        } else {
            keyboard?.hide()
            focusManager.clearFocus()
            relay.reset()
            text = ""
        }
    }

    LaunchedEffect(pending) {
        if (pending != ImeRequest.NONE) actions.imeConsumed()
    }

    if (wanted) {
        BasicTextField(
            value = text,
            onValueChange = { value ->
                relay.feed(value)?.let(actions::sendText)
                text = value
            },
            modifier =
                Modifier
                    .size(1.dp)
                    .alpha(0f)
                    .focusRequester(focusRequester)
                    .testTag(EngineTags.IME),
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.None),
        )
    }
}
