package dev.susanoo.app.data

import java.io.File
import java.util.Locale

/**
 * Picks the image that stands for a game (`cover::find_in_game`, JVM part).
 *
 * The order is the Rust one: `Graphics/Titles`, then `Graphics/Pictures`, then
 * `Graphics/System`; inside a folder `title*` before `logo*` before `cover*`
 * before anything else; then PNG, JPEG, BMP, WebP; then the larger file. Files
 * under [MIN_USEFUL_BYTES] are dropped when a larger candidate exists.
 *
 * This class only ranks files. Whether an image decodes is the caller's
 * question (`BitmapFactory` on the device), so the caller tries [candidates]
 * in order until one works, as `find_in_game` does.
 */
object CoverFinder {
    /** The longest edge of a cover kept in the cache (`cover::COVER_MAX_EDGE`). */
    const val MAX_EDGE = 512

    /** Files smaller than this lose to any larger candidate (`cover::MIN_USEFUL_BYTES`). */
    const val MIN_USEFUL_BYTES: Long = 8L * 1024

    /** Source files larger than this are not decoded at all. */
    const val MAX_SOURCE_BYTES: Long = 64L * 1024 * 1024

    private val EXTENSIONS = listOf("png", "jpg", "jpeg", "bmp", "webp")
    private val SOURCE_DIRS = listOf("Graphics/Titles", "Graphics/Pictures", "Graphics/System")
    private val NAME_PREFIXES = listOf("title", "logo", "cover")

    /** Every plausible image under [gameDir], best first. Empty when there is none. */
    fun candidates(gameDir: File): List<File> {
        val found = mutableListOf<Candidate>()
        SOURCE_DIRS.forEachIndexed { dirRank, relative ->
            val folder = File(gameDir, relative)
            val files = folder.listFiles() ?: return@forEachIndexed
            for (file in files) {
                val extRank = extensionRank(file.name) ?: continue
                // Symbolic links are followed, as the Rust code does (`fs::metadata`).
                if (!file.isFile) continue
                val size = file.length()
                if (size > MAX_SOURCE_BYTES) continue
                found += Candidate(file, dirRank, nameRank(file.name), extRank, size)
            }
        }
        val kept = if (found.any { it.size >= MIN_USEFUL_BYTES }) {
            found.filter { it.size >= MIN_USEFUL_BYTES }
        } else {
            found
        }
        return kept.sortedWith(
            compareBy<Candidate>(
                { it.dirRank },
                { it.nameRank },
                { it.extRank },
                { -it.size },
                { it.file.path },
            ),
        ).map { it.file }
    }

    /** The best candidate, without checking that it decodes; `null` when there is none. */
    fun best(gameDir: File): File? = candidates(gameDir).firstOrNull()

    /**
     * The sample size for a decoder (a power of two) such that the decoded image
     * keeps a longest edge of at least [maxEdge]: scaling it down to [maxEdge]
     * then loses no detail. Non-positive sizes give 1.
     */
    fun sampleSize(width: Int, height: Int, maxEdge: Int = MAX_EDGE): Int {
        val longest = maxOf(width, height)
        if (longest <= 0 || maxEdge <= 0) return 1
        var sample = 1
        while (longest / (sample * 2) >= maxEdge) sample *= 2
        return sample
    }

    /**
     * The size a cover is cached at: the longest edge is at most [maxEdge], the
     * aspect ratio is kept and nothing is enlarged (`cover::shrink`).
     */
    fun scaledSize(width: Int, height: Int, maxEdge: Int = MAX_EDGE): Pair<Int, Int> {
        val longest = maxOf(width, height)
        if (longest <= maxEdge || longest <= 0) return width to height
        val scale = maxEdge.toDouble() / longest
        val w = maxOf(1, Math.round(width * scale).toInt())
        val h = maxOf(1, Math.round(height * scale).toInt())
        return w to h
    }

    private class Candidate(
        val file: File,
        val dirRank: Int,
        val nameRank: Int,
        val extRank: Int,
        val size: Long,
    )

    /** Position of the extension in [EXTENSIONS], case-insensitively; `null` for no extension. */
    private fun extensionRank(name: String): Int? {
        val dot = name.lastIndexOf('.')
        if (dot <= 0) return null
        val extension = name.substring(dot + 1).lowercase(Locale.ROOT)
        return EXTENSIONS.indexOf(extension).takeIf { it >= 0 }
    }

    /** Position of the first name prefix the file stem starts with, or one past the end. */
    private fun nameRank(name: String): Int {
        val dot = name.lastIndexOf('.')
        val stem = (if (dot <= 0) name else name.substring(0, dot)).lowercase(Locale.ROOT)
        return NAME_PREFIXES.indexOfFirst { stem.startsWith(it) }.let { if (it < 0) NAME_PREFIXES.size else it }
    }
}

/**
 * The cover cache: one PNG per game, named by the game's id, in the covers folder
 * (`$dataDir/covers/<id>.png`, the folder the Rust app used). A cache file is
 * reused while it is not older than its source (`cover::is_up_to_date`).
 */
object CoverFiles {
    /** The cache file of game [id] in [coversDir]. */
    fun fileFor(coversDir: File, id: String): File = File(coversDir, "$id.png")

    /**
     * The cache file of game [id] when it can be reused: it exists, is not empty,
     * and is not older than the source [source] gives. With no source there is no
     * cover, as in `cover::for_game`. [source] is only asked when the cache exists.
     */
    fun reusable(coversDir: File, id: String, source: () -> File?): File? {
        val cache = fileFor(coversDir, id)
        if (!cache.isFile || cache.length() == 0L) return null
        val image = source() ?: return null
        return cache.takeIf { it.lastModified() >= image.lastModified() }
    }
}
