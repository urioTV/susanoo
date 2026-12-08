//! Scancode values used by the RGSS input tables.
//!
//! GENERATED from the SDL2 headers (sdl2-compat 2.32.74, SDL_scancode.h) and
//! the vKeyToScancode / defaultKbBindings tables in
//! runtime/mkxp-z/src/input/input.cpp and keybindings.cpp. Only the scancodes
//! referenced by the crate are listed. Values are USB HID usage IDs; the key
//! state array has 512 slots.

/// Number of scancodes; the key state array length.
pub const NUM_SCANCODES: usize = 512;

/// Scancode 0: what an unmapped virtual key resolves to in C++.
pub const UNKNOWN: u16 = 0;

pub const A: u16 = 4;
pub const B: u16 = 5;
pub const C: u16 = 6;
pub const D: u16 = 7;
pub const E: u16 = 8;
pub const F: u16 = 9;
pub const G: u16 = 10;
pub const H: u16 = 11;
pub const I: u16 = 12;
pub const J: u16 = 13;
pub const K: u16 = 14;
pub const L: u16 = 15;
pub const M: u16 = 16;
pub const N: u16 = 17;
pub const O: u16 = 18;
pub const P: u16 = 19;
pub const Q: u16 = 20;
pub const R: u16 = 21;
pub const S: u16 = 22;
pub const T: u16 = 23;
pub const U: u16 = 24;
pub const V: u16 = 25;
pub const W: u16 = 26;
pub const X: u16 = 27;
pub const Y: u16 = 28;
pub const Z: u16 = 29;
pub const NUM_1: u16 = 30;
pub const NUM_2: u16 = 31;
pub const NUM_3: u16 = 32;
pub const NUM_4: u16 = 33;
pub const NUM_5: u16 = 34;
pub const NUM_6: u16 = 35;
pub const NUM_7: u16 = 36;
pub const NUM_8: u16 = 37;
pub const NUM_9: u16 = 38;
pub const NUM_0: u16 = 39;
pub const RETURN: u16 = 40;
pub const ESCAPE: u16 = 41;
pub const BACKSPACE: u16 = 42;
pub const TAB: u16 = 43;
pub const SPACE: u16 = 44;
pub const MINUS: u16 = 45;
pub const EQUALS: u16 = 46;
pub const LEFTBRACKET: u16 = 47;
pub const RIGHTBRACKET: u16 = 48;
pub const BACKSLASH: u16 = 49;
pub const SEMICOLON: u16 = 51;
pub const APOSTROPHE: u16 = 52;
pub const GRAVE: u16 = 53;
pub const COMMA: u16 = 54;
pub const PERIOD: u16 = 55;
pub const SLASH: u16 = 56;
pub const CAPSLOCK: u16 = 57;
pub const F1: u16 = 58;
pub const F2: u16 = 59;
pub const F3: u16 = 60;
pub const F4: u16 = 61;
pub const F5: u16 = 62;
pub const F6: u16 = 63;
pub const F7: u16 = 64;
pub const F8: u16 = 65;
pub const F9: u16 = 66;
pub const F10: u16 = 67;
pub const F11: u16 = 68;
pub const F12: u16 = 69;
pub const PRINTSCREEN: u16 = 70;
pub const SCROLLLOCK: u16 = 71;
pub const PAUSE: u16 = 72;
pub const INSERT: u16 = 73;
pub const HOME: u16 = 74;
pub const PAGEUP: u16 = 75;
pub const DELETE: u16 = 76;
pub const END: u16 = 77;
pub const PAGEDOWN: u16 = 78;
pub const RIGHT: u16 = 79;
pub const LEFT: u16 = 80;
pub const DOWN: u16 = 81;
pub const UP: u16 = 82;
pub const NUMLOCKCLEAR: u16 = 83;
pub const KP_DIVIDE: u16 = 84;
pub const KP_MULTIPLY: u16 = 85;
pub const KP_MINUS: u16 = 86;
pub const KP_PLUS: u16 = 87;
pub const KP_ENTER: u16 = 88;
pub const KP_1: u16 = 89;
pub const KP_2: u16 = 90;
pub const KP_3: u16 = 91;
pub const KP_4: u16 = 92;
pub const KP_5: u16 = 93;
pub const KP_6: u16 = 94;
pub const KP_7: u16 = 95;
pub const KP_8: u16 = 96;
pub const KP_9: u16 = 97;
pub const KP_0: u16 = 98;
pub const APPLICATION: u16 = 101;
pub const F13: u16 = 104;
pub const F14: u16 = 105;
pub const F15: u16 = 106;
pub const F16: u16 = 107;
pub const F17: u16 = 108;
pub const F18: u16 = 109;
pub const F19: u16 = 110;
pub const F20: u16 = 111;
pub const F21: u16 = 112;
pub const F22: u16 = 113;
pub const F23: u16 = 114;
pub const F24: u16 = 115;
pub const EXECUTE: u16 = 116;
pub const HELP: u16 = 117;
pub const SELECT: u16 = 119;
pub const VOLUMEUP: u16 = 128;
pub const VOLUMEDOWN: u16 = 129;
pub const CANCEL: u16 = 155;
pub const CLEAR: u16 = 156;
pub const CRSEL: u16 = 163;
pub const EXSEL: u16 = 164;
pub const KP_DECIMAL: u16 = 220;
pub const LCTRL: u16 = 224;
pub const LSHIFT: u16 = 225;
pub const LALT: u16 = 226;
pub const LGUI: u16 = 227;
pub const RCTRL: u16 = 228;
pub const RSHIFT: u16 = 229;
pub const RALT: u16 = 230;
pub const RGUI: u16 = 231;
pub const AUDIONEXT: u16 = 258;
pub const AUDIOPREV: u16 = 259;
pub const AUDIOSTOP: u16 = 260;
pub const AUDIOPLAY: u16 = 261;
pub const AUDIOMUTE: u16 = 262;
pub const MEDIASELECT: u16 = 263;
pub const MAIL: u16 = 265;
pub const AC_SEARCH: u16 = 268;
pub const AC_HOME: u16 = 269;
pub const AC_BACK: u16 = 270;
pub const AC_FORWARD: u16 = 271;
pub const AC_STOP: u16 = 272;
pub const AC_REFRESH: u16 = 273;
pub const SLEEP: u16 = 282;

