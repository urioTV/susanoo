//! SFNT tables read the way FreeType reads them, without FreeType.
//!
//! The engine used FreeType for three things about a font file: the names in
//! its `name` table (to group files by family), the family and style FreeType
//! gives the face (`family_style`), and the Windows-compatible `ppem` for a
//! requested height (the size GDI would pick). All three are reproduced here
//! over the raw bytes, byte-exact with the C++ in `font.cpp` and
//! `fonttext.cpp` as FreeType 2.14 runs it. The reference harness is
//! `tests/reference/ref.cpp`.
//!
//! Reads follow FreeType's stream rules, which differ from a plain table
//! parser in two ways that matter for real fonts:
//!
//! - A table read is a window of the file, not clipped to the table's length.
//!   `load_VDMX` and friends read `n` bytes at `table + offset` and only fail
//!   when the window leaves the file.
//! - A table's length is only trusted as a cap for one read, so a short table
//!   yields a short result rather than an error. Callers see the length.
//!
//! Only the tables the engine uses are read: `name`, `head`, `OS/2`, `hhea`,
//! `VDMX`, and `CFF ` for a font without `head` (see `cff.rs`). Fonts FreeType
//! cannot open are refused where the refusal is reproduced (`family_style`
//! checks the tables that matter; WOFF wrappers are not handled at all). For
//! the rest, names are `None` and the ppem is `0`, where the C++ would never
//! have reached this code.

/// `FT_Get_Sfnt_Name` entry, grouped as `font.cpp` groups them: one entry per
/// `platform_id << 16 | language_id` key that has a family (name id 1) or a
/// subfamily (name id 2) record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    /// `platform_id << 16 | language_id`.
    pub key: u32,
    /// Name id 1, decoded as `decodeSfntName` does; empty when absent.
    pub family: Vec<u8>,
    /// Name id 2, decoded as `decodeSfntName` does; empty when absent.
    pub subfamily: Vec<u8>,
}

const TAG_HEAD: &[u8; 4] = b"head";
const TAG_HHEA: &[u8; 4] = b"hhea";
const TAG_NAME: &[u8; 4] = b"name";
const TAG_OS2: &[u8; 4] = b"OS/2";
const TAG_VDMX: &[u8; 4] = b"VDMX";

const MAX_PPEM: i32 = (1 << 16) - 1;

/// Name-table values FreeType's `tt_face_get_name` tests.
const PLATFORM_ISO: u16 = 2;
const PLATFORM_MACINTOSH: u16 = 1;
const MAC_LANGUAGE_ENGLISH: u16 = 0;
const MAC_ENCODING_ROMAN: u16 = 0;
const MS_LANGUAGE_ENGLISH: u16 = 0x009;
const MS_ENCODING_SYMBOL: u16 = 0;

/// Name ids used by `font.cpp`.
const NAME_ID_FAMILY: u16 = 1;
const NAME_ID_SUBFAMILY: u16 = 2;

/// Platform and encoding ids FreeType's names and `font.cpp` care about.
const PLATFORM_UNICODE: u16 = 0;
const PLATFORM_MICROSOFT: u16 = 3;
const MS_ENCODING_UNICODE_BMP: u16 = 1;
const MS_ENCODING_UCS4: u16 = 10;

/// The sfnt version tags FreeType's TrueType driver accepts.
const FORMAT_TRUETYPE: u32 = 0x0001_0000;
const FORMAT_TRUETYPE_WIN31: u32 = 0x0002_0000;
const FORMAT_TRUE: u32 = u32::from_be_bytes(*b"true");
const FORMAT_OTTO: u32 = u32::from_be_bytes(*b"OTTO");
const FORMAT_TTC: &[u8; 4] = b"ttcf";

/// The name entries of an SFNT font, in the order of first appearance of
/// their key. The C++ iterates an unordered map, so its order is unspecified;
/// callers must not depend on this one. `None` when the bytes are not an SFNT
/// font (or have no usable table directory).
pub fn sfnt_names(font: &[u8]) -> Option<Vec<NameEntry>> {
    let sfnt = Sfnt::parse(font)?;
    // A CFF font without `head` is named from its CFF tables and FreeType never
    // loads `name` for it, so it reports no names.
    if sfnt.is_pure_cff() {
        return Some(Vec::new());
    }
    let mut entries: Vec<NameEntry> = Vec::new();
    for record in sfnt.name_records() {
        // `name_map[key]` is created for family and subfamily records only.
        if record.name_id != NAME_ID_FAMILY && record.name_id != NAME_ID_SUBFAMILY {
            continue;
        }
        let key = (u32::from(record.platform_id) << 16) | u32::from(record.language_id);
        let index = match entries.iter().position(|entry| entry.key == key) {
            Some(index) => index,
            None => {
                entries.push(NameEntry {
                    key,
                    family: Vec::new(),
                    subfamily: Vec::new(),
                });
                entries.len() - 1
            }
        };
        // A later record with the same key and id replaces an earlier one,
        // as the assignment in `font.cpp` does.
        let text = decode_name(&record);
        let entry = &mut entries[index];
        if record.name_id == NAME_ID_FAMILY {
            entry.family = text;
        } else {
            entry.subfamily = text;
        }
    }
    Some(entries)
}

/// The size, in pixels per em, that `font.cpp` picks for `height`: the `VDMX`
/// entry when the font has one that matches, else the linear
/// `calc_ppem_for_height` result. `0` where the C++ reports 'not found', and
/// for fonts the C++ never asks about: `font.cpp` only calls this for faces
/// FreeType reports as scalable, and bitmap-only faces take a different path.
/// A negative height is a size in pixels per em (`-height`), and a result can
/// be negative for a font whose `hhea` ascender is below its descender; the
/// caller clamps it, as `font.cpp` does with `std::max(ppem * fontScale, 1)`.
pub fn windows_ppem(font: &[u8], height: i32) -> i32 {
    let Some(sfnt) = Sfnt::parse(font) else {
        return 0;
    };
    if !sfnt.is_scalable() {
        return 0;
    }
    let ppem = vdmx_ppem(&sfnt, height);
    if ppem != 0 {
        ppem
    } else if sfnt.is_pure_cff() {
        // FreeType never loads `OS/2` or `hhea` for such a face, so the line
        // height is zero and the calculation gives 1 for every size from 0 up.
        if height >= 0 {
            1
        } else {
            calc_ppem_for_height(&sfnt, height)
        }
    } else {
        calc_ppem_for_height(&sfnt, height)
    }
}

