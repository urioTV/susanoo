package dev.susanoo.app.data

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Path
import java.util.Locale

/**
 * What a game's own files say about it (`metadata::GameMetadata`): the title
 * (`Game.ini`, else `System.rxdata`), the version id, the engine, the saves and
 * the folder's modification time.
 */
internal data class GameMetadata(
    val title: String?,
    val engine: Engine,
    val saves: Int,
    val modified: Long?,
    val versionId: Long? = null,
) {
    companion object {
        /**
         * Reads what [dir] offers without failing on missing or unreadable files.
         * [savesDir] is the per-game save root (`$dataDir/saves`).
         */
        fun read(dir: File, savesDir: File): GameMetadata {
            val directory = dir.toPath()
            val modified = try {
                Files.getLastModifiedTime(directory).toMillis() / 1000
            } catch (unreadable: IOException) {
                null
            }

            var iniTitle: String? = null
            var library: String? = null
            val files = regularFiles(directory)
            for (path in files) {
                if (!path.fileName.toString().equals("Game.ini", ignoreCase = true)) continue
                val bytes = readIni(path) ?: continue
                val text = decodeIni(bytes)
                iniTitle = iniValue(text, "title")
                library = iniValue(text, "library")
            }

            val engine = engineFromLibrary(library)
                ?: archiveEngine(files)
                ?: Engine.UNKNOWN

            // Like metadata.rs: Game.ini wins for the title; System.rxdata
            // supplies it only when the INI has none, and always the version.
            val system = SystemRxdata.read(dir)

            return GameMetadata(
                title = iniTitle ?: system?.gameTitle,
                engine = engine,
                saves = countSaves(dir, gameDataDir(dir, savesDir)),
                modified = modified,
                versionId = system?.versionId,
            )
        }

        /** Game.ini larger than this is not read: a real one is a few hundred bytes. */
        private const val MAX_INI_BYTES: Long = 1024L * 1024

        /** The bytes of an INI file, or `null` when it is unreadable or too large. */
        private fun readIni(path: Path): ByteArray? = try {
            if (Files.size(path) > MAX_INI_BYTES) null else Files.readAllBytes(path)
        } catch (unreadable: IOException) {
            null
        }
    }
}

/**
 * Decodes an INI file the way `title.rs` and `metadata.rs` do: a UTF-16 byte
 * order mark selects UTF-16, a UTF-8 mark is dropped, and anything else is read
 * as UTF-8 with replacement characters.
 */
internal fun decodeIni(bytes: ByteArray): String {
    if (bytes.size >= 2 && bytes[0] == 0xFF.toByte() && bytes[1] == 0xFE.toByte()) {
        return String(bytes, 2, bytes.size - 2, Charsets.UTF_16LE)
    }
    if (bytes.size >= 2 && bytes[0] == 0xFE.toByte() && bytes[1] == 0xFF.toByte()) {
        return String(bytes, 2, bytes.size - 2, Charsets.UTF_16BE)
    }
    val start = if (bytes.size >= 3 && bytes[0] == 0xEF.toByte() && bytes[1] == 0xBB.toByte() && bytes[2] == 0xBF.toByte()) 3 else 0
    return String(bytes, start, bytes.size - start, Charsets.UTF_8)
}

/**
 * The value of `key` in the `[Game]` section, or `null`. Blank lines and lines
 * starting with `;` or `#` are skipped; the section and key names are
 * case-insensitive; the value is trimmed and must not be empty.
 */
internal fun iniValue(text: String, key: String): String? {
    var section = ""
    for (raw in text.lines()) {
        val line = raw.trim().trimStart('\uFEFF')
        if (line.isEmpty() || line.startsWith(";") || line.startsWith("#")) continue
        if (line.length >= 2 && line.startsWith("[") && line.endsWith("]")) {
            section = line.substring(1, line.length - 1).trim().lowercase(Locale.ROOT)
            continue
        }
        if (section != "game") continue
        val separator = line.indexOf('=')
        if (separator < 0) continue
        if (line.substring(0, separator).trim().equals(key, ignoreCase = true)) {
            val value = line.substring(separator + 1).trim()
            if (value.isNotEmpty()) return value
        }
    }
    return null
}

