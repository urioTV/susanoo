package dev.susanoo.app.data

import java.io.File
import java.util.Locale

/** The RGSS runtime a game was built for, as far as its files tell (`metadata::Engine`). */
enum class Engine(val key: String, val short: String, val rgss: String) {
    /** The runtime could not be identified. */
    UNKNOWN("unknown", "?", ""),
    RGSS1("rgss1", "XP", "RGSS1"),
    RGSS2("rgss2", "VX", "RGSS2"),
    RGSS3("rgss3", "VX Ace", "RGSS3");

    companion object {
        /** The engine stored under [key], or `null` for a name this version does not know. */
        fun parse(key: String): Engine? = values().firstOrNull { it.key == key }
    }
}

/** The runtime a game is launched with (`entry::RuntimeMode`). */
enum class RuntimeMode(val key: String, val label: String) {
    /** Picked from the game's files. */
    AUTO("auto", "Auto"),
    RUBY18("ruby18", "Ruby 1.8"),
    RUBY3_CLEAN("ruby3_clean", "Ruby 3"),
    RUBY3_PLUS("ruby3_plus", "Ruby 3+"),
    RUBY3_ADAPTED("ruby3_adapted", "Ruby 1.8+ (adapted)");

    companion object {
        /** The mode stored under [key], or `null` for a name this version does not know. */
        fun parse(key: String): RuntimeMode? = values().firstOrNull { it.key == key }
    }
}

/**
 * A game in the library (`entry::GameEntry`).
 *
 * [id] is [stableId] of [path]: it survives restarts and updates, so favourites
 * and per-game saves stay attached to the game. [path] is the game's folder,
 * as the scan found it. [unknown] keeps the fields this version does not know,
 * as their JSON text, and is written back on save.
 */
data class GameEntry(
    val id: String,
    val path: String,
    /** The title to show; empty when none was found. See [displayTitle]. */
    val title: String = "",
    /** `Game.exe`, if the game is unpacked. */
    val executable: String? = null,
    val icon: String? = null,
    val cover: String? = null,
    val engine: Engine = Engine.UNKNOWN,
    /** `version_id` from `Data/System.rxdata`; `null` when the file is absent or malformed. */
    val versionId: Long? = null,
    /** Number of saves found. */
    val saves: Int = 0,
    /** The game folder's modification time, in seconds since the epoch. */
    val lastModified: Long? = null,
    val runtime: RuntimeMode = RuntimeMode.AUTO,
    val favorite: Boolean = false,
    /** Time of the last launch, in seconds since the epoch. */
    val lastPlayed: Long? = null,
    /** Position in the player's order, from 0 with no gaps. */
    val manualOrder: Int = 0,
    val unknown: Map<String, String> = emptyMap(),
) {
    /** The title to show: [title], or the folder name when the title is blank. */
    fun displayTitle(): String {
        if (title.trim().isNotEmpty()) return title
        return File(path).name.ifEmpty { path }
    }

    /**
     * The one small line under a card: the engine (or the runtime when the
     * player picked one), and the save count. Mirrors `GameEntry::meta_line`.
     */
    fun metaLine(): String {
        val parts = mutableListOf<String>()
        if (engine != Engine.UNKNOWN) {
            parts += engine.short.uppercase(Locale.ROOT)
        } else if (runtime != RuntimeMode.AUTO) {
            parts += runtime.label.uppercase(Locale.ROOT)
        }
        if (saves > 0) {
            parts += if (saves == 1) "1 SAVE" else "$saves SAVES"
        }
        return parts.joinToString(" · ")
    }

    companion object {
        /** A new entry for [path], with its identifier set and every other field at its default. */
        fun of(path: String): GameEntry = GameEntry(id = stableId(path), path = path)
    }
}

/**
 * The identifier of a game folder: FNV-1a 64 over the UTF-8 bytes of the path
 * with `\` replaced by `/`, as 16 lowercase hex digits. Identical to
 * `susanoo_core::entry::stable_id`; the test `StableIdTest` pins the values.
 */
fun stableId(path: String): String {
    var hash = FNV_OFFSET_BASIS
    for (byte in path.replace('\\', '/').toByteArray(Charsets.UTF_8)) {
        hash = hash xor (byte.toLong() and 0xff)
        hash *= FNV_PRIME
    }
    return String.format(Locale.ROOT, "%016x", hash)
}

private val FNV_OFFSET_BASIS = 0xcbf29ce484222325UL.toLong()
private const val FNV_PRIME = 0x100000001b3L
