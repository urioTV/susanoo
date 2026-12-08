//! `susanoo_ruby::values::ValueObjects` over the host's own objects: the
//! `Color`, `Tone` and `Rect` of [`crate::etc_host`] and
//! [`susanoo_scene::Table`].
//!
//! Those are the objects the engine's C++ used to call `MkxpzHostEtc`,
//! `MkxpzHostTable` and `MkxpzHostData` for. The Ruby side now reaches them
//! through the trait, so the calls are ordinary Rust calls here — no ABI
//! function pointer in between — and the values, the clamping and the Marshal
//! forms are the ones `etc_host` and `susanoo_core::rgss_data` already
//! implement and test.
//!
//! Two rules of the C++ are kept exactly, because a game can see them:
//! - `make` builds a Color or a Tone from its channels, so the normalised form
//!   is derived (`Color::new`, `Tone::new`). A Color created with a zeroed
//!   normalised form would draw as black; that is not what `Color.new` does.
//! - A `Table`'s Marshal form is its 20-byte header plus one little-endian
//!   `i16` per element (`Table::serialSize`), and reading one validates the
//!   header (sizes, count, length) before a table is made from it.

use std::ffi::{c_int, c_void};

use susanoo_core::rgss_data;
use susanoo_ruby::engine::Kind;
use susanoo_ruby::values::{Handle, ValueObjects};
use susanoo_scene::Table;

use crate::etc_host::{Channel, Color, Field, Rect, Tone};

/// The one implementation, installed at start-up.
pub static HOST_VALUES: HostValues = HostValues;

pub struct HostValues;

/// The class a handle must belong to, checked while testing: a handle of the
/// wrong class would point at another type's object.
fn expect(object: Handle, kind: Kind) {
    debug_assert_eq!(object.kind(), kind, "a {} handle", object.kind().name());
}

/// The object a handle points at, mutably. The pointer is the box the allocator
/// made: live, aligned, and not aliased while this borrow lasts (a Ruby method
/// holds one handle; the two-handle calls read one before writing the other).
///
/// # Safety
/// The handle is live (its Ruby object is on the stack) and of `kind`.
unsafe fn object_of<'a, T>(object: Handle, kind: Kind) -> &'a mut T {
    expect(object, kind);
    // SAFETY: the caller's contract, and the type matches the kind.
    unsafe { &mut *object.raw().cast::<T>() }
}

/// The same object as a raw pointer, for the calls that touch two objects (the
/// C++ `colorAssign(c, c)` is defined, and two `&mut` would not be).
///
/// # Safety
/// As [`object_of`].
unsafe fn pointer_of<T>(object: Handle, kind: Kind) -> *mut T {
    expect(object, kind);
    // SAFETY: the caller's contract.
    unsafe { object.raw() }.cast::<T>()
}

/// A new boxed object, as the C++ `colorNew` and the others handed out.
fn boxed<T>(value: T) -> *mut c_void {
    Box::into_raw(Box::new(value)).cast()
}

impl ValueObjects for HostValues {
    fn channel(&self, object: Handle, index: i32) -> f64 {
        match object.kind() {
            // SAFETY: the handle is a live object of the kind the match names.
            Kind::Color => match Channel::from_abi(index) {
                Some(channel) => {
                    unsafe { object_of::<Color>(object, Kind::Color) }.channels()[channel.index()]
                }
                None => 0.0,
            },
            Kind::Tone => match Channel::from_abi(index) {
                Some(channel) => {
                    unsafe { object_of::<Tone>(object, Kind::Tone) }.channels()[channel.index()]
                }
                None => 0.0,
            },
            Kind::Rect => match Field::from_abi(index) {
                Some(field) => f64::from(
                    unsafe { object_of::<Rect>(object, Kind::Rect) }.values()[field.index()],
                ),
                None => 0.0,
            },
            // A Table has no channels (`Table#[]` reads an element instead).
            Kind::Table => 0.0,
        }
    }