/** The engine a `Library=` value names, such as `System\RGSS104E.dll`; `null` when none does. */
internal fun engineFromLibrary(value: String?): Engine? {
    if (value == null) return null
    val name = value.split('\\', '/').last().uppercase(Locale.ROOT)
    return when {
        name.startsWith("RGSS10") || name.startsWith("RGSS1") -> Engine.RGSS1
        name.startsWith("RGSS20") -> Engine.RGSS2
        name.startsWith("RGSS30") -> Engine.RGSS3
        else -> null
    }
}

/** The engine of the first RGSS archive in the folder, by its extension. */
private fun archiveEngine(files: List<Path>): Engine? {
    for (path in files) {
        val extension = path.fileName.toString().substringAfterLast('.', "").lowercase(Locale.ROOT)
        when (extension) {
            "rgssad" -> return Engine.RGSS1
            "rgss2a" -> return Engine.RGSS2
            "rgss3a" -> return Engine.RGSS3
        }
    }
    return null
}

/**
 * The folder the saves of the game at [gameDir] live in:
 * `saves/<folder name>-<first 8 hex digits of the canonical path's id>`, with
 * the name cut to 48 characters of `[A-Za-z0-9_-]`. Mirrors `engine::game_data_dir`.
 */
fun gameDataDir(gameDir: File, savesDir: File): File {
    val canonical = try {
        gameDir.canonicalPath
    } catch (unreadable: IOException) {
        gameDir.path
    }
    val mapped = StringBuilder()
    gameDir.name.codePoints().forEach { codePoint ->
        val keep = codePoint < 128 && (
            Character.isLetterOrDigit(codePoint) || codePoint == '-'.code || codePoint == '_'.code
            )
        mapped.append(if (keep) codePoint.toChar() else '-')
    }
    val name = mapped.toString().take(48).trim('-').ifEmpty { "game" }
    return File(savesDir, "$name-${stableId(canonical).substring(0, 8)}")
}

/**
 * Counts the saves of a game: save files in its data folder, and the RPG Maker
 * and Pokémon Essentials names in the game folder. Names are counted once, by
 * their lowercase ASCII form (`engine::count_saves`).
 */
private fun countSaves(gameDir: File, dataDir: File): Int {
    val names = HashSet<String>()
    for (name in regularFileNames(dataDir.toPath())) {
        val lower = asciiLower(name)
        if (hasSaveExtension(lower)) names += lower
    }
    for (name in regularFileNames(gameDir.toPath())) {
        val lower = asciiLower(name)
        if (isSaveName(lower)) names += lower
    }
    return names.size
}

private val SAVE_EXTENSIONS = setOf("rxdata", "rvdata", "rvdata2")

/** Whether a lowercase name has one of the three save extensions, with a stem. */
internal fun hasSaveExtension(lower: String): Boolean {
    val dot = lower.lastIndexOf('.')
    return dot > 0 && lower.substring(dot + 1) in SAVE_EXTENSIONS
}

/** RPG Maker writes `SaveN`; Pokémon Essentials writes `Game` and `Game_N`. `lower` is lowercase. */
internal fun isSaveName(lower: String): Boolean {
    val dot = lower.lastIndexOf('.')
    if (dot < 0) return false
    val stem = lower.substring(0, dot)
    val named = stem == "game" ||
        (stem.startsWith("game_") && isDigits(stem.substring(5))) ||
        (stem.startsWith("save") && isDigits(stem.substring(4)))
    return named && lower.substring(dot + 1) in SAVE_EXTENSIONS
}

private fun isDigits(text: String): Boolean = text.isNotEmpty() && text.all { it in '0'..'9' }

/** Lowercases ASCII letters only, as Rust's `to_ascii_lowercase`. */
internal fun asciiLower(text: String): String = buildString(text.length) {
    for (char in text) append(if (char in 'A'..'Z') char + 32 else char)
}

/** Names of the regular files directly in [dir] (symbolic links are not followed). */
private fun regularFileNames(dir: Path): List<String> = regularFiles(dir).map { it.fileName.toString() }

/** The regular files directly in [dir], sorted by name. Empty when [dir] cannot be read. */
internal fun regularFiles(dir: Path): List<Path> = try {
    Files.newDirectoryStream(dir).use { stream ->
        stream
            .filter { Files.isRegularFile(it, LinkOption.NOFOLLOW_LINKS) }
            .sortedBy { it.fileName.toString() }
    }
} catch (unreadable: IOException) {
    emptyList()
}
