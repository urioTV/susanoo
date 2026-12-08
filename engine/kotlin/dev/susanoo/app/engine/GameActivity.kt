package dev.susanoo.app.engine

import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.hardware.input.InputManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import dev.susanoo.app.controls.ShortcutsEditorController
import dev.susanoo.app.data.Settings
import dev.susanoo.app.data.SettingsStore
import dev.susanoo.app.data.StoreException
import dev.susanoo.app.data.SusanooPaths
import dev.susanoo.app.display.DisplayPhase
import dev.susanoo.app.display.PanelControls
import dev.susanoo.app.display.SecondScreenController
import java.io.File

/**
 * The game, in the `:engine` process.
 *
 * The launcher starts this activity through the same APK (it is not exported)
 * with the game folder and its title; see [EXTRA_GAME_DIR]. Everything the game
 * needs is here: the primary [android.view.SurfaceView] the engine draws into,
 * the Compose overlay for start-up, pause and errors, the input routing, the
 * on-screen controls ([GameControls]), the second screen, the soft keyboard and
 * the window's insets.
 *
 * One game per process. The activity binds to [EngineProcess], so a recreation
 * for a configuration change re-attaches a new surface generation to the running
 * engine instead of starting a second game, and the launcher — a different
 * process — is never killed. Finishing the activity (normal exit, Leave, Back)
 * stops and destroys the engine.
 *
 * The start waits for the engine to own a surface: [EngineHost.startIfReady] is
 * only called once `nativeSurface` returned 0. The overlay ends on the engine's
 * first **game** frame, not on a refresh.
 */
class GameActivity : ComponentActivity() {
    private val ui = mutableStateOf(EngineUiState())
    private val handler = Handler(Looper.getMainLooper())

    private lateinit var host: EngineHost
    private lateinit var actions: Actions
    private lateinit var second: SecondScreenController

    /** The game's controls, once the engine has created its handle (null before, or when the game did not start). */
    private var controls: GameControls? = null
    private var setup: GameControlsSetup? = null

    /** Bumped on every change of the controls, so the overlays redraw. */
    private val controlsRevision = mutableIntStateOf(0)

    /** The shortcut editor, while it is open over the pause menu. */
    private var shortcutsEditor by mutableStateOf<ShortcutsEditorController?>(null)

    private var poll = EnginePoll()
    private var gameTitle = ""
    private var fastForward: List<FastForwardOption> = FastForwardPolicy.DEFAULT
    private var startedAt = 0L
    private var paused = false
    private var gameStarted = false
    /** The soft keyboard as the host holds it: wanted, and any request not yet carried out. */
    private val soft = SoftKeyboard()

    /** Which key events are the pad's, paired down to up. */
    private val padKeys = PadKeyPairs()
    private var errorOverride: String? = null
    private var keepScreenOn = false
    private var fullscreen: Boolean? = null
    private var terminating = false

    /** Shortcut contract lines go to logcat only when the debug mode was asked for (see [EXTRA_DEBUG_CONTROLS]). */
    private var controlsLog: (String) -> Unit = {}

    private val deviceListener =
        object : InputManager.InputDeviceListener {
            override fun onInputDeviceAdded(deviceId: Int) = padArrived(deviceId)

            override fun onInputDeviceRemoved(deviceId: Int) {
                controls?.inputDeviceRemoved(deviceId)
            }

            override fun onInputDeviceChanged(deviceId: Int) = Unit
        }

    private val poller =
        object : Runnable {
            override fun run() {
                if (terminating) return
                host.startIfReady()
                pollOnce()
                // The `>>` hold is timed by the frame; the poll is the frame here.
                controls?.tick()
                handler.postDelayed(this, POLL_INTERVAL_MS)
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        startedAt = SystemClock.elapsedRealtime()
        gameTitle = intent?.getStringExtra(EXTRA_GAME_TITLE).orEmpty()
        val explicitSpeeds = SpeedPolicy.explicitSpeeds(intent?.getStringExtra(EXTRA_FAST_FORWARD))
        fastForward = SpeedPolicy.chips(explicitSpeeds)
        // Debug mode is explicit and only honoured in a debuggable build.
        val debuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        if (debuggable && intent?.getBooleanExtra(EXTRA_DEBUG_CONTROLS, false) == true) {
            controlsLog = { Log.i(CONTROLS_TAG, it) }
        }
        val gameDir = intent?.getStringExtra(EXTRA_GAME_DIR).orEmpty()

        host = EngineProcess.acquire { EngineHost(BridgeTransport(), log = { Log.i(TAG, it) }) }
        actions = Actions()
        onBackPressedDispatcher.addCallback(this, backCallback)

        val settings =
            try {
                SettingsStore(SusanooPaths(filesDir).settingsFile).load()
            } catch (error: StoreException) {
                Log.w(TAG, "settings not read (${error.message}); using the defaults")
                Settings()
            }
        second = SecondScreenController(context = this, controls = { placement -> GamePanel(placement) })
        second.setMode(settings.displayMode)
        second.setPadAvailable(packageManager.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN))
        second.start()

