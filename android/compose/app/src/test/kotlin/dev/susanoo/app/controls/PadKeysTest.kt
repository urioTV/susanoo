package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/** Key names and codes are stored data: a saved layout depends on them. */
class PadKeysTest {
    @Test
    fun legacyNamesMapToAndroidKeyCodes() {
        assertEquals(PadKey.Key(29), PadKey.fromName("KeyA"))
        assertEquals(PadKey.Key(54), PadKey.fromName("KeyZ"))
        assertEquals(PadKey.Key(52), PadKey.fromName("KeyX"))
        assertEquals(PadKey.Key(32), PadKey.fromName("KeyD"))
        assertEquals(PadKey.Key(66), PadKey.fromName("Enter"))
        assertEquals(PadKey.Key(57), PadKey.fromName("AltLeft"))
        assertEquals(PadKey.Key(111), PadKey.fromName("Esc"))
        assertEquals(PadKey.Key(111), PadKey.fromName("Escape"))
        assertEquals(PadKey.Key(59), PadKey.fromName("Shift"))
        assertEquals(PadKey.Key(59), PadKey.fromName("ShiftLeft"))
        assertEquals(PadKey.Key(82), PadKey.fromName("Menu"))
    }

    @Test
    fun unknownNameIsTheDeadKey() {
        assertEquals(PadKey.Key(0), PadKey.fromName("Nonsense"))
    }

    @Test
    fun actionsKeepTheirWireCodes() {
        assertEquals(PadKey.Action(PadAction.TOGGLE_KEYBOARD), PadKey.fromName("\$susanooKeyboard"))
        assertEquals(-1001, PadAction.TOGGLE_KEYBOARD.code)
        assertEquals(-1002, PadAction.TOGGLE_FAST_FORWARD.code)
        assertEquals(-1003, PadAction.TOGGLE_AUTO_PULSE.code)
        assertEquals(-1007, PadAction.TOGGLE_ONLINE_TRANSLATION.code)
        assertEquals(-1002, PadKey.Action(PadAction.TOGGLE_FAST_FORWARD).code)
    }

    @Test
    fun labelsMatchThePad() {
        assertEquals("A", keyLabel(29))
        assertEquals("S", keyLabel(47))
        assertEquals("D", keyLabel(32))
        assertEquals("Z", keyLabel(54))
        assertEquals("X", keyLabel(52))
        assertEquals("Enter", keyLabel(66))
        assertEquals("Alt", keyLabel(57))
        assertEquals("0", keyLabel(7))
        assertEquals("?", keyLabel(999))
    }

    @Test
    fun everyPickerNameIsARealKeyOrAction() {
        for (name in PAD_KEY_NAMES) {
            val key = PadKey.fromName(name)
            assertNotEquals("$name resolves to the dead key", PadKey.Key(0), key)
            if (key is PadKey.Key) assertNotEquals("$name has no label", "?", keyLabel(key.keyCode))
        }
        assertFalse("Menu is not offered", PAD_KEY_NAMES.contains("Menu"))
    }

    @Test
    fun defaultLabelsOfActions() {
        assertEquals(">>", PadKey.Action(PadAction.TOGGLE_FAST_FORWARD).defaultLabel)
        assertEquals("KEY", PadKey.Action(PadAction.TOGGLE_KEYBOARD).defaultLabel)
        assertEquals("AUTO", PadKey.Action(PadAction.TOGGLE_AUTO_PULSE).defaultLabel)
        assertEquals("T", PadKey.Action(PadAction.TOGGLE_ONLINE_TRANSLATION).defaultLabel)
    }
}
