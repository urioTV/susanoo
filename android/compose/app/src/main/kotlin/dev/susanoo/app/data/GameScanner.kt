package dev.susanoo.app.data

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Path
import java.nio.file.attribute.BasicFileAttributes
import java.util.Locale

/** Where Android keeps the shared storage that holds the player's games. */
object StorageRoots {
    /** The primary shared storage volume (`storage::ANDROID_SHARED_STORAGE`). */
    const val ANDROID_SHARED_STORAGE = "/storage/emulated/0"

    /**
     * The roots to scan on Android: the shared storage when it can be listed
     * (it needs `MANAGE_EXTERNAL_STORAGE`, which the shell asks for), else none.
     */
    fun android(): List<StorageRoot> {
        val shared = File(ANDROID_SHARED_STORAGE)
        return if (shared.isDirectory) listOf(StorageRoot(shared.path, "Internal storage")) else emptyList()
    }
}

/** A directory the scan starts from. */
data class StorageRoot(val path: String, val label: String)

/** Scan parameters (`scan::ScanOptions`). */
data class ScanOptions(
    /** Maximum depth below a root; 0 is the root's own children only. */
    val maxDepth: Int = 4,
    /** Skip directories whose names start with a dot. */
    val skipHidden: Boolean = true,
    /** Skip the `Android` folder of shared storage: other apps' private data, never games. */
    val skipAndroidFolder: Boolean = true,
)

/** A problem the scan went past (`scan::ScanIssue`). */
data class ScanIssue(val path: String, val message: String)

/**
 * The result of a scan (`scan::ScanOutcome`).
 *
 * [roots] are the roots that were walked: a root that is not there says nothing
 * about the games under it, so the library keeps them (see
 * [GameLibrary.mergeScan]).
 */
data class ScanOutcome(
    val entries: List<GameEntry>,
    val roots: List<String>,
    val issues: List<ScanIssue>,
    val visitedDirs: Int,
)

/**
 * Finds the games under [StorageRoots] (`scan.rs`, `detect.rs`, `metadata.rs`).
 *
 * The rule: once a folder is a game, the scan does not descend into it. Games
 * are only read, never written; [savesDir] is where the saves' folders are looked
 * up (`$dataDir/saves`). [coversDir] (`$dataDir/covers`) is where cached covers
 * are looked up: a cover already cached for a game is recorded on it, and
 * nothing is decoded or written here. Without it a game has no cover.
 */
class GameScanner(private val savesDir: File, private val coversDir: File? = null) {
    /** Scans [roots]. [progress] gets the number of visited directories. */
    fun scan(
        roots: List<StorageRoot>,
        options: ScanOptions = ScanOptions(),
        progress: (Int) -> Unit = {},
    ): ScanOutcome {
        val walk = Walk(savesDir, coversDir, options, progress)
        for (root in roots) walk.root(root)
        return walk.finish()
    }

