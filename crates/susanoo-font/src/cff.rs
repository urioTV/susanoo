//! Names for an OpenType/CFF font that has no `head` table.
//!
//! FreeType opens such a font through the CFF driver's pure-CFF path
//! (`cff_face_init` and `cff_font_load` in `cff/cffobjs.c` and
//! `cff/cffload.c`), which takes the family and style from the CFF tables and
//! not from `name`. The rules here follow that code, the DICT operators are the
//! ones `cff/cfftoken.h` lists, and the standard strings come from FreeType's
//! `psnames` (see `cff_standard.rs`).
//!
//! Only the reads that decide the names are made. The charset, the charstrings
//! and the private dictionaries are not parsed, so a font that FreeType rejects
//! only there is not caught.

use crate::cff_standard::{NAMES, OFFSETS};

/// The SID FreeType uses for a missing dictionary entry.
const NO_SID: u16 = 0xFFFF;

/// The Top DICT's operand stack depth (`CFF_MAX_STACK_DEPTH` in cffparse.h).
const MAX_STACK: usize = 96;

/// The family and style FreeType gives a pure CFF face at index 0. `None` for
/// the family is FreeType's NULL. `offset` is where the `CFF ` table starts.
pub(crate) fn names(file: &[u8], offset: usize) -> Option<(Option<Vec<u8>>, Vec<u8>)> {
    let header = read(file, offset, 4)?;
    // Major version 1, a header of at least 4 bytes, and an absolute offset
    // size no larger than 4.
    if header[0] != 1 || header[2] < 4 || header[3] > 4 {
        return None;
    }
    let names = Index::at(file, offset + usize::from(header[2]))?;
    if names.count > 1 && names.data_size < names.count {
        return None;
    }
    let dict = Index::at(file, names.end)?;
    let strings = Index::at(file, dict.end)?;
    let _global_subrs = Index::at(file, strings.end)?;
    if names.count > dict.count {
        return None;
    }
    // An empty Top DICT index is not an error: FreeType then parses no
    // entries (`cff_subfont_load` extracts the zero-length data).
    let top = match dict.element(0) {
        Some(bytes) => parse_top(bytes)?,
        None if dict.count == 0 => TopDict::default(),
        None => return None,
    };

    // cffobjs.c: the family comes from FamilyName, else from the first name
    // (without a six-letter subset prefix), and it is refined by FullName.
    let sid = |sid: u16| standard_or_string(&strings, sid);
    let mut family = sid(top.family_name);
    if family.is_none() {
        family = names.element(0).map(|name| {
            let mut name = cut_at_nul(name);
            remove_subset_prefix(&mut name);
            name
        });
    }
    let mut style = None;
    match family.as_mut() {
        Some(family) => {
            if let Some(full) = sid(top.full_name) {
                style = refine_from_full_name(family, &full);
            }
        }
        None => family = sid(top.cid_font_name),
    }
    Some((family, style.unwrap_or_else(|| b"Regular".to_vec())))
}

/// The bytes at `pos`, if they all lie inside the file (FreeType's stream
/// reads fail otherwise).
fn read(file: &[u8], pos: usize, n: usize) -> Option<&[u8]> {
    if pos >= file.len() {
        return None;
    }
    file.get(pos..pos.checked_add(n)?)
}

/// A CFF INDEX: `count` elements in `data`, which starts at `data_at`.
/// Element `i` is `data[offsets[i] - 1 .. offsets[i + 1] - 1]`.
struct Index<'a> {
    file: &'a [u8],
    count: usize,
    data_at: usize,
    data_size: usize,
    offsets: Vec<usize>,
    /// The file position just past the data.
    end: usize,
}

impl<'a> Index<'a> {
    /// `cff_index_init` (CFF, not CFF2): a count, then for a non-empty index an
    /// offset size and `count + 1` offsets, then the data.
    fn at(file: &'a [u8], pos: usize) -> Option<Self> {
        let count = usize::from(be16(read(file, pos, 2)?));
        if count == 0 {
            return Some(Self {
                file,
                count,
                data_at: pos + 2,
                data_size: 0,
                offsets: Vec::new(),
                end: pos + 2,
            });
        }
        let off_size = usize::from(read(file, pos + 2, 1)?[0]);
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let array_at = pos + 3;
        let array = read(file, array_at, (count + 1) * off_size)?;
        let offsets: Vec<usize> = array
            .chunks_exact(off_size)
            .map(|bytes| {
                bytes
                    .iter()
                    .fold(0usize, |value, byte| (value << 8) | usize::from(*byte))
            })
            .collect();
        let last = offsets[count];
        if last == 0 {
            return None;
        }
        let data_size = last - 1;
        let data_at = array_at + (count + 1) * off_size;
        let end = data_at + data_size;
        if end > file.len() {
            return None;
        }
        Some(Self {
            file,
            count,
            data_at,
            data_size,
            offsets,
            end,
        })
    }

