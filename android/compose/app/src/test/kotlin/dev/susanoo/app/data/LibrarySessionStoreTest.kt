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

class LibrarySessionStoreTest {
    @get:Rule
    val temp = TemporaryFolder()

    private fun sessionFile(): File = File(temp.root, "data/susanoo/library-session.json")

    @Test
    fun aRustWrittenRecordIsTakenOnceWithItsPendingGame() {
        val file = Fixtures.copyTo("library-session-v1-rust.json", temp.root)
        val store = LibrarySessionStore(file)

        val taken = store.take() as SessionTake.Restored
        assertEquals("favorites", taken.session.section)
        assertEquals("fusion", taken.session.search)
        assertEquals(512.5f, taken.session.scroll, 0f)
        assertEquals(
            PendingLaunch(
                gameDir = "/storage/emulated/0/Games/Alfa",
                configPath = "/data/susanoo/runs/alfa/susanoo-engine.json",
                title = "Alfa Title",
            ),
            taken.session.launch,
        )
        assertFalse("taken: one shot per return", file.exists())
        assertEquals(SessionTake.None, store.take())
    }

    @Test
    fun aRecordWithoutALaunchIsReadAsWritten() {
        val file = Fixtures.copyTo("library-session-no-launch-v1-rust.json", temp.root)
        val taken = LibrarySessionStore(file).take() as SessionTake.Restored

        assertEquals(LibrarySession(section = "library", search = "dark", scroll = 120f), taken.session)
        assertNull(taken.session.launch)
    }

    @Test
    fun whatIsWrittenIsTheDocumentRustWrites() {
        val session = LibrarySession(section = "favorites", search = "fusion", scroll = 512.5f).withLaunch(
            PendingLaunch(
                gameDir = "/storage/emulated/0/Games/Alfa",
                configPath = "/data/susanoo/runs/alfa/susanoo-engine.json",
                title = "Alfa Title",
            ),
        )
        val store = LibrarySessionStore(sessionFile())
        store.save(session)

        assertTrue(sameJson(Fixtures.json("library-session-v1-rust.json"), JSONObject(sessionFile().readText())))
        assertEquals(SessionTake.Restored(session), store.take())
    }

    @Test
    fun aSessionWithoutALaunchIsWrittenWithANullLaunch() {
        val file = sessionFile()
        LibrarySessionStore(file).save(LibrarySession(section = "library", search = "dark", scroll = 120f))

        assertTrue(sameJson(Fixtures.json("library-session-no-launch-v1-rust.json"), JSONObject(file.readText())))
    }

    @Test
    fun anEmptySessionRemovesTheOldRecord() {
        val store = LibrarySessionStore(sessionFile())
        store.save(LibrarySession(section = "library", search = "old", scroll = 80f))
        assertTrue(sessionFile().exists())

        store.save(LibrarySession())

        assertFalse(sessionFile().exists())
        assertEquals(SessionTake.None, store.take())
    }

    @Test
    fun aCorruptRecordIsMovedAsideNotDeleted() {
        val file = sessionFile().apply { parentFile.mkdirs() }
        file.writeText("{ not json")

        val result = LibrarySessionStore(file).take() as SessionTake.Quarantined

        assertFalse(file.exists())
        assertEquals("{ not json", result.moved.readText())
        assertTrue(result.moved.name.startsWith("library-session.json.corrupt-"))
    }

    @Test
    fun aRecordFromANewerVersionIsLeftInPlace() {
        val file = sessionFile().apply { parentFile.mkdirs() }
        file.writeText("""{"version": 7, "section": "library"}""")

        assertEquals(SessionTake.Unsupported(7), LibrarySessionStore(file).take())
        assertTrue(file.exists())
        assertEquals("""{"version": 7, "section": "library"}""", file.readText())
    }

    @Test
    fun aCorruptOrNewerRecordIsNotOverwrittenBySave() {
        val file = sessionFile().apply { parentFile.mkdirs() }
        file.writeText("{ broken")
        val store = LibrarySessionStore(file)

        assertThrows(CorruptStoreException::class.java) { store.save(LibrarySession(section = "library", scroll = 1f)) }
        assertEquals("{ broken", file.readText())

        file.writeText("""{"version": 9}""")
        assertThrows(UnsupportedVersionException::class.java) { store.save(LibrarySession(section = "library", scroll = 1f)) }
        assertEquals("""{"version": 9}""", file.readText())
    }

    @Test
    fun aMissingRecordIsNoneAndClearingItIsFine() {
        val store = LibrarySessionStore(sessionFile())
        assertEquals(SessionTake.None, store.take())
        store.clear()
    }

    @Test
    fun unknownFieldsSurviveAWrite() {
        val session = SessionFormat.decode(
            JSONObject(
                """{"version":1,"section":"library","future":[true],
                   "launch":{"game_dir":"/g","config_path":"/c","title":"T","future_launch":1}}""",
            ),
        )

        val written = SessionFormat.encode(session)

        assertTrue(written.getJSONArray("future").getBoolean(0))
        assertEquals(1, written.getJSONObject("launch").getInt("future_launch"))
    }
}
