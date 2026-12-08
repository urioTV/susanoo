package dev.susanoo.app.data

import java.io.File
import java.io.IOException

/** The result of a scan that was merged into the library. */
data class ScanReport(
    val merge: MergeReport,
    /** Problems the scan went past (unreadable folders, a root that is gone). */
    val issues: List<ScanIssue>,
    /** The roots that were walked. */
    val roots: List<String>,
    /** The library as saved. */
    val library: GameLibrary,
)

/**
 * The launcher's one entry point to its data: settings, library, session and
 * scan. Every call reads what is on disk, applies the change and writes it
 * back, so there is no cached state to go stale between two screens.
 *
 * Threading: every public method is `synchronized` on this object. Call them
 * from a background thread, never the UI thread: [scan] walks storage, which can
 * take seconds on a card.
 *
 * Errors: methods throw [StoreException] (a corrupt or newer file, see the
 * subclasses) or [IOException]. Nothing is overwritten on error; show the
 * message and leave the data as it is.
 */
class LibraryRepository(val paths: SusanooPaths) {
    private val settingsStore = SettingsStore(paths.settingsFile)
    private val libraryStore = LibraryStore(paths.libraryFile)
    private val sessionStore = LibrarySessionStore(paths.sessionFile)
    private val scanner = GameScanner(paths.savesDir, paths.coversDir)

    /** The settings. A missing file gives the defaults. */
    @Synchronized
    @Throws(IOException::class)
    fun settings(): Settings = settingsStore.load()

    /** Applies [edit] to the stored settings and returns what is now stored. */
    @Synchronized
    @Throws(IOException::class)
    fun updateSettings(edit: (Settings) -> Settings): Settings = settingsStore.update(edit)

    /** The library as stored. A missing file is an empty library. */
    @Synchronized
    @Throws(IOException::class)
    fun library(): GameLibrary = libraryStore.load()

    /**
     * Re-reads the library, applies [edit] and saves it. Returns the saved
     * library. Use this for any change not covered by the helpers below.
     */
    @Synchronized
    @Throws(IOException::class)
    fun editLibrary(edit: (GameLibrary) -> Unit): GameLibrary {
        val library = libraryStore.load()
        edit(library)
        libraryStore.save(library)
        return library
    }

    /** Sets the favourite flag. Returns the saved library. */
    @Throws(IOException::class)
    fun setFavorite(id: String, favorite: Boolean): GameLibrary =
        editLibrary { it.setFavorite(id, favorite) }

    /**
     * Moves a game one place: [delta] -1 is up (earlier) and +1 is down. A move
     * past either end does nothing. Returns the saved library.
     */
    @Throws(IOException::class)
    fun moveGame(id: String, delta: Int): GameLibrary = editLibrary { library ->
        val index = library.games.indexOfFirst { it.id == id }
        val target = index + delta
        if (index >= 0 && target in library.games.indices) {
            library.swapOrder(id, library.games[target].id)
        }
    }

    /** Puts the games in [ids] order first, the rest after. Returns the saved library. */
    @Throws(IOException::class)
    fun reorder(ids: List<String>): GameLibrary = editLibrary { it.reorder(ids) }

    /**
     * Removes a game from the library only. Its folder is never touched, and a
     * later scan finds it again. Returns the saved library.
     */
    @Throws(IOException::class)
    fun removeFromLibrary(id: String): GameLibrary = editLibrary { it.remove(id) }

    /** Records a launch at [unixSeconds] (seconds since the epoch). Returns the saved library. */
    @Throws(IOException::class)
    fun markPlayed(id: String, unixSeconds: Long): GameLibrary = editLibrary { library ->
        library.update(id) { it.copy(lastPlayed = unixSeconds) }
    }

    /**
     * Scans storage and merges the result into the library, then saves it.
     *
     * With no arguments the roots are [defaultRoots] and the depth is the
     * settings' `scanDepth`. [progress] receives the visited-directory count.
     */
    @Throws(IOException::class)
    fun scan(
        roots: List<StorageRoot>? = null,
        options: ScanOptions? = null,
        progress: (Int) -> Unit = {},
    ): ScanReport = synchronized(this) {
        val settings = settingsStore.load()
        val outcome = scanner.scan(
            roots ?: defaultRoots(settings),
            options ?: ScanOptions(maxDepth = settings.scanDepth),
            progress,
        )
        val library = libraryStore.load()
        val merge = library.mergeScan(outcome.entries, outcome.roots)
        libraryStore.save(library)
        ScanReport(merge, outcome.issues, outcome.roots, library)
    }

    /** Saves the session of the screen the player is leaving. See [LibrarySessionStore.save]. */
    @Synchronized
    @Throws(IOException::class)
    fun saveSession(session: LibrarySession) = sessionStore.save(session)

    /** Takes the one-shot session of the return from a game. See [LibrarySessionStore.take]. */
    @Synchronized
    @Throws(IOException::class)
    fun takeSession(): SessionTake = sessionStore.take()

    /** Removes the session record. */
    @Synchronized
    @Throws(IOException::class)
    fun clearSession() = sessionStore.clear()

    /**
     * The roots a default scan walks: the Android shared storage (when readable)
     * and the settings' extra roots, which must exist. Duplicates are dropped.
     */
    fun defaultRoots(settings: Settings = Settings()): List<StorageRoot> {
        val roots = mutableListOf<StorageRoot>()
        roots += StorageRoots.android()
        for (path in settings.scanRoots) {
            if (roots.none { it.path == path }) roots += StorageRoot(path, File(path).name.ifEmpty { path })
        }
        return roots.filter { File(it.path).isDirectory }
    }
}
