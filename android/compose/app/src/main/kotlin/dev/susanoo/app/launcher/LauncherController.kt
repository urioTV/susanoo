package dev.susanoo.app.launcher

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.susanoo.app.data.CorruptStoreException
import dev.susanoo.app.data.DisplayMode
import dev.susanoo.app.data.GameLibrary
import dev.susanoo.app.data.LaunchSettings
import dev.susanoo.app.data.LibraryLayout
import dev.susanoo.app.data.LibraryRepository
import dev.susanoo.app.data.LibrarySection
import dev.susanoo.app.data.LibrarySort
import dev.susanoo.app.data.PendingLaunch
import dev.susanoo.app.data.ScanReport
import dev.susanoo.app.data.SessionTake
import dev.susanoo.app.data.Settings
import dev.susanoo.app.data.UnsupportedVersionException
import dev.susanoo.app.controls.PadEditorController
import dev.susanoo.app.controls.PadPresetsStore
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The screens of the launcher. The library is the root; the others are reached from it. */
enum class LauncherScreen { LIBRARY, SETTINGS, PICKER, CONTROLS }

/** A line for the player. Errors stay until dismissed; information fades. */
data class Notice(val message: String, val error: Boolean)

/** A scan in progress: how many folders it has visited so far. */
data class ScanProgress(val visited: Int)

/** The folder picker's state: the folder shown, or why it cannot be shown. */
data class PickerState(val listing: FolderListing?, val loading: Boolean)

/**
 * The launcher's state and actions. The UI reads the properties (they are
 * Compose state) and calls the functions; every repository call runs on
 * [Dispatchers.IO] and its result is applied here on the scope's thread.
 *
 * Data that is damaged or from a newer Susanoo is reported in
 * [libraryError] or [settingsError] and is never overwritten: the repository
 * refuses to write over it, and the UI disables the controls that would.
 */
