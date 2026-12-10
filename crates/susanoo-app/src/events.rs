//! What the platform's events mean to the engine.
//!
//! `window.rs` translates the platform's input into these, and the keyboard
//! latch and the pad's state read them. They are deliberately small and
//! toolkit-free: nothing outside `window.rs` knows which platform produced
//! them.

pub mod codec;

/// A finger's phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Motion,
    Up,
}

/// One event as the application sees it.
///
/// `PartialEq` is for the tests: an event has no identity beyond its fields
/// (no timestamps, no ordering), so comparing two of them is exactly what a
/// test wants.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The player closed the window, or the system asked us to stop.
    Quit,
    /// The application went to (true) or came back from the background.
    Background(bool),
    /// The window gained (true) or lost the focus.
    Focus(bool),
    /// The drawable changed size, in physical pixels.
    Resized { width: u32, height: u32 },
    /// A key, in the engine's numbering: USB HID usage ids, the table
    /// `susanoo-input`'s key bindings use (`input::ESCAPE` and the rest).
    Key {
        scancode: i32,
        pressed: bool,
        repeat: bool,
    },
    /// Text the player typed (UTF-8).
    Text(String),
    /// A finger touched the window; `x` and `y` are 0..1 across it.
    Touch {
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
    },
    /// A game pad button changed state.
    PadButton { button: u8, pressed: bool },
    /// A game pad axis moved.
    PadAxis { axis: u8, value: i16 },
    /// A game pad was connected.
    PadAdded { name: String },
    /// A game pad went away.
    PadRemoved,
    /// The Android system Back button or gesture, once per press. It is not
    /// a key: the pad's `Esc` (RGSS B) and a keyboard's Escape stay separate.
    Back,
}
