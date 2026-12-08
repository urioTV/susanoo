package dev.susanoo.app.launcher

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FolderBrowserTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun listsReadableSubfoldersSortedAndSkipsHiddenAndFiles() {
        val root = temp.newFolder("storage")
        File(root, "beta").mkdir()
        File(root, "Alpha").mkdir()
        File(root, ".trash").mkdir()
        File(root, "notes.txt").writeText("x")

        val listing = FolderBrowser.list(root, sharedRoot = File(temp.root, "elsewhere"))

        assertNull(listing.error)
        assertEquals(listOf("Alpha", "beta"), listing.folders)
    }

    @Test
    fun skipsTheAndroidFolderOnlyAtTheSharedRoot() {
        val shared = temp.newFolder("emulated")
        File(shared, "Android").mkdir()
        File(shared, "Games").mkdir()

        assertEquals(listOf("Games"), FolderBrowser.list(shared, sharedRoot = shared).folders)

        val other = temp.newFolder("other")
        File(other, "Android").mkdir()
        assertEquals(listOf("Android"), FolderBrowser.list(other, sharedRoot = shared).folders)
    }

    @Test
    fun aFileIsNotAFolder() {
        val file = temp.newFile("Game.ini")
        val listing = FolderBrowser.list(file, sharedRoot = temp.root)
        assertEquals("not a folder", listing.error)
        assertTrue(listing.folders.isEmpty())
    }

    @Test
    fun theParentOfAFolderIsItsContainer() {
        val child = temp.newFolder("a", "b")
        val listing = FolderBrowser.list(child, sharedRoot = temp.root)
        assertNotNull(listing.parent)
        assertEquals(child.parentFile.canonicalPath, listing.parent!!.path)
        assertFalse(listing.folders.contains("a"))
    }
}
