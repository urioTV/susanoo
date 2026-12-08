//! Comma-separated tables for the engine (the old host ABI).
//!
//! `System.parse_csv` read its tables with the vendored `rapidcsv`; the
//! parsing lives here, and the engine keeps the Ruby array it builds.
//!
//! The rules are `rapidcsv`'s with the options the engine passed
//! (`LabelParams(-1, -1)`, `SeparatorParams(',', false, true, true, true)`):
//! `"` quotes a field, no cell is trimmed, a quoted field runs over line
//! breaks, `""` inside quotes is one quote, a leading UTF-8 BOM is skipped and
//! a trailing line break adds no row. A quote only opens a quoted field when
//! it is the first character of the cell; anywhere else it is literal. The
//! table is as wide as its first row, and the engine read exactly that many
//! cells per row: a row shorter than the first one is a malformed table, and
//! the cells past the first row's width are dropped.

use std::ffi::{CString, c_char, c_int, c_void};

/// The quote character the engine's tables use.
const QUOTE: u8 = b'"';
/// The column separator the engine's tables use.
const SEPARATOR: u8 = b',';
/// The byte order mark `rapidcsv` skipped at the start of a document.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// The C layout of `MkxpzCsvTable` in the old host ABI.
#[repr(C)]
pub struct CsvTable {
    pub rows: i32,
    pub cols: i32,
    pub offsets: *const u32,
    pub lengths: *const u32,
    pub cells: *const c_char,
}

/// A string handed to the engine, freed through [`free_string`].
fn into_c(text: String) -> *mut c_char {
    match CString::new(text) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Sets the failure's reason, when the caller wants one.
///
/// # Safety
/// `error` is either NULL or points at a slot the caller reads after a
/// failure.
unsafe fn set_error(error: *mut *mut c_char, reason: String) {
    if !error.is_null() {
        // SAFETY: the caller passes a writable slot, untouched on success.
        unsafe { *error = into_c(reason) };
    }
}

/// A parsed table, the three arrays the engine holds pointers to.
struct Owned {
    rows: i32,
    cols: i32,
    offsets: Box<[u32]>,
    lengths: Box<[u32]>,
    cells: Box<[u8]>,
}

impl Owned {
    /// Hands the arrays to the engine and leaks them until [`free`].
    fn into_abi(self) -> CsvTable {
        let table = CsvTable {
            rows: self.rows,
            cols: self.cols,
            offsets: self.offsets.as_ptr(),
            lengths: self.lengths.as_ptr(),
            cells: self.cells.as_ptr().cast::<c_char>(),
        };
        // free() rebuilds the boxes from these pointers.
        std::mem::forget(self.offsets);
        std::mem::forget(self.lengths);
        std::mem::forget(self.cells);
        table
    }
}

/// Rebuilds and drops one of the arrays [`Owned::into_abi`] leaked.
///
/// # Safety
/// `pointer` and `length` name an array leaked by [`Owned::into_abi`], and
/// that array is not dropped twice.
unsafe fn drop_array<T>(pointer: *const T, length: usize) {
    // An empty boxed slice allocated nothing, so there is nothing to rebuild.
    if length > 0 && !pointer.is_null() {
        // SAFETY: the caller passes back an allocation from Owned::into_abi.
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                pointer.cast_mut(),
                length,
            )));
        }
    }
}

/// Removes one pair of surrounding quotes and halves the quotes inside, as
/// `rapidcsv::Document::Unquote` did.
fn unquote(cell: &[u8]) -> Vec<u8> {
    let quoted = cell.len() >= 2 && cell[0] == QUOTE && cell[cell.len() - 1] == QUOTE;
    if !quoted {
        return cell.to_vec();
    }
    let inner = &cell[1..cell.len() - 1];
    let mut out = Vec::with_capacity(inner.len());
    let mut index = 0;
    while index < inner.len() {
        out.push(inner[index]);
        // `""` inside quotes is one quote; the scan is left to right and
        // does not overlap, as rapidcsv's replace did.
        index += if inner[index] == QUOTE && inner[index + 1..].first() == Some(&QUOTE) {
            2
        } else {
            1
        };
    }
    out
}