        val callbacks =
            SurfaceCallbacks(
                available = { surface, width, height -> host.surfaces.available(surface, width, height) },
                sizeChanged = { generation, width, height -> host.surfaces.resized(generation, width, height) },
                destroyed = { generation -> host.surfaces.destroyed(generation) },
                touch = { event -> forwardTouch(event) },
            )
        when {
            gameDir.isEmpty() -> fail("The launcher did not pass a game folder (GameActivity.EXTRA_GAME_DIR).")
            !host.create(applicationContext, resources.displayMetrics.density) ->
                fail(host.startupFailure ?: "The engine could not be created.")
            !host.startGame(gameDir, gameTitle) -> fail("This process is already running a game.")
            else -> {
                Log.i(TAG, "engine: waiting for a surface before starting $gameDir")
                setupControls(gameDir, settings)
            }
        }

        setContent {
            // The game is drawn dark: the chrome's own dark scheme (Susanoo's
            // palette, not Material's default) under the overlay and the pad.
            ChromeTheme {
                val panel = second.snapshot.value
                val state = ui.value
                val revision = controlsRevision.intValue
                // A pad moved to the other screen (or back) lets go of what it held.
                LaunchedEffect(panel.padOnSecondScreen) { controls?.releaseAll() }
                EngineScreen(
                    ui = state,
                    actions = actions,
                    callbacks = callbacks,
                    padSlot = {
                        controls?.let { live ->
                            // The picker is modal: the pad under it is not drawn, so it claims no touch.
                            // While paused the pad stays drawn under the pause window; the window
                            // blocks its touches (PauseInput, EngineScreen).
                            GameControlsOverlay(
                                controls = live,
                                revision = revision,
                                showPad = PauseInput.padDrawn(state.phase, panel.padOnMainScreen, live.pickerOpen),
                                // Under the pause window the pad is a picture of the controls:
                                // inert (no touch, no accessibility), and dimmed once by the
                                // pause overlay's scrim — not again by the pad's own opacity.
                                inert = PauseInput.padInert(state.phase),
                                dimWhileInert = false,
                            )
                            if (!panel.padOnSecondScreen) GameSpeedPicker(controls = live, revision = revision)
                        }
                    },
                    editorSlot = {
                        shortcutsEditor?.let { editor ->
                            GameShortcutsEditor(controller = editor, onDone = actions::closeShortcuts)
                        }
                    },
                    padHidden = controls?.session?.padHidden ?: false,
                    onTogglePad = controls?.let { live -> { toggleOnScreenPad(live) } },
                )
            }
        }
        refreshUi()
        handler.post(poller)
    }

    /**
     * The game's controls: the profile on disk (the game's own shortcut file,
     * from the engine's data directory), the pad settings, the fast-forward
     * policy; and the pads already connected. Called once the handle exists.
     */
    private fun setupControls(
        gameDir: String,
        settings: Settings,
    ) {
        val canonical = runCatching { File(gameDir).canonicalPath }.getOrDefault(gameDir)
        val dataDir = host.gameDataDir(canonical)?.let { File(it) }
        val explicitSpeeds = SpeedPolicy.explicitSpeeds(intent?.getStringExtra(EXTRA_FAST_FORWARD))
        val loaded = GameControlsSetup.load(SusanooPaths(filesDir), dataDir, settings, explicitSpeeds, controlsLog)
        setup = loaded
        controls =
            GameControls(
                session = loaded.session,
                sink = EngineControlsSink(host),
                fastForward = loaded.fastForward,
                onToggleKeyboard = actions::toggleKeyboard,
                onChanged = {
                    controlsRevision.intValue += 1
                    refreshUi()
                },
                log = controlsLog,
            )
        getSystemService(InputManager::class.java).registerInputDeviceListener(deviceListener, handler)
        InputDevice.getDeviceIds().forEach(::padArrived)
    }

