package dev.susanoo.app.launcher

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.LaunchedEffect
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.activity.result.contract.ActivityResultContracts
import dev.susanoo.app.data.DisplayMode
import dev.susanoo.app.data.LibraryRepository
import dev.susanoo.app.data.Settings
import dev.susanoo.app.data.SettingsStore
import dev.susanoo.app.data.StoreException
import dev.susanoo.app.data.SusanooPaths
import dev.susanoo.app.display.DisplayPhase
import dev.susanoo.app.display.SecondScreenController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel

/**
 * The launcher: the library, the folder picker and the settings, in one
 * process with the Compose UI. It starts a game by an explicit intent to the
 * engine activity and never runs the engine itself.
 *
 * Start-up: restores the session of a return from a game, then loads the data.
 * A debuggable build also accepts [DebugGameDir.EXTRA], a game folder to start
 * directly; a release build ignores it.
 */
class LauncherActivity : ComponentActivity() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var controller: LauncherController
    private lateinit var second: SecondScreenController
    private var resumedOnce = false
    private val editorBackDevices = mutableSetOf<Int>()

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { refreshStorageAccess() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // The old launcher drew edge to edge with the bars hidden; they stay a
        // swipe away and come back transiently, so the library keeps the
        // whole screen as its own canvas.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
        controller = LauncherController(LibraryRepository(SusanooPaths(filesDir)), scope)
        controller.start(::startGame)
        // The library's passive second-screen background (no controls). The
        // Settings choice is read now, so a SINGLE user never sees a panel flash.
        second = SecondScreenController(context = this, controls = {})
        second.setMode(savedDisplayMode())
        second.setPhase(DisplayPhase.LIBRARY)
        second.setPadAvailable(packageManager.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN))
        second.start()
        // A recreated activity must not start the debug game a second time.
        if (savedInstanceState == null) handleDebugExtra(intent)
        setContent {
            // A change in Settings reaches the second screen while the launcher is open.
            val mode = controller.effectiveSettings.displayMode
            LaunchedEffect(mode) { second.setMode(mode) }
            LauncherApp(
                controller = controller,
                onPlay = { id -> controller.play(id, ::startGame) },
                onAllowAccess = ::requestStorageAccess,
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleDebugExtra(intent)
    }

    override fun onResume() {
        super.onResume()
        second.setForeground(true)
        refreshStorageAccess()
        // The first resume follows start-up, which has just loaded the data.
        if (resumedOnce) controller.reload()
        resumedOnce = true
    }

    override fun onPause() {
        editorBackDevices.clear()
        // Leaving the launcher (a game, another app) releases the panel first.
        second.setForeground(false)
        super.onPause()
    }

    override fun onStop() {
        // Saved on every stop: the return from a game restores where the player was.
        controller.persistSession()
        super.onStop()
    }

    override fun onDestroy() {
        second.stop()
        scope.cancel()
        super.onDestroy()
    }

    /**
     * The pad's A button is the keyboard's DPAD centre (a click on the focused
     * control) and B is Back. Compose handles the rest of the focus traversal.
     *
     * androidx keeps `ComponentActivity.dispatchKeyEvent` restricted (it is its
     * predictive-back hook), but it is the only place that sees a pad's A/B
     * before the Compose tree, so the override is deliberate.
     */
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode == KeyEvent.KEYCODE_BUTTON_B) {
            // Let the focused editor leave edit mode before B becomes system
            // Back. Consume the matching key-up even after focus has moved.
            if (event.action == KeyEvent.ACTION_DOWN) {
                if (event.repeatCount == 0) {
                    editorBackDevices.remove(event.deviceId)
                    if (super.dispatchKeyEvent(event)) editorBackDevices.add(event.deviceId)
                }
                if (event.deviceId in editorBackDevices) return true
            } else if (event.action == KeyEvent.ACTION_UP && editorBackDevices.remove(event.deviceId)) {
                return true
            }
        }
        val mapped = when (event.keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> KeyEvent.KEYCODE_DPAD_CENTER
            KeyEvent.KEYCODE_BUTTON_B -> KeyEvent.KEYCODE_BACK
            else -> return super.dispatchKeyEvent(event)
        }
        val remapped = KeyEvent(
            event.downTime,
            event.eventTime,
            event.action,
            mapped,
            event.repeatCount,
            event.metaState,
            event.deviceId,
            event.scanCode,
            event.flags,
            event.source,
        )
        return super.dispatchKeyEvent(remapped)
    }

    /**
     * The debug direct path. Only a debuggable build honours it: the game folder
     * ([DebugGameDir.EXTRA]) and, with it, the engine's debug flag
     * ([EngineIntent.EXTRA_DEBUG_CONTROLS]). Both extras are consumed here, so a
     * re-delivered intent cannot start the game again.
     */
    private fun handleDebugExtra(intent: Intent?) {
        if (intent == null) return
        val raw = intent.getStringExtra(DebugGameDir.EXTRA)
        val wantsControls = intent.getBooleanExtra(EngineIntent.EXTRA_DEBUG_CONTROLS, false)
        intent.removeExtra(DebugGameDir.EXTRA)
        intent.removeExtra(EngineIntent.EXTRA_DEBUG_CONTROLS)
        when (val resolution = DebugGameDir.resolve(raw, isDebuggable())) {
            DebugGameDir.Resolution.Absent -> Unit
            is DebugGameDir.Resolution.Accept -> {
                val game = GameLaunch(resolution.dir.path, resolution.dir.name)
                val forward = EngineGuard.forwardDebugControls(wantsControls, accepted = true, debuggable = isDebuggable())
                Log.i(TAG, "debug: direct game ${game.gamePath} (debug controls ${if (forward) "on" else "off"})")
                launchEngine(game, debugControls = forward)?.let { controller.showError(it) }
            }
            is DebugGameDir.Resolution.Reject -> {
                Log.w(TAG, "debug: direct game refused: ${resolution.reason}")
                controller.showError("Debug game folder refused: ${resolution.reason}")
            }
        }
    }

    /** A normal launch (PLAY or a pending launch): never carries the debug flag. */
    private fun startGame(game: GameLaunch): String? = launchEngine(game, debugControls = false)

    /**
     * Starts the engine activity for [game] after the guard's checks. Returns
     * `null` when it was started, else the message to show.
     */
    private fun launchEngine(game: GameLaunch, debugControls: Boolean): String? {
        val refusal = EngineGuard.refusal(engineExported(), isDebuggable(), debugControls)
        if (refusal != null) {
            Log.w(TAG, "engine not started: $refusal")
            return refusal
        }
        return try {
            startActivity(EngineIntent.create(packageName, game, debugControls))
            null
        } catch (e: ActivityNotFoundException) {
            Log.w(TAG, "no engine activity for ${game.gamePath}: ${e.message}")
            EngineGuard.ENGINE_MISSING
        } catch (e: SecurityException) {
            Log.w(TAG, "engine activity refused: ${e.message}")
            "The game engine refused the launch."
        }
    }

    /** The Settings choice as saved on disk, read at start-up; the defaults when it cannot be read. */
    private fun savedDisplayMode(): DisplayMode =
        try {
            SettingsStore(SusanooPaths(filesDir).settingsFile).load().displayMode
        } catch (error: StoreException) {
            Log.w(TAG, "settings not read (${error.message}); using the defaults")
            Settings().displayMode
        }

    private fun isDebuggable(): Boolean = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0

    /**
     * Whether `GameActivity` is exported according to the installed manifest, or
     * `null` when this build has no such activity. The engine must stay private.
     */
    @Suppress("DEPRECATION")
    private fun engineExported(): Boolean? = try {
        val component = ComponentName(packageName, EngineIntent.ENGINE_ACTIVITY)
        val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            packageManager.getActivityInfo(component, PackageManager.ComponentInfoFlags.of(0L))
        } else {
            packageManager.getActivityInfo(component, 0)
        }
        info.exported
    } catch (e: PackageManager.NameNotFoundException) {
        null
    }

    private fun requestStorageAccess() {
        if (StorageAccess.usesAllFilesPage) {
            try {
                startActivity(StorageAccess.allFilesIntent(this))
            } catch (e: ActivityNotFoundException) {
                try {
                    startActivity(StorageAccess.appDetailsIntent(this))
                } catch (e2: ActivityNotFoundException) {
                    controller.showError("This device has no page to grant shared-storage access.")
                }
            }
        } else {
            permissionLauncher.launch(StorageAccess.legacyPermission)
        }
    }

    private fun refreshStorageAccess() {
        val granted = StorageAccess.granted(this)
        val before = controller.storageAccess
        controller.changeStorageAccess(granted)
        if (granted && !before) {
            controller.showInfo("Access to shared storage granted. Press Scan to look for games.")
        }
    }

    private companion object {
        const val TAG = "SusanooLauncher"
    }
}
