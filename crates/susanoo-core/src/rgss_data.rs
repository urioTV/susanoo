//! The binary forms of RGSS's `Table`, `Color`, `Tone` and `Rect`.
//!
//! These are what `Marshal.dump` stores for them (their `_dump` / `_load`),
//! so they appear in every RPG Maker data file (maps keep their tiles in a
//! `Table`) and save. The host's value objects read and write them
//! (`crates/susanoo-app/src/values_host.rs`, behind
//! `susanoo_ruby::values::ValueObjects`); the engine's C++ no longer does.
//!
//! All numbers are little-endian, as RPG Maker writes them:
//! - `Table`: `i32` dimension count (1-3, derived from the sizes), `i32` x,
//!   y, z sizes, `i32` element count, then `x * y * z` `i16` values.
//! - `Color` and `Tone`: four `f64` (red, green, blue, alpha or gray).
//! - `Rect`: four `i32` (x, y, width, height).
//!
//! Reading checks what the C++ checked, and also what it did not: negative
//! sizes and sizes whose product overflows are refused instead of allocating
//! a nonsense table.

/// A decoded table header: sizes and where the values start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableHeader {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// Bytes before a table's values.
pub const TABLE_HEADER: usize = 20;

/// The size of the four-double form: what `Color` and `Tone` marshal to, four
/// little-endian `f64` and nothing else.
pub const DOUBLE_FORM_SIZE: usize = 32;

/// The size of the four-int form: what `Rect` marshals to, four
/// little-endian `i32` and nothing else.
pub const INT_FORM_SIZE: usize = 16;