    /**
     * The pause window's Hide pad / Show pad row: the session's own visibility
     * (the same one the pad's SHOW PAD button uses), then a redraw. Hiding lets go
     * of what the pad holds, through the same events the pad itself sends.
     */
    private fun toggleOnScreenPad(live: GameControls) {
        if (live.session.padHidden) {
            live.session.showPad()
        } else {
            live.onScreenEvents(live.session.hidePad())
        }
        live.onChanged()
    }

    /** The second screen uses the same game state and actions as the main window. */
    @Composable
    private fun GamePanel(placement: PanelControls) {
        val live = controls ?: return
        GamePanelControls(
            controls = live,
            revision = controlsRevision.intValue,
            placement = placement,
            ui = ui.value,
            companion = ui.value.companion,
            onTogglePause = {
                if (paused) {
                    if (shortcutsEditor == null) actions.resumeGame()
                } else if (canPlay()) {
                    actions.pauseGame()
                }
            },
            onKeyboard = actions::toggleKeyboard,
            onBattle = { kind, index ->
                host.companionAction(kind, index)
                refreshUi()
            },
        )
    }

    private fun padArrived(deviceId: Int) {
        val device = InputDevice.getDevice(deviceId) ?: return
        controls?.padAdded(deviceId, device.name.orEmpty(), device.sources)
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        // singleTask: a second launch arrives here. One game per process, so it
        // is logged and ignored; the launcher must wait for this one to finish.
        Log.i(TAG, "engine: a second launch was ignored; a game is already running in this process")
    }