    fn set_channel(&self, object: Handle, index: i32, value: f64) {
        match object.kind() {
            // SAFETY: as above.
            Kind::Color => {
                if let Some(channel) = Channel::from_abi(index) {
                    unsafe { object_of::<Color>(object, Kind::Color) }.set_channel(channel, value);
                }
            }
            Kind::Tone => {
                if let Some(channel) = Channel::from_abi(index) {
                    unsafe { object_of::<Tone>(object, Kind::Tone) }.set_channel(channel, value);
                }
            }
            Kind::Rect => {
                if let Some(field) = Field::from_abi(index) {
                    unsafe { object_of::<Rect>(object, Kind::Rect) }.set_field(field, value as i32);
                }
            }
            Kind::Table => {}
        }
    }

    fn set_all(&self, object: Handle, values: [f64; 4]) {
        match object.kind() {
            // SAFETY: a live handle of the kind.
            Kind::Color => unsafe { object_of::<Color>(object, Kind::Color) }.set(values),
            Kind::Tone => unsafe { object_of::<Tone>(object, Kind::Tone) }.set(values),
            // `Rect#set`: the four ints as given. It compares them and would
            // notify when they differ (`rectPositionChanged`); nothing
            // subscribes any more, so the answer is dropped here as the C++
            // `engineSetAll` dropped it.
            Kind::Rect => {
                unsafe { object_of::<Rect>(object, Kind::Rect) }
                    .set(values.map(|value| value as i32));
            }
            Kind::Table => {}
        }
    }

    fn assign(&self, object: Handle, other: Handle) {
        match object.kind() {
            // SAFETY: two live handles of the same kind (`checked_object`
            // proved the other one's class). The raw copy is defined even when
            // both handles name the same object.
            Kind::Color => unsafe {
                *pointer_of::<Color>(object, Kind::Color) = *pointer_of::<Color>(other, Kind::Color)
            },
            Kind::Tone => unsafe {
                *pointer_of::<Tone>(object, Kind::Tone) = *pointer_of::<Tone>(other, Kind::Tone)
            },
            Kind::Rect => unsafe {
                *pointer_of::<Rect>(object, Kind::Rect) = *pointer_of::<Rect>(other, Kind::Rect)
            },
            // A Table is copied by value into the object itself, never by
            // replacing the box: `initialize_copy` on an attached table (a
            // tilemap's `map_data`) must keep the address the engine reads.
            // The clone is taken first so `t = t` does not read and write the
            // same place at once; the revision moves so a tilemap sees the new
            // contents.
            Kind::Table => unsafe {
                let source = (*pointer_of::<Table>(other, Kind::Table)).clone();
                object_of::<Table>(object, Kind::Table).assign(source);
            },
        }
    }

    fn make(&self, kind: Kind, values: Option<[f64; 4]>) -> Option<Handle> {
        let raw = match (kind, values) {
            // `colorNew()` and `colorNew(r, g, b, a)`: the channels as given,
            // the normalised form `channel / 255`, not clamped.
            (Kind::Color, None) => boxed(Color::new([0.0; 4])),
            (Kind::Color, Some(values)) => boxed(Color::new(values)),
            // `toneNew()`: the normalised form clamped (rgb to -255..=255, gray
            // to 0..=255) and divided in `f32`.
            (Kind::Tone, None) => boxed(Tone::new([0.0; 4])),
            (Kind::Tone, Some(values)) => boxed(Tone::new(values)),
            (Kind::Rect, None) => boxed(Rect::new(0, 0, 0, 0)),
            (Kind::Rect, Some(values)) => {
                let [x, y, width, height] = values.map(|value| value as i32);
                boxed(Rect::new(x, y, width, height))
            }
            // A Table is made from its sizes; with none, `Table.new`'s default
            // (and the allocator's) empty table. The C++ `engineMake` answered
            // NULL for that, but it was never asked: `Table#initialize` always
            // passes the sizes, and the allocator is the one caller now.
            (Kind::Table, None) => boxed(Table::new(0, 0, 0)),
            (Kind::Table, Some(values)) => boxed(Table::new(
                values[0] as i32,
                values[1] as i32,
                values[2] as i32,
            )),
        };
        // SAFETY: a fresh box nobody else owns.
        unsafe { Handle::from_raw(kind, raw) }
    }

