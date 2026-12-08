package dev.susanoo.app.data

import java.io.File
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class GameScannerTest {
    @get:Rule
    val temp = TemporaryFolder()

    /** A copy of the Rust-generated scan tree, under `storage/`. */
    private fun storage(): File {
        val storage = File(temp.root, "storage")
        Fixtures.file("scan-tree").copyRecursively(storage)
        return storage
    }

    private fun savesDir(): File = File(temp.root, "data/susanoo/saves")

    private fun games(storage: File) = listOf(StorageRoot(File(storage, "Games").path, "Games"))

    private fun engineOf(rust: String): Engine = when (rust) {
        "Unknown" -> Engine.UNKNOWN
        "Rgss1" -> Engine.RGSS1
        "Rgss2" -> Engine.RGSS2
        "Rgss3" -> Engine.RGSS3
        else -> error("engine $rust")
    }

    @Test
    fun theScanFindsWhatTheRustScanFinds() {
        val storage = storage()
        val outcome = GameScanner(savesDir()).scan(games(storage))

        val expected = JSONArray(Fixtures.text("scan-expected-rust.json"))
        assertEquals(expected.length(), outcome.entries.size)
        for (index in 0 until expected.length()) {
            val want = expected.getJSONObject(index)
            val got = outcome.entries[index]
            val path = File(storage, want.getString("path")).path
            assertEquals(path, got.path)
            assertEquals(want.getString("title"), got.title)
            assertEquals(
                want.optString("executable").takeIf { it.isNotEmpty() }?.let { File(storage, it).path },
                got.executable,
            )
            assertEquals(engineOf(want.getString("engine")), got.engine)
            assertEquals(want.getInt("saves"), got.saves)
            assertEquals(GameEntry.of(path).id, got.id)
        }
        assertEquals(listOf(File(storage, "Games").path), outcome.roots)
        assertEquals(emptyList<ScanIssue>(), outcome.issues)
    }

    @Test
    fun theGameFolderIsNeverWrittenTo() {
        val storage = storage()
        val before = snapshot(storage)

        GameScanner(savesDir()).scan(games(storage))

        assertEquals(before, snapshot(storage))
        assertFalse("the saves folder is only read", savesDir().exists())
    }

    @Test
    fun aGameIsNotDescendedInto() {
        val storage = storage()
        File(storage, "Games/Alfa/Sub").apply { mkdirs() }
        File(storage, "Games/Alfa/Sub/Game.exe").writeText("MZ")

        val paths = GameScanner(savesDir()).scan(games(storage)).entries.map { it.path }

        assertFalse(paths.any { it.endsWith("Alfa/Sub") })
    }

    @Test
    fun androidPrivateFolderIsSkipped() {
        val storage = storage()
        File(storage, "Games/Android/data").apply { mkdirs() }
        File(storage, "Games/Android/Game.exe").writeText("MZ")

        val paths = GameScanner(savesDir()).scan(games(storage)).entries.map { it.path }

        assertFalse(paths.any { it.contains("/Android") })
    }

    @Test
    fun savesAreCountedInTheGameFolderAndInItsDataFolder() {
        val storage = storage()
        val alfa = File(storage, "Games/Alfa")
        val dataFolder = gameDataDir(alfa, savesDir())
        dataFolder.mkdirs()
        File(dataFolder, "Save2.rxdata").writeText("x")
        File(dataFolder, "game.rvdata2").writeText("x")
        File(dataFolder, "notes.txt").writeText("x")

        val alfaEntry = GameScanner(savesDir()).scan(games(storage)).entries.first { it.path == alfa.path }

        // Save1.rxdata in the game folder, Save2.rxdata and game.rvdata2 in the data folder.
        assertEquals(3, alfaEntry.saves)
    }

    @Test
    fun theDataFolderNameIsTheGameFolderAndEightHexDigitsOfItsId() {
        // Non-ASCII and punctuation become '-', the ends are trimmed, then the first 8 hex digits of the id.
        val game = File("/storage/emulated/0/Games/Zażółć Gra!")
        val folder = gameDataDir(game, File("/d/saves"))

        val hash = stableId(game.canonicalPath).substring(0, 8)
        assertEquals(File("/d/saves/Za-----Gra-$hash"), folder)
    }

    @Test
    fun aMissingRootIsAnIssueAndIsNotWalked() {
        val missing = File(temp.root, "missing")

        val outcome = GameScanner(savesDir()).scan(listOf(StorageRoot(missing.path, "Card")))

        assertTrue(outcome.entries.isEmpty())
        assertTrue(outcome.roots.isEmpty())
        assertEquals(listOf(missing.path), outcome.issues.map { it.path })
    }

    @Test
    fun aRootThatIsItselfAGameIsOneEntry() {
        val storage = storage()
        val alfa = File(storage, "Games/Alfa")

        val outcome = GameScanner(savesDir()).scan(listOf(StorageRoot(alfa.path, "Alfa")))

        assertEquals(listOf(alfa.path), outcome.entries.map { it.path })
    }

    @Test
    fun anIniTitleIsReadAndAGameWithoutOneShowsItsFolderName() {
        val storage = storage()
        val entries = GameScanner(savesDir()).scan(games(storage)).entries

        // Beta's Game.ini has a UTF-16 title.
        assertEquals("Béta Gra", entries.first { it.path.endsWith("/Beta") }.displayTitle())
        // A game with no title anywhere shows its folder name.
        assertEquals("", GameEntry.of("/games/Nameless").title)
        assertEquals("Nameless", GameEntry.of("/games/Nameless").displayTitle())
    }
}