    override fun onResume() {
        super.onResume()
        host.resume()
        host.focus(true)
        second.setForeground(true)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) {
            controls?.focusLost()
            soft.release()
        }
        host.focus(hasFocus)
    }

    override fun onPause() {
        super.onPause()
        // The controls let go first, while the engine still takes input.
        controls?.pauseChanged(paused = true)
        soft.release()
        host.focus(false)
        host.pause()
        second.setForeground(false)
        if (!terminating && host.hasGame) {
            // The picture nobody can see must not keep running (and playing its
            // soundtrack): a real pause, not a hidden window.
            host.setGamePaused(true)
            paused = true
            refreshUi()
        }
    }

    override fun onDestroy() {
        handler.removeCallbacks(poller)
        getSystemService(InputManager::class.java).unregisterInputDeviceListener(deviceListener)
        second.stop()
        if (isFinishing || terminating) {
            EngineProcess.release()
        } else {
            // A configuration change: the engine keeps running and the new
            // activity attaches a new surface generation.
            host.surfaces.releaseAttached()
        }
        super.onDestroy()
    }

    // Key events go to the engine from the activity, not from dispatchKeyEvent:
    // androidx's ComponentActivity keeps that override for its predictive-back
    // handling (lint's RestrictedApi). During play no Compose node takes focus,
    // so onKeyDown/onKeyUp see every key.
    override fun onKeyDown(
        keyCode: Int,
        event: KeyEvent,
    ): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK || !canPlay()) return super.onKeyDown(keyCode, event)
        dispatchToEngine(event, pressed = true)
        return true
    }

    override fun onKeyUp(
        keyCode: Int,
        event: KeyEvent,
    ): Boolean {
        // A release always goes to the router, paused or not: it sends only what it
        // sent down, so a key held across a pause is let go and never sent twice.
        if (keyCode == KeyEvent.KEYCODE_BACK) return super.onKeyUp(keyCode, event)
        dispatchToEngine(event, pressed = false)
        return true
    }

    private fun dispatchToEngine(
        event: KeyEvent,
        pressed: Boolean,
    ) {
        // The device decides, not the event's source: a mixed device's D-pad arrives with
        // the keyboard source. A down is classified once and its up follows it.
        val deviceSources = InputDevice.getDevice(event.deviceId)?.sources
        if (padKeys.classify(event.deviceId, event.keyCode, pressed, deviceSources, event.source)) {
            actions.padButton(event.deviceId, event.keyCode, pressed)
        } else {
            actions.sendKey(event.deviceId, event.keyCode, pressed, event.repeatCount > 0, event.metaState)
        }
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!canPlay() || !event.isFromSource(InputDevice.SOURCE_JOYSTICK)) {
            return super.onGenericMotionEvent(event)
        }
        actions.padStick(event.deviceId, event.getAxisValue(MotionEvent.AXIS_X), event.getAxisValue(MotionEvent.AXIS_Y))
        // A hat is the D-pad as motion (ABS_HAT0X/Y); it becomes D-pad edges, as its keys would.
        actions.padHat(event.deviceId, event.getAxisValue(MotionEvent.AXIS_HAT_X), event.getAxisValue(MotionEvent.AXIS_HAT_Y))
        return true
    }

    private val backCallback =
        object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val live = controls
                when {
                    live?.pickerOpen == true -> live.dismissPicker()
                    shortcutsEditor != null -> actions.closeShortcuts()
                    soft.wanted -> actions.hideIme()
                    ui.value.phase == EnginePhase.FAILED || ui.value.phase == EnginePhase.ENDED -> terminate()
                    ui.value.phase == EnginePhase.PAUSED -> actions.resumeGame()
                    ui.value.phase == EnginePhase.RUNNING -> actions.pauseGame()
                    // The start-up is past its point of no return.
                    else -> Log.i(TAG, "back: the start-up cannot be cancelled")
                }
            }
        }

    private fun pollOnce() {
        poll = host.poll()
        if (poll.firstFramePresented && !gameStarted) {
            // The game's first frame: a new game starts with the pad up, nothing held, 1x.
            gameStarted = true
            controls?.startGame()
        }
        refreshUi()
        applyChrome(poll.keepScreenOn, poll.fullscreen)
        // The poll is one-shot: NONE is no request. A request made while paused is not
        // carried out (the pause menu owns the screen); the keyboard stays down.
        if (!paused) soft.engineRequest(poll.ime)

        if (poll.state == EngineState.ENDED && !terminating) {
            Log.i(TAG, "engine: the game ended (exit code ${poll.exitCode})")
            terminate()
        }
    }

    private fun refreshUi() {
        val error = poll.error ?: errorOverride
        val phase = phaseOf(poll.copy(error = error), paused)
        ui.value =
            EngineUiState(
                phase = phase,
                title = gameTitle,
                stage = poll.stage,
                stageText = poll.stageText,
                elapsedMs = if (phase == EnginePhase.STARTING) SystemClock.elapsedRealtime() - startedAt else 0L,
                error = error,
                exitCode = poll.exitCode,
                paused = paused,
                speed = controls?.speed ?: 1f,
                fastForward = fastForward,
                imeWanted = soft.wanted && !paused && !terminating,
                imePending = soft.pending,
                shortcutsAvailable = setup?.shortcutsStore != null,
                shortcutsOpen = shortcutsEditor != null,
                companion = poll.companion,
            )
        second.setPhase(
            when (phase) {
                EnginePhase.STARTING -> DisplayPhase.STARTING
                EnginePhase.RUNNING, EnginePhase.PAUSED -> DisplayPhase.GAME
                EnginePhase.FAILED, EnginePhase.ENDED -> DisplayPhase.LIBRARY
            },
        )
    }

    private fun fail(message: String) {
        errorOverride = message
        Log.e(TAG, message)
    }

    /** Game input may go in: the game runs, is not paused, and no picker or editor is up. */
    private fun canPlay(): Boolean = !terminating && !paused && poll.state == EngineState.RUNNING && poll.firstFramePresented

    private fun inputOpen(): Boolean = canPlay() && controls?.inputGated != true

    private fun forwardTouch(event: MotionEvent): Boolean {
        if (!inputOpen()) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN ->
                sendPointer(event, event.actionIndex, PHASE_DOWN)
            MotionEvent.ACTION_MOVE -> for (index in 0 until event.pointerCount) sendPointer(event, index, PHASE_MOVE)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                sendPointer(event, event.actionIndex, PHASE_UP)
            MotionEvent.ACTION_CANCEL -> for (index in 0 until event.pointerCount) sendPointer(event, index, PHASE_UP)
        }
        return true
    }

    private fun sendPointer(
        event: MotionEvent,
        index: Int,
        phase: Int,
    ) {
        host.touch(event.getPointerId(index).toLong(), phase, event.getX(index), event.getY(index))
    }

    private fun applyChrome(
        keepOn: Boolean,
        wantFullscreen: Boolean,
    ) {
        if (keepOn != keepScreenOn) {
            keepScreenOn = keepOn
            if (keepOn) {
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            } else {
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
        }
        if (fullscreen != wantFullscreen) {
            fullscreen = wantFullscreen
            val controller = WindowCompat.getInsetsController(window, window.decorView)
            controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (wantFullscreen) {
                controller.hide(WindowInsetsCompat.Type.systemBars())
            } else {
                controller.show(WindowInsetsCompat.Type.systemBars())
            }
        }
    }

    private fun terminate() {
        if (terminating) return
        terminating = true
        handler.removeCallbacks(poller)
        controls?.focusLost()
        soft.release()
        host.focus(false)
        EngineProcess.release()
        finish()
    }

    private inner class Actions : HostActions {
        override fun resumeGame() {
            paused = false
            host.setGamePaused(false)
            refreshUi()
        }

        override fun pauseGame() {
            // The controls let go before the engine stops taking input.
            controls?.pauseChanged(paused = true)
            soft.release()
            paused = true
            host.setGamePaused(true)
            refreshUi()
        }

        override fun setSpeed(multiplier: Float) {
            controls?.selectSpeed(multiplier)
        }

        override fun leaveGame() = terminate()

        override fun hideIme() {
            soft.hide()
            refreshUi()
        }

        override fun toggleKeyboard() {
            soft.toggle()
            refreshUi()
        }

        override fun imeConsumed() {
            soft.consumed()
            refreshUi()
        }

        override fun openShortcuts() {
            val store = setup?.shortcutsStore ?: return
            if (!paused || shortcutsEditor != null) return
            shortcutsEditor = ShortcutsEditorController.open(store)
            refreshUi()
        }

        override fun closeShortcuts() {
            // Done: the controls take what is on disk. Unsaved edits are not on disk and go.
            shortcutsEditor = null
            setup?.shortcutsStore?.let { store ->
                try {
                    controls?.updateProfile(store.load())
                } catch (error: StoreException) {
                    Log.w(TAG, "shortcuts not reloaded (${error.message}); the profile in use is kept")
                }
            }
            refreshUi()
        }

        override fun sendText(text: String) {
            if (controls?.inputGated == true) return
            host.text(text)
        }

        override fun sendKey(
            deviceId: Int,
            keyCode: Int,
            pressed: Boolean,
            repeat: Boolean,
            metaState: Int,
        ) {
            controls?.rawKey(deviceId, keyCode, pressed, repeat, metaState)
        }

        override fun padButton(
            deviceId: Int,
            keyCode: Int,
            pressed: Boolean,
        ) {
            controls?.physicalButton(deviceId, keyCode, pressed)
        }

        override fun padStick(
            deviceId: Int,
            x: Float,
            y: Float,
        ) {
            controls?.physicalAxis(deviceId, x, y)
        }

        override fun padHat(
            deviceId: Int,
            x: Float,
            y: Float,
        ) {
            controls?.physicalHat(deviceId, x, y)
        }

        override fun touch(
            id: Long,
            phase: Int,
            x: Float,
            y: Float,
        ) = host.touch(id, phase, x, y)
    }

    companion object {
        private const val TAG = "SusanooEngine"
        private const val CONTROLS_TAG = "SusanooControls"
        private const val POLL_INTERVAL_MS = 100L

        /** Absolute path to the game folder (String, required). */
        const val EXTRA_GAME_DIR = "dev.susanoo.app.engine.extra.GAME_DIR"

        /** The game's display title (String, optional). */
        const val EXTRA_GAME_TITLE = "dev.susanoo.app.engine.extra.GAME_TITLE"

        /** The game's fast-forward multipliers, comma separated (String, optional). */
        const val EXTRA_FAST_FORWARD = "dev.susanoo.app.engine.extra.FAST_FORWARD"

        /**
         * Debug mode (Boolean, optional, debuggable builds only): logs the shortcut
         * contract lines (`shortcuts: …`) under the tag `SusanooControls`.
         */
        const val EXTRA_DEBUG_CONTROLS = "dev.susanoo.app.engine.extra.DEBUG_CONTROLS"

        private const val PHASE_DOWN = 0
        private const val PHASE_MOVE = 1
        private const val PHASE_UP = 2
    }
}