/// The family and style names FreeType 2.14 puts in `FT_Face::family_name`
/// and `style_name` for an SFNT font opened at index 0 (`sfobjs.c`,
/// `sfnt_load_face`). The strings are ASCII: FreeType converts every name to
/// it, replacing characters outside 32..=127 with `?` and stopping at NUL.
///
/// `None` where FreeType fails to open the face. A missing name is an empty
/// vector here; FreeType reports NULL, which the engine's C++ turns into an
/// empty string where it does not crash on it.
pub fn family_style(font: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let sfnt = Sfnt::parse(font)?;
    if sfnt.is_pure_cff() {
        // No `head`: FreeType opens the CFF table on its own, and names it from
        // the CFF tables. A CFF2 table takes priority there, and is not handled.
        if sfnt.table(b"CFF2").is_some() {
            return None;
        }
        let cff = sfnt.table(b"CFF ")?;
        let (family, style) = crate::cff::names(font, cff.offset)?;
        return Some((family.unwrap_or_default(), style));
    }
    if !sfnt.opens() {
        return None;
    }
    let records = sfnt.name_records();
    // A WWS-only face (`fsSelection` bit 8) prefers the typographic names;
    // the other faces prefer the WWS names, then the typographic ones.
    let wws = sfnt.os2().is_some_and(|os2| os2.fs_selection & 256 != 0);
    let name = |id: u16| name_by_id(&records, id);
    let (family, style) = if wws {
        (name(16).or_else(|| name(1)), name(17).or_else(|| name(2)))
    } else {
        (
            name(21).or_else(|| name(16)).or_else(|| name(1)),
            name(22).or_else(|| name(17)).or_else(|| name(2)),
        )
    };
    Some((family.unwrap_or_default(), style.unwrap_or_default()))
}

