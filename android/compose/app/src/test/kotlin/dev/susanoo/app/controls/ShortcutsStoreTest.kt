package dev.susanoo.app.controls

import dev.susanoo.app.data.CorruptStoreException
import dev.susanoo.app.data.UnsupportedVersionException
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.Rule
import org.junit.rules.TemporaryFolder

class ShortcutsStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun fileIn(name: String = SHORTCUTS_FILE) = File(folder.root, name)

    @Test
    fun aMissingFileIsTheEmptyProfile() {
        assertEquals(ShortcutProfile(), ShortcutsStore(fileIn()).load())
    }

    @Test
    fun aRustWrittenProfileReadsAsRustReadsIt() {
        val profile = ShortcutsStore(ControlsFixtures.file("shortcuts-v1-rust.json")).load()
        assertEquals(
            listOf(
                Shortcut(scancode = 7, padButton = 0, touch = true),
                Shortcut(scancode = 8, padButton = null, touch = false),
                Shortcut(scancode = 40, padButton = null, touch = true),
            ),
            profile.shortcuts,
        )
    }

    @Test
    fun theWrittenFileMatchesTheRustFormat() {
        val target = fileIn()
        ShortcutsStore(target).save(ShortcutProfile(listOf(Shortcut(7, 0, true), Shortcut(8, null, false))))
        val json = JSONObject(target.readText())
        assertEquals(1, json.getInt("version"))
        val rows = json.getJSONArray("shortcuts")
        assertEquals("D", rows.getJSONObject(0).getString("key"))
        assertEquals("A", rows.getJSONObject(0).getString("pad_button"))
        assertEquals(false, rows.getJSONObject(1).has("pad_button"))
        assertEquals(false, rows.getJSONObject(1).getBoolean("touch"))
    }

    @Test
    fun aGameProfileLivesInTheDirectoryTheCallerGives() {
        val gameDataDir = File(folder.root, "game-data")
        val store = ShortcutsStore.inGameDataDir(gameDataDir)
        store.save(ShortcutProfile(listOf(Shortcut(4))))
        assertTrue(File(gameDataDir, SHORTCUTS_FILE).isFile)
        assertEquals(listOf(Shortcut(4)), store.load().shortcuts)
    }

    @Test
    fun addAnswersTheExistingRowAndRefusesWhenFull() {
        var profile = ShortcutProfile()
        val (first, index) = profile.add(7)
        profile = first
        assertEquals(0, index)
        val (again, sameRow) = profile.add(7)
        assertEquals(0, sameRow)
        assertEquals(1, again.shortcuts.size)

        var full = ShortcutProfile()
        for (choice in KEY_CHOICES.take(MAX_SHORTCUTS)) full = full.add(choice.scancode).first
        val (refused, none) = full.add(KEY_CHOICES[MAX_SHORTCUTS].scancode)
        assertNull(none)
        assertEquals(MAX_SHORTCUTS, refused.shortcuts.size)
    }

    @Test
    fun oneButtonSendsOneKeyAndOneKeyIsOneRow() {
        var profile = ShortcutProfile(listOf(Shortcut(7), Shortcut(8)))
        profile = profile.setPadButton(0, 0)
        assertEquals(7, profile.keyForButton(0))
        profile = profile.setPadButton(1, 0)
        assertEquals(8, profile.keyForButton(0))
        assertNull(profile.shortcuts[0].padButton)

        // Editing row 0 onto row 1's key drops row 1 (and its button with it).
        profile = profile.setPadButton(1, 1).setKey(0, 8)
        assertEquals(listOf(Shortcut(8, null, true)), profile.shortcuts)
        assertNull(profile.keyForButton(1))
    }

    @Test
    fun setKeyWithAnEarlierRowKeepsTheEditedRow() {
        val profile = ShortcutProfile(listOf(Shortcut(7), Shortcut(8), Shortcut(9)))
            .setPadButton(2, 3)
            .setKey(2, 7)
        // Row 0 (key 7) is removed as the duplicate; the edited row moves up one.
        assertEquals(listOf(Shortcut(8), Shortcut(7, 3)), profile.shortcuts)
    }

    @Test
    fun removeRestoreAndTouchRowsAreWholeOperations() {
        var profile = ShortcutProfile(listOf(Shortcut(7), Shortcut(8, touch = false)))
        assertEquals(listOf(Shortcut(7)), profile.remove(1).shortcuts)
        assertEquals(profile, profile.remove(9))
        assertEquals(listOf(Shortcut(7)), profile.touchRows())
        profile = profile.setTouch(1, true)
        assertEquals(2, profile.touchRows().size)
        assertEquals(ShortcutProfile(), profile.restoreDefaults())
    }

    @Test
    fun scancodeFormIsKeptAndUnknownRowsAreKeptNotDropped() {
        val target = fileIn()
        target.writeText(
            """{"version":1,"shortcuts":[
                {"key":"NOT_A_KEY","touch":true},
                {"key":"SCANCODE_300","touch":false},
                {"key":"SCANCODE_0"},
                {"key":"D","pad_button":"NOT_A_BUTTON"},
                {"key":"D"},
                {"key":"E","pad_button":"A"},
                {"key":"F","pad_button":"A"}
            ]}""",
        )
        val profile = ShortcutsStore(target).load()
        assertEquals(
            listOf(
                Shortcut(300, null, false),
                Shortcut(7, null, true, rawPadButton = "NOT_A_BUTTON"),
                Shortcut(8, 0, true),
                Shortcut(9, null, true, rawPadButton = "A"),
            ),
            profile.shortcuts,
        )
        assertEquals(3, profile.kept.size)
        assertTrue(profile.kept[0].contains("NOT_A_KEY"))
        assertTrue(profile.kept[1].contains("SCANCODE_0"))
        assertTrue(profile.kept[2].contains("\"key\":\"D\""))
    }

    @Test
    fun keptRowsSurviveASaveAndTheEditedRowsComeFirst() {
        val target = fileIn()
        target.writeText(
            """{"version":1,"shortcuts":[{"key":"NEWER_KEY","touch":true,"pad_button":"A"},{"key":"D"}]}""",
        )
        val store = ShortcutsStore(target)
        val loaded = store.load()
        store.save(loaded.setTouch(0, true).add(8).first)

        val rows = JSONObject(target.readText()).getJSONArray("shortcuts")
        assertEquals(3, rows.length())
        assertEquals("D", rows.getJSONObject(0).getString("key"))
        assertEquals("E", rows.getJSONObject(1).getString("key"))
        assertEquals("NEWER_KEY", rows.getJSONObject(2).getString("key"))
        assertEquals("A", rows.getJSONObject(2).getString("pad_button"))
        // Reading it again gives the same profile.
        assertEquals(store.load().kept, loaded.kept)
    }

    @Test
    fun aRawPadButtonIsWrittenBackUntilTheRowIsGivenAButton() {
        val target = fileIn()
        target.writeText("""{"version":1,"shortcuts":[{"key":"D","pad_button":"LATER_BUTTON"}]}""")
        val store = ShortcutsStore(target)
        store.save(store.load())
        assertEquals("LATER_BUTTON", JSONObject(target.readText()).getJSONArray("shortcuts").getJSONObject(0).getString("pad_button"))

        val edited = store.load().setPadButton(0, 1)
        store.save(edited)
        assertEquals("B", JSONObject(target.readText()).getJSONArray("shortcuts").getJSONObject(0).getString("pad_button"))
    }

    @Test
    fun aFileWithRowsThisVersionDoesNotKnowReadsAndKeepsThem() {
        // Written by hand (see tests/compat/android-controls/README.md): Rust loads 2 rows from it too.
        val loaded = ShortcutsStore(ControlsFixtures.file("shortcuts-kept-rows-v1.json")).load()
        assertEquals(listOf(Shortcut(7, 0, true), Shortcut(8, null, false)), loaded.shortcuts)
        assertEquals(2, loaded.kept.size)

        val target = fileIn()
        ShortcutsStore(target).save(loaded)
        val rows = JSONObject(target.readText()).getJSONArray("shortcuts")
        assertEquals(4, rows.length())
        assertEquals("NEWER_KEY", rows.getJSONObject(2).getString("key"))
        assertEquals("SCANCODE_600", rows.getJSONObject(3).getString("key"))
    }

    @Test
    fun aFutureVersionIsRefusedAndNotOverwritten() {
        val target = fileIn()
        val text = """{"version":2,"shortcuts":[]}"""
        target.writeText(text)
        val store = ShortcutsStore(target)
        assertThrows(UnsupportedVersionException::class.java) { store.load() }
        assertThrows(UnsupportedVersionException::class.java) { store.save(ShortcutProfile()) }
        assertEquals(text, target.readText())
    }

    @Test
    fun aCorruptFileIsRefusedAndNotOverwritten() {
        val cases = listOf("{", "[]", """{"version":1,"shortcuts":"x"}""", """{"version":1,"shortcuts":[{"key":3}]}""")
        for ((index, text) in cases.withIndex()) {
            val target = File(folder.root, "bad-$index.json")
            target.writeText(text)
            assertThrows("case $index", CorruptStoreException::class.java) { ShortcutsStore(target).load() }
            assertEquals(text, target.readText())
        }
    }
}
