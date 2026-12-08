package dev.susanoo.app.controls

import dev.susanoo.app.data.CorruptStoreException
import dev.susanoo.app.data.UnsupportedVersionException
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class PadPresetsStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun store(name: String = "pad-presets.json") = PadPresetsStore(File(folder.root, name))

    @Test
    fun aMissingFileIsTheDefaults() {
        val presets = store().load()
        assertEquals(PRESET_COUNT, presets.presets.size)
        assertEquals(0, presets.current)
        assertEquals(DEFAULT_PAD_SCALE, presets.scale, 0f)
        assertEquals(DEFAULT_PAD_OPACITY, presets.opacity, 0f)
        assertEquals(DpadStyle.CROSS, presets.dpadStyle)
        assertTrue(presets.haptics)
        assertTrue(presets.hideOnPhysicalPad)
        assertEquals(FreePad.rgssFullLandscape(), presets.presets[FULL_PRESET_INDEX])
    }

    @Test
    fun aRustWrittenV1FileReadsAsRustReadsIt() {
        val presets = PadPresetsStore(ControlsFixtures.file("pad-presets-v1-rust.json")).load()
        assertEquals(PRESET_COUNT, presets.presets.size)
        assertEquals(3, presets.current)
        assertEquals(0.42f, presets.presets[3].dpadX, 1e-6f)
        assertEquals(1.25f, presets.scale, 1e-6f)
        assertEquals(0.4f, presets.opacity, 1e-6f)
        assertEquals(DpadStyle.GRID, presets.dpadStyle)
        assertFalse(presets.haptics)
    }

    @Test
    fun aTwelveSlotFileGainsSusanoosSlotAndNoSlotMoves() {
        val source = ControlsFixtures.file("pad-presets-12-slot-rust.json")
        val presets = PadPresetsStore(source).load()

        assertEquals(PRESET_COUNT, presets.presets.size)
        assertEquals(3, presets.current)
        assertEquals(0.42f, presets.presets[3].dpadX, 1e-6f)
        assertEquals(FreePad.defaultLandscape().copy(dpadX = 0.42f), presets.presets[3])
        for (index in 0 until 12) {
            if (index != 3) assertEquals("slot $index moved", FreePad.defaultLandscape(), presets.presets[index])
        }
        assertEquals(FreePad.rgssFullLandscape(), presets.presets[FULL_PRESET_INDEX])
        assertTrue(presets.haptics)
    }

    @Test
    fun migrationOnSaveWritesThirteenSlotsAndLosesNothing() {
        val target = folder.newFile("pad-presets.json")
        ControlsFixtures.file("pad-presets-12-slot-rust.json").copyTo(target, overwrite = true)
        val before = PadPresetsStore(target).load()

        PadPresetsStore(target).update { it.withScale(0.8f) }

        val after = JSONObject(target.readText())
        assertEquals(PRESET_COUNT, after.getJSONArray("presets").length())
        assertEquals(1, after.getInt("version"))
        val reread = PadPresetsStore(target).load()
        assertEquals(before.presets, reread.presets)
        assertEquals(0.8f, reread.scale, 1e-6f)
    }

    @Test
    fun slotsPastThirteenAndUnknownFieldsSurviveASave() {
        val target = File(folder.root, "pad-presets.json")
        val base = JSONObject(ControlsFixtures.file("pad-presets-v1-rust.json").readText())
        base.getJSONArray("presets").put(JSONObject("{\"controls\":[],\"dpad_x\":0.1,\"dpad_y\":0.2,\"dpad_size_dp\":100}"))
        base.put("from_a_newer_build", JSONObject("{\"keep\":[1,2]}"))
        target.writeText(base.toString())

        val store = PadPresetsStore(target)
        val loaded = store.load()
        assertEquals(1, loaded.extraSlots.size)
        store.save(loaded.withOpacity(0.5f))

        val written = JSONObject(target.readText())
        assertEquals(14, written.getJSONArray("presets").length())
        assertEquals(0.1, written.getJSONArray("presets").getJSONObject(13).getDouble("dpad_x"), 1e-6)
        assertEquals(2, written.getJSONObject("from_a_newer_build").getJSONArray("keep").length())
    }

    @Test
    fun futureVersionIsRefusedAndNotOverwritten() {
        val target = File(folder.root, "pad-presets.json")
        val text = "{\"version\":2,\"current\":0,\"presets\":[]}"
        target.writeText(text)
        val store = PadPresetsStore(target)

        assertThrows(UnsupportedVersionException::class.java) { store.load() }
        assertThrows(UnsupportedVersionException::class.java) { store.update { it.withScale(0.5f) } }
        assertThrows(UnsupportedVersionException::class.java) { store.save(PadPresets.defaults()) }
        assertEquals(text, target.readText())
    }

    @Test
    fun corruptFilesAreRefusedAndNotOverwritten() {
        val cases = listOf(
            "not json at all",
            "{\"version\":1}",
            "{\"version\":1,\"presets\":\"nope\"}",
            "{\"version\":1,\"presets\":[{\"controls\":[{\"key\":{\"Key\":1,\"Other\":2},\"label\":\"x\",\"x\":0,\"y\":0,\"size_dp\":1}],\"dpad_x\":0,\"dpad_y\":0,\"dpad_size_dp\":1}]}",
            "{\"version\":1,\"presets\":[],\"dpad_style\":\"spiral\"}",
            "{\"version\":1,\"presets\":[],\"current\":-1}",
        )
        for ((index, text) in cases.withIndex()) {
            val target = File(folder.root, "corrupt-$index.json")
            target.writeText(text)
            assertThrows("case $index", CorruptStoreException::class.java) { PadPresetsStore(target).load() }
            assertThrows("case $index", CorruptStoreException::class.java) {
                PadPresetsStore(target).update { it }
            }
            assertEquals(text, target.readText())
        }
    }

    @Test
    fun scaleAndOpacityAreClampedOnLoadAndOnChange() {
        val presets = PadPresets.defaults()
        assertEquals(MAX_PAD_SCALE, presets.withScale(9f).scale, 0f)
        assertEquals(MIN_PAD_SCALE, presets.withScale(0f).scale, 0f)
        assertEquals(1f, presets.withOpacity(3f).opacity, 0f)
        assertEquals(0f, presets.withOpacity(-1f).opacity, 0f)

        val target = File(folder.root, "clamp.json")
        target.writeText("{\"version\":1,\"presets\":[],\"scale\":7,\"opacity\":-2}")
        val loaded = PadPresetsStore(target).load()
        assertEquals(MAX_PAD_SCALE, loaded.scale, 0f)
        assertEquals(0f, loaded.opacity, 0f)
    }

    @Test
    fun aRoundTripKeepsEveryField() {
        val store = store()
        val chosen = PadPresets.defaults()
            .select(3)
            .withCurrentLayout(FreePad.defaultLandscape().copy(dpadY = 0.5f))
            .withScale(1.25f)
            .withOpacity(0.4f)
            .copy(dpadStyle = DpadStyle.STICK, haptics = false, hideOnPhysicalPad = false)
        store.save(chosen)
        assertEquals(chosen, store.load())
    }

    @Test
    fun layoutFollowsTheOrientationOnlyForUntouchedBuiltIns() {
        val presets = PadPresets.defaults()
        assertEquals(FreePad.defaultPortrait(), presets.layoutFor(Orientation.PORTRAIT))
        assertEquals(FreePad.rgssFullPortrait(), presets.select(FULL_PRESET_INDEX).layoutFor(Orientation.PORTRAIT))
        val edited = presets.select(FULL_PRESET_INDEX).withCurrentLayout(FreePad.rgssFullLandscape().copy(dpadY = 0.5f))
        assertEquals(edited.current(), edited.layoutFor(Orientation.PORTRAIT))
        assertNotEquals(FreePad.rgssFullPortrait(), edited.layoutFor(Orientation.PORTRAIT))
    }

    @Test
    fun selectionWrapsAndResetRestoresTheSlotsBuiltIn() {
        val presets = PadPresets.defaults()
        assertEquals(PRESET_COUNT - 1, presets.previous().current)
        assertEquals(0, presets.previous().next().current)
        val full = presets.select(FULL_PRESET_INDEX).withCurrentLayout(FreePad.defaultLandscape())
        assertEquals(FreePad.rgssFullLandscape(), full.resetCurrent().current())
        assertEquals(11, FreePad.rgssFullLandscape().controls.size)
    }
}