fn int(bytes: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The element count of a table, `None` when the sizes cannot be a table.
pub fn table_len(x: i32, y: i32, z: i32) -> Option<usize> {
    let (x, y, z) = (
        usize::try_from(x).ok()?,
        usize::try_from(y).ok()?,
        usize::try_from(z).ok()?,
    );
    let len = x.checked_mul(y)?.checked_mul(z)?;
    // The C++ keeps the count in an int and the byte size in an int too.
    (len <= (i32::MAX as usize - TABLE_HEADER) / 2).then_some(len)
}

/// Checks a serialised table (`Table::deserialize`). The values are
/// `bytes[TABLE_HEADER..]`, `x * y * z` little-endian `i16`.
pub fn decode_table(bytes: &[u8]) -> Option<TableHeader> {
    if bytes.len() < TABLE_HEADER {
        return None;
    }
    let (x, y, z, size) = (int(bytes, 4), int(bytes, 8), int(bytes, 12), int(bytes, 16));
    let len = table_len(x, y, z)?;
    if usize::try_from(size).ok()? != len || bytes.len() != TABLE_HEADER + len * 2 {
        return None;
    }
    Some(TableHeader { x, y, z })
}

/// Serialises a table (`Table::serialize`).
pub fn encode_table(x: i32, y: i32, z: i32, values: &[i16]) -> Option<Vec<u8>> {
    let len = table_len(x, y, z)?;
    if values.len() != len {
        return None;
    }
    // RPG Maker records how many dimensions are in use.
    let dims: i32 = if z > 1 {
        3
    } else if y > 1 {
        2
    } else {
        1
    };
    let mut out = Vec::with_capacity(TABLE_HEADER + len * 2);
    for value in [dims, x, y, z, len as i32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    Some(out)
}

/// Reads four `f64` (`Color` / `Tone::deserialize`): exactly
/// [`DOUBLE_FORM_SIZE`] bytes.
pub fn decode_doubles(bytes: &[u8]) -> Option<[f64; 4]> {
    let (chunks, rest) = bytes.as_chunks::<8>();
    if chunks.len() != 4 || !rest.is_empty() {
        return None;
    }
    Some(std::array::from_fn(|i| f64::from_le_bytes(chunks[i])))
}

/// Writes four `f64` (`Color` / `Tone::serialize`).
pub fn encode_doubles(values: [f64; 4]) -> [u8; DOUBLE_FORM_SIZE] {
    let mut out = [0u8; DOUBLE_FORM_SIZE];
    for (slot, value) in out.as_chunks_mut::<8>().0.iter_mut().zip(values) {
        *slot = value.to_le_bytes();
    }
    out
}

/// Reads four `i32` (`Rect::deserialize`): exactly [`INT_FORM_SIZE`] bytes.
pub fn decode_ints(bytes: &[u8]) -> Option<[i32; 4]> {
    let (chunks, rest) = bytes.as_chunks::<4>();
    if chunks.len() != 4 || !rest.is_empty() {
        return None;
    }
    Some(std::array::from_fn(|i| i32::from_le_bytes(chunks[i])))
}

/// Writes four `i32` (`Rect::serialize`).
pub fn encode_ints(values: [i32; 4]) -> [u8; INT_FORM_SIZE] {
    let mut out = [0u8; INT_FORM_SIZE];
    for (slot, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *slot = value.to_le_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_sized_table_round_trips() {
        let values: Vec<i16> = (0..20 * 15 * 3)
            .map(|i| (i * 7 % 3000) as i16 - 1000)
            .collect();
        let bytes = encode_table(20, 15, 3, &values).unwrap();
        assert_eq!(&bytes[..4], &3i32.to_le_bytes(), "three dimensions");
        assert_eq!(bytes.len(), 20 + values.len() * 2);
        let header = decode_table(&bytes).unwrap();
        assert_eq!(header, TableHeader { x: 20, y: 15, z: 3 });
        let back: Vec<i16> = bytes[TABLE_HEADER..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        assert_eq!(back, values);
    }

    #[test]
    fn the_dimension_count_follows_the_sizes() {
        let dims = |x, y, z| {
            int(
                &encode_table(x, y, z, &vec![0; (x * y * z) as usize]).unwrap(),
                0,
            )
        };
        assert_eq!(dims(5, 1, 1), 1);
        assert_eq!(dims(5, 4, 1), 2);
        assert_eq!(dims(5, 4, 2), 3);
        assert_eq!(dims(0, 1, 1), 1, "an empty table");
    }

    #[test]
    fn bad_tables_are_refused() {
        let good = encode_table(2, 2, 1, &[1, 2, 3, 4]).unwrap();
        assert!(decode_table(&good).is_some());

        let mut wrong_count = good.clone();
        wrong_count[16] = 5;
        let mut negative = good.clone();
        negative[4..8].copy_from_slice(&(-2i32).to_le_bytes());
        negative[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        let mut overflow = good.clone();
        for at in [4, 8, 12] {
            overflow[at..at + 4].copy_from_slice(&65536i32.to_le_bytes());
        }
        let short = &good[..good.len() - 2];
        for (name, bytes) in [
            ("count", &wrong_count[..]),
            ("negative sizes", &negative),
            ("overflow", &overflow),
            ("short", short),
            ("header only", &good[..19]),
        ] {
            assert_eq!(decode_table(bytes), None, "{name}");
        }
        assert_eq!(encode_table(2, 2, 1, &[1, 2, 3]), None, "too few values");
    }

    #[test]
    fn colours_tones_and_rects_round_trip() {
        let colour = [255.0, 128.5, 0.0, 64.25];
        assert_eq!(decode_doubles(&encode_doubles(colour)), Some(colour));
        let rect = [-4, 8, 640, 480];
        assert_eq!(decode_ints(&encode_ints(rect)), Some(rect));
        assert_eq!(decode_doubles(&[0; 31]), None);
        assert_eq!(decode_ints(&[0; 17]), None);
        // RPG Maker's own bytes for Color.new(255, 0, 0, 255).
        let mut red = Vec::new();
        for v in [255.0f64, 0.0, 0.0, 255.0] {
            red.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(decode_doubles(&red), Some([255.0, 0.0, 0.0, 255.0]));
    }
}
