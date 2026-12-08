package dev.susanoo.app.controls

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The editors' persisting: saves land, failures are shown and keep the draft, bad files are never written over. */
class EditorControllersTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun aSavedPadEditWritesTheV1FileAndClearsDirty() {
        val file = File(folder.root, "pad-presets.json")
        val controller = PadEditorController.open(PadPresetsStore(file))
        assertFalse(controller.state.dirty)
        controller.update { PadEditing.setScale(it, 1.25f) }
        assertTrue(controller.state.dirty)

        assertTrue(controller.save())
        assertFalse(controller.state.dirty)
        assertNull(controller.state.error)
        assertEquals("Saved", controller.state.notice)
        val json = JSONObject(file.readText())
        assertEquals(1, json.getInt("version"))
        assertEquals(1.25, json.getDouble("scale"), 1e-6)
        assertEquals(PRESET_COUNT, json.getJSONArray("presets").length())
    }

    @Test
    fun aFailedSaveIsShownAndTheDraftIsKept() {
        // The parent of the settings file is a regular file, so the write fails.
        val blocker = File(folder.root, "blocked").apply { writeText("not a folder") }
        val file = File(blocker, "pad-presets.json")
        val controller = PadEditorController.open(PadPresetsStore(file))
        controller.update { PadEditing.setOpacity(it, 0.3f) }

        assertFalse(controller.save())
        val error = controller.state.error
        assertNotNull(error)
        assertTrue(error!!.startsWith("Not saved:"))
        assertTrue("the draft is still there", controller.state.dirty)
        assertEquals(0.3f, controller.state.presets.opacity, 1e-6f)
        assertNull(controller.state.notice)
    }

    @Test
    fun aRetryAfterTheFolderAppearsSavesAndClearsTheError() {
        // The folder is a regular file for now, so the save fails.
        val parent = File(folder.root, "later")
        parent.writeText("file, for now")
        val file = File(parent, "pad-presets.json")
        val controller = PadEditorController.open(PadPresetsStore(file))
        controller.update { PadEditing.setScale(it, 0.5f) }
        assertFalse(controller.save())

        parent.delete()
        parent.mkdirs()
        assertTrue(controller.save())
        assertNull(controller.state.error)
        assertTrue(file.isFile)
    }

    @Test
    fun aFutureFileGivesAReadOnlyEditorThatWritesNothing() {
        val file = File(folder.root, "pad-presets.json")
        val text = """{"version":2,"presets":[]}"""
        file.writeText(text)
        val controller = PadEditorController.open(PadPresetsStore(file))
        assertFalse(controller.state.writable)
        assertTrue(controller.state.error!!.startsWith("Could not read"))

        controller.update { PadEditing.setScale(it, 0.5f) }
        assertFalse(controller.save())
        assertTrue(controller.state.error!!.contains("nothing is written"))
        assertEquals(text, file.readText())
    }

    @Test
    fun aCorruptFileGivesAReadOnlyEditorThatWritesNothing() {
        val file = File(folder.root, "pad-presets.json")
        file.writeText("{ not json")
        val controller = PadEditorController.open(PadPresetsStore(file))
        assertFalse(controller.state.writable)
        assertFalse(controller.save())
        assertEquals("{ not json", file.readText())
    }

    @Test
    fun revertBringsBackTheSavedDocument() {
        val file = File(folder.root, "pad-presets.json")
        val controller = PadEditorController.open(PadPresetsStore(file))
        controller.update { PadEditing.setStyle(it, DpadStyle.GRID) }
        controller.revert()
        assertEquals(DpadStyle.CROSS, controller.state.presets.dpadStyle)
        assertFalse(controller.state.dirty)
    }

    @Test
    fun aShortcutSaveWritesTheGameFileAndKeepsRowsItDoesNotShow() {
        val gameData = File(folder.root, "game-data")
        val store = ShortcutsStore.inGameDataDir(gameData)
        val file = store.path
        file.parentFile.mkdirs()
        file.writeText("""{"version":1,"shortcuts":[{"key":"SOMETHING_NEW"},{"key":"D"}]}""")

        val controller = ShortcutsEditorController.open(store)
        assertEquals(1, controller.state.profile.shortcuts.size)
        controller.update { ShortcutsEditing.setTouch(it, 0, false) }
        assertTrue(controller.save())

        val rows = JSONObject(file.readText()).getJSONArray("shortcuts")
        assertEquals("D", rows.getJSONObject(0).getString("key"))
        assertEquals(false, rows.getJSONObject(0).getBoolean("touch"))
        assertEquals("SOMETHING_NEW", rows.getJSONObject(1).getString("key"))
    }

    @Test
    fun aShortcutFailureIsShownAndKeepsTheDraft() {
        val blocker = File(folder.root, "blocked").apply { writeText("x") }
        val controller = ShortcutsEditorController.open(ShortcutsStore.inGameDataDir(blocker))
        controller.update { ShortcutsEditing.addKey(it, 7) }
        assertFalse(controller.save())
        assertTrue(controller.state.error!!.startsWith("Not saved:"))
        assertTrue(controller.state.dirty)
        assertEquals(listOf(7), controller.state.profile.shortcuts.map { it.scancode })
    }

    @Test
    fun aCorruptShortcutFileIsReadOnly() {
        val gameData = File(folder.root, "game")
        gameData.mkdirs()
        File(gameData, SHORTCUTS_FILE).writeText("[]")
        val controller = ShortcutsEditorController.open(ShortcutsStore.inGameDataDir(gameData))
        assertFalse(controller.state.writable)
        assertFalse(controller.save())
        assertEquals("[]", File(gameData, SHORTCUTS_FILE).readText())
    }
}
