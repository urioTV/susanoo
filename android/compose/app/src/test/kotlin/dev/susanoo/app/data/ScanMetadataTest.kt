package dev.susanoo.app.data

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * Title, version and cover as the scan reports them: `Game.ini` first, then
 * `System.rxdata`; a malformed file costs its own field and nothing else; a cover
 * cached by the Rust app or by this one is recorded, and the folders are only read.
 */
class ScanMetadataTest {
    @get:Rule
    val temp = TemporaryFolder()

    private val covers: File get() = File(temp.root, "data/susanoo/covers")

    @Test
    fun theIniTitleWinsAndTheVersionComesFromSystemRxdata() {
        val game = game("Ini")
        File(game, "Game.ini").writeText("[Game]\nTitle=From Ini\nLibrary=System\\RGSS104E.dll\n")
        system(game, "system-rxdata-minimal.rxdata")

        val entry = scan(game).single()

        assertEquals("From Ini", entry.title)
        assertEquals(42L, entry.versionId)
        assertEquals(Engine.RGSS1, entry.engine)
    }

    @Test
    fun withoutAnIniTitleTheSystemTitleIsUsed() {
        val game = game("Rxdata")
        File(game, "Game.exe").writeText("MZ")
        system(game, "system-rxdata-ruby34.rxdata")

        val entry = scan(game).single()

        assertEquals("Gra ünïcode テスト", entry.title)
        assertEquals(1L shl 40, entry.versionId)
        assertEquals("Gra ünïcode テスト", entry.displayTitle())
    }

    @Test
    fun aBlankIniTitleFallsBackToSystemToo() {
        val game = game("Blank")
        File(game, "Game.ini").writeText("[Game]\nTitle=   \n")
        system(game, "system-rxdata-ruby31.rxdata")

        assertEquals("From System", scan(game).single().title)
    }

    @Test
    fun aMalformedSystemFileCostsOnlyItsFields() {
        val game = game("Broken")
        File(game, "Game.exe").writeText("MZ")
        File(game, "Data").mkdirs()
        File(game, "Data/System.rxdata").writeText("this is not marshal")
        val before = snapshot(temp.root)

        val entry = scan(game).single()

        assertEquals("", entry.title)
        assertNull(entry.versionId)
        assertEquals("Broken", entry.displayTitle())
        assertEquals("the game folder is not written", before, snapshot(temp.root))
    }

    @Test
    fun aMalformedIniDoesNotStopTheSystemTitle() {
        val game = game("BadIni")
        File(game, "Game.ini").writeBytes(ByteArray(2 * 1024 * 1024) { 0x5b }) // too large: not read
        system(game, "system-rxdata-ruby31.rxdata")

        assertEquals("From System", scan(game).single().title)
    }

    @Test
    fun aCachedCoverIsRecordedOnTheGame() {
        val game = game("Cached")
        File(game, "Game.exe").writeText("MZ")
        val source = image(game, "Graphics/Titles/title.png")
        val id = GameEntry.of(game.path).id
        val cache = CoverFiles.fileFor(covers, id).apply {
            parentFile.mkdirs()
            writeBytes(ByteArray(100) { 1 })
            setLastModified(source.lastModified() + 1000)
        }

        assertEquals(cache.path, scan(game).single().cover)
    }

    @Test
    fun aCoverOlderThanItsSourceIsNotRecorded() {
        val game = game("Stale")
        File(game, "Game.exe").writeText("MZ")
        val source = image(game, "Graphics/Titles/title.png")
        val id = GameEntry.of(game.path).id
        CoverFiles.fileFor(covers, id).apply {
            parentFile.mkdirs()
            writeBytes(ByteArray(100) { 1 })
            setLastModified(source.lastModified() - 10_000)
        }

        assertNull(scan(game).single().cover)
    }

    @Test
    fun noCoversFolderMeansNoCoverAndNoCoverFolder() {
        val game = game("Plain")
        File(game, "Game.exe").writeText("MZ")
        image(game, "Graphics/Titles/title.png")

        assertNull(scan(game).single().cover)
        assertFalse(covers.exists())
    }

    @Test
    fun aScanNeverWritesIntoTheGameFolder() {
        val game = game("ReadOnly")
        File(game, "Game.ini").writeText("[Game]\nTitle=Read Only\n")
        system(game, "system-rxdata-minimal.rxdata")
        image(game, "Graphics/Titles/title.png")
        val before = snapshot(game)

        scan(game)

        assertEquals(before, snapshot(game))
    }

    private fun game(name: String): File = File(temp.root, "Games/$name").apply { mkdirs() }

    private fun system(game: File, fixture: String) {
        File(game, "Data").mkdirs()
        Fixtures.file(fixture).copyTo(File(game, "Data/System.rxdata"), overwrite = true)
    }

    private fun image(game: File, relative: String): File =
        File(game, relative).apply {
            parentFile.mkdirs()
            writeBytes(ByteArray(9 * 1024))
        }

    /** Scans exactly one game folder; its parent is the root. */
    private fun scan(game: File): List<GameEntry> {
        val savesDir = File(temp.root, "data/susanoo/saves")
        return GameScanner(savesDir, covers).scan(listOf(StorageRoot(game.path, game.name))).entries
    }
}
