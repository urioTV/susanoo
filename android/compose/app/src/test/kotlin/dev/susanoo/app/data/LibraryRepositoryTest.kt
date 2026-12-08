package dev.susanoo.app.data

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class LibraryRepositoryTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun repository(): LibraryRepository = LibraryRepository(SusanooPaths(File(temp.root, "files")))

    private fun storage(): File {
        val storage = File(temp.root, "storage")
        Fixtures.file("scan-tree").copyRecursively(storage)
        return storage
    }

    @Test
    fun aFreshRepositoryHasDefaultsAndAnEmptyLibrary() {
        val repo = repository()
        assertEquals(Settings(), repo.settings())
        assertTrue(repo.library().games.isEmpty())
        assertEquals(TakeOutcome.NONE, TakeOutcome.of(repo.takeSession()))
    }

    @Test
    fun aScanFindsTheGamesAndSavesThemWithTheSettingsDepth() {
        val storage = storage()
        val repo = repository()
        repo.updateSettings { it.copy(scanRoots = listOf(File(storage, "Games").path)) }

        val report = repo.scan()

        assertEquals(3, report.library.size)
        assertEquals(3, report.merge.added)
        assertEquals(0, report.merge.removed)
        assertEquals(listOf(File(storage, "Games").path), report.roots)
        // The saved library is what a later read sees.
        assertEquals(report.library.games, repo.library().games)
    }

    @Test
    fun aRescanKeepsThePlayersChoices() {
        val storage = storage()
        val repo = repository()
        val roots = listOf(StorageRoot(File(storage, "Games").path, "Games"))
        repo.scan(roots = roots)
        val alfa = repo.library().games.first { it.path.endsWith("/Alfa") }
        repo.setFavorite(alfa.id, true)
        repo.markPlayed(alfa.id, 1_700_000_000L)

        val report = repo.scan(roots = roots)

        assertEquals(0, report.merge.added)
        val kept = repo.library()[alfa.id]!!
        assertTrue(kept.favorite)
        assertEquals(1_700_000_000L, kept.lastPlayed)
    }

    @Test
    fun aGameMovesOneStepAndNotPastTheEnds() {
        val repo = repository()
        repo.editLibrary { library ->
            for (name in listOf("Alfa", "Beta", "Gamma")) library.add(GameEntry.of("/games/$name").copy(title = name))
        }
        val ids = repo.library().games.map { it.id }

        repo.moveGame(ids[2], -1)
        assertEquals(listOf(ids[0], ids[2], ids[1]), repo.library().games.map { it.id })

        repo.moveGame(ids[0], -1)
        assertEquals("the top does not move up", listOf(ids[0], ids[2], ids[1]), repo.library().games.map { it.id })
        assertEquals(listOf(0, 1, 2), repo.library().games.map { it.manualOrder })
    }

    @Test
    fun removingFromTheLibraryLeavesTheFolderAlone() {
        val storage = storage()
        val repo = repository()
        val alfaPath = File(storage, "Games/Alfa").path
        repo.editLibrary { it.add(GameEntry.of(alfaPath)) }

        repo.removeFromLibrary(GameEntry.of(alfaPath).id)

        assertTrue(repo.library().games.isEmpty())
        assertTrue(File(alfaPath, "Game.exe").isFile)
    }

    @Test
    fun aSessionIsTakenOnceThroughTheRepository() {
        val repo = repository()
        repo.saveSession(LibrarySession(section = "favorites", search = "fusion", scroll = 12f))

        val taken = repo.takeSession()
        assertEquals(SessionTake.Restored(LibrarySession(section = "favorites", search = "fusion", scroll = 12f)), taken)
        assertEquals(TakeOutcome.NONE, TakeOutcome.of(repo.takeSession()))
    }

    @Test
    fun aCorruptSettingsFileIsReportedAndNotOverwritten() {
        val repo = repository()
        val file = repo.paths.settingsFile
        file.parentFile.mkdirs()
        file.writeText("{ broken")

        var failed = false
        try {
            repo.updateSettings { it.copy(view = "list") }
        } catch (expected: CorruptStoreException) {
            failed = true
        }
        assertTrue(failed)
        assertEquals("{ broken", file.readText())
    }

    @Test
    fun defaultRootsKeepOnlyExistingDistinctFolders() {
        val storage = storage()
        val repo = repository()
        val settings = Settings(scanRoots = listOf(File(storage, "Games").path, File(storage, "Games").path, "/does/not/exist"))

        val roots = repo.defaultRoots(settings)

        assertEquals(listOf(File(storage, "Games").path), roots.map { it.path })
        assertNull(roots.firstOrNull { it.path == "/does/not/exist" })
        assertFalse(roots.isEmpty())
    }
}

/** Test helper: what a [SessionTake] says, without its payload. */
private enum class TakeOutcome {
    NONE, RESTORED, QUARANTINED, UNSUPPORTED;

    companion object {
        fun of(take: SessionTake): TakeOutcome = when (take) {
            SessionTake.None -> NONE
            is SessionTake.Restored -> RESTORED
            is SessionTake.Quarantined -> QUARANTINED
            is SessionTake.Unsupported -> UNSUPPORTED
        }
    }
}