/// `tt_face_get_name`: the ASCII string for name id `id`, chosen among the
/// records the way FreeType chooses. `None` when no record qualifies, or when
/// the chosen record's string cannot be read (FreeType then reports NULL and
/// the caller falls back to the next id).
fn name_by_id(records: &[NameRecord], id: u16) -> Option<Vec<u8>> {
    let mut apple_english = None;
    let mut apple_roman = None;
    let mut win = None;
    let mut win_is_english = false;
    let mut unicode = None;
    for (index, record) in records.iter().enumerate() {
        if record.name_id != id {
            continue;
        }
        match record.platform_id {
            // Apple Unicode and ISO: UTF-16, language not considered.
            PLATFORM_UNICODE | PLATFORM_ISO => unicode = Some(index),
            PLATFORM_MACINTOSH => {
                if record.language_id == MAC_LANGUAGE_ENGLISH {
                    apple_english = Some(index);
                } else if record.encoding_id == MAC_ENCODING_ROMAN {
                    apple_roman = Some(index);
                }
            }
            PLATFORM_MICROSOFT => {
                // A non-English Windows name is taken only when nothing else
                // was found.
                let english = (record.language_id & 0x3FF) == MS_LANGUAGE_ENGLISH;
                if win.is_none() || english {
                    match record.encoding_id {
                        MS_ENCODING_SYMBOL | MS_ENCODING_UNICODE_BMP | MS_ENCODING_UCS4 => {
                            win_is_english = english;
                            win = Some(index);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let apple = apple_english.or(apple_roman);
    // Windows names win, unless the only Apple name is English and the Windows
    // one is not.
    let (index, ascii_from_utf16) = match win.filter(|_| !(apple.is_some() && !win_is_english)) {
        Some(index) => (index, true),
        None => match (apple, unicode) {
            (Some(index), _) => (index, false),
            (None, Some(index)) => (index, true),
            (None, None) => return None,
        },
    };
    let record = &records[index];
    let string = record.string.as_deref()?;
    Some(if ascii_from_utf16 {
        ascii_from_utf16_units(string)
    } else {
        ascii_from_bytes(string)
    })
}

/// `tt_name_ascii_from_utf16`: each big-endian unit up to the first zero unit,
/// with units outside 32..=127 replaced by `?`.
fn ascii_from_utf16_units(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_be_bytes(*unit))
        .take_while(|unit| *unit != 0)
        .map(|unit| ascii_or_question(u32::from(unit)))
        .collect()
}

/// `tt_name_ascii_from_other`: the bytes up to the first zero byte, with bytes
/// outside 32..=127 replaced by `?`.
fn ascii_from_bytes(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| ascii_or_question(u32::from(*byte)))
        .collect()
}

fn ascii_or_question(code: u32) -> u8 {
    if (32..=127).contains(&code) {
        code as u8
    } else {
        b'?'
    }
}

/// The checks that make `FT_New_Face` fail for the tables this module reads,
/// as `tt_face_init`, `check_table_dir` and `sfnt_load_face` make them. Only
/// the failures that matter for a face's names are reproduced; a font that
/// FreeType rejects for some other reason is not caught here.
impl Sfnt<'_> {
    /// An OpenType/CFF font without `head`: FreeType opens it through the CFF
    /// driver's pure-CFF path, which skips the sfnt tables.
    fn is_pure_cff(&self) -> bool {
        self.format == FORMAT_OTTO && self.table(TAG_HEAD).is_none()
    }

    fn opens(&self) -> bool {
        // The sfnt driver handles TrueType outlines; the CFF driver handles
        // OpenType/CFF ('OTTO'). Both then load the same tables.
        if self.format == FORMAT_OTTO
            && !(self.table(b"CFF ").is_some() || self.table(b"CFF2").is_some())
        {
            return false;
        }
        // `check_table_dir` (sfnt drivers only): a `head` table of at least 54
        // bytes, which `sfnt_load_face` then requires; the CFF driver loads the
        // same header when the font has a `head` table.
        if self.format != FORMAT_OTTO {
            match self.table(TAG_HEAD) {
                Some(head) if head.length >= 0x36 => {}
                _ => return false,
            }
        }
        if self.table(TAG_HEAD).is_some() {
            // `head` must read and carry units per em in 16..=16384.
            if self.units_per_em().is_none() {
                return false;
            }
            // `hhea` is required, except in 'true' (Mac) fonts; `hmtx` always.
            match self.table(TAG_HHEA) {
                Some(table) => {
                    if self.read(table.offset, 36).is_none() {
                        return false;
                    }
                }
                None => {
                    if self.format != FORMAT_TRUE {
                        return false;
                    }
                }
            }
            if self.table(b"hmtx").is_none() && self.table(TAG_HHEA).is_some() {
                return false;
            }
        }
        // A font with glyph data needs its `loca` table.
        if self.table(b"glyf").is_some() && self.table(b"loca").is_none() {
            return false;
        }
        true
    }
}

/// The `OS/2` fields the metrics and the naming rules use.
struct Os2 {
    win_ascent: u16,
    win_descent: u16,
    fs_selection: u16,
}

/// A table directory entry: where the table starts and how long it claims to be.
#[derive(Debug, Clone, Copy)]
struct Table {
    offset: usize,
    length: usize,
}

/// An SFNT file, with its table directory as FreeType builds it.
struct Sfnt<'a> {
    data: &'a [u8],
    /// The sfnt version tag at the start of the directory.
    format: u32,
    tables: Vec<([u8; 4], Table)>,
}

/// One `name` record, after FreeType's validation, with its string read.
struct NameRecord {
    platform_id: u16,
    encoding_id: u16,
    language_id: u16,
    name_id: u16,
    /// `None` when the string could not be read. `FT_Get_Sfnt_Name` then reports
    /// an empty string, but the naming code treats the record as absent.
    string: Option<Vec<u8>>,
}

impl<'a> Sfnt<'a> {
    /// Reads the table directory of the first font in `data` (a plain sfnt, or
    /// the first member of a collection), keeping the first valid entry per tag
    /// as `tt_face_load_font_dir` does.
    fn parse(data: &'a [u8]) -> Option<Self> {
        let base = if data.get(..4)? == FORMAT_TTC {
            be32(data.get(12..16)?) as usize
        } else {
            0
        };
        let format = be32(data.get(base..base.checked_add(4)?)?);
        if !matches!(
            format,
            FORMAT_TRUETYPE | FORMAT_TRUETYPE_WIN31 | FORMAT_TRUE | FORMAT_OTTO
        ) {
            return None;
        }
        let count = be16(data.get(base + 4..base + 6)?) as usize;
        let directory = data.get(base + 12..base + 12 + 16 * count)?;
        let mut tables: Vec<([u8; 4], Table)> = Vec::new();
        for record in directory.as_chunks::<16>().0 {
            let tag: [u8; 4] = record[0..4].try_into().ok()?;
            let offset = be32(&record[8..12]) as usize;
            let length = be32(&record[12..16]) as usize;
            // An entry that starts past the file, or runs off its end, is
            // dropped (FreeType does this for every table but hmtx and vmtx,
            // which this module never reads).
            if offset > data.len() || length > data.len() - offset {
                continue;
            }
            if tables.iter().any(|(seen, _)| *seen == tag) {
                continue;
            }
            tables.push((tag, Table { offset, length }));
        }
        if tables.is_empty() {
            return None;
        }
        Some(Self {
            data,
            format,
            tables,
        })
    }

    /// `FT_IS_SCALABLE` for the sfnt driver (sfobjs.c): a font with outlines
    /// (`glyf`, `CFF `, `CFF2`) is scalable unless it is an `sbix` font; a font
    /// without outlines is scalable only when it has no bitmap strikes (its
    /// `CBLC`, `EBLC` or `bloc` tables). FreeType's further check, which clears
    /// the flag for a font whose only outline is `.notdef`, is not reproduced.
    fn is_scalable(&self) -> bool {
        let has = |tag: &[u8; 4]| self.table(tag).is_some();
        let has_outline = has(b"glyf") || has(b"CFF ") || has(b"CFF2");
        if has_outline {
            !has(b"sbix")
        } else {
            !(has(b"CBLC") || has(b"EBLC") || has(b"bloc") || has(b"sbix"))
        }
    }

    fn table(&self, tag: &[u8; 4]) -> Option<Table> {
        self.tables
            .iter()
            .find(|(seen, _)| seen == tag)
            .map(|(_, table)| *table)
    }

    /// `n` bytes at file position `pos`, as FreeType's stream reads them: the
    /// position must be inside the file and the bytes must all be there.
    fn read(&self, pos: usize, n: usize) -> Option<&'a [u8]> {
        if pos >= self.data.len() {
            return None;
        }
        let end = pos.checked_add(n)?;
        self.data.get(pos..end)
    }

    /// `freetype_get_font_data` in `font.cpp`: up to `want` bytes of `tag`
    /// starting `offset` into the table. The count is capped at the table's
    /// length, so the result may be shorter than `want`; that is not an error.
    /// `None` only when the read leaves the file (FreeType's `GDI_ERROR`).
    fn font_data(&self, tag: &[u8; 4], offset: usize, want: usize) -> Option<&'a [u8]> {
        let table = self.table(tag)?;
        let n = want.min(table.length);
        if n == 0 {
            return Some(&[]);
        }
        self.read(table.offset + offset, n)
    }

    /// `usWinAscent` and `usWinDescent` from `OS/2`, or `None` where FreeType
    /// reports no usable `OS/2` table (missing, unreadable, or version 0xFFFF).
    fn os2(&self) -> Option<Os2> {
        let table = self.table(TAG_OS2)?;
        let fixed = self.read(table.offset, 78)?;
        let version = be16(&fixed[0..2]);
        if version == 0xFFFF {
            return None;
        }
        // The fields of later versions are read as well, so a table too short
        // for its own version is unusable, as it is for FreeType.
        if version >= 1 {
            self.read(table.offset + 78, 8)?;
        }
        if version >= 2 {
            self.read(table.offset + 86, 10)?;
        }
        if version >= 5 {
            self.read(table.offset + 96, 4)?;
        }
        Some(Os2 {
            win_ascent: be16(&fixed[74..76]),
            win_descent: be16(&fixed[76..78]),
            fs_selection: be16(&fixed[62..64]),
        })
    }

    /// `ascender` and `descender` from `hhea`. Zero when the table is missing
    /// or unreadable, as FreeType's zeroed horizontal header is.
    fn hhea_extent(&self) -> (i16, i16) {
        let Some(table) = self.table(TAG_HHEA) else {
            return (0, 0);
        };
        match self.read(table.offset, 36) {
            Some(bytes) => (be16(&bytes[4..6]) as i16, be16(&bytes[6..8]) as i16),
            None => (0, 0),
        }
    }

    /// `unitsPerEm` from `head`, or `None` where FreeType refuses the font
    /// (the header is missing, unreadable, or outside 16..=16384).
    fn units_per_em(&self) -> Option<i64> {
        let table = self.table(TAG_HEAD)?;
        let header = self.read(table.offset, 54)?;
        let units = be16(&header[18..20]);
        if (16..=16384).contains(&units) {
            Some(i64::from(units))
        } else {
            None
        }
    }

    /// The `name` records FreeType keeps, in record order, with their strings.
    /// Empty when the table is missing or malformed (FreeType then reports no
    /// names).
    fn name_records(&self) -> Vec<NameRecord> {
        self.read_name_records().unwrap_or_default()
    }

    fn read_name_records(&self) -> Option<Vec<NameRecord>> {
        let table = self.table(TAG_NAME)?;
        let pos = table.offset;
        let header = self.read(pos, 6)?;
        let format = be16(&header[0..2]);
        let count = be16(&header[2..4]) as usize;
        let storage_offset = be16(&header[4..6]) as usize;
        let mut storage_start = pos + 6 + 12 * count;
        let storage_limit = pos + table.length;
        if storage_start > storage_limit {
            return None;
        }

        // Format 1 adds language tags, whose string lengths decide which
        // records with language ids of 0x8000 and up are kept.
        let mut lang_tag_lengths: Vec<u16> = Vec::new();
        if format == 1 {
            let count_bytes = self.read(storage_start, 2)?;
            let lang_count = be16(count_bytes) as usize;
            let tags_at = storage_start + 2;
            storage_start += 2 + 4 * lang_count;
            let tags = self.read(tags_at, 4 * lang_count)?;
            for tag in tags.as_chunks::<4>().0 {
                let length = be16(&tag[0..2]);
                let offset = be16(&tag[2..4]) as usize + pos + storage_offset;
                if offset < storage_start || offset + length as usize > storage_limit {
                    lang_tag_lengths.push(0);
                } else {
                    lang_tag_lengths.push(length);
                }
            }
        }

        let raw = self.read(pos + 6, 12 * count)?;
        let mut records = Vec::new();
        for entry in raw.as_chunks::<12>().0 {
            let platform_id = be16(&entry[0..2]);
            let encoding_id = be16(&entry[2..4]);
            let language_id = be16(&entry[4..6]);
            let name_id = be16(&entry[6..8]);
            let length = be16(&entry[8..10]) as usize;
            if length == 0 {
                continue;
            }
            let offset = be16(&entry[10..12]) as usize + pos + storage_offset;
            if offset < storage_start || offset + length > storage_limit {
                continue;
            }
            if format == 1 && language_id >= 0x8000 {
                let index = usize::from(language_id - 0x8000);
                if lang_tag_lengths.get(index).is_none_or(|len| *len == 0) {
                    continue;
                }
            }
            let string = self.read(offset, length).map(<[u8]>::to_vec);
            records.push(NameRecord {
                platform_id,
                encoding_id,
                language_id,
                name_id,
                string,
            });
        }
        Some(records)
    }
}

