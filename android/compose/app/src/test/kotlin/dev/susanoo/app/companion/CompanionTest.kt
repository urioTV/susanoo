package dev.susanoo.app.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The snapshot the engine forwards: what an Essentials-shaped game published,
 * exactly as `companion.rb` builds it. Nothing here runs a game.
 */
class CompanionTest {
    private val json =
        """{"badges":3,"bag":[{"name":"POTION","pocket":0,"quantity":5},""" +
            """{"name":"BICYCLE","pocket":7,"quantity":1}],""" +
            """"dexOwned":17,"dexSeen":42,"frames":2412,"game":"PROBE",""" +
            """"map":"PALLET TOWN","mapId":1,"money":12345,""" +
            """"party":[{"egg":false,"gender":"M","hp":30,"item":null,"level":12,""" +
            """"name":"PIKACHU","status":null,"total":45},""" +
            """{"egg":false,"gender":"F","hp":0,"item":"ORAN BERRY","level":9,""" +
            """"name":"ODDISH","status":"PSN","total":28},""" +
            """{"egg":true,"gender":null,"hp":null,"item":null,"level":null,""" +
            """"name":"EGG","status":null,"total":null}]}"""

    @Test
    fun aSnapshotCarriesEveryPageThePanelDraws() {
        val companion = parseCompanion(json)!!
        assertEquals("PROBE", companion.game)
        assertEquals("PALLET TOWN", companion.map)
        assertEquals(12_345, companion.money)
        assertEquals(3, companion.badges)
        assertEquals(42, companion.dexSeen)
        assertEquals(17, companion.dexOwned)
        assertEquals(2, companion.bag.size)
        assertEquals(7, companion.bag[1].pocket)
        assertEquals(3, companion.party.size)
        assertTrue(companion.isKnown)
    }

    @Test
    fun aPartySlotReadsAsHealthAndStatus() {
        val party = parseCompanion(json)!!.party
        assertEquals("PIKACHU", party[0].name)
        assertEquals(12, party[0].level)
        assertEquals(30f / 45f, party[0].fraction, 0.001f)
        assertFalse(party[0].isFainted)
        // A fainted slot is what the panel greys out.
        assertTrue(party[1].isFainted)
        assertEquals("PSN", party[1].status)
        assertEquals("ORAN BERRY", party[1].item)
        // An egg has no numbers at all; it must not divide by zero.
        assertEquals(0f, party[2].fraction, 0f)
        assertTrue(party[2].egg)
    }

    @Test
    fun thePartyCarriesTheGamesOwnIconSheet() {
        val withIcons = parseCompanion(
            """{"iconDir":"/data/user/0/dev.susanoo.app/files/data/susanoo/companion",""" +
                """"party":[{"name":"A","icon":"party-0-abc.png","iconFrame":64,"iconFrames":2}]}""",
        )!!
        assertEquals("/data/user/0/dev.susanoo.app/files/data/susanoo/companion", withIcons.iconDir)
        assertEquals("party-0-abc.png", withIcons.party[0].icon)
        assertEquals(64, withIcons.party[0].iconFrame)
        assertEquals(2, withIcons.party[0].iconFrames)
        // A game whose icons could not be drawn is a party without pictures.
        val without = parseCompanion("""{"party":[{"name":"A"}]}""")!!
        assertNull(without.iconDir)
        assertNull(without.party[0].icon)
    }

    @Test
    fun aWaitingBattleCarriesItsCommands() {
        val battle = parseCompanion(
            """{"battle":{"kind":"command","battler":"PIKACHU",""" +
                """"commands":["FIGHT","BAG","POKéMON","RUN"]}}""",
        )!!.battle!!
        assertTrue(battle.isCommand)
        assertEquals("PIKACHU", battle.battler)
        assertEquals(listOf("FIGHT", "BAG", "POKéMON", "RUN"), battle.commands)
        assertEquals(0, battle.moves.size)
    }

    @Test
    fun aWaitingBattleCarriesTheMovesAndTheirPP() {
        val battle = parseCompanion(
            """{"battle":{"kind":"move","battler":"PIKACHU","mega":true,"moves":[""" +
                """{"name":"Thunderbolt","pp":10,"ppMax":15,"type":"ELECTRIC","usable":true},""" +
                """{"name":"Quick Attack","pp":0,"ppMax":30,"type":"NORMAL","usable":false}]}}""",
        )!!.battle!!
        assertTrue(battle.isMove)
        assertTrue(battle.mega)
        assertEquals(2, battle.moves.size)
        assertEquals("Thunderbolt", battle.moves[0].name)
        assertEquals(15, battle.moves[0].ppMax)
        assertTrue(battle.moves[0].usable)
        // A move out of PP is offered but not usable: the game refuses it too.
        assertFalse(battle.moves[1].usable)
        assertEquals(0, battle.moves[1].pp)
    }

    @Test
    fun aGameThatIsNotInABattleHasNoQuestion() {
        assertNull(parseCompanion("""{"game":"PROBE","party":[]}""")!!.battle)
        assertTrue(parseCompanion("""{"battle":{"kind":"command","commands":["FIGHT"]}}""")!!.battle!!.isCommand)
    }

    @Test
    fun thePlayTimerReadsLikeTheTrainerCard() {
        // Hours and minutes; 40 frames a second unless the game says otherwise.
        assertEquals("28:37", parseCompanion("""{"game":"A","frames":4122028}""")!!.playtime)
        assertEquals("19:05", parseCompanion("""{"game":"A","frames":4122028,"frameRate":60}""")!!.playtime)
        assertEquals("0:00", parseCompanion("""{"game":"A","frames":0}""")!!.playtime)
    }

    @Test
    fun pocketsUseTheGamesOwnNamesThenTheStandardEight() {
        val named = parseCompanion("""{"game":"A","pocketNames":[null,"Things","Cures"]}""")!!
        assertEquals("Things", named.pocketName(1))
        assertEquals("Cures", named.pocketName(2))
        assertEquals("Poké Balls", named.pocketName(3))
        assertEquals("Key Items", parseCompanion("""{"game":"A"}""")!!.pocketName(8))
    }

    @Test
    fun aGameThatPublishesNothingIsNoCompanion() {
        assertNull(parseCompanion(null))
        assertNull(parseCompanion(""))
        assertFalse(parseCompanion("{}")!!.isKnown)
        assertTrue(parseCompanion("""{"game":"X"}""")!!.isKnown)
        assertTrue(parseCompanion("""{"party":[{"name":"A"}]}""")!!.isKnown)
    }

    @Test
    fun aFieldTheGameDoesNotHaveIsEmptyNotAnError() {
        val sparse = parseCompanion("""{"party":[{"name":"A","level":5}]}""")!!
        assertEquals(5, sparse.party[0].level)
        assertNull(sparse.party[0].hp)
        assertNull(sparse.party[0].status)
        assertNull(sparse.money)
        assertNull(sparse.playtime)
    }

    @Test
    fun aHealthyMonHasNoStatusBadge() {
        val healthy = parseCompanion("""{"party":[{"name":"A","status":"NONE"},{"name":"B","status":"SLP"}]}""")!!
        assertNull(healthy.party[0].status)
        assertEquals("SLP", healthy.party[1].status)
    }

    @Test
    fun brokenJsonIsNoCompanionRatherThanACrash() {
        assertNull(parseCompanion("""{"party":[{"name":""" ))
        assertNull(parseCompanion("not json at all"))
    }
}
