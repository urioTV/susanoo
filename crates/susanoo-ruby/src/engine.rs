//! The engine's table for the Ruby classes (`MkxpzEngineRuby`,
//! `runtime/mkxp-z/src/susanoo-host-ruby.h`).
//!
//! What is left of the table is the one answer only the engine can give: its
//! RGSS version. The exception classes were the table's second entry; they are
//! this crate's now ([`crate::exceptions`]), like the objects of `Color`,
//! `Tone`, `Rect` and `Table` (the host's), their typed data ([`crate::typed`]),
//! their values ([`crate::values::ValueObjects`]) and their classes.
//!
//! The engine hands the table to the host once; the host gives it to
//! [`install`]. The fields are in the header's order and the header's rules
//! apply: append only, never reordered. `tests/vm.rs` pins the layout.

use std::ffi::c_int;
use std::sync::OnceLock;

/// The engine's calls, one field per function of the header.
#[repr(C)]
pub struct EngineRuby {
    pub rgss_version: unsafe extern "C" fn() -> c_int,
}

/// `MKXPZ_RUBY_FONT`: the number `valueDataType` answers `crate::font`'s typed
/// data for. `Font` is not a value class (`Kind`), so it has no entry there.
pub const FONT: c_int = 4;

/// `MKXPZ_RUBY_BITMAP`: the same for `crate::bitmap`.
pub const BITMAP: c_int = 5;

/// `MKXPZ_RUBY_VIEWPORT`: the same for `crate::viewport`. A viewport's typed
/// data is Rust's as well, but it is not one of the four value classes: the
/// engine's scene binding asks for it to recognise a `Viewport` argument
/// (`scene::checked`) and to read the host record out of it.
pub const VIEWPORT: c_int = 6;

static ENGINE: OnceLock<&'static EngineRuby> = OnceLock::new();

/// Installs the engine's table. The first table installed is kept.
pub fn install(engine: &'static EngineRuby) {
    let _ = ENGINE.set(engine);
}

/// The installed table. Calling a method before [`install`] is a host bug.
pub fn get() -> &'static EngineRuby {
    ENGINE
        .get()
        .copied()
        .expect("susanoo-ruby: the engine's Ruby table is not installed")
}

/// Which engine class an object belongs to: the four value classes whose
/// objects the host holds (`MKXPZ_RUBY_*` in the old host ABI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Color,
    Tone,
    Rect,
    Table,
}

impl Kind {
    /// Every kind, in the engine's order.
    pub const ALL: [Kind; 4] = [Kind::Color, Kind::Tone, Kind::Rect, Kind::Table];

    /// The `MKXPZ_RUBY_*` number: the host's `valueDataType` answers for it,
    /// and `MKXPZ_ETC_OBJECT_*` numbered the same three Marshal forms.
    pub fn index(self) -> i32 {
        match self {
            Kind::Color => 0,
            Kind::Tone => 1,
            Kind::Rect => 2,
            Kind::Table => 3,
        }
    }

    /// The kind an `MKXPZ_RUBY_*` number names, or `None` for anything else.
    pub fn from_index(value: c_int) -> Option<Self> {
        match value {
            0 => Some(Kind::Color),
            1 => Some(Kind::Tone),
            2 => Some(Kind::Rect),
            3 => Some(Kind::Table),
            _ => None,
        }
    }

    /// The Ruby class name, which is also the name `raiseDisposedAccess` uses.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Color => "Color",
            Kind::Tone => "Tone",
            Kind::Rect => "Rect",
            Kind::Table => "Table",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The header's order: every field is one function pointer, so each one
    /// is a pointer apart. A field moved or inserted in the middle breaks the
    /// offsets pinned here; a field appended extends the size.
    #[test]
    fn the_table_has_the_headers_layout() {
        let word = size_of::<usize>();
        assert_eq!(size_of::<EngineRuby>(), word);
        assert_eq!(offset_of!(EngineRuby, rgss_version), 0);
    }

    #[test]
    fn kinds_are_the_engine_numbers() {
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(kind.index(), index as i32);
            assert_eq!(Kind::from_index(index as i32), Some(kind));
        }
        assert_eq!(Kind::from_index(4), None);
        assert_eq!(Kind::from_index(-1), None);
        assert_eq!(Kind::Table.name(), "Table");
    }
}