/// `decodeSfntName` in `font.cpp`, with the hosted encoding converter: UTF-16BE
/// for Unicode and Microsoft Unicode BMP names, UTF-32BE for Microsoft UCS-4,
/// the bytes unchanged otherwise, and also unchanged when the conversion fails.
fn decode_name(record: &NameRecord) -> Vec<u8> {
    let string = record.string.as_deref().unwrap_or(&[]);
    let converted = if (record.platform_id == PLATFORM_MICROSOFT
        && record.encoding_id == MS_ENCODING_UNICODE_BMP)
        || record.platform_id == PLATFORM_UNICODE
    {
        utf16be_to_utf8(string)
    } else if record.platform_id == PLATFORM_MICROSOFT && record.encoding_id == MS_ENCODING_UCS4 {
        utf32be_to_utf8(string)
    } else {
        None
    };
    converted.unwrap_or_else(|| string.to_vec())
}

/// Strict UTF-16BE to UTF-8: an odd length or an unpaired surrogate fails.
fn utf16be_to_utf8(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair));
    let mut text = String::with_capacity(bytes.len());
    for decoded in char::decode_utf16(units) {
        text.push(decoded.ok()?);
    }
    Some(text.into_bytes())
}

/// Strict UTF-32BE to UTF-8: a length that is not a multiple of four, or a
/// value that is not a scalar value, fails.
fn utf32be_to_utf8(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut text = String::with_capacity(bytes.len() / 4);
    for unit in bytes.as_chunks::<4>().0 {
        text.push(char::from_u32(be32(unit))?);
    }
    Some(text.into_bytes())
}

/// `load_VDMX`: the `ppem` of the `VDMX` entry whose yMax - yMin matches
/// `height`, or the last one below it, for device ratio 1:1. `0` when there is
/// no matching entry, or where the C++ would read garbage (a table too short
/// for its own header).
fn vdmx_ppem(sfnt: &Sfnt<'_>, height: i32) -> i32 {
    let Some(header) = sfnt
        .font_data(TAG_VDMX, 0, 6)
        .filter(|bytes| bytes.len() == 6)
    else {
        return 0;
    };
    let num_ratios = be16(&header[4..6]) as usize;

    let mut group_offset = None;
    for i in 0..num_ratios {
        let Some(ratio) = sfnt
            .font_data(TAG_VDMX, 6 + 4 * i, 4)
            .filter(|bytes| bytes.len() == 4)
        else {
            return 0;
        };
        let (char_set, x_ratio, y_start, y_end) = (ratio[0], ratio[1], ratio[2], ratio[3]);
        if char_set == 0 {
            continue;
        }
        // The device aspect ratio is 1:1 (`devXRatio`, `devYRatio`).
        let dev_x = 1u8;
        let dev_y = 1u8;
        if (x_ratio == 0 && y_start == 0 && y_end == 0)
            || (dev_x == x_ratio && dev_y >= y_start && dev_y <= y_end)
        {
            let Some(bytes) = sfnt
                .font_data(TAG_VDMX, 6 + num_ratios * 4 + i * 2, 2)
                .filter(|bytes| bytes.len() == 2)
            else {
                return 0;
            };
            group_offset = Some(be16(bytes) as usize);
            break;
        }
    }
    let Some(offset) = group_offset else {
        return 0;
    };

    let Some(group) = sfnt
        .font_data(TAG_VDMX, offset, 4)
        .filter(|bytes| bytes.len() == 4)
    else {
        return 0;
    };
    let records = be16(&group[0..2]) as usize;

    // `vTable` is zero-filled, so a short read leaves zero entries behind.
    let Some(read) = sfnt.font_data(TAG_VDMX, offset + 4, records * 6) else {
        return 0;
    };
    let mut entries = vec![[0u8; 6]; records];
    for (index, chunk) in read.chunks(6).enumerate().take(records) {
        entries[index][..chunk.len()].copy_from_slice(chunk);
    }

    let mut ppem = 0i32;
    let mut y_max_found = 0i16;
    let mut index = 0usize;
    while index < records {
        let entry = entries[index];
        let y_max = be16(&entry[2..4]) as i16;
        let y_min = be16(&entry[4..6]) as i16;
        ppem = i32::from(be16(&entry[0..2]));
        if i32::from(y_max) - i32::from(y_min) == height {
            y_max_found = y_max;
            break;
        }
        if i32::from(y_max) - i32::from(y_min) > height {
            if index == 0 {
                return 0;
            }
            index -= 1;
            let previous = entries[index];
            y_max_found = be16(&previous[2..4]) as i16;
            ppem = i32::from(be16(&previous[0..2]));
            break;
        }
        index += 1;
    }
    // `font->yMax` stays zero when no entry was taken: 'not found'.
    if y_max_found == 0 { 0 } else { ppem }
}

