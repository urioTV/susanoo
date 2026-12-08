//! Writes RGSS archives in memory, for tests of readers in other crates.
//!
//! The layouts follow the readers in [`crate::Archive`]: RGSSAD version 1
//! (`.rgssad`, `.rgss2a`) and RGSS3A (`.rgss3a`). Names are bytes, so tests
//! can cover names that are not UTF-8.

use crate::archive::{RGSS1_KEY, apply_keystream};

/// Header prefix shared by all variants.
const HEADER: &[u8; 7] = b"RGSSAD\0";

/// Builds an RGSSAD or RGSS2A archive. `version` is the header version, 1:
/// the two variants share the format, and only the extension tells them apart.
pub fn rgss1(files: &[(&[u8], &[u8])], version: u8) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(HEADER);
    out.push(version);

    let mut key = RGSS1_KEY;
    for (name, data) in files {
        let name_len = u32::try_from(name.len()).expect("name length fits in u32");
        let size = u32::try_from(data.len()).expect("size fits in u32");

        out.extend_from_slice(&(name_len ^ key).to_le_bytes());
        key = key.wrapping_mul(7).wrapping_add(3);
        for byte in *name {
            out.push(byte ^ (key & 0xFF) as u8);
            key = key.wrapping_mul(7).wrapping_add(3);
        }
        out.extend_from_slice(&(size ^ key).to_le_bytes());
        key = key.wrapping_mul(7).wrapping_add(3);

        let mut blob = data.to_vec();
        apply_keystream(&mut blob, key);
        out.extend_from_slice(&blob);
    }
    out
}

/// Builds an RGSS3A archive with the given seed.
pub fn rgss3(files: &[(&[u8], &[u8])], seed: u32) -> Vec<u8> {
    let key = seed.wrapping_mul(9).wrapping_add(3);
    let index_len: usize = files.iter().map(|(name, _)| 16 + name.len()).sum::<usize>() + 4;
    let data_start = HEADER.len() + 1 + 4 + index_len;

    let mut out = Vec::new();
    out.extend_from_slice(HEADER);
    out.push(3);
    out.extend_from_slice(&seed.to_le_bytes());

    let mut offset = data_start;
    let mut blobs = Vec::with_capacity(files.len());
    for (i, (name, data)) in files.iter().enumerate() {
        let magic = 0x1000_0000u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9));
        let offset_u32 = u32::try_from(offset).expect("offset fits in u32");
        let size_u32 = u32::try_from(data.len()).expect("size fits in u32");
        let name_len = u32::try_from(name.len()).expect("name length fits in u32");

        out.extend_from_slice(&(offset_u32 ^ key).to_le_bytes());
        out.extend_from_slice(&(size_u32 ^ key).to_le_bytes());
        out.extend_from_slice(&(magic ^ key).to_le_bytes());
        out.extend_from_slice(&(name_len ^ key).to_le_bytes());
        for (j, byte) in name.iter().enumerate() {
            out.push(byte ^ ((key >> ((j % 4) * 8)) & 0xFF) as u8);
        }

        let mut blob = data.to_vec();
        apply_keystream(&mut blob, magic);
        blobs.push(blob);
        offset += data.len();
    }
    // Terminator: offset 0 encrypted with the key, i.e. simply `key`.
    out.extend_from_slice(&key.to_le_bytes());
    for blob in blobs {
        out.extend_from_slice(&blob);
    }
    out
}