class LauncherController(
    private val repo: LibraryRepository,
    private val scope: CoroutineScope,
    private val now: () -> Long = { System.currentTimeMillis() / 1000 },
) {
    var screen by mutableStateOf(LauncherScreen.LIBRARY)
        private set
    var section by mutableStateOf(LibrarySection.LIBRARY)
        private set
    var search by mutableStateOf("")
        private set

    /** Index of the first visible game; restored after a game returns (Compose lists scroll by item, not by point). */
    var restoredScroll by mutableStateOf<Int?>(null)
        private set
    var scrollIndex: Int = 0
        private set

    var library by mutableStateOf<GameLibrary?>(null)
        private set
    var libraryError by mutableStateOf<String?>(null)
        private set
    var settings by mutableStateOf<Settings?>(null)
        private set
    var settingsError by mutableStateOf<String?>(null)
        private set
    var scanProgress by mutableStateOf<ScanProgress?>(null)
        private set
    var notice by mutableStateOf<Notice?>(null)
        private set
    var storageAccess by mutableStateOf(true)
        private set
    var picker by mutableStateOf<PickerState?>(null)
        private set

    /** The EDIT PAD route's editor, once it has been opened off the UI thread; `null` while it loads. */
    var padEditor by mutableStateOf<PadEditorController?>(null)
        private set
    private var padOpening = false

    /**
     * The inline ON-SCREEN GAMEPAD section's editor. A controller of its own,
     * so leaving Settings persists only the inline preferences and never an
     * abandoned draft from the explicit editor (which has Save/Revert of its
     * own).
     */
    var settingsPadEditor by mutableStateOf<PadEditorController?>(null)
        private set
    private var settingsPadOpening = false
    private var pickerReturn = LauncherScreen.SETTINGS

    /** The settings in force; defaults while they cannot be read. */
    val effectiveSettings: Settings get() = settings ?: Settings()

    /** Whether the library has loaded (successfully). */
    val loaded: Boolean get() = library != null

    // ---- start-up and session -------------------------------------------

    /**
     * Start-up: restores the session of the return from a game, then loads the
     * settings and the library. [onPendingLaunch] starts a game the previous
     * process could not run; it returns `null` when the engine was started, or
     * the message to show when it was not.
     */
    fun start(onPendingLaunch: (GameLaunch) -> String?) {
        launchIo {
            when (val take = io { repo.takeSession() }) {
                SessionTake.None -> Unit
                is SessionTake.Restored -> {
                    val session = take.session
                    section = LibrarySection.fromKey(session.section)
                    search = session.search
                    restoredScroll = session.scroll.toInt().coerceAtLeast(0)
                    scrollIndex = restoredScroll ?: 0
                    session.launch?.let { pending ->
                        onPendingLaunch(pending.toGameLaunch())?.let { reason ->
                            notice = Notice(reason, error = true)
                        }
                    }
                }
                is SessionTake.Quarantined -> notice = Notice(
                    "The library session was unreadable (${take.reason}). It was moved to ${take.moved.name}; " +
                        "the library opened at its defaults.",
                    error = true,
                )
                is SessionTake.Unsupported -> notice = Notice(
                    "The library session is from a newer Susanoo (format ${take.version}). It was left in place.",
                    error = true,
                )
            }
            loadAll()
        }
    }

    /** Reloads settings and library from disk. Skipped while a scan holds them. */
    fun reload() {
        if (scanProgress != null) return
        launchIo { loadAll() }
    }

    /** Saves where the player is, so the process that comes back restores it. Best effort. */
    fun persistSession() {
        scope.launch {
            try {
                io { repo.saveSession(LauncherRules.sessionOf(section, search, scrollIndex)) }
            } catch (e: IOException) {
                report("The library session could not be saved", e)
            }
        }
    }

    // ---- storage ---------------------------------------------------------

    fun changeStorageAccess(granted: Boolean) {
        storageAccess = granted
    }

    // ---- library view state ----------------------------------------------

    fun selectSection(next: LibrarySection) {
        section = next
    }

    fun changeSearch(text: String) {
        search = text
    }

    fun rememberScroll(index: Int) {
        scrollIndex = index
    }

    fun consumeRestoredScroll() {
        restoredScroll = null
    }

    fun setSort(sort: LibrarySort) = updateSettings { it.copy(sort = sort.key) }

    fun setLayout(layout: LibraryLayout) = updateSettings { it.copy(view = layout.key) }

    // ---- library actions -------------------------------------------------

    fun toggleFavorite(id: String) {
        val favorite = library?.get(id)?.favorite ?: return
        libraryOp { repo.setFavorite(id, !favorite) }
    }

    /** Swaps [id] with its neighbour [other] in the displayed order (manual sort). */
    fun swapOrder(id: String, other: String) {
        val ids = library?.games?.map { it.id } ?: return
        libraryOp { repo.reorder(LauncherRules.swapOrder(ids, id, other)) }
    }

    fun removeFromLibrary(id: String) {
        val title = library?.get(id)?.displayTitle() ?: return
        launchIo {
            library = io { repo.removeFromLibrary(id) }
            notice = Notice("Removed \"$title\" from the library. Its folder was not touched.", error = false)
        }
    }

    /**
     * Starts a game: saves the session first (so the return finds the library
     * where it was), starts the engine with [start], then records the launch.
     */
    fun play(id: String, start: (GameLaunch) -> String?) {
        val game = library?.get(id) ?: return
        launchIo {
            try {
                io { repo.saveSession(LauncherRules.sessionOf(section, search, scrollIndex)) }
            } catch (e: IOException) {
                // The session is best effort: the game still starts.
                report("The library session could not be saved", e)
            }
            start(GameLaunch(game.path, game.displayTitle()))?.let { reason ->
                notice = Notice(reason, error = true)
                return@launchIo
            }
            library = io { repo.markPlayed(id, now()) }
        }
    }

    // ---- scan -------------------------------------------------------------

    fun scan() {
        if (scanProgress != null) return
        if (!storageAccess) {
            notice = Notice(
                "Allow access to shared storage first. A scan without it would drop every game from the library.",
                error = true,
            )
            return
        }
        launchIo {
            scanProgress = ScanProgress(0)
            try {
                val report: ScanReport = io {
                    repo.scan(progress = { visited ->
                        if (visited % PROGRESS_EVERY == 0) {
                            scope.launch { scanProgress = ScanProgress(visited) }
                        }
                    })
                }
                library = report.library
                libraryError = null
                notice = Notice(LauncherRules.describeScan(report), error = report.issues.isNotEmpty())
            } finally {
                scanProgress = null
            }
        }
    }

    // ---- settings ---------------------------------------------------------

    fun updateLaunch(edit: (LaunchSettings) -> LaunchSettings) = updateSettings { it.copy(launch = edit(it.launch)) }

    /** The music volume, from the settings slider (0..100). */
    fun setMusicVolume(value: Int) = updateLaunch { it.copy(musicVolume = value.coerceIn(0, 100)) }

    /** The effects volume, from the settings slider (0..100). */
    fun setEffectsVolume(value: Int) = updateLaunch { it.copy(effectsVolume = value.coerceIn(0, 100)) }

    fun stepScanDepth(delta: Int) = updateSettings { it.copy(scanDepth = LauncherRules.stepDepth(it.scanDepth, delta)) }

    /** The scan depth, from the settings slider. */
    fun setScanDepth(value: Int) = updateSettings {
        it.copy(scanDepth = value.coerceIn(SCAN_DEPTH_RANGE.first, SCAN_DEPTH_RANGE.last))
    }

    fun setSoundfont(path: String?) = updateSettings { it.copy(launch = it.launch.copy(soundfont = path)) }

    fun setDisplayMode(mode: DisplayMode) = updateSettings { it.copy(displayMode = mode) }

    fun addScanRoot(path: String) = updateSettings { LauncherRules.withScanRoot(it, path) }

    fun removeScanRoot(path: String) = updateSettings { LauncherRules.withoutScanRoot(it, path) }

    private fun updateSettings(edit: (Settings) -> Settings) {
        launchIo { settings = io { repo.updateSettings(edit) } }
    }

    // ---- folder picker ----------------------------------------------------

    fun openPicker(from: LauncherScreen, start: File) {
        pickerReturn = from
        screen = LauncherScreen.PICKER
        browse(start)
    }

    fun pickerEnter(name: String) {
        val dir = picker?.listing?.dir ?: return
        browse(File(dir, name))
    }

    fun pickerUp() {
        val parent = picker?.listing?.parent ?: return
        browse(parent)
    }

    /** Adds the folder being shown as an extra scan root, then returns. */
    fun pickerSelect() {
        val listing = picker?.listing ?: return
        if (listing.error != null) return
        addScanRoot(listing.dir.path)
        back()
    }

    private fun browse(dir: File) {
        picker = PickerState(listing = picker?.listing, loading = true)
        scope.launch {
            val listing = withContext(Dispatchers.IO) { FolderBrowser.list(dir) }
            picker = PickerState(listing = listing, loading = false)
        }
    }

    /** Re-reads the folder being shown; the picker's REFRESH. */
    fun pickerRefresh() {
        picker?.listing?.dir?.let(::browse)
    }

    // ---- navigation -------------------------------------------------------

    fun openSettings() {
        screen = LauncherScreen.SETTINGS
    }

    fun openLibrary() {
        screen = LauncherScreen.LIBRARY
    }

    /** One step back: picker to where it was opened, settings to the library; the library stays. */
    fun back() {
        when (screen) {
            LauncherScreen.PICKER -> {
                picker = null
                screen = pickerReturn
            }
            LauncherScreen.SETTINGS -> {
                // Inline preferences are settings, so they persist on the way out
                // (best effort, with the draft kept and a notice on failure).
                saveSettingsPadDraftIfDirty()
                screen = LauncherScreen.LIBRARY
            }
            LauncherScreen.CONTROLS -> {
                // The explicit editor keeps its own draft; only its SAVE writes it.
                if (padEditor?.state?.dirty == true) {
                    notice = Notice(
                        "Unsaved on-screen control changes are kept. Open Controls again to save or revert them.",
                        error = false,
                    )
                }
                // The inline section follows the file the editor may have saved,
                // not an abandoned editor draft.
                refreshSettingsPadEditorFromDisk()
                screen = LauncherScreen.SETTINGS
            }
            LauncherScreen.LIBRARY -> Unit
        }
    }

    // ---- on-screen controls -----------------------------------------------

    /**
     * Opens the explicit pad editor over the app's private pad presets file.
     * Inline changes are persisted first (they are settings, as in the legacy
     * screen); a failure keeps the Settings screen and the draft, so nothing is
     * silently lost. A draft the editor itself already holds is kept as it is;
     * otherwise it is reopened so it shows what is on disk now.
     */
    fun openControls() {
        val inline = settingsPadEditor
        if (inline != null && inline.state.dirty) {
            launchIo {
                val saved = io { inline.save() }
                if (!saved) {
                    notice = Notice(inline.state.error ?: "The on-screen pad settings were not saved.", error = true)
                    return@launchIo
                }
                // The inline preferences are newer than an abandoned editor draft, so
                // the editor opens on the file rather than on stale geometry. Say so:
                // the draft is replaced, not discarded silently.
                enterControls(discardDraft = padEditor?.state?.dirty == true)
            }
        } else {
            enterControls()
        }
    }

    private fun enterControls(discardDraft: Boolean = false) {
        screen = LauncherScreen.CONTROLS
        val current = padEditor
        if (padOpening) return
        if (current != null && current.state.dirty) {
            if (!discardDraft) return
            padEditor = null
            notice = Notice(
                "The previous on-screen pad draft was replaced by the settings you just saved.",
                error = false,
            )
        }
        loadPadEditor()
    }

    /**
     * Loads the inline section's editor without leaving Settings. It is a
     * separate controller from the explicit editor's, so the two drafts never
     * overwrite each other.
     */
    fun ensureSettingsPadEditor() {
        if (settingsPadEditor != null || settingsPadOpening) return
        loadSettingsPadEditor()
    }

    private fun loadSettingsPadEditor() {
        settingsPadOpening = true
        launchIo {
            try {
                settingsPadEditor = io { PadEditorController.open(PadPresetsStore(repo.paths.padPresetsFile)) }
            } finally {
                settingsPadOpening = false
            }
        }
    }

    /** Re-reads the file for the inline section after the explicit editor; a dirty inline draft wins. */
    private fun refreshSettingsPadEditorFromDisk() {
        val current = settingsPadEditor ?: return
        if (current.state.dirty || settingsPadOpening) return
        loadSettingsPadEditor()
    }

    private fun loadPadEditor() {
        padOpening = true
        launchIo {
            try {
                padEditor = io { PadEditorController.open(PadPresetsStore(repo.paths.padPresetsFile)) }
            } finally {
                padOpening = false
            }
        }
    }

    /** Writes the inline section's draft when Settings is left; best effort, with a notice on failure. */
    private fun saveSettingsPadDraftIfDirty() {
        val editor = settingsPadEditor ?: return
        if (!editor.state.dirty) return
        launchIo {
            val saved = io { editor.save() }
            if (!saved) {
                notice = Notice(editor.state.error ?: "The on-screen pad settings were not saved.", error = true)
            }
        }
    }

    /** The controls screen leaves through [back]; a Save or Revert happens inside the editor. */
    val controlsReady: Boolean get() = padEditor != null

    fun dismissNotice() {
        notice = null
    }

    fun showError(message: String) {
        notice = Notice(message, error = true)
    }

    fun showInfo(message: String) {
        notice = Notice(message, error = false)
    }

    /** Clears a non-error notice after a short while, as the library's notices fade. */
    suspend fun fadeNotice(current: Notice) {
        if (current.error) return
        delay(NOTICE_MILLIS)
        if (notice == current) notice = null
    }

    // ---- internals --------------------------------------------------------

    private suspend fun loadAll() {
        try {
            settings = io { repo.settings() }
            settingsError = null
        } catch (e: IOException) {
            settingsError = e.message ?: "the settings could not be read"
        }
        try {
            library = io { repo.library() }
            libraryError = null
        } catch (e: IOException) {
            library = null
            libraryError = e.message ?: "the library could not be read"
        }
    }

    /** Runs a repository change on the IO dispatcher and applies the library it saved. */
    private fun libraryOp(block: () -> GameLibrary) {
        launchIo { library = io { block() } }
    }

    private fun launchIo(block: suspend () -> Unit) {
        scope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: IOException) {
                report("Could not finish", e)
            }
        }
    }

    private suspend fun <T> io(block: () -> T): T = withContext(Dispatchers.IO) { block() }

    /**
     * Routes a failure: damaged or newer library and settings files get their
     * own panel (they stay on disk untouched); anything else is a notice.
     */
    private fun report(prefix: String, e: IOException) {
        val file = when (e) {
            is CorruptStoreException -> e.file
            is UnsupportedVersionException -> e.file
            else -> null
        }
        val message = e.message ?: e.javaClass.simpleName
        when {
            file != null && file == repo.paths.libraryFile -> libraryError = message
            file != null && file == repo.paths.settingsFile -> settingsError = message
            else -> notice = Notice("$prefix: $message", error = true)
        }
    }

    private companion object {
        const val PROGRESS_EVERY = 25
        const val NOTICE_MILLIS = 4_000L
    }
}

private fun PendingLaunch.toGameLaunch(): GameLaunch = GameLaunch(gamePath = gameDir, title = title)

/** Shown when this build cannot start a game: the engine activity is not packaged. */
internal const val ENGINE_MISSING_MESSAGE = EngineGuard.ENGINE_MISSING
