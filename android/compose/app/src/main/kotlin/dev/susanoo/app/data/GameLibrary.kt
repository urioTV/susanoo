package dev.susanoo.app.data

import java.io.File
import java.nio.file.Files
import java.nio.file.InvalidPathException
import java.nio.file.Path
import java.nio.file.Paths
import java.util.Collections
import org.json.JSONArray
import org.json.JSONObject

/** Library format version, as `library.rs` writes it. */
const val LIBRARY_VERSION = 1

/** What a scan changed in the library (`library::MergeReport`). */
data class MergeReport(
    val added: Int = 0,
    val updated: Int = 0,
    val unchanged: Int = 0,
    val removed: Int = 0,
)

/**
 * The games the launcher knows, in the player's order (`library::GameLibrary`).
 *
 * The order of [games] is the display order and is kept as [GameEntry.manualOrder]
 * (0, 1, 2 … with no gaps). Favourites are a flag on the entry. [unknown] keeps
 * the top-level fields this version does not know, as their JSON text.
 *
 * Mutations change this object only; [LibraryStore.save] writes it.
 */
class GameLibrary(games: List<GameEntry> = emptyList(), internal val unknown: Map<String, String> = emptyMap()) {
    private val entries: MutableList<GameEntry> = games.toMutableList()

    init {
        renumber()
    }

    /** The games in display order. The list is a read-only view. */
    val games: List<GameEntry>
        get() = Collections.unmodifiableList(entries)

    val size: Int
        get() = entries.size

    /** The game with [id], or `null`. */
    operator fun get(id: String): GameEntry? = entries.firstOrNull { it.id == id }

    /** Appends [entry] at the end of the order. Returns `false` if its id is already here. */
    fun add(entry: GameEntry): Boolean {
        if (get(entry.id) != null) return false
        entries += entry.copy(manualOrder = entries.size)
        return true
    }

    /** Removes a game; the games after it move up. Returns `false` if there was no such game. */
    fun remove(id: String): Boolean {
        val removed = entries.removeAll { it.id == id }
        renumber()
        return removed
    }

    /** Exchanges the places of two games. Returns `false` if either id is unknown. */
    fun swapOrder(first: String, second: String): Boolean {
        val a = entries.indexOfFirst { it.id == first }
        val b = entries.indexOfFirst { it.id == second }
        if (a < 0 || b < 0) return false
        Collections.swap(entries, a, b)
        renumber()
        return true
    }

    /**
     * Replaces the game with [id] by `change(game)`. The identifier and the
     * manual order are kept whatever [change] returns. Returns `false` if there
     * is no such game.
     */
    fun update(id: String, change: (GameEntry) -> GameEntry): Boolean {
        val index = entries.indexOfFirst { it.id == id }
        if (index < 0) return false
        val before = entries[index]
        entries[index] = change(before).copy(id = before.id, manualOrder = before.manualOrder)
        return true
    }

    /** Sets the favourite flag. Returns `false` if there is no such game. */
    fun setFavorite(id: String, favorite: Boolean): Boolean {
        val index = entries.indexOfFirst { it.id == id }
        if (index < 0) return false
        entries[index] = entries[index].copy(favorite = favorite)
        return true
    }

    /** The favourites, in display order. */
    fun favorites(): List<GameEntry> = entries.filter { it.favorite }

    /**
     * Puts the ids in [order] first, in that order. Games not listed keep their
     * place after them. Unknown and repeated ids are ignored.
     */
    fun reorder(order: List<String>) {
        val reordered = ArrayList<GameEntry>(entries.size)
        for (id in order) {
            if (reordered.any { it.id == id }) continue
            entries.firstOrNull { it.id == id }?.let(reordered::add)
        }
        for (entry in entries) {
            if (reordered.none { it.id == entry.id }) reordered += entry
        }
        entries.clear()
        entries += reordered
        renumber()
    }

    /**
     * Merges a scan into the library (`GameLibrary::merge_scan`).
     *
     * - New games go to the end; a rescan never reorders.
     * - Existing games get their path, executable, engine, saves and modification
     *   time from the scan. A title is filled only when it is blank, and a cover
     *   only when the scan found one. Favourites, runtime, icon and a title the
     *   player set are kept.
     * - A game the scan did not find is dropped only when its folder lies under a
     *   root that was walked: a disconnected card says nothing about its games.
     */
    fun mergeScan(scanned: List<GameEntry>, scannedRoots: List<String>): MergeReport {
        var added = 0
        var updated = 0
        var unchanged = 0

        for (candidate in scanned) {
            val index = entries.indexOfFirst { it.id == candidate.id }
            if (index < 0) {
                entries += candidate.copy(manualOrder = entries.size)
                added++
                continue
            }
            val before = entries[index]
            val after = before.copy(
                path = candidate.path,
                executable = candidate.executable,
                engine = candidate.engine,
                versionId = candidate.versionId,
                saves = candidate.saves,
                lastModified = candidate.lastModified,
                title = if (before.title.isBlank() && candidate.title.isNotBlank()) candidate.title else before.title,
                cover = candidate.cover ?: before.cover,
            )
            entries[index] = after
            if (after == before) unchanged++ else updated++
        }

        val scannedIds = scanned.map { it.id }.toSet()
        val roots = scannedRoots.mapNotNull { pathOrNull(it) }
        val before = entries.size
        entries.removeAll { existing ->
            val path = pathOrNull(existing.path) ?: return@removeAll false
            val underScannedRoot = roots.any { path.startsWith(it) }
            underScannedRoot && existing.id !in scannedIds
        }
        renumber()

        return MergeReport(added = added, updated = updated, unchanged = unchanged, removed = before - entries.size)
    }