    fn element(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        let (start, stop) = (self.offsets[index], self.offsets[index + 1]);
        if start == 0 || stop < start || stop - 1 > self.data_size {
            return None;
        }
        self.file
            .get(self.data_at + start - 1..self.data_at + stop - 1)
    }
}

/// The Top DICT entries the names use. Other operators are read only to keep
/// the operand stack in step, as `cff_parser_run` does.
struct TopDict {
    full_name: u16,
    family_name: u16,
    cid_font_name: u16,
}

impl Default for TopDict {
    /// The entries FreeType starts from: all missing.
    fn default() -> Self {
        Self {
            full_name: NO_SID,
            family_name: NO_SID,
            cid_font_name: NO_SID,
        }
    }
}

/// `cff_parser_run` over the Top DICT. The operands are integers here; a real
/// operand (`30`) is skipped, and its value is not used for a SID.
fn parse_top(bytes: &[u8]) -> Option<TopDict> {
    let mut top = TopDict::default();
    let mut stack: Vec<i64> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let v = bytes[i];
        if v >= 27 && v != 31 && v != 255 {
            if stack.len() >= MAX_STACK {
                return None;
            }
            let (value, size) = match v {
                28 => (i64::from(i16::from_be_bytes(two(bytes, i + 1)?)), 3),
                29 => (i64::from(i32::from_be_bytes(four(bytes, i + 1)?)), 5),
                30 => (0, real_size(bytes, i)?),
                247..=250 => (
                    i64::from(v - 247) * 256 + i64::from(*bytes.get(i + 1)?) + 108,
                    2,
                ),
                251..=254 => (
                    -i64::from(v - 251) * 256 - i64::from(*bytes.get(i + 1)?) - 108,
                    2,
                ),
                _ => (i64::from(v) - 139, 1),
            };
            stack.push(value);
            i += size;
            continue;
        }
        let mut code = u16::from(v);
        if v == 12 {
            i += 1;
            code = 0x100 | u16::from(*bytes.get(i)?);
        }
        match code {
            // The string operators take their SID from the first operand.
            0x0002 => top.full_name = sid_operand(&stack)?,
            0x0003 => top.family_name = sid_operand(&stack)?,
            0x0126 => top.cid_font_name = sid_operand(&stack)?,
            // The ROS operator needs its three operands (registry, ordering,
            // supplement); FreeType fails the face without them.
            0x011E if stack.len() < 3 => return None,
            _ => {}
        }
        stack.clear();
        i += 1;
    }
    Some(top)
}

/// The SID operand: the first operand on the stack, as the 16-bit field holds.
fn sid_operand(stack: &[i64]) -> Option<u16> {
    stack.first().map(|value| *value as u16)
}

/// The size of a real number that starts at `start` (`0x1E`): nibbles up to
/// and including the one that is `0xF`.
fn real_size(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    loop {
        let byte = *bytes.get(i)?;
        if byte >> 4 == 0xF || byte & 0xF == 0xF {
            return Some(i + 1 - start);
        }
        i += 1;
    }
}

fn two(bytes: &[u8], at: usize) -> Option<[u8; 2]> {
    bytes.get(at..at + 2)?.try_into().ok()
}

fn four(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at + 4)?.try_into().ok()
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

/// `cff_index_get_sid_string`: `None` for a missing entry; a SID above 390 is
/// an entry of the String INDEX, the others are standard strings.
fn standard_or_string(strings: &Index<'_>, sid: u16) -> Option<Vec<u8>> {
    if sid == NO_SID {
        return None;
    }
    let raw = if sid > 390 {
        strings.element(usize::from(sid) - 391)?
    } else {
        NAMES.get(usize::from(OFFSETS[usize::from(sid)])..)?
    };
    Some(cut_at_nul(raw))
}

/// The bytes before the first NUL: what a C string holds.
fn cut_at_nul(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .take_while(|byte| **byte != 0)
        .copied()
        .collect()
}

/// `remove_subset_prefix`: strips every leading `ABCDEF+` (six uppercase
/// letters and a plus sign).
fn remove_subset_prefix(name: &mut Vec<u8>) {
    let mut cut = 0;
    let mut i = 0;
    loop {
        let letters = (0..6).all(|k| name.get(i + k).is_some_and(|c| c.is_ascii_uppercase()));
        if !(letters && name.get(i + 6) == Some(&b'+')) {
            break;
        }
        i += 7;
        cut = i;
    }
    if cut > 0 {
        name.drain(..cut);
    }
}