    /** The state of one scan. */
    private class Walk(
        val savesDir: File,
        val coversDir: File?,
        val options: ScanOptions,
        val progress: (Int) -> Unit,
    ) {
        private val found = mutableListOf<GameEntry>()
        private val seen = HashSet<String>()
        private val roots = mutableListOf<String>()
        private val issues = mutableListOf<ScanIssue>()
        private var visited = 0

        fun root(root: StorageRoot) {
            val dir = File(root.path)
            if (!Files.isDirectory(dir.toPath())) {
                issues += ScanIssue(root.path, "root is not a directory")
                return
            }
            roots += root.path
            val layout = try {
                GameProbe.probe(dir)
            } catch (error: IOException) {
                issues += ScanIssue(root.path, error.message ?: "unreadable")
                return
            }
            if (layout != null) {
                visited++
                progress(visited)
                add(entryFor(dir, layout))
                return
            }
            walk(dir, 0)
        }

        private fun walk(dir: File, depth: Int) {
            visited++
            progress(visited)

            val children = try {
                Files.newDirectoryStream(dir.toPath()).use { stream -> stream.toList() }
            } catch (error: IOException) {
                issues += ScanIssue(dir.path, error.message ?: "unreadable")
                return
            }

            val subdirectories = mutableListOf<File>()
            for (child in children.sortedBy { it.fileName.toString() }) {
                // Symbolic links are not followed: the only reliable way to avoid
                // looping on the player's storage.
                if (!isPlainDirectory(child)) continue

                val name = child.fileName.toString()
                if (options.skipHidden && name.startsWith(".")) continue
                if (IGNORED_DIRS.any { it.equals(name, ignoreCase = true) }) continue
                if (options.skipAndroidFolder && name == "Android") continue

                val childDir = child.toFile()
                val layout: GameLayout? = try {
                    GameProbe.probe(childDir)
                } catch (error: IOException) {
                    issues += ScanIssue(childDir.path, error.message ?: "unreadable")
                    null
                }
                if (layout != null) {
                    add(entryFor(childDir, layout))
                } else {
                    subdirectories += childDir
                }
            }

            if (depth >= options.maxDepth) return
            for (subdirectory in subdirectories) walk(subdirectory, depth + 1)
        }

        private fun isPlainDirectory(path: Path): Boolean = try {
            val attributes = Files.readAttributes(path, BasicFileAttributes::class.java, LinkOption.NOFOLLOW_LINKS)
            attributes.isDirectory && !attributes.isSymbolicLink
        } catch (unreadable: IOException) {
            false
        }

        private fun entryFor(dir: File, layout: GameLayout): GameEntry {
            val metadata = GameMetadata.read(dir, savesDir)
            val base = GameEntry.of(dir.path)
            val cover = coversDir?.let { CoverFiles.reusable(it, base.id) { CoverFinder.best(dir) } }
            return base.copy(
                executable = layout.executable?.path,
                title = metadata.title ?: "",
                engine = metadata.engine,
                versionId = metadata.versionId,
                saves = metadata.saves,
                lastModified = metadata.modified,
                cover = cover?.path,
            )
        }

        private fun add(entry: GameEntry) {
            if (seen.add(entry.id)) found += entry
        }

        fun finish(): ScanOutcome {
            val sorted = found.sortedWith(
                compareBy<GameEntry>({ it.displayTitle().lowercase(Locale.ROOT) }, { it.path }),
            )
            return ScanOutcome(sorted, roots.toList(), issues.toList(), visited)
        }
    }

    private companion object {
        /** Directory names that are never worth entering (`scan::IGNORED_DIRS`). */
        val IGNORED_DIRS = listOf(
            ".git", ".svn", ".hg", "node_modules", "__pycache__", "System Volume Information",
            "\$RECYCLE.BIN", "lost+found", "AppData", ".Trash",
        )
    }
}

/** What marks a folder as a game (`detect::GameLayout`). */
data class GameLayout(
    /** `Game.exe`, if present. */
    val executable: File?,
    /** `Game.ini`, if present. */
    val ini: File?,
)

/** Recognises an RPG Maker game folder from its file names (`detect::probe`). */
object GameProbe {
    /**
     * The layout of [dir], or `null` when it does not look like a game: it is
     * not a directory, or it holds neither `Game.exe` nor `Game.ini` (names are
     * matched case-insensitively). Throws when the folder cannot be read.
     */
    @Throws(IOException::class)
    fun probe(dir: File): GameLayout? {
        val path = dir.toPath()
        if (!Files.isDirectory(path)) return null

        var executable: File? = null
        var ini: File? = null
        Files.newDirectoryStream(path).use { stream ->
            for (child in stream.sortedBy { it.fileName.toString() }) {
                if (!Files.isRegularFile(child, LinkOption.NOFOLLOW_LINKS)) continue
                val name = child.fileName.toString()
                if (executable == null && name.equals("Game.exe", ignoreCase = true)) executable = child.toFile()
                if (ini == null && name.equals("Game.ini", ignoreCase = true)) ini = child.toFile()
            }
        }
        if (executable == null && ini == null) return null
        return GameLayout(executable, ini)
    }
}