    fn copy(&self, other: Handle) -> Option<Handle> {
        let raw = match other.kind() {
            // SAFETY: a live handle; the copy is a new box.
            Kind::Color => boxed(*unsafe { object_of::<Color>(other, Kind::Color) }),
            Kind::Tone => boxed(*unsafe { object_of::<Tone>(other, Kind::Tone) }),
            Kind::Rect => boxed(*unsafe { object_of::<Rect>(other, Kind::Rect) }),
            Kind::Table => boxed(unsafe { object_of::<Table>(other, Kind::Table) }.clone()),
        };
        // SAFETY: a fresh box nobody else owns.
        unsafe { Handle::from_raw(other.kind(), raw) }
    }

    fn equal(&self, one: Handle, other: Handle) -> bool {
        // SAFETY: two live handles of the same kind (`checked_object` proved
        // the argument's class). The values are read, not borrowed mutably, so
        // `a == a` is fine.
        unsafe {
            match one.kind() {
                Kind::Color => {
                    *pointer_of::<Color>(one, Kind::Color)
                        == *pointer_of::<Color>(other, Kind::Color)
                }
                Kind::Tone => {
                    *pointer_of::<Tone>(one, Kind::Tone) == *pointer_of::<Tone>(other, Kind::Tone)
                }
                Kind::Rect => {
                    *pointer_of::<Rect>(one, Kind::Rect) == *pointer_of::<Rect>(other, Kind::Rect)
                }
                // A Table had no value equality in the engine: two objects with
                // the same numbers were never `==`.
                Kind::Table => false,
            }
        }
    }

    fn rect_empty(&self, object: Handle) {
        // SAFETY: a live Rect handle.
        unsafe { object_of::<Rect>(object, Kind::Rect) }.empty();
    }

    unsafe fn destroy(&self, object: Handle) {
        // SAFETY: the caller's contract: an owned box from this module,
        // released once (the typed data's free function, or a value no Ruby
        // object took) and borrowed by nobody.
        let raw = unsafe { object.raw() };
        match object.kind() {
            Kind::Color => drop(unsafe { Box::from_raw(raw.cast::<Color>()) }),
            Kind::Tone => drop(unsafe { Box::from_raw(raw.cast::<Tone>()) }),
            Kind::Rect => drop(unsafe { Box::from_raw(raw.cast::<Rect>()) }),
            Kind::Table => drop(unsafe { Box::from_raw(raw.cast::<Table>()) }),
        }
    }

    fn marshal_size(&self, object: Handle) -> c_int {
        match object.kind() {
            // `Table::serialSize`: the 20-byte header and two bytes per value.
            // `table_len` refuses the sizes the C++ would have overflowed on.
            Kind::Table => {
                let [x, y, z] = unsafe { object_of::<Table>(object, Kind::Table) }.size();
                rgss_data::table_len(x, y, z)
                    .and_then(|len| c_int::try_from(rgss_data::TABLE_HEADER + len * 2).ok())
                    .unwrap_or(0)
            }
            Kind::Color | Kind::Tone => rgss_data::DOUBLE_FORM_SIZE as c_int,
            Kind::Rect => rgss_data::INT_FORM_SIZE as c_int,
        }
    }