class DiscoveryParsingTest {
    @Test
    fun theIniDecodingFollowsTheByteOrderMark() {
        val utf8 = "\uFEFF[Game]\r\nTitle=Zażółć\r\n".toByteArray(Charsets.UTF_8)
        val utf16le = byteArrayOf(0xFF.toByte(), 0xFE.toByte()) +
            "[Game]\nTitle=Gra\n".toByteArray(Charsets.UTF_16LE)
        val utf16be = byteArrayOf(0xFE.toByte(), 0xFF.toByte()) +
            "[Game]\nTitle=Gra\n".toByteArray(Charsets.UTF_16BE)

        assertEquals("Zażółć", iniValue(decodeIni(utf8), "title"))
        assertEquals("Gra", iniValue(decodeIni(utf16le), "title"))
        assertEquals("Gra", iniValue(decodeIni(utf16be), "title"))
    }

    @Test
    fun theIniValueIsReadOnlyInTheGameSectionAndSkipsComments() {
        val text = """
            [Other]
            Title=Not this
            [game]
            ; Title=commented
            # Title=hashed
            Title =  Yes this  
            Library=System\RGSS301.dll
        """.trimIndent()

        assertEquals("Yes this", iniValue(text, "title"))
        assertEquals("System\\RGSS301.dll", iniValue(text, "library"))
        assertNull(iniValue("[Game]\nTitle=\n", "title"))
    }

    @Test
    fun theEngineComesFromTheLibraryLineOrTheArchive() {
        assertEquals(Engine.RGSS1, engineFromLibrary("System\\RGSS104E.dll"))
        assertEquals(Engine.RGSS2, engineFromLibrary("RGSS202J.dll"))
        assertEquals(Engine.RGSS3, engineFromLibrary("System/RGSS301.dll"))
        assertNull(engineFromLibrary("Something.dll"))
        assertNull(engineFromLibrary(null))
    }

    @Test
    fun saveNamesFollowRpgMakerAndEssentials() {
        assertTrue(isSaveName("save1.rxdata"))
        assertTrue(isSaveName("game_12.rvdata2"))
        assertTrue(isSaveName("game.rxdata"))
        assertFalse(isSaveName("gamer.rxdata"))
        assertFalse(isSaveName("save.rxdata"))
        assertFalse(isSaveName("system.rxdata"))
        assertFalse(hasSaveExtension(".rxdata"))
        assertTrue(hasSaveExtension("backup000.rxdata"))
    }

    @Test
    fun stableIdsMatchTheRustHashAndIgnoreSeparatorStyle() {
        val expected = JSONArray(Fixtures.text("stable-ids-rust.json"))
        for (index in 0 until expected.length()) {
            val sample = expected.getJSONObject(index)
            assertEquals(sample.getString("path"), sample.getString("id"), stableId(sample.getString("path")))
        }
        assertEquals(stableId("C:/Games/Beta"), stableId("C:\\Games\\Beta"))
    }

    @Test
    fun theMetaLineAndTheStorageRootsAreTheRustOnes() {
        assertEquals("", GameEntry.of("/g").metaLine())
        assertEquals("VX ACE · 1 SAVE", GameEntry.of("/g").copy(engine = Engine.RGSS3, saves = 1).metaLine())
        assertEquals("/storage/emulated/0", StorageRoots.ANDROID_SHARED_STORAGE)
    }
}

class SusanooPathsTest {
    @Test
    fun theFilesLiveWhereTheNativeShellPutsThem() {
        val paths = SusanooPaths(File("/data/user/0/dev.susanoo.app/files"))

        // HOME = filesDir (settings: $HOME/.config); XDG_DATA_HOME = filesDir/data.
        assertEquals(File("/data/user/0/dev.susanoo.app/files/.config/susanoo/settings.json"), paths.settingsFile)
        assertEquals(File("/data/user/0/dev.susanoo.app/files/data/susanoo/game-library.json"), paths.libraryFile)
        assertEquals(File("/data/user/0/dev.susanoo.app/files/data/susanoo/library-session.json"), paths.sessionFile)
        assertEquals(File("/data/user/0/dev.susanoo.app/files/data/susanoo/saves"), paths.savesDir)
    }
}
