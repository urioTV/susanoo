package dev.susanoo.app.engine

import dev.susanoo.app.controls.PadPresets
import dev.susanoo.app.controls.Shortcut
import dev.susanoo.app.controls.ShortcutProfile
import dev.susanoo.app.controls.ShortcutsStore
import dev.susanoo.app.data.Settings
import dev.susanoo.app.data.SusanooPaths
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class GameControlsSetupTest {
    @get:Rule val tmp = TemporaryFolder()

    private fun paths(): SusanooPaths = SusanooPaths(tmp.newFolder("files"))

    private fun gameData(): File = File(tmp.root, "game-data").apply { mkdirs() }

    @Test
    fun aFreshInstallStartsFromTheDefaultsWithoutNoticesAndWritesNothing() {
        val paths = paths()
        val setup = GameControlsSetup.load(paths, gameData(), Settings(), explicitSpeeds = null)
        assertEquals(PadPresets.defaults(), setup.presets)
        assertTrue(setup.shortcuts.isEmpty)
        assertTrue(setup.notices.isEmpty())
        assertTrue("nothing is written by a load", !paths.padPresetsFile.exists())
        assertEquals(1f, setup.fastForward.multiplier(), 0f)
    }

    @Test
    fun theGamesOwnShortcutFileIsTheProfileInUse() {
        val dir = gameData()
        ShortcutsStore.inGameDataDir(dir).save(ShortcutProfile(listOf(Shortcut(7, padButton = 0, touch = true))))
        val setup = GameControlsSetup.load(paths(), dir, Settings(), explicitSpeeds = null)
        assertEquals(listOf(7), setup.shortcuts.shortcuts.map { it.scancode })
        assertTrue(setup.session.ownsButton(96))
    }

    @Test
    fun aCorruptShortcutFileGivesNoticeNoProfileAndIsNotOverwritten() {
        val dir = gameData()
        val file = ShortcutsStore.inGameDataDir(dir).path
        file.writeText("{ not json")
        val setup = GameControlsSetup.load(paths(), dir, Settings(), explicitSpeeds = null)
        assertTrue(setup.shortcuts.isEmpty)
        assertEquals(1, setup.notices.size)
        assertEquals("{ not json", file.readText())
    }

    @Test
    fun aCorruptPadSettingsFileGivesDefaultsAndIsNotOverwritten() {
        val paths = paths()
        paths.dataDir.mkdirs()
        paths.padPresetsFile.writeText("garbage")
        val setup = GameControlsSetup.load(paths, null, Settings(), explicitSpeeds = null)
        assertEquals(PadPresets.defaults(), setup.presets)
        assertEquals(1, setup.notices.size)
        assertEquals("garbage", paths.padPresetsFile.readText())
    }

    @Test
    fun aGameWithoutADataDirectoryHasNoShortcutFileToEdit() {
        val setup = GameControlsSetup.load(paths(), null, Settings(), explicitSpeeds = null)
        assertNull(setup.gameDataDir)
        assertNull(setup.shortcutsStore)
    }

    @Test
    fun theLauncherListIsThePickerAndTheSettingStartsWithinIt() {
        val settings = Settings(fastForwardMultiplier = 4)
        val setup = GameControlsSetup.load(paths(), null, settings, explicitSpeeds = listOf(1f, 2f, 4f))
        assertEquals(listOf(2, 4), setup.fastForward.pickerOptions)
        assertEquals(4f, setup.fastForward.choose(4), 0f)
    }

    @Test
    fun theDefaultPickerStartsAtTheSettingsThreeTimes() {
        val setup = GameControlsSetup.load(paths(), null, Settings(), explicitSpeeds = null)
        assertEquals(listOf(2, 3, 4, 5), setup.fastForward.pickerOptions)
        assertEquals(3f, setup.fastForward.toggle(), 0f)
    }

    @Test
    fun theShortcutContractLogsTheCountAndTheDirectoryLeafOnly() {
        val dir = gameData()
        ShortcutsStore.inGameDataDir(dir).save(ShortcutProfile(listOf(Shortcut(7, padButton = 0), Shortcut(8))))
        val lines = mutableListOf<String>()
        GameControlsSetup.load(paths(), dir, Settings(), explicitSpeeds = null, log = lines::add)
        assertEquals(listOf("shortcuts: loaded 2 for game-data"), lines)
        assertTrue("the full path is not logged", lines.none { it.contains(tmp.root.path) })
    }

    @Test
    fun aGameWithoutADataDirectoryLogsThatAndNothingElse() {
        val lines = mutableListOf<String>()
        GameControlsSetup.load(paths(), null, Settings(), explicitSpeeds = null, log = lines::add)
        assertEquals(listOf("shortcuts: no data directory for this game"), lines)
    }

    @Test
    fun aCorruptShortcutFileLogsItsClassAndNoneInUse() {
        val dir = gameData()
        ShortcutsStore.inGameDataDir(dir).path.writeText("{ not json")
        val lines = mutableListOf<String>()
        GameControlsSetup.load(paths(), dir, Settings(), explicitSpeeds = null, log = lines::add)
        assertEquals(1, lines.size)
        assertTrue(lines.single(), lines.single().startsWith("shortcuts: not read (") && lines.single().endsWith("for game-data; none in use, nothing written"))
    }
}
