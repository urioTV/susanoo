//! RGSS `Input` in pure Rust: keyboard, pad and mouse state per frame, the
//! RGSS repeat timing, directions, and the binding file's data.
//!
//! Semantics are those of the deleted mkxp-z `input.cpp` and `keybindings.cpp`;
//! each public item names the C++ it mirrors. The crate has no clock and no
//! I/O: time is passed in, and input comes from an [`InputSnapshot`] per frame.
//!
//! ```
//! use susanoo_input::{ButtonCode, Input, InputSnapshot, keybindings};
//!
//! let mut input = Input::new(2, 60);
//! input.set_bindings(&keybindings::default_bindings(2));
//!
//! let mut snap = InputSnapshot::default();
//! snap.key_down(susanoo_input::scancode::Z);
//! input.update(&snap, 0.0);
//! assert!(input.is_triggered(ButtonCode::C.0));
//! ```

pub mod button;
pub mod codes;
pub mod file;
pub mod input;
pub mod keybindings;
pub mod scancode;
pub mod snapshot;
pub mod vkey;

pub use button::ButtonCode;
pub use input::{ButtonState, Input, MouseMapping};
pub use keybindings::{AxisDir, BindingDesc, SourceDesc};
pub use snapshot::InputSnapshot;
