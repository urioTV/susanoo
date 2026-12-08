package dev.susanoo.app.data

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class LibraryStoreTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun libraryFile(): File = File(temp.root, "data/susanoo/game-library.json")

    private fun game(path: String, title: String = ""): GameEntry = GameEntry.of(path).copy(title = title)

    private fun titles(library: GameLibrary): List<String> = library.games.map { it.displayTitle() }

    private fun orders(library: GameLibrary): List<Int> = library.games.map { it.manualOrder }

    @Test
    fun aMissingFileIsAnEmptyLibrary() {
        val library = LibraryStore(libraryFile()).load()
        assertTrue(library.games.isEmpty())
        assertFalse(libraryFile().exists())
    }

    @Test
    fun aFileWrittenByTheRustAppReadsAsItsEntries() {
        val file = Fixtures.copyTo("game-library-v1-rust.json", temp.root)
        val library = LibraryStore(file).load()

        assertEquals(2, library.size)
        val alfa = library.games[0]
        assertEquals("994150336491d8e5", alfa.id)
        assertEquals("/storage/emulated/0/Games/Alfa", alfa.path)
        assertEquals("Alfa Title", alfa.title)
        assertEquals("/storage/emulated/0/Games/Alfa/Game.exe", alfa.executable)
        assertEquals("/data/susanoo/icons/alfa.png", alfa.icon)
        assertEquals("/data/susanoo/covers/alfa.png", alfa.cover)
        assertEquals(Engine.RGSS1, alfa.engine)
        assertEquals(-42L, alfa.versionId)
        assertEquals(3, alfa.saves)
        assertEquals(1_700_000_000L, alfa.lastModified)
        assertEquals(RuntimeMode.RUBY18, alfa.runtime)
        assertTrue(alfa.favorite)
        assertEquals(1_700_000_500L, alfa.lastPlayed)
        assertEquals(0, alfa.manualOrder)

        val beta = library.games[1]
        assertEquals(Engine.RGSS3, beta.engine)
        assertNull(beta.versionId)
        assertNull(beta.lastModified)
        assertNull(beta.lastPlayed)
        assertEquals(1, beta.manualOrder)
    }

    @Test
    fun theLibraryIsWrittenAsTheDocumentRustWrites() {
        val library = LibraryStore(Fixtures.copyTo("game-library-v1-rust.json", temp.root)).load()
        LibraryStore(libraryFile()).save(library)

        assertTrue(sameJson(Fixtures.json("game-library-v1-rust.json"), JSONObject(libraryFile().readText())))
        assertEquals(library.games, LibraryStore(libraryFile()).load().games)
    }

    @Test
    fun theCardLinesMatchTheRustMetaLine() {
        val library = LibraryStore(Fixtures.copyTo("game-library-v1-rust.json", temp.root)).load()
        assertEquals("XP · 3 SAVES", library.games[0].metaLine())
        assertEquals("VX ACE", library.games[1].metaLine())
        assertEquals("RUBY 1.8", game("/g/Plain").copy(runtime = RuntimeMode.RUBY18).metaLine())
        assertEquals("", game("/g/Plain").metaLine())
    }

    @Test
    fun unknownFieldsOfTheLibraryAndOfEachGameSurviveASave() {
        libraryFile().parentFile.mkdirs()
        libraryFile().writeText(
            """{"version":1,"future_top":true,"games":[
                {"id":"a1","path":"/g/Alfa","title":"Alfa","future_entry":{"x":[1]},"manual_order":0}
            ]}""",
        )
        val store = LibraryStore(libraryFile())
        val library = store.load()
        library.setFavorite("a1", true)
        store.save(library)

        val json = JSONObject(libraryFile().readText())
        assertTrue(json.getBoolean("future_top"))
        val entry = json.getJSONArray("games").getJSONObject(0)
        assertEquals(true, entry.getBoolean("favorite"))
        assertEquals(1, entry.getJSONObject("future_entry").getJSONArray("x").getInt(0))
    }

    @Test
    fun aNewerLibraryIsRefusedAndNotOverwritten() {
        libraryFile().parentFile.mkdirs()
        val text = """{"version": 999, "games": []}"""
        libraryFile().writeText(text)
        val store = LibraryStore(libraryFile())

        assertThrows(UnsupportedVersionException::class.java) { store.load() }
        assertThrows(UnsupportedVersionException::class.java) { store.save(GameLibrary()) }
        assertEquals(text, libraryFile().readText())
    }

    @Test
    fun aCorruptLibraryIsRefusedAndNotOverwritten() {
        libraryFile().parentFile.mkdirs()
        for (text in listOf(
            """{"version":1,"games":[{"id":"x"}]}""",
            """{"version":1,"games":[{"id":"x","path":"/g","runtime":"ruby9"}]}""",
            """{"version":1,"games":[{"id":"x","path":"/g","engine":"rgss9"}]}""",
            """{"version":1,"games":[{"id":"x","path":"/g","saves":-1}]}""",
            "[1, 2]",
        )) {
            libraryFile().writeText(text)
            val store = LibraryStore(libraryFile())

            assertThrows(text, CorruptStoreException::class.java) { store.load() }
            assertThrows(text, CorruptStoreException::class.java) { store.save(GameLibrary()) }
            assertEquals(text, libraryFile().readText())
        }
    }

    @Test
    fun aFileWithoutManualOrderLoadsInItsSavedSequence() {
        libraryFile().parentFile.mkdirs()
        libraryFile().writeText(
            """{"version": 1, "games": [
                {"id": "b", "path": "/games/Beta", "title": "Beta"},
                {"id": "a", "path": "/games/Alfa", "title": "Alfa"}
            ]}""",
        )

        val library = LibraryStore(libraryFile()).load()

        assertEquals(listOf("Beta", "Alfa"), titles(library))
        assertEquals(listOf(0, 1), orders(library))
    }

    @Test
    fun theManualOrderIsSavedAndReadBack() {
        val library = GameLibrary()
        for (name in listOf("Alfa", "Beta", "Gamma")) library.add(game("/games/$name", name))
        assertTrue(library.swapOrder(library.games[2].id, library.games[1].id))
        LibraryStore(libraryFile()).save(library)

        val loaded = LibraryStore(libraryFile()).load()
        assertEquals(listOf("Alfa", "Gamma", "Beta"), titles(loaded))
        assertEquals(listOf(0, 1, 2), orders(loaded))
    }

    @Test
    fun removingAGameLeavesNoGap() {
        val library = GameLibrary()
        for (name in listOf("Alfa", "Beta", "Gamma")) library.add(game("/games/$name", name))

        assertTrue(library.remove(library.games[1].id))
        assertEquals(listOf("Alfa", "Gamma"), titles(library))
        assertEquals(listOf(0, 1), orders(library))
    }

    @Test
    fun reorderPutsTheListedGamesFirstAndIgnoresUnknownIds() {
        val library = GameLibrary()
        for (name in listOf("Alfa", "Beta", "Gamma")) library.add(game("/games/$name", name))
        val gamma = library.games[2].id
        val alfa = library.games[0].id

        library.reorder(listOf(gamma, "nieznane", alfa, gamma))

        assertEquals(listOf("Gamma", "Alfa", "Beta"), titles(library))
        assertEquals(listOf(0, 1, 2), orders(library))
    }

    @Test
    fun favouritesAreAFlagOnTheEntry() {
        val library = GameLibrary()
        library.add(game("/games/Alfa", "Alfa"))
        library.add(game("/games/Beta", "Beta"))
        val alfa = library.games[0].id

        assertTrue(library.setFavorite(alfa, true))
        assertFalse(library.setFavorite("nieznane", true))
        assertEquals(listOf("Alfa"), library.favorites().map { it.displayTitle() })
    }

    @Test
    fun aRescanRefreshesWhatTheScanKnowsAndKeepsWhatThePlayerChose() {
        val library = GameLibrary()
        library.add(
            game("/games/Alfa", "Moja nazwa").copy(
                favorite = true,
                runtime = RuntimeMode.RUBY3_PLUS,
                cover = "/covers/alfa.png",
                saves = 1,
            ),
        )
        val scanned = GameEntry.of("/games/Alfa").copy(
            title = "Tytuł z ini",
            executable = "/games/Alfa/Game.exe",
            engine = Engine.RGSS3,
            saves = 3,
        )

        val report = library.mergeScan(listOf(scanned, game("/games/Beta", "Beta")), listOf("/games"))

        assertEquals(MergeReport(added = 1, updated = 1, unchanged = 0, removed = 0), report)
        val alfa = library.games[0]
        assertEquals("Moja nazwa", alfa.title)
        assertTrue(alfa.favorite)
        assertEquals(RuntimeMode.RUBY3_PLUS, alfa.runtime)
        assertEquals("/covers/alfa.png", alfa.cover)
        assertEquals("/games/Alfa/Game.exe", alfa.executable)
        assertEquals(Engine.RGSS3, alfa.engine)
        assertEquals(3, alfa.saves)
        assertEquals(listOf(0, 1), orders(library))
    }

    @Test
    fun aBlankTitleIsFilledByAScanAndANewGameGoesToTheEnd() {
        val library = GameLibrary()
        library.add(game("/games/Alfa", ""))

        val report = library.mergeScan(listOf(game("/games/Alfa", "Z ini")), listOf("/games"))

        assertEquals(1, report.updated)
        assertEquals("Z ini", library.games[0].title)
    }

    @Test
    fun aGameOutsideTheWalkedRootsIsKeptAndAGoneGameUnderThemIsDropped() {
        val library = GameLibrary()
        library.add(game("/cards/Beta", "Beta"))
        library.add(game("/games/Alfa", "Alfa"))
        library.add(game("/games/Gone", "Gone"))

        val report = library.mergeScan(listOf(game("/games/Alfa", "Alfa")), listOf("/games"))

        assertEquals(1, report.removed)
        assertEquals(listOf("Beta", "Alfa"), titles(library))
        assertEquals(listOf(0, 1), orders(library))
    }

    @Test
    fun nothingIsDroppedWhenNoRootWasWalked() {
        val library = GameLibrary()
        library.add(game("/games/Alfa", "Alfa"))

        val report = library.mergeScan(emptyList(), emptyList())

        assertEquals(0, report.removed)
        assertEquals(1, library.size)
    }

    @Test
    fun aRescanNeverReordersAndAppendsNewGames() {
        val library = GameLibrary()
        for (name in listOf("Alfa", "Beta", "Gamma")) library.add(game("/games/$name", name))
        library.swapOrder(library.games[2].id, library.games[0].id)

        val scanned = listOf("Alfa", "Beta", "Gamma", "Delta").map { game("/games/$it", it) }
        val report = library.mergeScan(scanned, listOf("/games"))

        assertEquals(1, report.added)
        assertEquals(listOf("Gamma", "Beta", "Alfa", "Delta"), titles(library))
        assertEquals(listOf(0, 1, 2, 3), orders(library))
    }

    @Test
    fun theLibraryFolderIsCreatedOnFirstSave() {
        val file = libraryFile()
        assertFalse(file.parentFile.exists())

        LibraryStore(file).save(GameLibrary())

        assertTrue(file.isFile)
        assertEquals(0, LibraryStore(file).load().size)
    }
}
