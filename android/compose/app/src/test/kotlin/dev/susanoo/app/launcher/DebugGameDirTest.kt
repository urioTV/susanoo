package dev.susanoo.app.launcher

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class DebugGameDirTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun absentWithoutTheExtra() {
        assertEquals(DebugGameDir.Resolution.Absent, DebugGameDir.resolve(null, debuggable = true))
    }

    @Test
    fun ignoredCompletelyInAReleaseBuild() {
        val game = temp.newFolder("Game")
        // Even a perfectly valid folder is not looked at: the extra does not exist for release.
        assertEquals(DebugGameDir.Resolution.Absent, DebugGameDir.resolve(game.path, debuggable = false))
    }

    @Test
    fun acceptsADirectoryAndCanonicalisesIt() {
        val game = temp.newFolder("Games", "Alpha")
        val roundabout = File(game, "../Alpha/.").path
        val resolved = DebugGameDir.resolve(roundabout, debuggable = true)
        val accepted = resolved as DebugGameDir.Resolution.Accept
        assertEquals(game.canonicalPath, accepted.dir.path)
    }

    @Test
    fun rejectsBlankMissingAndPlainFiles() {
        assertTrue(DebugGameDir.resolve("  ", debuggable = true) is DebugGameDir.Resolution.Reject)
        val missing = File(temp.root, "nope").path
        assertTrue(DebugGameDir.resolve(missing, debuggable = true) is DebugGameDir.Resolution.Reject)
        val file = temp.newFile("Game.ini")
        assertTrue(DebugGameDir.resolve(file.path, debuggable = true) is DebugGameDir.Resolution.Reject)
    }

    @Test
    fun theRejectionNamesThePath() {
        val missing = File(temp.root, "nope").canonicalPath
        val reject = DebugGameDir.resolve(missing, debuggable = true) as DebugGameDir.Resolution.Reject
        assertTrue(reject.reason.contains(missing))
        assertFalse(reject.reason.isBlank())
    }
}
