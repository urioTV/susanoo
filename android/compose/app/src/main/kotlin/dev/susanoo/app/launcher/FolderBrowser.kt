package dev.susanoo.app.launcher

import dev.susanoo.app.data.StorageRoots
import java.io.File
import java.io.IOException

/** What the folder picker shows for one directory. */
data class FolderListing(
    /** The canonical directory, as it was read. */
    val dir: File,
    /** Names of the readable subfolders, sorted case-insensitively. */
    val folders: List<String>,
    /** Why [dir] cannot be read or is not a folder; `null` when it can be browsed. */
    val error: String?,
) {
    /** The folder above, or `null` at the file-system root. */
    val parent: File? get() = dir.parentFile
}

/**
 * Lists folders for the picker. Read-only: it never creates, renames or writes
 * anything, so picking a folder cannot touch a game.
 */
object FolderBrowser {
    /**
     * Lists [dir]. Hidden folders (leading dot) are not offered, and the
     * `Android` folder of [sharedRoot] is skipped: it is other apps' private
     * data, never a place for games.
     */
    fun list(
        dir: File,
        sharedRoot: File = File(StorageRoots.ANDROID_SHARED_STORAGE),
    ): FolderListing {
        val canonical = try {
            dir.canonicalFile
        } catch (e: IOException) {
            return FolderListing(dir, emptyList(), e.message ?: "cannot resolve the path")
        }
        if (!canonical.isDirectory) {
            return FolderListing(canonical, emptyList(), "not a folder")
        }
        val children = canonical.listFiles()
            ?: return FolderListing(canonical, emptyList(), "the system does not allow reading it")
        val atSharedRoot = canonical == runCatching { sharedRoot.canonicalFile }.getOrNull()
        val folders = children
            .filter { it.isDirectory }
            .map { it.name }
            .filterNot { it.startsWith(".") }
            .filterNot { atSharedRoot && it == "Android" }
            .sortedWith(compareBy({ it.lowercase() }, { it }))
        return FolderListing(canonical, folders, null)
    }

    /** Where the picker opens first: shared storage when it exists, else [fallback]. */
    fun startDirectory(fallback: File): File {
        val shared = File(StorageRoots.ANDROID_SHARED_STORAGE)
        return if (shared.isDirectory) shared else fallback
    }
}
