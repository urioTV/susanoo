package dev.susanoo.app.launcher

import java.io.File
import java.io.IOException

/**
 * The debug-only direct game path: a game folder given to [LauncherActivity]
 * in the intent extra [EXTRA], so the harness can start a game without
 * touching the library. It is honoured only when the running application is
 * debuggable (`ApplicationInfo.FLAG_DEBUGGABLE`); a release build ignores the
 * extra entirely. The path is canonicalised and must be a readable directory.
 */
object DebugGameDir {
    const val EXTRA = "dev.susanoo.app.extra.DEBUG_GAME_DIR"

    sealed interface Resolution {
        /** No extra, or the build is not debuggable: nothing to do. */
        data object Absent : Resolution

        /** A readable directory, canonical. */
        data class Accept(val dir: File) : Resolution

        /** The extra was given in a debuggable build but cannot be used. */
        data class Reject(val reason: String) : Resolution
    }

    /**
     * Decides what to do with the raw extra. [debuggable] must be the
     * application's `FLAG_DEBUGGABLE`, never a build constant.
     */
    fun resolve(raw: String?, debuggable: Boolean): Resolution {
        if (raw == null || !debuggable) return Resolution.Absent
        if (raw.isBlank()) return Resolution.Reject("$EXTRA is empty")
        val canonical = try {
            File(raw).canonicalFile
        } catch (e: IOException) {
            return Resolution.Reject("$EXTRA cannot be resolved: ${e.message}")
        }
        if (!canonical.isDirectory) return Resolution.Reject("not a directory: ${canonical.path}")
        if (!canonical.canRead()) return Resolution.Reject("not readable: ${canonical.path}")
        return Resolution.Accept(canonical)
    }
}