    fn marshal_write(&self, object: Handle, out: &mut [u8]) -> c_int {
        let encoded = match object.kind() {
            // SAFETY: a live handle of the kind.
            Kind::Color => {
                let values = unsafe { object_of::<Color>(object, Kind::Color) }.channels();
                rgss_data::encode_doubles(values).to_vec()
            }
            Kind::Tone => {
                let values = unsafe { object_of::<Tone>(object, Kind::Tone) }.channels();
                rgss_data::encode_doubles(values).to_vec()
            }
            Kind::Rect => {
                let values = unsafe { object_of::<Rect>(object, Kind::Rect) }.values();
                rgss_data::encode_ints(values).to_vec()
            }
            Kind::Table => {
                let table = unsafe { object_of::<Table>(object, Kind::Table) };
                let [x, y, z] = table.size();
                let Some(encoded) = rgss_data::encode_table(x, y, z, table.values()) else {
                    return -1;
                };
                encoded
            }
        };
        // The caller sized the buffer with `marshal_size`; a shorter one is a
        // host fault the C++ refused with -1 as well.
        if encoded.len() > out.len() {
            return -1;
        }
        out[..encoded.len()].copy_from_slice(&encoded);
        0
    }

    fn marshal_read(&self, kind: Kind, data: &[u8]) -> Option<Handle> {
        let raw = match kind {
            Kind::Color => {
                let values = rgss_data::decode_doubles(data)?;
                let color = Color::new(values);
                boxed(color)
            }
            Kind::Tone => {
                let values = rgss_data::decode_doubles(data)?;
                let tone = Tone::new(values);
                boxed(tone)
            }
            Kind::Rect => {
                let [x, y, width, height] = rgss_data::decode_ints(data)?;
                boxed(Rect::new(x, y, width, height))
            }
            // `Table::deserialize`: `decode_table` checks the dimension count,
            // the sizes, the element count and that the buffer is exactly the
            // header plus two bytes per element; the values are then read little
            // -endian (`from_le_bytes`), so the buffer's alignment is
            // irrelevant (the C++ `memcpy` did not require one either, but a
            // cast to `*const i16` would).
            Kind::Table => {
                let header = rgss_data::decode_table(data)?;
                let mut table = Table::new(header.x, header.y, header.z);
                let body = &data[rgss_data::TABLE_HEADER..];
                for (slot, bytes) in table.values_mut().iter_mut().zip(body.as_chunks::<2>().0) {
                    *slot = i16::from_le_bytes(*bytes);
                }
                boxed(table)
            }
        };
        // SAFETY: a fresh box nobody else owns.
        unsafe { Handle::from_raw(kind, raw) }
    }

    fn table_get(&self, table: Handle, x: i32, y: i32, z: i32) -> i16 {
        // SAFETY: a live Table handle.
        unsafe { object_of::<Table>(table, Kind::Table) }.get(x, y, z)
    }

    fn table_set(&self, table: Handle, value: i32, x: i32, y: i32, z: i32) {
        // SAFETY: a live Table handle.
        unsafe { object_of::<Table>(table, Kind::Table) }.set(value as i16, x, y, z);
    }

    fn table_size(&self, table: Handle) -> [i32; 3] {
        // SAFETY: a live Table handle.
        unsafe { object_of::<Table>(table, Kind::Table) }.size()
    }

