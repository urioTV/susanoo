//! Controller and mouse codes the input tables use.
//!
//! The numbers are a data format: mkxp-z's key bindings files store them, and
//! the C++ engine indexes its state arrays with them. They are the numbering
//! mkxp-z's key bindings store (SDL2's originally); changing a value breaks
//! saved bindings. The array sizes match the C++ state arrays
//! (`MouseState::buttons[32]` in `eventthread.h`).

/// Controller buttons, as the engine numbers them.
pub mod pad {
    /// Length of the button state array.
    pub const BUTTON_COUNT: usize = 21;
    /// Length of the axis state array.
    pub const AXIS_COUNT: usize = 6;

    /// Button indices as stored in the state array.
    pub mod button {
        pub const A: u8 = 0;
        pub const B: u8 = 1;
        pub const X: u8 = 2;
        pub const Y: u8 = 3;
        pub const BACK: u8 = 4;
        pub const GUIDE: u8 = 5;
        pub const START: u8 = 6;
        pub const LEFTSTICK: u8 = 7;
        pub const RIGHTSTICK: u8 = 8;
        pub const LEFTSHOULDER: u8 = 9;
        pub const RIGHTSHOULDER: u8 = 10;
        pub const DPAD_UP: u8 = 11;
        pub const DPAD_DOWN: u8 = 12;
        pub const DPAD_LEFT: u8 = 13;
        pub const DPAD_RIGHT: u8 = 14;
        pub const MISC1: u8 = 15;
        pub const PADDLE1: u8 = 16;
        pub const PADDLE2: u8 = 17;
        pub const PADDLE3: u8 = 18;
        pub const PADDLE4: u8 = 19;
        pub const TOUCHPAD: u8 = 20;
    }

    /// Axis indices as stored in the axis state array.
    pub mod axis {
        pub const LEFTX: u8 = 0;
        pub const LEFTY: u8 = 1;
        pub const RIGHTX: u8 = 2;
        pub const RIGHTY: u8 = 3;
        pub const TRIGGERLEFT: u8 = 4;
        pub const TRIGGERRIGHT: u8 = 5;
    }

    /// The button names the Ruby `Controller` methods accept
    /// (`strToGCButton` in runtime/mkxp-z/src/input/input.cpp), to the
    /// indices of [`button`].
    pub const NAMED: &[(&str, u8)] = &[
        ("A", 0),
        ("B", 1),
        ("X", 2),
        ("Y", 3),
        ("BACK", 4),
        ("GUIDE", 5),
        ("START", 6),
        ("LEFTSTICK", 7),
        ("RIGHTSTICK", 8),
        ("LEFTSHOULDER", 9),
        ("RIGHTSHOULDER", 10),
        ("DPAD_UP", 11),
        ("DPAD_DOWN", 12),
        ("DPAD_LEFT", 13),
        ("DPAD_RIGHT", 14),
    ];

    /// The button index of a name, or 0 for a name the table does not have
    /// (the C++ map's default was 0 too).
    pub fn button_from_name(name: &str) -> u8 {
        NAMED
            .iter()
            .find(|(known, _)| *known == name)
            .map_or(0, |(_, index)| *index)
    }
}

/// Mouse buttons, indexed by their 1-based button number.
pub mod mouse {
    /// Length of `MouseState::buttons` in mkxp-z (`eventthread.h`).
    pub const BUTTON_SLOTS: usize = 32;
    pub const BUTTON_LEFT: u8 = 1;
    pub const BUTTON_MIDDLE: u8 = 2;
    pub const BUTTON_RIGHT: u8 = 3;
    pub const BUTTON_X1: u8 = 4;
    pub const BUTTON_X2: u8 = 5;
}
