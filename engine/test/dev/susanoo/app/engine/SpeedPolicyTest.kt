package dev.susanoo.app.engine

import org.junit.Assert.assertEquals
import org.junit.Test

class SpeedPolicyTest {
    @Test
    fun withoutALauncherListThePickerOffersTwoToFiveTimes() {
        assertEquals(listOf(2, 3, 4, 5), SpeedPolicy.pickerOptions(null))
        assertEquals(listOf(2, 3, 4, 5), SpeedPolicy.pickerOptions(emptyList()))
    }

    @Test
    fun anExplicitLauncherListIsThePolicyAboveOneTimes() {
        assertEquals(listOf(2, 4), SpeedPolicy.pickerOptions(listOf(1f, 2f, 4f)))
        assertEquals(listOf(3), SpeedPolicy.pickerOptions(listOf(3f, 2.5f)))
    }

    @Test
    fun aListWithNothingAboveOneFallsBackToTheDefaultPicker() {
        assertEquals(listOf(2, 3, 4, 5), SpeedPolicy.pickerOptions(listOf(1f)))
    }

    @Test
    fun theStartingMultiplierIsTheSettingWhenThePickerOffersItElseItsFirstOption() {
        assertEquals(3, SpeedPolicy.startingMultiplier(3, listOf(2, 3, 4, 5)))
        assertEquals(2, SpeedPolicy.startingMultiplier(3, listOf(2, 4)))
        assertEquals(4, SpeedPolicy.startingMultiplier(4, listOf(2, 4)))
    }

    @Test
    fun aTapTogglesBetweenOneAndTheRememberedMultiplierWhichStartsAtThreeTimes() {
        val fastForward = FastForward(3)
        assertEquals(1f, fastForward.multiplier(), 0f)
        assertEquals(3f, fastForward.toggle(), 0f)
        assertEquals(1f, fastForward.toggle(), 0f)
    }

    @Test
    fun aChipSelectsAListedSpeedAndOneTimesIsOff() {
        val fastForward = FastForward(3, listOf(2, 4))
        assertEquals(4f, fastForward.select(4f), 0f)
        assertEquals(1f, fastForward.select(1f), 0f)
        assertEquals("a fraction is not a listed speed", 1f, fastForward.select(2.5f), 0f)
        assertEquals("an unlisted whole speed is not on either", 1f, fastForward.select(3f), 0f)
    }

    @Test
    fun aPanelOneTimesTurnsOffWhileTheRememberedMultiplierStays() {
        val fastForward = FastForward(4)
        fastForward.choose(2)
        fastForward.off()
        assertEquals("the remembered 2x, not the setting", 2f, fastForward.toggle(), 0f)
    }

    @Test
    fun theChipsAreOneXToFiveXByDefaultAndTheLaunchersListWhenGiven() {
        assertEquals(listOf("1x", "2x", "3x", "4x", "5x"), SpeedPolicy.chips(null).map { it.label })
        assertEquals(listOf("1x", "2x", "4x"), SpeedPolicy.chips(listOf(1f, 2f, 4f)).map { it.label })
    }

    @Test
    fun aCustomListIsFilteredToWholeMultipliersAboveOneSoNoChipOrPanelButtonIsOutOfPicker() {
        val explicit = SpeedPolicy.explicitSpeeds("0.5,2.5,8,1")
        assertEquals(listOf(8), SpeedPolicy.pickerOptions(explicit))
        assertEquals(listOf("1x", "8x"), SpeedPolicy.chips(explicit).map { it.label })
        assertEquals(listOf(2, 3, 4, 5), SpeedPolicy.pickerOptions(SpeedPolicy.explicitSpeeds(null)))
    }

    @Test
    fun aFastForwardOutsideThePickerNeverThrowsAndChangesNothing() {
        val fastForward = FastForward(3, listOf(2, 4))
        assertEquals(1f, fastForward.choose(7), 0f)
        assertEquals(1f, fastForward.select(3f), 0f)
        assertEquals(4f, fastForward.choose(4), 0f)
    }
}