/// `calc_ppem_for_height` in `font.cpp`, after Wine. Positive heights scale the
/// em to the Windows line height (`usWinAscent + usWinDescent`, or the `hhea`
/// extent when that is zero); negative heights are the em itself.
///
/// The C++ dereferences a missing `OS/2` table here; this returns `0` instead.
fn calc_ppem_for_height(sfnt: &Sfnt<'_>, height: i32) -> i32 {
    let height = if height == 0 { 16 } else { height };
    if height > 0 {
        let Some(Os2 {
            win_ascent,
            win_descent,
            ..
        }) = sfnt.os2()
        else {
            return 0;
        };
        let Some(units_per_em) = sfnt.units_per_em() else {
            return 0;
        };
        // Some fonts store a signed descent in the unsigned field.
        let windescent = i64::from((win_descent as i16).unsigned_abs());
        let line = i64::from(win_ascent) + windescent;
        let units = if line == 0 {
            let (ascender, descender) = sfnt.hhea_extent();
            i64::from(ascender) - i64::from(descender)
        } else {
            line
        };
        let mut ppem = mul_div(units_per_em, i64::from(height), units) as i32;
        // If rounding ends up exceeding the height, take a smaller ppem.
        if ppem > 1 && mul_div(units, i64::from(ppem), units_per_em) > i64::from(height) {
            ppem -= 1;
        }
        if ppem > MAX_PPEM {
            ppem = 1;
        }
        ppem
    } else if height >= -MAX_PPEM {
        -height
    } else {
        1
    }
}

/// FreeType's `FT_MulDiv` (the 64-bit variant): `a * b / c` rounded half away
/// from zero, with the sign of the product. A zero `c` gives `0x7FFF_FFFF`
/// before the sign is applied.
fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    let negative = (a < 0) ^ (b < 0) ^ (c < 0);
    let (a, b, c) = (a.unsigned_abs(), b.unsigned_abs(), c.unsigned_abs());
    let magnitude = if c > 0 {
        ((u128::from(a) * u128::from(b) + u128::from(c / 2)) / u128::from(c)) as u64
    } else {
        0x7FFF_FFFF
    };
    let value = magnitude as i64;
    if negative { -value } else { value }
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_div_rounds_half_away_from_zero() {
        assert_eq!(mul_div(1, 1, 2), 1);
        assert_eq!(mul_div(1, 1, 3), 0);
        assert_eq!(mul_div(2048, 16, 2048), 16);
        assert_eq!(mul_div(-1, 1, 2), -1);
        assert_eq!(mul_div(1, -1, 2), -1);
        assert_eq!(mul_div(-1, -1, 2), 1);
        assert_eq!(mul_div(7, 3, -2), -11);
    }

    #[test]
    fn mul_div_with_a_zero_divisor_is_the_freetype_sentinel() {
        assert_eq!(mul_div(2048, 16, 0), 0x7FFF_FFFF);
        assert_eq!(mul_div(-2048, 16, 0), -0x7FFF_FFFF);
    }

    #[test]
    fn utf16_names_convert_strictly() {
        let name = "MS ゴシック 😀";
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(utf16be_to_utf8(&utf16).as_deref(), Some(name.as_bytes()));
        assert_eq!(utf16be_to_utf8(&[]).as_deref(), Some(&b""[..]));
        assert_eq!(utf16be_to_utf8(&[0, 0x41, 0]), None, "odd length");
        assert_eq!(utf16be_to_utf8(&[0xD8, 0x00]), None, "lone high surrogate");
        assert_eq!(utf16be_to_utf8(&[0xDC, 0x00]), None, "lone low surrogate");
    }

    #[test]
    fn utf32_names_convert_strictly() {
        let name = "ゴシック";
        let utf32: Vec<u8> = name
            .chars()
            .flat_map(|c| (c as u32).to_be_bytes())
            .collect();
        assert_eq!(utf32be_to_utf8(&utf32).as_deref(), Some(name.as_bytes()));
        assert_eq!(utf32be_to_utf8(&utf32[..5]), None, "truncated");
        assert_eq!(utf32be_to_utf8(&0xD800u32.to_be_bytes()), None, "surrogate");
        assert_eq!(
            utf32be_to_utf8(&0x11_0000u32.to_be_bytes()),
            None,
            "beyond Unicode"
        );
    }

    #[test]
    fn a_failed_conversion_keeps_the_raw_bytes() {
        let record = NameRecord {
            platform_id: PLATFORM_UNICODE,
            encoding_id: 3,
            language_id: 0,
            name_id: NAME_ID_FAMILY,
            string: Some(vec![0xD8, 0x00]),
        };
        assert_eq!(decode_name(&record), vec![0xD8, 0x00]);
        let mac = NameRecord {
            platform_id: 1,
            encoding_id: 0,
            language_id: 0,
            name_id: NAME_ID_FAMILY,
            string: Some(b"Caf\xe9".to_vec()),
        };
        assert_eq!(decode_name(&mac), b"Caf\xe9".to_vec());
    }

    #[test]
    fn bytes_that_are_not_an_sfnt_have_no_names_and_no_ppem() {
        assert_eq!(sfnt_names(b"not a font at all, certainly"), None);
        assert_eq!(sfnt_names(&[]), None);
        assert_eq!(windows_ppem(b"not a font at all, certainly", 16), 0);
        assert_eq!(windows_ppem(&[], 16), 0);
    }
}

/// Minimal SFNT images for the tests: only the tables the module reads, plus
/// the few that FreeType insists on for a scalable face (`maxp`, `loca`,
/// `glyf`, `hmtx`). Every value is spelled out, so an expectation can be
/// worked out by hand.
#[cfg(test)]
pub(crate) mod images {
    /// A `name` record: platform, encoding, language, name id, and the string.
    pub(crate) struct Rec {
        pub platform: u16,
        pub encoding: u16,
        pub language: u16,
        pub name_id: u16,
        pub string: Vec<u8>,
    }