/// Splits `text` into rows of cells, as `rapidcsv`'s parse loop did.
fn rows_of(text: &[u8]) -> Vec<Vec<Vec<u8>>> {
    let text = text.strip_prefix(&BOM[..]).unwrap_or(text);
    let mut data: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut row: Vec<Vec<u8>> = Vec::new();
    let mut cell: Vec<u8> = Vec::new();
    let mut quoted = false;
    for &byte in text {
        match byte {
            QUOTE => {
                // A quote toggles quoting only at the start of a cell: with
                // no trimming, a quote after other text is just a character.
                if cell.is_empty() || cell[0] == QUOTE {
                    quoted = !quoted;
                }
                cell.push(byte);
            }
            SEPARATOR => {
                if quoted {
                    cell.push(byte);
                } else {
                    row.push(unquote(&cell));
                    cell.clear();
                }
            }
            b'\r' => {
                // A line break inside quotes is text; outside quotes the
                // reader dropped it, so CRLF reads as LF (and a lone CR does
                // not end a row at all).
                if quoted {
                    cell.push(byte);
                }
            }
            b'\n' => {
                if quoted {
                    cell.push(byte);
                } else {
                    row.push(unquote(&cell));
                    data.push(std::mem::take(&mut row));
                    cell.clear();
                    quoted = false;
                }
            }
            _ => cell.push(byte),
        }
    }
    // A last row without a line break; a trailing line break added none.
    if !(row.is_empty() && cell.is_empty()) {
        row.push(unquote(&cell));
        data.push(row);
    }
    data
}

/// Lays a parsed text out as the rectangular table the engine reads.
fn table_of(text: &[u8]) -> Result<Owned, String> {
    let data = rows_of(text);
    let cols = data.first().map_or(0, Vec::len);
    // The engine asked for exactly this many cells in every row, and the
    // reader refused a row that did not have them.
    if let Some((index, row)) = data.iter().enumerate().find(|(_, row)| row.len() < cols) {
        return Err(format!(
            "row {} has {} column(s), the first row has {}",
            index + 1,
            row.len(),
            cols
        ));
    }
    let rows = i32::try_from(data.len()).map_err(|_| "the table has too many rows".to_string())?;
    let count = rows as usize * cols;
    let mut offsets: Vec<u32> = Vec::with_capacity(count);
    let mut lengths: Vec<u32> = Vec::with_capacity(count);
    let mut cells: Vec<u8> = Vec::new();
    for row in &data {
        for cell in row.iter().take(cols) {
            let end = cells.len().saturating_add(cell.len());
            if end > u32::MAX as usize {
                return Err("the table is too large".to_string());
            }
            offsets.push(cells.len() as u32);
            lengths.push(cell.len() as u32);
            cells.extend_from_slice(cell);
        }
    }
    Ok(Owned {
        rows,
        cols: i32::try_from(cols).map_err(|_| "the table is too wide".to_string())?,
        offsets: offsets.into_boxed_slice(),
        lengths: lengths.into_boxed_slice(),
        cells: cells.into_boxed_slice(),
    })
}

/// # Safety
/// `text` is `size` readable bytes (or NULL with a size of 0), `table` is
/// writable, and `error` is NULL or writable. On success the table's arrays
/// stay alive until [`free`].
unsafe extern "C" fn parse(
    _user: *mut c_void,
    text: *const c_char,
    size: usize,
    table: *mut CsvTable,
    error: *mut *mut c_char,
) -> c_int {
    if table.is_null() {
        return 0;
    }
    if text.is_null() && size > 0 {
        // SAFETY: the caller passes a writable error slot.
        unsafe { set_error(error, "no text to parse".to_string()) };
        return 0;
    }
    // SAFETY: the caller promises size readable bytes.
    let bytes = if size == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(text.cast::<u8>(), size) }
    };
    match table_of(bytes) {
        Ok(owned) => {
            // SAFETY: the caller passes a writable table.
            unsafe { *table = owned.into_abi() };
            1
        }
        Err(reason) => {
            // SAFETY: the caller passes a writable error slot.
            unsafe { set_error(error, reason) };
            0
        }
    }
}

/// # Safety
/// `table` was filled by [`parse`] and is freed once.
unsafe extern "C" fn free(_user: *mut c_void, table: *mut CsvTable) {
    if table.is_null() {
        return;
    }
    let table = unsafe { &*table };
    let rows = table.rows.max(0) as usize;
    let cols = table.cols.max(0) as usize;
    let count = rows * cols;
    // The offsets are cumulative, so the last cell ends the buffer.
    let cells = if count > 0 {
        // SAFETY: parse allocated offsets and lengths with this length.
        unsafe { *table.offsets.add(count - 1) as usize + *table.lengths.add(count - 1) as usize }
    } else {
        0
    };
    // SAFETY: all three arrays come from Owned::into_abi and are dropped once.
    unsafe {
        drop_array(table.offsets, count);
        drop_array(table.lengths, count);
        drop_array(table.cells, cells);
    }
}