/// The names the Ruby `Input` methods accept (`Input.pressex?(:A)`), to the
/// scancodes above: `strToScancode` in runtime/mkxp-z/src/input/input.cpp, in
/// its order. `UNKNOWN` is not listed; it is what an unknown name gives.
pub const NAMED: &[(&str, u16)] = &[
    ("NUMBER_0", 39),
    ("NUMBER_1", 30),
    ("NUMBER_2", 31),
    ("NUMBER_3", 32),
    ("NUMBER_4", 33),
    ("NUMBER_5", 34),
    ("NUMBER_6", 35),
    ("NUMBER_7", 36),
    ("NUMBER_8", 37),
    ("NUMBER_9", 38),
    ("A", 4),
    ("AC_BACK", 270),
    ("AC_BOOKMARKS", 274),
    ("AC_FORWARD", 271),
    ("AC_HOME", 269),
    ("AC_REFRESH", 273),
    ("AC_SEARCH", 268),
    ("AC_STOP", 272),
    ("AGAIN", 121),
    ("ALTERASE", 153),
    ("APOSTROPHE", 52),
    ("APPLICATION", 101),
    ("AUDIOMUTE", 262),
    ("AUDIONEXT", 258),
    ("AUDIOPLAY", 261),
    ("AUDIOPREV", 259),
    ("AUDIOSTOP", 260),
    ("B", 5),
    ("BACKSLASH", 49),
    ("BACKSPACE", 42),
    ("BRIGHTNESSDOWN", 275),
    ("BRIGHTNESSUP", 276),
    ("C", 6),
    ("CALCULATOR", 266),
    ("CANCEL", 155),
    ("CAPSLOCK", 57),
    ("CLEAR", 156),
    ("CLEARAGAIN", 162),
    ("COMMA", 54),
    ("COMPUTER", 267),
    ("COPY", 124),
    ("CRSEL", 163),
    ("CURRENCYSUBUNIT", 181),
    ("CURRENCYUNIT", 180),
    ("CUT", 123),
    ("D", 7),
    ("DECIMALSEPARATOR", 179),
    ("DELETE", 76),
    ("DISPLAYSWITCH", 277),
    ("DOWN", 81),
    ("E", 8),
    ("EJECT", 281),
    ("END", 77),
    ("EQUALS", 46),
    ("ESCAPE", 41),
    ("EXECUTE", 116),
    ("EXSEL", 164),
    ("F", 9),
    ("F1", 58),
    ("F2", 59),
    ("F3", 60),
    ("F4", 61),
    ("F5", 62),
    ("F6", 63),
    ("F7", 64),
    ("F8", 65),
    ("F9", 66),
    ("F10", 67),
    ("F11", 68),
    ("F12", 69),
    ("F13", 104),
    ("F14", 105),
    ("F15", 106),
    ("F16", 107),
    ("F17", 108),
    ("F18", 109),
    ("F19", 110),
    ("F20", 111),
    ("F21", 112),
    ("F22", 113),
    ("F23", 114),
    ("F24", 115),
    ("FIND", 126),
    ("G", 10),
    ("GRAVE", 53),
    ("H", 11),
    ("HELP", 117),
    ("HOME", 74),
    ("I", 12),
    ("INSERT", 73),
    ("J", 13),
    ("K", 14),
    ("KBDILLUMDOWN", 279),
    ("KBDILLUMTOGGLE", 278),
    ("KBDILLUMUP", 280),
    ("KP_0", 98),
    ("KP_00", 176),
    ("KP_000", 177),
    ("KP_1", 89),
    ("KP_2", 90),
    ("KP_3", 91),
    ("KP_4", 92),
    ("KP_5", 93),
    ("KP_6", 94),
    ("KP_7", 95),
    ("KP_8", 96),
    ("KP_9", 97),
    ("KP_A", 188),
    ("KP_AMPERSAND", 199),
    ("KP_AT", 206),
    ("KP_B", 189),
    ("KP_BACKSPACE", 187),
    ("KP_BINARY", 218),
    ("KP_C", 190),
    ("KP_CLEAR", 216),
    ("KP_CLEARENTRY", 217),
    ("KP_COLON", 203),
    ("KP_COMMA", 133),
    ("KP_D", 191),
    ("KP_DBLAMPERSAND", 200),
    ("KP_DBLVERTICALBAR", 202),
    ("KP_DECIMAL", 220),
    ("KP_DIVIDE", 84),
    ("KP_E", 192),
    ("KP_ENTER", 88),
    ("KP_EQUALS", 103),
    ("KP_EQUALSAS400", 134),
    ("KP_EXCLAM", 207),
    ("KP_F", 193),
    ("KP_GREATER", 198),
    ("KP_HASH", 204),
    ("KP_HEXADECIMAL", 221),
    ("KP_LEFTBRACE", 184),
    ("KP_LEFTPAREN", 182),
    ("KP_LESS", 197),
    ("KP_MEMADD", 211),
    ("KP_MEMCLEAR", 210),
    ("KP_MEMDIVIDE", 214),
    ("KP_MEMMULTIPLY", 213),
    ("KP_MEMRECALL", 209),
    ("KP_MEMSTORE", 208),
    ("KP_MEMSUBTRACT", 212),
    ("KP_MINUS", 86),
    ("KP_MULTIPLY", 85),
    ("KP_OCTAL", 219),
    ("KP_PERCENT", 196),
    ("KP_PERIOD", 99),
    ("KP_PLUS", 87),
    ("KP_PLUSMINUS", 215),
    ("KP_POWER", 195),
    ("KP_RIGHTBRACE", 185),
    ("KP_RIGHTPAREN", 183),
    ("KP_SPACE", 205),
    ("KP_TAB", 186),
    ("KP_VERTICALBAR", 201),
    ("KP_XOR", 194),
    ("L", 15),
    ("LALT", 226),
    ("LCTRL", 224),
    ("LEFT", 80),
    ("LEFTBRACKET", 47),
    ("LGUI", 227),
    ("LSHIFT", 225),
    ("M", 16),
    ("MAIL", 265),
    ("MEDIASELECT", 263),
    ("MENU", 118),
    ("MINUS", 45),
    ("MODE", 257),
    ("MUTE", 127),
    ("N", 17),
    ("NUMLOCKCLEAR", 83),
    ("O", 18),
    ("OPER", 161),
    ("OUT", 160),
    ("P", 19),
    ("PAGEDOWN", 78),
    ("PAGEUP", 75),
    ("PASTE", 125),
    ("PAUSE", 72),
    ("PERIOD", 55),
    ("POWER", 102),
    ("PRINTSCREEN", 70),
    ("PRIOR", 157),
    ("Q", 20),
    ("R", 21),
    ("RALT", 230),
    ("RCTRL", 228),
    ("RETURN", 40),
    ("RETURN2", 158),
    ("RGUI", 231),
    ("RIGHT", 79),
    ("RIGHTBRACKET", 48),
    ("RSHIFT", 229),
    ("S", 22),
    ("SCROLLLOCK", 71),
    ("SELECT", 119),
    ("SEMICOLON", 51),
    ("SEPARATOR", 159),
    ("SLASH", 56),
    ("SLEEP", 282),
    ("SPACE", 44),
    ("STOP", 120),
    ("SYSREQ", 154),
    ("T", 23),
    ("TAB", 43),
    ("THOUSANDSSEPARATOR", 178),
    ("U", 24),
    ("UNDO", 122),
    ("UNKNOWN", 0),
    ("UP", 82),
    ("V", 25),
    ("VOLUMEDOWN", 129),
    ("VOLUMEUP", 128),
    ("W", 26),
    ("WWW", 264),
    ("X", 27),
    ("Y", 28),
    ("Z", 29),
    ("INTERNATIONAL1", 135),
    ("INTERNATIONAL2", 136),
    ("INTERNATIONAL3", 137),
    ("INTERNATIONAL4", 138),
    ("INTERNATIONAL5", 139),
    ("INTERNATIONAL6", 140),
    ("INTERNATIONAL7", 141),
    ("INTERNATIONAL8", 142),
    ("INTERNATIONAL9", 143),
    ("LANG1", 144),
    ("LANG2", 145),
    ("LANG3", 146),
    ("LANG4", 147),
    ("LANG5", 148),
    ("LANG6", 149),
    ("LANG7", 150),
    ("LANG8", 151),
    ("LANG9", 152),
    ("NONUSBACKSLASH", 100),
    ("NONUSHASH", 50),
];

/// The scancode of a key name, or [`UNKNOWN`] for a name the table does not
/// have (the C++ map's default was 0 too).
pub fn from_name(name: &str) -> u16 {
    NAMED
        .iter()
        .find(|(known, _)| *known == name)
        .map_or(UNKNOWN, |(_, code)| *code)
}