    fn table_resize(&self, table: Handle, x: i32, y: i32, z: i32) {
        // SAFETY: a live Table handle.
        unsafe { object_of::<Table>(table, Kind::Table) }.resize(x, y, z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live handle, released when the test ends: the same boxes the trait
    /// hands out.
    struct Owned {
        object: Handle,
    }

    impl Owned {
        fn new(kind: Kind, values: Option<[f64; 4]>) -> Owned {
            Owned {
                object: HOST_VALUES.make(kind, values).expect("the host makes it"),
            }
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: a fresh object this test owns, released once here.
            unsafe { HOST_VALUES.destroy(self.object) };
        }
    }

    fn color(values: [f64; 4]) -> Owned {
        Owned::new(Kind::Color, Some(values))
    }

    fn table(x: i32, y: i32, z: i32) -> Owned {
        Owned::new(
            Kind::Table,
            Some([f64::from(x), f64::from(y), f64::from(z), 0.0]),
        )
    }

    #[test]
    fn a_colour_is_made_with_its_normalised_form_derived() {
        let colour = color([255.0, 0.0, 128.0, 255.0]);
        // SAFETY: a live Color handle this test owns.
        let stored = unsafe { object_of::<Color>(colour.object, Kind::Color) };
        assert_eq!(stored.channels(), [255.0, 0.0, 128.0, 255.0]);
        assert_eq!(
            stored.normalised(),
            [1.0, 0.0, (128.0f64 / 255.0) as f32, 1.0],
            "channel / 255, never the zeroed form a raw create would leave"
        );
    }

    #[test]
    fn a_tone_is_made_with_its_clamped_normalised_form() {
        let tone = Owned::new(Kind::Tone, Some([-300.0, 300.0, 128.0, 300.0]));
        // SAFETY: a live Tone handle this test owns.
        let stored = unsafe { object_of::<Tone>(tone.object, Kind::Tone) };
        assert_eq!(stored.channels(), [-300.0, 300.0, 128.0, 300.0], "as given");
        assert_eq!(
            stored.normalised(),
            [-1.0, 1.0, 128.0f32 / 255.0, 1.0],
            "rgb -255..=255, gray 0..=255, divided in f32"
        );
    }

    #[test]
    fn the_defaults_are_the_constructors_defaults() {
        for (kind, name) in [
            (Kind::Color, "Color"),
            (Kind::Tone, "Tone"),
            (Kind::Rect, "Rect"),
            (Kind::Table, "Table"),
        ] {
            let object = Owned::new(kind, None);
            match kind {
                Kind::Color => {
                    // SAFETY: a live handle of this kind.
                    let stored = unsafe { object_of::<Color>(object.object, kind) };
                    assert_eq!(stored.channels(), [0.0; 4], "{name}");
                    assert_eq!(stored.normalised(), [0.0; 4], "{name}");
                }
                Kind::Tone => {
                    let stored = unsafe { object_of::<Tone>(object.object, kind) };
                    assert_eq!(stored.channels(), [0.0; 4], "{name}");
                    assert_eq!(stored.normalised(), [0.0; 4], "{name}");
                }
                Kind::Rect => {
                    let stored = unsafe { object_of::<Rect>(object.object, kind) };
                    assert_eq!(stored.values(), [0; 4], "{name}");
                }
                Kind::Table => {
                    let stored = unsafe { object_of::<Table>(object.object, kind) };
                    assert_eq!(stored.size(), [0, 0, 0], "{name}");
                }
            }
        }
    }

    #[test]
    fn channels_are_read_and_written_by_index() {
        let colour = color([10.0, 20.0, 30.0, 40.0]);
        assert_eq!(HOST_VALUES.channel(colour.object, 0), 10.0);
        assert_eq!(HOST_VALUES.channel(colour.object, 3), 40.0);
        assert_eq!(HOST_VALUES.channel(colour.object, 4), 0.0, "out of range");
        assert_eq!(HOST_VALUES.channel(colour.object, -1), 0.0);

        // `Color#alpha=`: the channel as given, the normalised form clamped.
        HOST_VALUES.set_channel(colour.object, 0, 300.0);
        assert_eq!(HOST_VALUES.channel(colour.object, 0), 300.0);
        let stored = unsafe { object_of::<Color>(colour.object, Kind::Color) };
        assert_eq!(stored.normalised()[0], 1.0);

        let rect = Owned::new(Kind::Rect, Some([-4.0, 8.0, 640.0, 480.0]));
        assert_eq!(HOST_VALUES.channel(rect.object, 0), -4.0);
        HOST_VALUES.set_channel(rect.object, 2, -7.0);
        assert_eq!(HOST_VALUES.channel(rect.object, 2), -7.0);
    }

    #[test]
    fn assignment_copies_every_field_and_survives_a_self_copy() {
        let one = color([1.0, 2.0, 3.0, 4.0]);
        let other = color([5.0, 6.0, 7.0, 8.0]);
        HOST_VALUES.assign(one.object, other.object);
        for (index, expected) in [5.0, 6.0, 7.0, 8.0].into_iter().enumerate() {
            assert_eq!(HOST_VALUES.channel(one.object, index as i32), expected);
        }
        HOST_VALUES.assign(one.object, one.object);
        assert_eq!(HOST_VALUES.channel(one.object, 0), 5.0, "itself");

        let rect = Owned::new(Kind::Rect, Some([1.0, 2.0, 3.0, 4.0]));
        let other_rect = Owned::new(Kind::Rect, Some([-1.0, -2.0, -3.0, -4.0]));
        HOST_VALUES.assign(rect.object, other_rect.object);
        assert_eq!(HOST_VALUES.channel(rect.object, 3), -4.0);
    }

    /// What `initialize_copy` on an attached table relies on: the same box,
    /// new contents, and an independent copy afterwards (the source and the
    /// receiver never share their values).
    #[test]
    fn a_table_assignment_keeps_the_address_and_copies_the_values() {
        let receiver = table(2, 2, 1);
        let source = table(3, 1, 1);
        HOST_VALUES.table_set(source.object, 42, 2, 0, 0);
        let address = receiver.object;
        HOST_VALUES.assign(receiver.object, source.object);
        assert_eq!(receiver.object, address, "the box is the engine's to keep");
        assert_eq!(HOST_VALUES.table_size(receiver.object), [3, 1, 1]);
        assert_eq!(HOST_VALUES.table_get(receiver.object, 2, 0, 0), 42);

        // Independent after the copy: a write to one never reaches the other.
        HOST_VALUES.table_set(source.object, 7, 0, 0, 0);
        assert_eq!(HOST_VALUES.table_get(receiver.object, 0, 0, 0), 0);
        HOST_VALUES.table_set(receiver.object, 9, 1, 0, 0);
        assert_eq!(HOST_VALUES.table_get(source.object, 1, 0, 0), 0);

        // `t = t` is defined too (the clone is taken before the write).
        HOST_VALUES.assign(receiver.object, receiver.object);
        assert_eq!(HOST_VALUES.table_get(receiver.object, 1, 0, 0), 9);
    }

    #[test]
    fn a_copy_is_a_separate_object() {
        let original = color([1.0, 2.0, 3.0, 4.0]);
        let copy = Owned {
            object: HOST_VALUES.copy(original.object).expect("a copy"),
        };
        HOST_VALUES.set_channel(copy.object, 0, 9.0);
        assert_eq!(HOST_VALUES.channel(original.object, 0), 1.0, "unchanged");
        assert_eq!(HOST_VALUES.channel(copy.object, 0), 9.0);
    }

    #[test]
    fn equality_is_the_channels_only() {
        let one = color([1.0, 2.0, 3.0, 4.0]);
        let same = color([1.0, 2.0, 3.0, 4.0]);
        let other = color([1.0, 2.0, 3.0, 5.0]);
        assert!(HOST_VALUES.equal(one.object, same.object));
        assert!(!HOST_VALUES.equal(one.object, other.object));

        // A Table never compares equal: the engine had no Table#==.
        let first = table(2, 2, 1);
        let second = table(2, 2, 1);
        assert!(!HOST_VALUES.equal(first.object, second.object));
    }

    #[test]
    fn a_tables_value_is_read_written_and_resized() {
        let values = table(2, 2, 1);
        HOST_VALUES.table_set(values.object, 300, 1, 1, 0);
        assert_eq!(HOST_VALUES.table_get(values.object, 1, 1, 0), 300);
        assert_eq!(HOST_VALUES.table_get(values.object, 2, 0, 0), 0, "outside");
        assert_eq!(HOST_VALUES.table_size(values.object), [2, 2, 1]);
        HOST_VALUES.table_resize(values.object, 3, 1, 1);
        assert_eq!(HOST_VALUES.table_size(values.object), [3, 1, 1]);
        assert_eq!(
            HOST_VALUES.table_get(values.object, 0, 0, 0),
            0,
            "x fastest, so (1,1) does not survive a narrower table"
        );
    }

    /// The value forms: four little-endian `f64`, four little-endian `i32`.
    #[test]
    fn the_value_forms_are_the_engines() {
        let colour = color([255.0, 0.0, 0.0, 255.0]);
        assert_eq!(HOST_VALUES.marshal_size(colour.object), 32);
        let mut out = [0u8; 32];
        assert_eq!(HOST_VALUES.marshal_write(colour.object, &mut out), 0);
        let mut expected = Vec::new();
        for value in [255.0f64, 0.0, 0.0, 255.0] {
            expected.extend_from_slice(&value.to_le_bytes());
        }
        assert_eq!(out.to_vec(), expected, "RPG Maker's own bytes");

        let rect = Owned::new(Kind::Rect, Some([-4.0, 8.0, 640.0, 480.0]));
        assert_eq!(HOST_VALUES.marshal_size(rect.object), 16);
        let mut out = [0u8; 16];
        assert_eq!(HOST_VALUES.marshal_write(rect.object, &mut out), 0);
        let mut expected = Vec::new();
        for value in [-4i32, 8, 640, 480] {
            expected.extend_from_slice(&value.to_le_bytes());
        }
        assert_eq!(out.to_vec(), expected);
    }

    #[test]
    fn a_colour_and_a_tone_and_a_rect_round_trip() {
        for (kind, size) in [(Kind::Color, 32), (Kind::Tone, 32), (Kind::Rect, 16)] {
            let values = if kind == Kind::Rect {
                [1.0, -2.0, 3.0, -4.0]
            } else {
                [255.0, -0.5, 128.0, 3.0]
            };
            let original = Owned::new(kind, Some(values));
            assert_eq!(HOST_VALUES.marshal_size(original.object), size);
            let mut form = vec![0u8; size as usize];
            assert_eq!(HOST_VALUES.marshal_write(original.object, &mut form), 0);
            let decoded = HOST_VALUES.marshal_read(kind, &form).expect("a round trip");
            assert!(HOST_VALUES.equal(original.object, decoded));
            // SAFETY: a fresh object from `marshal_read`, released once.
            unsafe { HOST_VALUES.destroy(decoded) };
        }
    }

    #[test]
    fn a_tables_form_is_its_header_and_its_values() {
        let values = table(3, 2, 1);
        // x varies fastest, so the values go in row by row.
        for (index, value) in [1i16, -2, 3, -4, 5, -6].into_iter().enumerate() {
            let x = index as i32 % 3;
            let y = index as i32 / 3;
            HOST_VALUES.table_set(values.object, i32::from(value), x, y, 0);
        }

        let size = HOST_VALUES.marshal_size(values.object);
        assert_eq!(size, 20 + 6 * 2, "Table::serialSize");
        let mut form = vec![0u8; size as usize];
        assert_eq!(HOST_VALUES.marshal_write(values.object, &mut form), 0);

        // The header: dimension count, x, y, z, element count, little-endian.
        let header: Vec<i32> = form[..20]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| i32::from_le_bytes(*bytes))
            .collect();
        assert_eq!(header, vec![2, 3, 2, 1, 6], "two dimensions in use");
        let body: Vec<i16> = form[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| i16::from_le_bytes(*bytes))
            .collect();
        assert_eq!(body, vec![1, -2, 3, -4, 5, -6]);

        let decoded = HOST_VALUES
            .marshal_read(Kind::Table, &form)
            .expect("a round trip");
        assert_eq!(HOST_VALUES.table_size(decoded), [3, 2, 1]);
        for (index, value) in [1i16, -2, 3, -4, 5, -6].into_iter().enumerate() {
            let x = index as i32 % 3;
            let y = index as i32 / 3;
            assert_eq!(HOST_VALUES.table_get(decoded, x, y, 0), value);
        }
        // SAFETY: a fresh object from `marshal_read`, released once.
        unsafe { HOST_VALUES.destroy(decoded) };
    }

    /// Reading a table checks what the C++ checked (the header, the count, the
    /// length) and refuses the rest without making a table.
    #[test]
    fn a_bad_table_form_is_refused() {
        let values = table(2, 2, 1);
        let size = HOST_VALUES.marshal_size(values.object);
        let mut form = vec![0u8; size as usize];
        assert_eq!(HOST_VALUES.marshal_write(values.object, &mut form), 0);
        assert!(HOST_VALUES.marshal_read(Kind::Table, &form).is_some());

        let mut wrong_count = form.clone();
        wrong_count[16..20].copy_from_slice(&5i32.to_le_bytes());
        let mut negative = form.clone();
        negative[4..8].copy_from_slice(&(-2i32).to_le_bytes());
        let mut overflow = form.clone();
        for at in [4, 8, 12] {
            overflow[at..at + 4].copy_from_slice(&65536i32.to_le_bytes());
        }
        for (name, bytes) in [
            ("count", &wrong_count[..]),
            ("negative sizes", &negative[..]),
            ("overflow", &overflow[..]),
            ("short", &form[..form.len() - 2]),
            ("header only", &form[..19]),
        ] {
            assert!(
                HOST_VALUES.marshal_read(Kind::Table, bytes).is_none(),
                "{name}"
            );
        }
    }

    /// RPG Maker's bytes are read from wherever they are: a buffer that does
    /// not start at an aligned address is fine, because the values are read
    /// byte by byte (`i16::from_le_bytes`), never through a `*const i16` cast.
    #[test]
    fn a_form_at_an_unaligned_address_reads_the_same() {
        let values = table(2, 2, 1);
        let size = HOST_VALUES.marshal_size(values.object) as usize;
        let mut form = vec![0u8; size + 1];
        assert_eq!(HOST_VALUES.marshal_write(values.object, &mut form[1..]), 0);
        assert_eq!((form.as_ptr() as usize + 1) % 2, 1, "an odd address");

        let decoded = HOST_VALUES
            .marshal_read(Kind::Table, &form[1..])
            .expect("the same form, one byte in");
        assert_eq!(HOST_VALUES.table_size(decoded), [2, 2, 1]);
        // SAFETY: a fresh object from `marshal_read`, released once.
        unsafe { HOST_VALUES.destroy(decoded) };

        // The same for a Color's four doubles.
        let colour = Owned::new(Kind::Color, Some([1.5, 2.5, 3.5, 4.5]));
        let mut form = vec![0u8; HOST_VALUES.marshal_size(colour.object) as usize + 1];
        assert_eq!(HOST_VALUES.marshal_write(colour.object, &mut form[1..]), 0);
        let decoded = HOST_VALUES
            .marshal_read(Kind::Color, &form[1..])
            .expect("the same form, one byte in");
        assert!(HOST_VALUES.equal(colour.object, decoded));
        // SAFETY: a fresh object from `marshal_read`, released once.
        unsafe { HOST_VALUES.destroy(decoded) };
    }

    /// A buffer shorter than the form is refused with -1, as the C++
    /// `marshalWrite` was.
    #[test]
    fn a_short_buffer_is_refused() {
        let colour = color([1.0, 2.0, 3.0, 4.0]);
        let mut out = [0u8; 31];
        assert_eq!(HOST_VALUES.marshal_write(colour.object, &mut out), -1);
        let values = table(2, 2, 1);
        let mut out = [0u8; 20 + 8 - 1];
        assert_eq!(HOST_VALUES.marshal_write(values.object, &mut out), -1);
    }

    #[test]
    fn a_value_form_of_the_wrong_size_is_refused() {
        let colour = color([1.0, 2.0, 3.0, 4.0]);
        let mut form = [0u8; 32];
        assert_eq!(HOST_VALUES.marshal_write(colour.object, &mut form), 0);
        assert!(HOST_VALUES.marshal_read(Kind::Color, &form[..31]).is_none());
        assert!(HOST_VALUES.marshal_read(Kind::Color, &[0u8; 33]).is_none());
        assert!(HOST_VALUES.marshal_read(Kind::Rect, &form[..16]).is_some());
    }
}
