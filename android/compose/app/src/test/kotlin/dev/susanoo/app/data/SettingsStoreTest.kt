package dev.susanoo.app.data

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

class SettingsStoreTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun settingsFile(): File = File(temp.root, "config/susanoo/settings.json")

    @Test
    fun aMissingFileMeansTheDefaultsAndIsNotCreated() {
        assertEquals(Settings(), SettingsStore(settingsFile()).load())
        assertFalse(settingsFile().exists())
    }

    @Test
    fun aFileWrittenByTheRustAppReadsAsItsValues() {
        val file = Fixtures.copyTo("settings-v1-rust.json", temp.root)
        val settings = SettingsStore(file).load()

        assertEquals(
            LaunchSettings(
                debug = true,
                displayFps = true,
                vsync = false,
                fullscreen = true,
                fixedAspectRatio = false,
                pixelPerfect = true,
                smoothScaling = true,
                ambilight = false,
                soundfont = "/storage/emulated/0/Music/GeneralUser.sf2",
                musicVolume = 80,
                effectsVolume = 60,
            ),
            settings.launch,
        )
        assertEquals(listOf("/storage/emulated/0/Games"), settings.scanRoots)
        assertEquals(6, settings.scanDepth)
        assertEquals("title_asc", settings.sort)
        assertEquals("list", settings.view)
        assertEquals(DisplayMode.SINGLE, settings.displayMode)
        assertEquals(4, settings.fastForwardMultiplier)
    }

    @Test
    fun whatIsWrittenIsTheDocumentRustWrites() {
        val settings = SettingsStore(Fixtures.copyTo("settings-v1-rust.json", temp.root)).load()
        val written = settingsFile()
        SettingsStore(written).save(settings)

        assertTrue(sameJson(Fixtures.json("settings-v1-rust.json"), JSONObject(written.readText())))
        assertEquals(settings, SettingsStore(written).load())
    }

    @Test
    fun unknownFieldsSurviveAnUpdate() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        file.writeText(
            """{"version":1,"future_flag":{"a":[1,2]},"view":"grid",
               "launch":{"future_launch":"kept","vsync":false}}""",
        )

        SettingsStore(file).update { it.copy(view = "list") }

        val json = JSONObject(file.readText())
        assertEquals("list", json.getString("view"))
        assertEquals(2, json.getJSONObject("future_flag").getJSONArray("a").getInt(1))
        assertEquals("kept", json.getJSONObject("launch").getString("future_launch"))
        assertFalse(json.getJSONObject("launch").getBoolean("vsync"))
    }

    @Test
    fun aNewerFileIsRefusedAndNotOverwritten() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        val text = """{"version": 2, "view": "list"}"""
        file.writeText(text)
        val store = SettingsStore(file)

        assertThrows(UnsupportedVersionException::class.java) { store.load() }
        assertThrows(UnsupportedVersionException::class.java) { store.update { it.copy(view = "grid") } }
        assertThrows(UnsupportedVersionException::class.java) { store.save(Settings()) }
        assertEquals(text, file.readText())
    }

    @Test
    fun aCorruptFileIsRefusedAndNotOverwritten() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        for (text in listOf("{ not json", """{"scan_depth": "four"}""", """{"launch": [1]}""")) {
            file.writeText(text)
            val store = SettingsStore(file)

            assertThrows(CorruptStoreException::class.java) { store.load() }
            assertThrows(CorruptStoreException::class.java) { store.save(Settings()) }
            assertEquals(text, file.readText())
        }
    }

    @Test
    fun invalidUtf8IsCorruptNotGarbage() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        file.writeBytes(byteArrayOf('{'.code.toByte(), '"'.code.toByte(), 0xC3.toByte(), 0x28, '"'.code.toByte(), '}'.code.toByte()))

        assertThrows(CorruptStoreException::class.java) { SettingsStore(file).load() }
    }

    @Test
    fun displayModeFallsBackToAutoWithoutLosingTheRest() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        val cases = mapOf(
            "\"mirror\"" to DisplayMode.AUTO,
            "\"Single\"" to DisplayMode.SINGLE,
            "\" off \"" to DisplayMode.SINGLE,
            "false" to DisplayMode.SINGLE,
            "true" to DisplayMode.AUTO,
            "1" to DisplayMode.SINGLE,
            "0" to DisplayMode.AUTO,
            "null" to DisplayMode.AUTO,
        )
        for ((raw, expected) in cases) {
            file.writeText("""{"scan_depth": 6, "view": "list", "display_mode": $raw}""")
            val settings = SettingsStore(file).load()
            assertEquals(raw, expected, settings.displayMode)
            assertEquals(raw, 6, settings.scanDepth)
            assertEquals(raw, "list", settings.view)
        }
    }

    @Test
    fun fastForwardMultiplierFallsBackToThreeWithoutLosingTheRest() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        val cases = mapOf(
            "4" to 4,
            "4.6" to 4,
            "\"5\"" to 5,
            "\"fast\"" to 3,
            "null" to 3,
            "true" to 3,
            "-2" to 3,
            "300" to 3,
        )
        for ((raw, expected) in cases) {
            file.writeText("""{"scan_depth": 4, "fast_forward_multiplier": $raw}""")
            val settings = SettingsStore(file).load()
            assertEquals(raw, expected, settings.fastForwardMultiplier)
            assertEquals(raw, 4, settings.scanDepth)
        }
    }

    @Test
    fun aFileWithoutTheNewerFieldsMeansTheirDefaults() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        file.writeText("""{"version":1,"scan_depth":4,"sort":"title_asc","view":"grid"}""")

        val settings = SettingsStore(file).load()

        assertEquals(DisplayMode.AUTO, settings.displayMode)
        assertEquals(3, settings.fastForwardMultiplier)
        assertTrue(settings.launch.ambilight)
        assertTrue(settings.launch.vsync)
    }

    @Test
    fun anUpdateKeepsWhatAnotherWriterChanged() {
        val file = settingsFile().apply { parentFile.mkdirs() }
        val stale = Settings()
        SettingsStore(file).save(Settings(scanDepth = 6, view = "list", launch = LaunchSettings(debug = true)))

        // The player picks a speed while a game runs; the copy read earlier is stale.
        SettingsStore(file).update { it.copy(fastForwardMultiplier = 4) }

        val settings = SettingsStore(file).load()
        assertEquals(4, settings.fastForwardMultiplier)
        assertEquals(6, settings.scanDepth)
        assertEquals("list", settings.view)
        assertTrue(settings.launch.debug)
        assertNotEquals(stale, settings)
    }

    @Test
    fun aSaveLeavesNoTemporaryFileBehind() {
        val file = settingsFile()
        SettingsStore(file).save(Settings())

        val leftovers = file.parentFile.listFiles()!!.map { it.name }.filter { it.endsWith(".tmp") }
        assertEquals(emptyList<String>(), leftovers)
    }
}
