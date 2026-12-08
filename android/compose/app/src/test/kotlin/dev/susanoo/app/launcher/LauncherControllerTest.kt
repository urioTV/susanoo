package dev.susanoo.app.launcher

import dev.susanoo.app.controls.PadPresetsStore
import dev.susanoo.app.data.GameEntry
import dev.susanoo.app.data.LibraryRepository
import dev.susanoo.app.data.LibrarySection
import dev.susanoo.app.data.SusanooPaths
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * The controller on the JVM: a scope that runs on the test thread's dispatcher
 * (Unconfined, so no Android main looper is needed) and the real repository on
 * a temporary files directory. Repository calls hop to Dispatchers.IO, so each
 * check waits for the state it expects.
 */
class LauncherControllerTest {
    @get:Rule
    val temp = TemporaryFolder()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)

    @After
    fun stop() {
        scope.cancel()
    }

    private fun repo(): LibraryRepository = LibraryRepository(SusanooPaths(temp.root))

    private fun controller(repo: LibraryRepository) = LauncherController(repo, scope, now = { 1_000L })

    private fun waitUntil(message: String, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + 10_000
        while (!condition()) {
            if (System.currentTimeMillis() > deadline) throw AssertionError("timed out: $message")
            Thread.sleep(5)
        }
    }

    private fun write(file: File, text: String) {
        file.parentFile?.mkdirs()
        file.writeText(text)
    }

    @Test
    fun aDamagedSettingsFileIsReportedAndNeverOverwritten() {
        val repo = repo()
        val settings = repo.paths.settingsFile
        write(settings, "{ this is not json")
        val before = settings.readText()

        val c = controller(repo)
        c.start { null }
        waitUntil("settings error") { c.settingsError != null }

        assertNull(c.settings)
        c.toggleFavorite("nothing")
        c.changeSearch("zelda")
        c.setSort(dev.susanoo.app.data.LibrarySort.TITLE_DESC)
        // The refusal lands in settingsError (the file is named), so give the
        // IO hop a moment before checking that nothing was written.
        Thread.sleep(300)
        assertEquals(before, settings.readText())
    }

    @Test
    fun aNewerLibraryFileIsReportedAndNeverOverwritten() {
        val repo = repo()
        write(repo.paths.libraryFile, "{\"version\": 999, \"games\": []}")
        val before = repo.paths.libraryFile.readText()

        val c = controller(repo)
        c.start { null }
        waitUntil("library error") { c.libraryError != null }

        assertNull(c.library)
        assertTrue(c.libraryError!!.contains("newer"))
        c.reload()
        waitUntil("still an error") { c.libraryError != null }
        assertEquals(before, repo.paths.libraryFile.readText())
    }

    @Test
    fun scanIsRefusedWithoutStorageAccess() {
        val repo = repo()
        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.settings != null || c.settingsError != null }

        c.changeStorageAccess(false)
        c.scan()

        assertTrue(c.notice!!.error)
        assertNull(c.scanProgress)
        assertFalse(repo.paths.libraryFile.exists())
    }

    @Test
    fun extraRootsArePersistedInSettings() {
        val repo = repo()
        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.settings != null }

        c.addScanRoot("/storage/emulated/0/Games")
        c.addScanRoot("/storage/emulated/0/Games")
        waitUntil("root added") { c.settings?.scanRoots == listOf("/storage/emulated/0/Games") }
        assertEquals(listOf("/storage/emulated/0/Games"), repo.settings().scanRoots)

        c.removeScanRoot("/storage/emulated/0/Games")
        waitUntil("root removed") { c.settings?.scanRoots?.isEmpty() == true }
        assertTrue(repo.settings().scanRoots.isEmpty())
    }

    @Test
    fun theSettingsSlidersClampAndPersist() {
        val repo = repo()
        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.settings != null }

        c.setMusicVolume(140)
        c.setEffectsVolume(-5)
        waitUntil("volumes clamped") {
            c.settings?.launch?.musicVolume == 100 && c.settings?.launch?.effectsVolume == 0
        }
        c.setScanDepth(99)
        waitUntil("depth clamped high") { c.settings?.scanDepth == SCAN_DEPTH_RANGE.last }
        c.setScanDepth(0)
        waitUntil("depth clamped low") { c.settings?.scanDepth == SCAN_DEPTH_RANGE.first }

        val saved = repo.settings()
        assertEquals(100, saved.launch.musicVolume)
        assertEquals(0, saved.launch.effectsVolume)
        assertEquals(SCAN_DEPTH_RANGE.first, saved.scanDepth)
    }

    @Test
    fun favoriteAndRemoveChangeTheLibraryOnly() {
        val repo = repo()
        val folder = temp.newFolder("Games", "Alpha")
        repo.editLibrary { it.add(GameEntry.of(folder.path).copy(title = "Alpha")) }
        val id = GameEntry.of(folder.path).id

        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.library != null }

        c.toggleFavorite(id)
        waitUntil("favorite") { c.library?.get(id)?.favorite == true }
        assertTrue(repo.library().get(id)!!.favorite)

        c.removeFromLibrary(id)
        waitUntil("removed") { c.notice != null }
        assertEquals(0, c.library?.size)
        assertTrue(folder.isDirectory)
        assertFalse(c.notice!!.error)
    }

    @Test
    fun aGameThatCannotStartIsNotRecordedAsPlayed() {
        val repo = repo()
        val folder = temp.newFolder("Games", "Beta")
        repo.editLibrary { it.add(GameEntry.of(folder.path).copy(title = "Beta")) }
        val id = GameEntry.of(folder.path).id
        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.library != null }

        val started = AtomicReference<GameLaunch?>(null)
        c.play(id) { launch ->
            started.set(launch)
            ENGINE_REFUSAL
        }
        waitUntil("notice") { c.notice?.error == true }
        assertEquals(ENGINE_REFUSAL, c.notice?.message)
        assertEquals(folder.path, started.get()?.gamePath)
        assertNull(repo.library().get(id)!!.lastPlayed)
    }

    @Test
    fun aStartedGameIsRecordedAndTheSessionIsKept() {
        val repo = repo()
        val folder = temp.newFolder("Games", "Gamma")
        repo.editLibrary { it.add(GameEntry.of(folder.path).copy(title = "Gamma")) }
        val id = GameEntry.of(folder.path).id
        val c = controller(repo)
        c.start { null }
        waitUntil("loaded") { c.library != null }
        c.selectSection(LibrarySection.FAVORITES)
        c.changeSearch("gam")

        c.play(id) { null }
        waitUntil("played") { repo.library().get(id)?.lastPlayed == 1_000L }
        val taken = repo.takeSession() as dev.susanoo.app.data.SessionTake.Restored
        assertEquals("favorites", taken.session.section)
    }

    @Test
    fun aSessionIsRestoredOnceAndAPendingLaunchStarts() {
        val repo = repo()
        repo.saveSession(
            dev.susanoo.app.data.LibrarySession(
                section = "favorites",
                search = "zel",
                scroll = 4f,
                launch = dev.susanoo.app.data.PendingLaunch(
                    gameDir = temp.root.path,
                    configPath = "",
                    title = "Pending",
                ),
            ),
        )
        val c = controller(repo)
        val pending = AtomicReference<GameLaunch?>(null)
        c.start { launch ->
            pending.set(launch)
            null
        }
        waitUntil("restored") { c.loaded || c.libraryError != null }

        assertEquals(LibrarySection.FAVORITES, c.section)
        assertEquals("zel", c.search)
        assertEquals(4, c.restoredScroll)
        assertEquals("Pending", pending.get()?.title)
        assertFalse(repo.paths.sessionFile.exists())
    }

    @Test
    fun aCorruptSessionIsMovedAsideAndSaysSo() {
        val repo = repo()
        write(repo.paths.sessionFile, "{ broken")
        val c = controller(repo)
        c.start { null }
        waitUntil("notice") { c.notice != null }

        assertTrue(c.notice!!.message.contains("moved to"))
        assertEquals(LibrarySection.LIBRARY, c.section)
        assertTrue(repo.paths.dataDir.listFiles()!!.any { it.name.contains("corrupt") })
    }

    private val ENGINE_REFUSAL = "engine refused"

    private fun padFile(repo: LibraryRepository) = repo.paths.padPresetsFile

    @Test
    fun theControlsEditorOpensOffTheUiThreadOverThePrivateFile() {
        val repo = repo()
        PadPresetsStore(padFile(repo)).save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openControls()
        waitUntil("editor opened") { c.padEditor != null }

        assertEquals(LauncherScreen.CONTROLS, c.screen)
        assertTrue(c.padEditor!!.state.writable)
        assertNull(c.padEditor!!.state.error)
        assertFalse(c.padEditor!!.state.dirty)
    }

    @Test
    fun leavingSettingsSavesTheInlinePadDraft() {
        val repo = repo()
        val store = PadPresetsStore(padFile(repo))
        store.save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openSettings()
        c.ensureSettingsPadEditor()
        waitUntil("inline editor loaded") { c.settingsPadEditor != null }
        val editor = c.settingsPadEditor!!
        val wanted = !editor.state.presets.haptics
        editor.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, wanted) }
        assertTrue(editor.state.dirty)

        c.back()
        assertEquals(LauncherScreen.LIBRARY, c.screen)
        waitUntil("pad draft saved") { !editor.state.dirty }
        assertEquals(wanted, store.load().haptics)
    }

    @Test
    fun inlinePadChangesAreSavedBeforeTheExplicitEditorOpens() {
        val repo = repo()
        val store = PadPresetsStore(padFile(repo))
        store.save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openSettings()
        c.ensureSettingsPadEditor()
        waitUntil("inline editor loaded") { c.settingsPadEditor != null }
        val wanted = !c.settingsPadEditor!!.state.presets.haptics
        c.settingsPadEditor!!.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, wanted) }

        c.openControls()
        waitUntil("explicit editor opened after the inline save") {
            c.screen == LauncherScreen.CONTROLS && c.padEditor != null
        }
        assertEquals(wanted, store.load().haptics)
        assertEquals(wanted, c.padEditor!!.state.presets.haptics)
    }

    @Test
    fun newerInlineSettingsReplaceAnAbandonedEditorDraft() {
        val repo = repo()
        val store = PadPresetsStore(padFile(repo))
        store.save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openSettings()
        c.ensureSettingsPadEditor()
        waitUntil("inline editor loaded") { c.settingsPadEditor != null }
        val firstInline = c.settingsPadEditor

        c.openControls()
        waitUntil("explicit editor loaded") { c.padEditor != null }
        val abandoned = c.padEditor!!
        abandoned.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, !it.presets.haptics) }
        c.back()
        assertEquals(LauncherScreen.SETTINGS, c.screen)
        waitUntil("inline editor re-read") { c.settingsPadEditor != null && c.settingsPadEditor !== firstInline }
        val inline = c.settingsPadEditor!!
        val scale = if (inline.state.presets.scale < 1.1f) 1.1f else 1.0f
        inline.update { dev.susanoo.app.controls.PadEditing.setScale(it, scale) }

        c.openControls()
        waitUntil("editor reopened on the saved file") { c.padEditor != null && c.padEditor !== abandoned }
        assertEquals(scale, store.load().scale, 0.001f)
        assertFalse(c.padEditor!!.state.dirty)
        assertTrue(c.notice?.message?.contains("replaced") == true)
    }

    @Test
    fun anInlineDraftThatCannotBeSavedKeepsSettingsAndTheDraft() {
        val repo = repo()
        write(padFile(repo), "{ not json")
        val before = padFile(repo).readText()
        val c = controller(repo)
        c.openSettings()
        c.ensureSettingsPadEditor()
        waitUntil("inline editor loaded") { c.settingsPadEditor != null }
        val editor = c.settingsPadEditor!!
        assertFalse(editor.state.writable)
        editor.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, !it.presets.haptics) }

        c.openControls()
        waitUntil("save refusal reported") { c.notice?.error == true }
        assertEquals(LauncherScreen.SETTINGS, c.screen)
        assertTrue("the draft is kept", editor.state.dirty)
        assertEquals(before, padFile(repo).readText())
    }

    @Test
    fun theExplicitEditorsAbandonedDraftIsNotSavedByLeavingSettings() {
        val repo = repo()
        val store = PadPresetsStore(padFile(repo))
        store.save(dev.susanoo.app.controls.PadPresets.defaults())
        val savedHaptics = store.load().haptics
        val c = controller(repo)
        c.openSettings()
        c.ensureSettingsPadEditor()
        waitUntil("inline editor loaded") { c.settingsPadEditor != null }

        c.openControls()
        waitUntil("explicit editor loaded") { c.padEditor != null }
        val editor = c.padEditor!!
        editor.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, !it.presets.haptics) }
        assertTrue(editor.state.dirty)

        c.back()
        assertEquals(LauncherScreen.SETTINGS, c.screen)
        c.back()
        assertEquals(LauncherScreen.LIBRARY, c.screen)
        Thread.sleep(300)
        assertEquals(savedHaptics, store.load().haptics)
        assertTrue("the editor draft is kept for its own Save/Revert", editor.state.dirty)
    }

    @Test
    fun anUnreadablePadFileGivesAReadOnlyEditorThatWritesNothing() {
        val repo = repo()
        write(padFile(repo), "{ not json")
        val before = padFile(repo).readText()
        val c = controller(repo)
        c.openControls()
        waitUntil("editor opened") { c.padEditor != null }

        val state = c.padEditor!!.state
        assertFalse(state.writable)
        assertTrue(state.error!!.contains("Could not read"))
        assertFalse(c.padEditor!!.save())
        assertEquals(before, padFile(repo).readText())
    }

    @Test
    fun aDraftWithUnsavedChangesSurvivesLeavingAndComingBack() {
        val repo = repo()
        PadPresetsStore(padFile(repo)).save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openControls()
        waitUntil("editor opened") { c.padEditor != null }
        val editor = c.padEditor!!
        editor.update { dev.susanoo.app.controls.PadEditing.setHaptics(it, !it.presets.haptics) }
        assertTrue(editor.state.dirty)
        val onDisk = padFile(repo).readText()

        c.back()
        assertEquals(LauncherScreen.SETTINGS, c.screen)
        assertTrue(c.notice!!.message.contains("kept"))

        c.openControls()
        // A dirty draft is not reopened: the same editor, with the draft still in it.
        assertSame(editor, c.padEditor)
        assertTrue(c.padEditor!!.state.dirty)
        assertEquals(onDisk, padFile(repo).readText())
    }

    @Test
    fun aCleanEditorIsReopenedSoItShowsWhatIsOnDisk() {
        val repo = repo()
        PadPresetsStore(padFile(repo)).save(dev.susanoo.app.controls.PadPresets.defaults())
        val c = controller(repo)
        c.openControls()
        waitUntil("editor opened") { c.padEditor != null }
        val first = c.padEditor!!
        c.back()

        PadPresetsStore(padFile(repo)).save(
            dev.susanoo.app.controls.PadPresets.defaults().copy(haptics = !first.state.presets.haptics),
        )
        c.openControls()
        waitUntil("reopened") { c.padEditor !== first }
        assertEquals(!first.state.presets.haptics, c.padEditor!!.state.presets.haptics)
    }
}