/// `cffobjs.c`: when the full name starts with the family name, the rest of
/// the full name is the style. Spaces and hyphens are skipped on both sides.
/// The family is then trimmed by `remove_style`. Returns the style, if any.
fn refine_from_full_name(family: &mut Vec<u8>, full: &[u8]) -> Option<Vec<u8>> {
    let (mut f, mut u) = (0usize, 0usize);
    while u < full.len() {
        let family_byte = family.get(f).copied().unwrap_or(0);
        let full_byte = full[u];
        if full_byte == family_byte {
            f += 1;
            u += 1;
            continue;
        }
        if full_byte == b' ' || full_byte == b'-' {
            u += 1;
            continue;
        }
        if family_byte == b' ' || family_byte == b'-' {
            f += 1;
            continue;
        }
        if family_byte == 0 {
            // The family is used up: what is left of the full name is the style.
            let style = full[u..].to_vec();
            remove_style(family, &style);
            return Some(style);
        }
        break;
    }
    None
}

/// `remove_style`: when `style` is a suffix of `family`, cut it off, and any
/// separators before it.
fn remove_style(family: &mut Vec<u8>, style: &[u8]) {
    let (mut f, mut s) = (family.len(), style.len());
    while s > 0 {
        if f == 0 || style[s - 1] != family[f - 1] {
            return;
        }
        s -= 1;
        f -= 1;
    }
    let mut p = f;
    loop {
        family.truncate(p);
        if p == 0 {
            break;
        }
        p -= 1;
        if !matches!(family[p], b'-' | b' ' | b'_' | b'+') {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CFF INDEX over `items` (offset size 1, so each item must be short).
    fn index(items: &[&[u8]]) -> Vec<u8> {
        if items.is_empty() {
            return vec![0, 0];
        }
        let mut offsets = vec![1u8];
        let mut data = Vec::new();
        for item in items {
            data.extend_from_slice(item);
            offsets.push(u8::try_from(data.len() + 1).expect("short items"));
        }
        let mut out = (items.len() as u16).to_be_bytes().to_vec();
        out.push(1);
        out.extend(offsets);
        out.extend(data);
        out
    }

    /// A DICT operand for `value`, in the 5-byte form.
    fn int(value: i32) -> Vec<u8> {
        let mut out = vec![29];
        out.extend(value.to_be_bytes());
        out
    }

    /// A CFF table with the given names, one Top DICT, and the String INDEX.
    fn cff(names: &[&[u8]], top: &[u8], strings: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![1, 0, 4, 4];
        out.extend(index(names));
        out.extend(index(&[top]));
        out.extend(index(strings));
        out.extend(index(&[]));
        out
    }

    /// A Top DICT entry: `operand` then `operator`.
    fn entry(operand: Vec<u8>, operator: &[u8]) -> Vec<u8> {
        let mut out = operand;
        out.extend_from_slice(operator);
        out
    }

    /// The SID of the first custom string (the String INDEX starts at 391).
    const FIRST: i32 = 391;

    #[test]
    fn the_family_is_refined_by_the_full_name() {
        let top = [entry(int(FIRST), &[3]), entry(int(FIRST + 1), &[2])].concat();
        let table = cff(&[b"LibSans"], &top, &[b"Lib Sans", b"Lib Sans Bold"]);
        assert_eq!(
            names(&table, 0),
            Some((Some(b"Lib Sans".to_vec()), b"Bold".to_vec()))
        );
    }

    #[test]
    fn the_style_is_cut_off_the_family_with_its_separators() {
        // The full name is the family, a space, and the style "b"; the style is
        // a suffix of the family, so it goes, with the separator before it.
        let top = [entry(int(FIRST), &[3]), entry(int(FIRST + 1), &[2])].concat();
        let table = cff(&[b"Ab"], &top, &[b"Ab", b"Ab b"]);
        assert_eq!(names(&table, 0), Some((Some(b"A".to_vec()), b"b".to_vec())));
    }

    #[test]
    fn the_family_falls_back_to_the_name_without_its_subset_prefix() {
        let table = cff(&[b"ABCDEF+ABCDEG+Lib Sans"], &[], &[]);
        assert_eq!(
            names(&table, 0),
            Some((Some(b"Lib Sans".to_vec()), b"Regular".to_vec()))
        );
    }

    #[test]
    fn a_cid_font_without_a_family_uses_its_font_name() {
        // CIDFontName is operator 12 38; no family, and no name at all (an
        // empty name INDEX), so FreeType takes the CID name.
        let top = entry(int(FIRST), &[12, 38]);
        let table = cff(&[], &top, &[b"Lib Sans CID"]);
        assert_eq!(
            names(&table, 0),
            Some((Some(b"Lib Sans CID".to_vec()), b"Regular".to_vec()))
        );
    }

    #[test]
    fn the_string_operators_need_an_operand_and_ros_needs_three() {
        let no_operand = entry(vec![], &[3]);
        assert_eq!(names(&cff(&[b"x"], &no_operand, &[]), 0), None);
        let short_ros = entry([int(1), int(2)].concat(), &[12, 30]);
        assert_eq!(names(&cff(&[b"x"], &short_ros, &[]), 0), None);
        let full_ros = entry([int(1), int(2), int(0)].concat(), &[12, 30]);
        assert_eq!(
            names(&cff(&[b"x"], &full_ros, &[]), 0),
            Some((Some(b"x".to_vec()), b"Regular".to_vec()))
        );
    }

    #[test]
    fn a_top_dict_with_too_many_operands_is_refused() {
        let operands = vec![0x8b; MAX_STACK + 1];
        assert_eq!(names(&cff(&[b"x"], &operands, &[]), 0), None);
    }

    #[test]
    fn remove_style_and_the_subset_prefix_follow_cffobjs() {
        let mut family = b"Foo-Bold".to_vec();
        remove_style(&mut family, b"Bold");
        assert_eq!(family, b"Foo");
        let mut family = b"Bold".to_vec();
        remove_style(&mut family, b"Bold");
        assert_eq!(family, b"");
        let mut family = b"Foo Bar".to_vec();
        remove_style(&mut family, b"Baz");
        assert_eq!(family, b"Foo Bar", "no suffix, no change");
        let mut name = b"ABCDEF+ABCDEG+Name".to_vec();
        remove_subset_prefix(&mut name);
        assert_eq!(name, b"Name");
        let mut name = b"ABCDE+Name".to_vec();
        remove_subset_prefix(&mut name);
        assert_eq!(name, b"ABCDE+Name", "five letters are not a prefix");
    }

    #[test]
    fn the_standard_strings_are_the_adobe_ones() {
        // SID 1 is "space" and SID 390 is "Semibold", the last standard string.
        let empty = index(&[]);
        let strings = Index::at(&empty, 0).expect("an empty INDEX");
        assert_eq!(standard_or_string(&strings, 1), Some(b"space".to_vec()));
        assert_eq!(
            standard_or_string(&strings, 390),
            Some(b"Semibold".to_vec())
        );
        assert_eq!(
            standard_or_string(&strings, 391),
            None,
            "past the String INDEX"
        );
        assert_eq!(standard_or_string(&strings, NO_SID), None, "missing");
    }

    #[test]
    fn an_otto_font_without_head_is_named_from_its_cff_table() {
        use crate::sfnt::images::{rec_name_table, sfnt_format};
        let top = [entry(int(FIRST), &[3]), entry(int(FIRST + 1), &[2])].concat();
        let cff_table = cff(&[b"LibSans"], &top, &[b"Lib Sans", b"Lib Sans Bold"]);
        let font = sfnt_format(
            u32::from_be_bytes(*b"OTTO"),
            vec![(b"CFF ", cff_table), (b"name", rec_name_table("Ignored"))],
        );
        assert_eq!(
            crate::sfnt::family_style(&font),
            Some((b"Lib Sans".to_vec(), b"Bold".to_vec()))
        );
        assert_eq!(crate::sfnt::sfnt_names(&font), Some(Vec::new()));
        // With `head` the same font is an sfnt: the `name` table decides, and
        // with no style record the style is empty (the sfnt path has no
        // "Regular" default, unlike the CFF one).
        let with_head = sfnt_format(
            u32::from_be_bytes(*b"OTTO"),
            vec![
                (
                    b"CFF ",
                    cff(&[b"LibSans"], &top, &[b"Lib Sans", b"Lib Sans Bold"]),
                ),
                (b"name", rec_name_table("Ignored")),
                (b"head", crate::sfnt::images::head(2048)),
                (b"hhea", crate::sfnt::images::hhea(1854, -434)),
                (b"hmtx", crate::sfnt::images::hmtx()),
            ],
        );
        assert_eq!(
            crate::sfnt::family_style(&with_head),
            Some((b"Ignored".to_vec(), Vec::new()))
        );
    }
}