    /// Stores tables under a sfnt header (TrueType) and a sorted directory.
    pub(crate) fn sfnt(tables: Vec<(&'static [u8; 4], Vec<u8>)>) -> Vec<u8> {
        sfnt_format(0x0001_0000, tables)
    }

    /// Stores tables under a sfnt header with the given version tag.
    pub(crate) fn sfnt_format(
        format: u32,
        mut tables: Vec<(&'static [u8; 4], Vec<u8>)>,
    ) -> Vec<u8> {
        tables.sort_by_key(|(tag, _)| **tag);
        let count = tables.len() as u16;
        let mut out = Vec::new();
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&[0u8; 6]);
        let mut offset = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in &tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&(offset as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            offset = 12 + 16 * tables.len() + body.len();
        }
        out.extend_from_slice(&body);
        out
    }

    /// `head` with the given units per em, and short `loca` offsets.
    pub(crate) fn head(units_per_em: u16) -> Vec<u8> {
        let mut t = vec![0u8; 54];
        t[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        t[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        t[18..20].copy_from_slice(&units_per_em.to_be_bytes());
        t
    }

    /// `hhea` with the given ascender and descender, one horizontal metric.
    pub(crate) fn hhea(ascender: i16, descender: i16) -> Vec<u8> {
        let mut t = vec![0u8; 36];
        t[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        t[4..6].copy_from_slice(&ascender.to_be_bytes());
        t[6..8].copy_from_slice(&descender.to_be_bytes());
        t[34..36].copy_from_slice(&1u16.to_be_bytes());
        t
    }

    /// `OS/2` with a `fsSelection` value (bit 8 is the WWS flag).
    pub(crate) fn os2_fs(
        version: u16,
        win_ascent: u16,
        win_descent: u16,
        fs_selection: u16,
    ) -> Vec<u8> {
        let mut t = os2(version, win_ascent, win_descent);
        t[62..64].copy_from_slice(&fs_selection.to_be_bytes());
        t
    }

    /// `OS/2` of the given version (0 or 4), with the Windows metrics as
    /// stored: the descent is a raw u16, so a signed value is passed as `as u16`.
    pub(crate) fn os2(version: u16, win_ascent: u16, win_descent: u16) -> Vec<u8> {
        let len = if version == 0 { 78 } else { 96 };
        let mut t = vec![0u8; len];
        t[0..2].copy_from_slice(&version.to_be_bytes());
        t[74..76].copy_from_slice(&win_ascent.to_be_bytes());
        t[76..78].copy_from_slice(&win_descent.to_be_bytes());
        t
    }

    pub(crate) fn maxp() -> Vec<u8> {
        let mut t = vec![0u8; 6];
        t[0..4].copy_from_slice(&0x0000_5000u32.to_be_bytes());
        t[4..6].copy_from_slice(&1u16.to_be_bytes());
        t
    }

    /// One glyph, empty, in short `loca` format.
    pub(crate) fn loca() -> Vec<u8> {
        vec![0u8; 4]
    }

    pub(crate) fn hmtx() -> Vec<u8> {
        vec![0u8; 4]
    }

    /// A `name` table, format 0, or format 1 when `lang_tags` is given (the
    /// tags are UTF-16BE strings, as the spec stores them).
    pub(crate) fn name(records: &[Rec], lang_tags: Option<&[Vec<u8>]>) -> Vec<u8> {
        let tags = lang_tags.unwrap_or(&[]);
        let format: u16 = if lang_tags.is_some() { 1 } else { 0 };
        let mut storage = Vec::new();
        let mut add = |data: &[u8]| -> u16 {
            let at = storage.len() as u16;
            storage.extend_from_slice(data);
            at
        };
        let tag_entries: Vec<(u16, u16)> = tags
            .iter()
            .map(|tag| (tag.len() as u16, add(tag)))
            .collect();
        let mut recs = Vec::new();
        for r in records {
            let at = add(&r.string);
            recs.extend_from_slice(&r.platform.to_be_bytes());
            recs.extend_from_slice(&r.encoding.to_be_bytes());
            recs.extend_from_slice(&r.language.to_be_bytes());
            recs.extend_from_slice(&r.name_id.to_be_bytes());
            recs.extend_from_slice(&(r.string.len() as u16).to_be_bytes());
            recs.extend_from_slice(&at.to_be_bytes());
        }
        let mut lang = Vec::new();
        if format == 1 {
            lang.extend_from_slice(&(tags.len() as u16).to_be_bytes());
            for (len, at) in &tag_entries {
                lang.extend_from_slice(&len.to_be_bytes());
                lang.extend_from_slice(&at.to_be_bytes());
            }
        }
        let storage_offset = (6 + recs.len() + lang.len()) as u16;
        let mut out = Vec::new();
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(records.len() as u16).to_be_bytes());
        out.extend_from_slice(&storage_offset.to_be_bytes());
        out.extend_from_slice(&recs);
        out.extend_from_slice(&lang);
        out.extend_from_slice(&storage);
        out
    }

    /// A `VDMX` table: `ratios` are (charset, x, y start, y end, group index);
    /// `groups` are lists of (ppem, yMax, yMin).
    pub(crate) fn vdmx(
        ratios: &[(u8, u8, u8, u8, usize)],
        groups: &[Vec<(u16, i16, i16)>],
    ) -> Vec<u8> {
        let n = ratios.len();
        let header = 6 + 4 * n + 2 * n;
        let mut body = Vec::new();
        let mut starts = Vec::new();
        for group in groups {
            starts.push(header + body.len());
            body.extend_from_slice(&(group.len() as u16).to_be_bytes());
            body.extend_from_slice(&[1, 255]);
            for (ppem, y_max, y_min) in group {
                body.extend_from_slice(&ppem.to_be_bytes());
                body.extend_from_slice(&y_max.to_be_bytes());
                body.extend_from_slice(&y_min.to_be_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&(groups.len() as u16).to_be_bytes());
        out.extend_from_slice(&(n as u16).to_be_bytes());
        for (charset, x, y0, y1, _) in ratios {
            out.extend_from_slice(&[*charset, *x, *y0, *y1]);
        }
        for (_, _, _, _, group) in ratios {
            out.extend_from_slice(&(starts[*group] as u16).to_be_bytes());
        }
        out.extend_from_slice(&body);
        out
    }

    /// A `name` table with one English family record.
    pub(crate) fn rec_name_table(family: &str) -> Vec<u8> {
        let utf16: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        name(
            &[Rec {
                platform: 3,
                encoding: 1,
                language: 0x409,
                name_id: 1,
                string: utf16,
            }],
            None,
        )
    }

    /// A complete font with the tables the tests need.
    pub(crate) fn font(
        upem: u16,
        os2: Vec<u8>,
        hhea: Vec<u8>,
        extra: Vec<(&'static [u8; 4], Vec<u8>)>,
    ) -> Vec<u8> {
        let mut tables: Vec<(&'static [u8; 4], Vec<u8>)> = vec![
            (b"OS/2", os2),
            (b"glyf", Vec::new()),
            (b"head", head(upem)),
            (b"hhea", hhea),
            (b"hmtx", hmtx()),
            (b"loca", loca()),
            (b"maxp", maxp()),
        ];
        tables.extend(extra);
        sfnt(tables)
    }
}

#[cfg(test)]
mod image_tests {
    use super::images::{Rec, font, hhea, name, os2, os2_fs, vdmx};
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    fn rec(platform: u16, encoding: u16, language: u16, name_id: u16, string: Vec<u8>) -> Rec {
        Rec {
            platform,
            encoding,
            language,
            name_id,
            string,
        }
    }

    /// Fonts with known VDMX, OS/2 and name contents.
    pub(super) fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
        // Entries (ppem, yMax, yMin); the span yMax - yMin is the height.
        let g0 = vec![(10, 7, -3)];
        let g1 = vec![(12, 9, -3), (16, 12, -4), (20, 15, -5)];
        let vdmx_ratios = vdmx(
            &[(0, 0, 0, 0, 0), (1, 2, 1, 1, 0), (1, 1, 0, 2, 1)],
            &[g0, g1.clone()],
        );
        let vdmx_none = vdmx(&[(1, 2, 2, 2, 0)], std::slice::from_ref(&g1));
        let vdmx_ymax_zero = vdmx(&[(1, 1, 1, 1, 0)], &[vec![(12, 0, -3), (16, 12, -4)]]);
        let vdmx_wild = vdmx(&[(1, 0, 0, 0, 0)], &[g1]);
        let family_names = || {
            name(
                &[
                    rec(3, 1, 0x409, 1, utf16("Fam One")),
                    rec(3, 1, 0x409, 2, utf16("Sty One")),
                    rec(3, 1, 0x409, 16, utf16("Typo Fam")),
                    rec(3, 1, 0x409, 17, utf16("Typo Sty")),
                    rec(3, 1, 0x409, 21, utf16("Wws Fam")),
                    rec(3, 1, 0x409, 22, utf16("Wws Sty")),
                ],
                None,
            )
        };
        let lang_names = name(
            &[
                rec(3, 1, 0x8000, 1, utf16("Fr")),
                rec(3, 1, 0x8001, 1, utf16("Out")),
                rec(3, 1, 0x8000, 2, utf16("Sub fr")),
                rec(3, 1, 0x409, 2, utf16("Regular")),
            ],
            Some(&[utf16("fr-FR")]),
        );
        let names = name(
            &[
                rec(3, 1, 0x409, 1, utf16("Alpha")),
                rec(3, 1, 0x409, 1, utf16("Beta")),
                rec(3, 1, 0x409, 2, utf16("Regular")),
                rec(3, 1, 0x407, 1, utf16("Alpha DE")),
                rec(0, 3, 0, 1, utf16("Uni")),
                rec(1, 0, 0, 1, b"Mac\x8e".to_vec()),
                rec(3, 1, 0x409, 1, Vec::new()),
                rec(3, 1, 0x40C, 1, vec![0, 0x41, 0]),
                rec(
                    3,
                    10,
                    0x409,
                    2,
                    "Ucs"
                        .chars()
                        .flat_map(|c| (c as u32).to_be_bytes())
                        .collect(),
                ),
            ],
            None,
        );
        vec![
            (
                "vdmx_ratios",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"VDMX", vdmx_ratios)],
                ),
            ),
            (
                "vdmx_none",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"VDMX", vdmx_none)],
                ),
            ),
            (
                "vdmx_ymax_zero",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"VDMX", vdmx_ymax_zero)],
                ),
            ),
            (
                "vdmx_wild",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"VDMX", vdmx_wild)],
                ),
            ),
            (
                "windescent_signed",
                font(2048, os2(4, 1854, 0xFE00), hhea(1854, -434), vec![]),
            ),
            (
                "zero_line_hhea",
                font(2048, os2(4, 0, 0), hhea(1800, -400), vec![]),
            ),
            (
                "zero_line_hhea_negative",
                font(2048, os2(0, 0, 0), hhea(-200, 300), vec![]),
            ),
            (
                "names",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"name", names)],
                ),
            ),
            (
                "family_wws",
                font(
                    2048,
                    os2_fs(4, 1854, 434, 256),
                    hhea(1854, -434),
                    vec![(b"name", family_names())],
                ),
            ),
            (
                "family_no_wws",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"name", family_names())],
                ),
            ),
            (
                "family_wws_no_typographic",
                font(
                    2048,
                    os2_fs(4, 1854, 434, 256),
                    hhea(1854, -434),
                    vec![(
                        b"name",
                        name(
                            &[
                                rec(3, 1, 0x409, 1, utf16("Fam One")),
                                rec(3, 1, 0x409, 2, utf16("Sty One")),
                                rec(3, 1, 0x409, 21, utf16("Wws Fam")),
                            ],
                            None,
                        ),
                    )],
                ),
            ),
            (
                "family_mac_and_nonenglish_windows",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(
                        b"name",
                        name(
                            &[
                                rec(3, 1, 0x407, 1, utf16("Deutsch")),
                                rec(1, 0, 0, 1, b"English".to_vec()),
                                rec(1, 0, 0, 2, b"Sub Mac\x8e".to_vec()),
                            ],
                            None,
                        ),
                    )],
                ),
            ),
            (
                "family_missing",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(
                        b"name",
                        name(&[rec(3, 1, 0x409, 2, utf16("Regular"))], None),
                    )],
                ),
            ),
            (
                "names_lang",
                font(
                    2048,
                    os2(4, 1854, 434),
                    hhea(1854, -434),
                    vec![(b"name", lang_names)],
                ),
            ),
        ]
    }

    fn fixture(name: &str) -> Vec<u8> {
        fixtures()
            .into_iter()
            .find(|(seen, _)| *seen == name)
            .map(|(_, bytes)| bytes)
            .expect("known fixture")
    }

    fn ppems(name: &str, heights: &[i32]) -> Vec<i32> {
        let font = fixture(name);
        heights.iter().map(|h| windows_ppem(&font, *h)).collect()
    }

    fn entry(key: u32, family: &str, subfamily: &str) -> NameEntry {
        NameEntry {
            key,
            family: family.as_bytes().to_vec(),
            subfamily: subfamily.as_bytes().to_vec(),
        }
    }

    #[test]
    fn vdmx_entries_are_taken_for_matching_or_smaller_heights() {
        // The ratio group with charset 1 and y range 0..=2 (index 1) is the
        // one used; the charset 0 entry is skipped. Heights between two
        // entries take the smaller one; a height below the first entry falls
        // back to the calculation (11 -> 10 from 2048 * 11 / 2288).
        assert_eq!(
            ppems("vdmx_ratios", &[11, 12, 13, 16, 0, -16]),
            [10, 12, 12, 16, 14, 16]
        );
    }

    #[test]
    fn a_missing_ratio_falls_back_to_the_calculation() {
        assert_eq!(ppems("vdmx_none", &[12, 16]), [11, 14]);
    }

    #[test]
    fn a_zero_ymax_entry_is_not_found() {
        // The entry for height 3 has yMax 0, which font.cpp treats as not found.
        assert_eq!(ppems("vdmx_ymax_zero", &[3, 16]), [3, 16]);
    }

    #[test]
    fn a_wildcard_ratio_takes_the_first_group() {
        assert_eq!(ppems("vdmx_wild", &[12, 13, 16]), [12, 12, 16]);
    }

    #[test]
    fn the_windows_descent_is_its_absolute_value() {
        // usWinDescent 0xFE00 is -512: the line is 1854 + 512 = 2366 units,
        // so 16 px gives 2048 * 16 / 2366 = 13.85, rounded to 14. Read as an
        // unsigned value the line would be far taller and the result 0.
        assert_eq!(ppems("windescent_signed", &[16, 11]), [14, 9]);
    }

    #[test]
    fn a_zero_line_takes_the_hhea_extent() {
        // 1800 + 400 = 2200 units: 2048 * 16 / 2200 = 14.9 rounds to 15, and
        // 2200 * 15 / 2048 = 16.1 rounds to 16, which does not exceed 16.
        assert_eq!(ppems("zero_line_hhea", &[16]), [15]);
    }

    #[test]
    fn a_negative_hhea_extent_gives_a_negative_ppem() {
        // Ascender -200 and descender 300: a span of -500 units. The result is
        // returned as is; the caller clamps it.
        assert_eq!(ppems("zero_line_hhea_negative", &[16, 1]), [-66, -4]);
    }

    #[test]
    fn negative_heights_are_the_em_size_and_out_of_range_ones_are_one() {
        let font = fixture("vdmx_none");
        assert_eq!(windows_ppem(&font, -16), 16);
        assert_eq!(windows_ppem(&font, -65535), 65535);
        assert_eq!(windows_ppem(&font, -65536), 1);
        assert_eq!(windows_ppem(&font, i32::MIN), 1);
    }

    /// The entries sorted by key, since the order the API returns is unspecified.
    fn sorted(mut names: Vec<NameEntry>) -> Vec<NameEntry> {
        names.sort_by_key(|entry| entry.key);
        names
    }

    #[test]
    fn names_group_by_key_with_the_last_record_winning() {
        let names = sorted(sfnt_names(&fixture("names")).expect("an sfnt"));
        assert_eq!(
            names,
            vec![
                entry(0, "Uni", ""),
                NameEntry {
                    key: 65536,
                    family: b"Mac\x8e".to_vec(),
                    subfamily: Vec::new(),
                },
                entry(197639, "Alpha DE", ""),
                entry(197641, "Beta", "Ucs"),
                NameEntry {
                    key: 197644,
                    family: vec![0, 0x41, 0],
                    subfamily: Vec::new(),
                },
            ]
        );
    }

    #[test]
    fn language_tag_records_are_kept_only_for_valid_tags() {
        let names = sorted(sfnt_names(&fixture("names_lang")).expect("an sfnt"));
        // Language 0x8000 is tag 0 ("fr-FR"); 0x8001 has no tag and is dropped.
        assert_eq!(
            names,
            vec![entry(197641, "", "Regular"), entry(229376, "Fr", "Sub fr"),]
        );
    }

    #[test]
    fn a_font_with_no_name_records_has_no_entries() {
        let font = fixture("vdmx_none");
        assert_eq!(sfnt_names(&font), Some(Vec::new()));
    }

    fn family_style_of(name: &str) -> (String, String) {
        let (family, style) = family_style(&fixture(name)).expect("a font FreeType opens");
        (
            String::from_utf8(family).expect("ASCII"),
            String::from_utf8(style).expect("ASCII"),
        )
    }

    fn pair(family: &str, style: &str) -> (String, String) {
        (family.to_owned(), style.to_owned())
    }

    #[test]
    fn a_wws_face_prefers_the_typographic_names() {
        // fsSelection bit 8 set: 16 and 17, then 1 and 2.
        assert_eq!(family_style_of("family_wws"), pair("Typo Fam", "Typo Sty"));
    }

    #[test]
    fn other_faces_prefer_the_wws_names() {
        // 21 and 22 come first; 16 and 17 are the next choice.
        assert_eq!(family_style_of("family_no_wws"), pair("Wws Fam", "Wws Sty"));
    }

    #[test]
    fn a_wws_face_without_typographic_names_falls_back_to_the_font_names() {
        assert_eq!(
            family_style_of("family_wws_no_typographic"),
            pair("Fam One", "Sty One")
        );
    }

    #[test]
    fn an_english_mac_name_beats_a_non_english_windows_one() {
        // Mac English is used because the Windows name is not English. The
        // Mac Roman byte 0x8E is not ASCII and becomes '?'.
        assert_eq!(
            family_style_of("family_mac_and_nonenglish_windows"),
            pair("English", "Sub Mac?")
        );
    }

    #[test]
    fn a_missing_family_is_empty_and_the_style_is_kept() {
        // FreeType's NULL family; the engine's wrapper gives an empty string.
        assert_eq!(family_style_of("family_missing"), pair("", "Regular"));
    }

    #[test]
    fn a_font_freetype_refuses_has_no_family_style() {
        // No hmtx: sfnt_load_face fails with Hmtx_Table_Missing.
        let font = images::sfnt(vec![
            (b"OS/2", images::os2(4, 1854, 434)),
            (b"glyf", Vec::new()),
            (b"head", images::head(2048)),
            (b"hhea", hhea(1854, -434)),
            (b"loca", images::loca()),
            (b"maxp", images::maxp()),
        ]);
        assert_eq!(family_style(&font), None);
        assert_eq!(sfnt_names(&font).map(|names| names.len()), Some(0));
    }

    #[test]
    #[ignore = "writes the fixtures for tests/reference/compare.sh"]
    fn dump_fixtures() {
        let dir = std::env::var("SFNT_DUMP_DIR").expect("set SFNT_DUMP_DIR");
        for (name, bytes) in fixtures() {
            std::fs::write(format!("{dir}/{name}.ttf"), bytes).expect("writable dir");
        }
    }
}
