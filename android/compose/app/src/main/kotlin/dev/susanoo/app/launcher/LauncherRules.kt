package dev.susanoo.app.launcher

import dev.susanoo.app.data.GameLibrary
import dev.susanoo.app.data.LibrarySection
import dev.susanoo.app.data.LibrarySession
import dev.susanoo.app.data.ScanReport
import dev.susanoo.app.data.Settings

/** The scan depth the settings screen offers (`settings.rs` UI: 1..8). */
val SCAN_DEPTH_RANGE = 1..8

/** Volumes the settings screen offers, in steps of [VOLUME_STEP]. */
const val VOLUME_STEP = 10

/** Why a library list is empty, when it is. */
enum class EmptyReason { NO_STORAGE_ACCESS, LIBRARY_EMPTY, NO_FAVORITES, NO_MATCHES }

/**
 * Pure rules of the launcher: no Android and no file I/O, so they are unit
 * tested on the JVM. Screens and the controller call these; they never decide
 * anything themselves.
 */
object LauncherRules {
    /** [settings] with [path] added to the extra scan roots, or the same object when it is already there. */
    fun withScanRoot(settings: Settings, path: String): Settings {
        if (settings.scanRoots.contains(path)) return settings
        return settings.copy(scanRoots = settings.scanRoots + path)
    }

    /** [settings] without [path] in the extra scan roots. */
    fun withoutScanRoot(settings: Settings, path: String): Settings =
        settings.copy(scanRoots = settings.scanRoots.filter { it != path })

    /** [current] moved by [delta] and clamped to [SCAN_DEPTH_RANGE]. */
    fun stepDepth(current: Int, delta: Int): Int =
        (current + delta).coerceIn(SCAN_DEPTH_RANGE.first, SCAN_DEPTH_RANGE.last)

    /** [current] moved by one [VOLUME_STEP] in [delta]'s direction, clamped to 0..100. */
    fun stepVolume(current: Int, delta: Int): Int =
        (current + delta * VOLUME_STEP).coerceIn(0, 100)

    /** [ids] with the two entries [a] and [b] exchanged (both must be present; otherwise [ids] unchanged). */
    fun swapOrder(ids: List<String>, a: String, b: String): List<String> {
        val i = ids.indexOf(a)
        val j = ids.indexOf(b)
        if (i < 0 || j < 0 || i == j) return ids
        return ids.toMutableList().also {
            it[i] = b
            it[j] = a
        }
    }

    /**
     * The one-line result of a scan, shown as a notice. Lists the counts and
     * the number of problems the scan went past.
     */
    fun describeScan(report: ScanReport): String {
        val m = report.merge
        val text = "Scan finished: ${m.added} added, ${m.updated} updated, " +
            "${m.unchanged} unchanged, ${m.removed} removed"
        val issues = report.issues.size
        return if (issues == 0) "$text." else "$text. $issues folder(s) could not be read."
    }

    /**
     * Why the list is empty, or `null` when it has games to show. The order
     * matters: a missing storage permission explains an empty library first.
     */
    fun emptyReason(
        library: GameLibrary,
        section: LibrarySection,
        search: String,
        storageAccess: Boolean,
        shownCount: Int,
    ): EmptyReason? {
        if (shownCount > 0) return null
        if (search.isNotBlank()) return EmptyReason.NO_MATCHES
        if (section == LibrarySection.FAVORITES) return EmptyReason.NO_FAVORITES
        if (library.size == 0 && !storageAccess) return EmptyReason.NO_STORAGE_ACCESS
        return EmptyReason.LIBRARY_EMPTY
    }

    /** The session record of the screen being left (no pending launch). */
    fun sessionOf(section: LibrarySection, search: String, scroll: Int): LibrarySession =
        LibrarySession(section = section.key, search = search, scroll = scroll.toFloat())
}