    /** Makes `manualOrder` match each game's position. */
    private fun renumber() {
        for (index in entries.indices) {
            if (entries[index].manualOrder != index) {
                entries[index] = entries[index].copy(manualOrder = index)
            }
        }
    }

    private fun pathOrNull(text: String): Path? = try {
        Paths.get(text)
    } catch (invalid: InvalidPathException) {
        null
    }
}

/** The JSON form of [GameLibrary]. */
internal object LibraryFormat {
    private val knownKeys = setOf("version", "games")
    private val entryKeys = setOf(
        "id", "path", "title", "executable", "icon", "cover", "engine", "version_id",
        "saves", "last_modified", "runtime", "favorite", "last_played", "manual_order",
    )

    fun decode(json: JSONObject): GameLibrary {
        val games = Fields(json).optArray("games")?.let { array ->
            (0 until array.length()).map { index ->
                val entry = array.optJSONObject(index)
                    ?: throw SchemaException("games[$index]: expected an object")
                decodeEntry(entry)
            }
        } ?: emptyList()
        // Stable sort: files written before the manual order existed carry 0
        // everywhere and keep the sequence they were saved in.
        return GameLibrary(games.sortedBy { it.manualOrder }, unknownFields(json, knownKeys))
    }

    fun encode(library: GameLibrary): JSONObject {
        val games = JSONArray()
        for (entry in library.games) games.put(encodeEntry(entry))
        return JSONObject()
            .putUnknown(library.unknown)
            .put("version", LIBRARY_VERSION)
            .put("games", games)
    }

    private fun decodeEntry(json: JSONObject): GameEntry {
        val fields = Fields(json)
        val engineKey = fields.optString("engine")
        val runtimeKey = fields.optString("runtime")
        return GameEntry(
            id = fields.optString("id") ?: throw SchemaException("id: missing"),
            path = fields.optString("path") ?: throw SchemaException("path: missing"),
            title = fields.string("title", ""),
            executable = fields.optString("executable"),
            icon = fields.optString("icon"),
            cover = fields.optString("cover"),
            engine = engineKey?.let { Engine.parse(it) ?: throw SchemaException("engine: unknown \"$it\"") }
                ?: Engine.UNKNOWN,
            versionId = fields.optLong("version_id"),
            saves = fields.int("saves", 0, 0, Int.MAX_VALUE),
            lastModified = fields.optLong("last_modified", NON_NEGATIVE),
            runtime = runtimeKey?.let { RuntimeMode.parse(it) ?: throw SchemaException("runtime: unknown \"$it\"") }
                ?: RuntimeMode.AUTO,
            favorite = fields.boolean("favorite", false),
            lastPlayed = fields.optLong("last_played", NON_NEGATIVE),
            manualOrder = fields.int("manual_order", 0, 0, Int.MAX_VALUE),
            unknown = unknownFields(json, entryKeys),
        )
    }

    private fun encodeEntry(entry: GameEntry): JSONObject {
        val json = JSONObject()
            .putUnknown(entry.unknown)
            .put("id", entry.id)
            .put("path", entry.path)
            .put("title", entry.title)
        // Optional values are left out when absent, as serde's skip_serializing_if
        // does; the ones serde writes as null are written as null.
        entry.executable?.let { json.put("executable", it) }
        entry.icon?.let { json.put("icon", it) }
        entry.cover?.let { json.put("cover", it) }
        entry.lastPlayed?.let { json.put("last_played", it) }
        return json
            .put("engine", entry.engine.key)
            .put("version_id", entry.versionId ?: JSONObject.NULL)
            .put("saves", entry.saves)
            .put("last_modified", entry.lastModified ?: JSONObject.NULL)
            .put("runtime", entry.runtime.key)
            .put("favorite", entry.favorite)
            .put("manual_order", entry.manualOrder)
    }
}

/**
 * The library file (`game-library.json`).
 *
 * [load] returns an empty library when there is no file. [save] writes it
 * atomically, and refuses (throws) when the file on disk is corrupt or newer.
 */
class LibraryStore(private val file: File) {
    @Throws(StoreException::class)
    fun load(): GameLibrary {
        val json = JsonFile.read(file, LIBRARY_VERSION) ?: return GameLibrary()
        return JsonFile.decode(file) { LibraryFormat.decode(json) }
    }

    @Throws(StoreException::class)
    fun save(library: GameLibrary) {
        if (Files.isRegularFile(file.toPath())) load()
        JsonFile.write(file, LibraryFormat.encode(library))
    }
}