/// # Safety
/// `text` is either NULL or a string from [`into_c`], freed once.
unsafe extern "C" fn free_string(_user: *mut c_void, text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller promises a string from this module.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// The engine's view of this table.
pub const HOST_CSV: HostCsv = HostCsv {
    parse,
    free,
    free_string,
    user: std::ptr::null_mut(),
};

pub use abi::HostCsv;

mod abi {
    use std::ffi::{c_char, c_int, c_void};

    use super::CsvTable;

    /// The C layout of `MkxpzHostCsv` in the old host ABI.
    #[repr(C)]
    pub struct HostCsv {
        pub parse: unsafe extern "C" fn(
            *mut c_void,
            *const c_char,
            usize,
            *mut CsvTable,
            *mut *mut c_char,
        ) -> c_int,
        pub free: unsafe extern "C" fn(*mut c_void, *mut CsvTable),
        pub free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
        pub user: *mut c_void,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;

    use super::*;

    /// The cells of a parsed text, read through the layout the engine reads.
    fn cells(text: &str) -> Result<Vec<Vec<String>>, String> {
        let table = table_of(text.as_bytes())?;
        read(&table)
    }

    /// Reads a table the way `parseCsvToRuby` does.
    fn read(table: &Owned) -> Result<Vec<Vec<String>>, String> {
        let cols = table.cols as usize;
        let mut out = Vec::with_capacity(table.rows as usize);
        for row in 0..table.rows as usize {
            let mut cells = Vec::with_capacity(cols);
            for col in 0..cols {
                let at = row * cols + col;
                let start = table.offsets[at] as usize;
                let end = start + table.lengths[at] as usize;
                match std::str::from_utf8(&table.cells[start..end]) {
                    Ok(cell) => cells.push(cell.to_string()),
                    Err(_) => return Err("the table is not UTF-8".to_string()),
                }
            }
            out.push(cells);
        }
        Ok(out)
    }

    /// A table written out as rows of cells, for readable assertions.
    fn grid(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| row.iter().map(|cell| (*cell).to_string()).collect())
            .collect()
    }

    #[test]
    fn a_plain_table_keeps_its_shape() {
        assert_eq!(
            cells("name,id\nPotion,1\n").unwrap(),
            grid(&[&["name", "id"], &["Potion", "1"]])
        );
    }

    #[test]
    fn a_trailing_line_break_adds_no_row() {
        assert_eq!(cells("a,b\n").unwrap(), grid(&[&["a", "b"]]));
        assert_eq!(cells("a,b").unwrap(), grid(&[&["a", "b"]]));
        assert_eq!(
            cells("a,b\n\n").unwrap_err(),
            "row 2 has 1 column(s), the first row has 2"
        );
    }

    #[test]
    fn empty_fields_stay_empty_and_nothing_is_trimmed() {
        assert_eq!(
            cells("a,,c\n , b ,\n").unwrap(),
            grid(&[&["a", "", "c"], &[" ", " b ", ""]])
        );
    }

    #[test]
    fn quotes_group_commas_and_double_themselves() {
        assert_eq!(
            cells("\"a,b\",c\n\"he said \"\"hi\"\"\",d\n").unwrap(),
            grid(&[&["a,b", "c"], &["he said \"hi\"", "d"]])
        );
    }

    #[test]
    fn a_quoted_field_runs_over_line_breaks() {
        assert_eq!(
            cells("\"one\ntwo\",b\n").unwrap(),
            grid(&[&["one\ntwo", "b"]])
        );
        assert_eq!(
            cells("a,\"one\r\ntwo\"\r\n").unwrap(),
            grid(&[&["a", "one\r\ntwo"]])
        );
    }

    #[test]
    fn crlf_ends_rows_and_a_lone_cr_does_not() {
        assert_eq!(
            cells("a,b\r\n1,2\r\n").unwrap(),
            grid(&[&["a", "b"], &["1", "2"]])
        );
        // Outside quotes rapidcsv dropped the CR without ending the row.
        assert_eq!(cells("a,b\rc,d\r").unwrap(), grid(&[&["a", "bc", "d"]]));
    }

    #[test]
    fn a_row_wider_than_the_first_loses_its_extra_cells() {
        assert_eq!(
            cells("a,b\n1,2,3\n").unwrap(),
            grid(&[&["a", "b"], &["1", "2"]])
        );
    }

    #[test]
    fn a_row_narrower_than_the_first_is_a_malformed_table() {
        assert_eq!(
            cells("a,b,c\n1,2\n").unwrap_err(),
            "row 2 has 2 column(s), the first row has 3"
        );
        // A blank line is a row of one empty cell, and a narrow table.
        assert_eq!(
            cells("a,b\n1,2\n\n").unwrap_err(),
            "row 3 has 1 column(s), the first row has 2"
        );
    }

    #[test]
    fn only_quotes_make_a_quote() {
        assert_eq!(cells("\"\"\n").unwrap(), grid(&[&[""]]));
        assert_eq!(cells("\"\"\"\"\n").unwrap(), grid(&[&["\""]]));
        assert_eq!(cells("\"a\"\"\",b\n").unwrap(), grid(&[&["a\"", "b"]]));
        assert_eq!(cells("\",\",\",\"\n").unwrap(), grid(&[&[",", ","]]));
        // One lone quote is not a pair, so it stays.
        assert_eq!(cells("\"\n").unwrap(), grid(&[&["\"\n"]]));
        assert_eq!(cells("\"").unwrap(), grid(&[&["\""]]));
    }

    #[test]
    fn a_quote_that_does_not_open_the_cell_is_literal() {
        assert_eq!(cells("a\"b,c\n").unwrap(), grid(&[&["a\"b", "c"]]));
        assert_eq!(
            cells(" \"a,b\",c\n").unwrap(),
            grid(&[&[" \"a", "b\"", "c"]])
        );
    }

    #[test]
    fn an_empty_text_is_an_empty_table() {
        assert_eq!(cells("").unwrap(), grid(&[]));
        assert_eq!(cells("\n").unwrap(), grid(&[&[""]]));
    }

    #[test]
    fn a_byte_order_mark_is_skipped() {
        assert_eq!(
            cells("\u{feff}name,id\r\nPotion,1\r\n").unwrap(),
            grid(&[&["name", "id"], &["Potion", "1"]])
        );
    }

    #[test]
    fn an_unterminated_quote_keeps_reading_to_the_end() {
        assert_eq!(cells("\"a,b\nc,d\n").unwrap(), grid(&[&["\"a,b\nc,d\n"]]));
    }

    #[test]
    fn a_quoted_cell_that_ends_with_text_keeps_its_quotes() {
        assert_eq!(cells("\"ab\"cd,e\n").unwrap(), grid(&[&["\"ab\"cd", "e"]]));
        assert_eq!(cells("a\"b\"c,d\n").unwrap(), grid(&[&["a\"b\"c", "d"]]));
        assert_eq!(cells("\"a,b\"\n").unwrap(), grid(&[&["a,b"]]));
    }

    #[test]
    fn a_byte_of_the_host_is_a_byte_of_the_table() {
        // The ABI parses exactly the bytes it is given: the engine's helper
        // is what stops at a NUL byte, as the stringstream it replaced did.
        assert_eq!(cells("a\0b,c\n").unwrap(), grid(&[&["a\0b", "c"]]));
    }

    #[test]
    fn the_abi_fills_a_table_and_frees_it() {
        let text = CString::new("a,\"b,c\"\n1,2\n").unwrap();
        let mut table = CsvTable {
            rows: 0,
            cols: 0,
            offsets: std::ptr::null(),
            lengths: std::ptr::null(),
            cells: std::ptr::null(),
        };
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: a valid text, a writable table and error slot.
        let ok = unsafe {
            (HOST_CSV.parse)(
                std::ptr::null_mut(),
                text.as_ptr(),
                text.as_bytes().len(),
                &mut table,
                &mut error,
            )
        };
        assert_eq!(ok, 1);
        assert!(error.is_null());
        assert_eq!((table.rows, table.cols), (2, 2));
        // SAFETY: the table is filled and freed once.
        unsafe { (HOST_CSV.free)(std::ptr::null_mut(), &mut table) };
    }

    #[test]
    fn the_abi_reports_a_malformed_table() {
        let text = CString::new("a,b\n1\n").unwrap();
        let mut table = CsvTable {
            rows: 0,
            cols: 0,
            offsets: std::ptr::null(),
            lengths: std::ptr::null(),
            cells: std::ptr::null(),
        };
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: a valid text, a writable table and error slot.
        let ok = unsafe {
            (HOST_CSV.parse)(
                std::ptr::null_mut(),
                text.as_ptr(),
                text.as_bytes().len(),
                &mut table,
                &mut error,
            )
        };
        assert_eq!(ok, 0);
        assert!(!error.is_null());
        // SAFETY: parse returned an error string from into_c.
        let reason = unsafe { CStr::from_ptr(error) }
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(reason, "row 2 has 1 column(s), the first row has 2");
        // SAFETY: the string comes from this module and is freed once.
        unsafe { (HOST_CSV.free_string)(std::ptr::null_mut(), error) };
    }

    #[test]
    fn an_empty_table_frees_cleanly() {
        let mut table = CsvTable {
            rows: 0,
            cols: 0,
            offsets: std::ptr::null(),
            lengths: std::ptr::null(),
            cells: std::ptr::null(),
        };
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: a NULL text of size 0 is an empty table.
        let ok = unsafe {
            (HOST_CSV.parse)(
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                &mut table,
                &mut error,
            )
        };
        assert_eq!(ok, 1);
        assert_eq!((table.rows, table.cols), (0, 0));
        // SAFETY: the table is filled and freed once.
        unsafe { (HOST_CSV.free)(std::ptr::null_mut(), &mut table) };
    }
}
