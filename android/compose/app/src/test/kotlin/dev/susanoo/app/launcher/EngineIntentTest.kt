package dev.susanoo.app.launcher

import dev.susanoo.app.engine.GameActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class EngineIntentTest {
    private val game = GameLaunch("/storage/emulated/0/Games/Alpha", "Alpha")

    @Test
    fun theContractLiteralsAreTheEnginesOwn() {
        assertEquals("dev.susanoo.app.engine.GameActivity", EngineIntent.ENGINE_ACTIVITY)
        assertEquals("dev.susanoo.app.engine.extra.GAME_DIR", EngineIntent.EXTRA_GAME_DIR)
        assertEquals("dev.susanoo.app.engine.extra.GAME_TITLE", EngineIntent.EXTRA_GAME_TITLE)
        assertEquals("dev.susanoo.app.engine.extra.DEBUG_CONTROLS", EngineIntent.EXTRA_DEBUG_CONTROLS)
        assertEquals(GameActivity.EXTRA_DEBUG_CONTROLS, EngineIntent.EXTRA_DEBUG_CONTROLS)
    }

    @Test
    fun aNormalLaunchCarriesOnlyTheFolderAndTheTitle() {
        val extras = EngineIntent.extras(game)
        assertEquals(setOf(EngineIntent.EXTRA_GAME_DIR, EngineIntent.EXTRA_GAME_TITLE), extras.keys)
        assertEquals(game.gamePath, extras[EngineIntent.EXTRA_GAME_DIR])
        assertFalse(extras.containsKey(EngineIntent.EXTRA_DEBUG_CONTROLS))
    }

    @Test
    fun theDebugFlagIsAddedOnlyAsTrueAndAsABoolean() {
        val extras = EngineIntent.extras(game, debugControls = true)
        assertEquals(true, extras[EngineIntent.EXTRA_DEBUG_CONTROLS])
        assertEquals(3, extras.size)
    }

    @Test
    fun theEngineRefusesToStartWhenItIsExportedOrMissing() {
        assertEquals(EngineGuard.ENGINE_MISSING, EngineGuard.refusal(engineExported = null, debuggable = true, debugControls = false))
        assertTrue(EngineGuard.refusal(engineExported = true, debuggable = true, debugControls = false)!!.contains("exported"))
        assertTrue(EngineGuard.refusal(engineExported = true, debuggable = false, debugControls = false)!!.contains("exported"))
    }

    @Test
    fun theDebugFlagIsRefusedOutsideADebuggableBuild() {
        assertTrue(EngineGuard.refusal(engineExported = false, debuggable = false, debugControls = true)!!.contains("debuggable"))
        assertNull(EngineGuard.refusal(engineExported = false, debuggable = true, debugControls = true))
        assertNull(EngineGuard.refusal(engineExported = false, debuggable = false, debugControls = false))
    }

    @Test
    fun theDebugFlagIsForwardedOnlyForAnAcceptedPathInADebuggableBuild() {
        for (requested in listOf(true, false)) {
            for (accepted in listOf(true, false)) {
                for (debuggable in listOf(true, false)) {
                    val expected = requested && accepted && debuggable
                    assertEquals(
                        "requested=$requested accepted=$accepted debuggable=$debuggable",
                        expected,
                        EngineGuard.forwardDebugControls(requested, accepted, debuggable),
                    )
                }
            }
        }
    }
}
