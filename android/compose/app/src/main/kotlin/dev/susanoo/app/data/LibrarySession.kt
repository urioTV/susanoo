package dev.susanoo.app.data

import java.io.File
import java.nio.file.Files
import org.json.JSONObject

/** Session record format version, as `session.rs` writes it. */
const val SESSION_VERSION = 1

/**
 * A game the library asked for in a process that could not run it (a PLAY
 * that needed a fresh process). The process that comes back starts it, once.
 * Mirrors `session::PendingLaunch`.
 */
data class PendingLaunch(
    /** Folder holding `Game.ini`. */
    val gameDir: String,
    /** Susanoo's engine settings for that game (`susanoo-engine.json`). */
    val configPath: String,
    /** Title for the window. */
    val title: String,
    val unknown: Map<String, String> = emptyMap(),
)

/**
 * What the library was showing when a game started (`session::LibrarySession`).
 *
 * [section] is `library` or `favorites`; [search] is the filter; [scroll] is in
 * points. [launch] is a game to start, if one was asked for. An empty session
 * is not written at all.
 */
data class LibrarySession(
    val section: String = "",
    val search: String = "",
    val scroll: Float = 0f,
    val launch: PendingLaunch? = null,
    val unknown: Map<String, String> = emptyMap(),
) {
    /** Whether there is nothing to come back to. */
    val isEmpty: Boolean
        get() = section.isEmpty() && search.isEmpty() && scroll <= 0f && launch == null

    /** The same session, carrying [launch]. */
    fun withLaunch(launch: PendingLaunch?): LibrarySession = copy(launch = launch)
}

/** What [LibrarySessionStore.take] found. */
sealed interface SessionTake {
    /** There was no record. */
    object None : SessionTake

    /** The record of the one return, now removed from disk. */
    data class Restored(val session: LibrarySession) : SessionTake

    /**
     * The record was unreadable. It was moved to [moved] (kept, never deleted):
     * the player gets the library at its defaults and the data is still there.
     */
    data class Quarantined(val moved: File, val reason: String) : SessionTake

    /** The record is from a newer Susanoo. It is left in place. */
    data class Unsupported(val version: Int) : SessionTake
}

/**
 * The session record (`library-session.json`), next to the library and the
 * settings. It is best effort: the return from a game is worth a scroll offset
 * or a filter, never the start of the game itself.
 */
class LibrarySessionStore(private val file: File) {
    /**
     * Writes [session]. An empty session removes the record instead, so the next
     * process opens the library at its defaults. Throws when the file on disk is
     * corrupt or newer, since it must not be overwritten.
     */
    @Throws(StoreException::class)
    fun save(session: LibrarySession) {
        if (session.isEmpty) {
            clear()
            return
        }
        // Refuses a corrupt or newer record: reading it throws before anything is written.
        JsonFile.read(file, SESSION_VERSION)?.let { existing ->
            JsonFile.decode(file) { SessionFormat.decode(existing) }
        }
        JsonFile.write(file, SessionFormat.encode(session))
    }

    /**
     * Takes the record: reads it and removes it, so it is the one-shot record of
     * exactly one return. A corrupt record is moved aside, never deleted; a newer
     * one is left alone.
     */
    @Throws(java.io.IOException::class)
    fun take(): SessionTake {
        if (!file.isFile) return SessionTake.None
        val session = try {
            val json = JsonFile.read(file, SESSION_VERSION) ?: return SessionTake.None
            JsonFile.decode(file) { SessionFormat.decode(json) }
        } catch (newer: UnsupportedVersionException) {
            return SessionTake.Unsupported(newer.version)
        } catch (corrupt: CorruptStoreException) {
            return quarantine(corrupt.message ?: "unreadable")
        }
        clear()
        return if (session.isEmpty) SessionTake.None else SessionTake.Restored(session)
    }

    /** Removes the record, if there is one. */
    @Throws(java.io.IOException::class)
    fun clear() {
        Files.deleteIfExists(file.toPath())
    }

    private fun quarantine(reason: String): SessionTake {
        val moved = File(file.parentFile, "${file.name}.corrupt-${System.currentTimeMillis()}")
        Files.move(file.toPath(), moved.toPath())
        return SessionTake.Quarantined(moved, reason)
    }
}

/** The JSON form of [LibrarySession]. */
internal object SessionFormat {
    private val knownKeys = setOf("version", "section", "search", "scroll", "launch")
    private val knownLaunchKeys = setOf("game_dir", "config_path", "title")

    fun decode(json: JSONObject): LibrarySession {
        val fields = Fields(json)
        val launch = fields.optObject("launch")?.let { decodeLaunch(it) }
        return LibrarySession(
            section = fields.string("section", ""),
            search = fields.string("search", ""),
            scroll = fields.optFloat("scroll") ?: 0f,
            launch = launch,
            unknown = unknownFields(json, knownKeys),
        )
    }

    fun encode(session: LibrarySession): JSONObject {
        val launch = session.launch?.let { encodeLaunch(it) } ?: JSONObject.NULL
        return JSONObject()
            .putUnknown(session.unknown)
            .put("version", SESSION_VERSION)
            .put("section", session.section)
            .put("search", session.search)
            .put("scroll", session.scroll)
            .put("launch", launch)
    }

    private fun decodeLaunch(json: JSONObject): PendingLaunch {
        val fields = Fields(json)
        return PendingLaunch(
            gameDir = fields.optString("game_dir") ?: throw SchemaException("launch.game_dir: missing"),
            configPath = fields.optString("config_path") ?: throw SchemaException("launch.config_path: missing"),
            title = fields.optString("title") ?: throw SchemaException("launch.title: missing"),
            unknown = unknownFields(json, knownLaunchKeys),
        )
    }

    private fun encodeLaunch(launch: PendingLaunch): JSONObject = JSONObject()
        .putUnknown(launch.unknown)
        .put("game_dir", launch.gameDir)
        .put("config_path", launch.configPath)
        .put("title", launch.title)
}
