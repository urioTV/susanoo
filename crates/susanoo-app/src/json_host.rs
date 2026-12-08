//! JSON5 values for the engine (the old host ABI).
//!
//! The engine's C++ used the vendored `json5pp` for its configuration
//! (`mkxp.json`, the host's own file, the user's file), for `System::CONFIG`
//! and for HTTPLite's JSON. Parsing, merging and writing live here; the
//! engine keeps its option list and its Ruby conversions.
//!
//! The rules follow the vendored `json5pp.hpp` it replaces, which was the
//! specification: its acceptance, its number and string rules, its output
//! (`stringify5(rule::space_indent<>)`: `%g` numbers, sorted keys, escapes),
//! its merge (`copyObject` in config.cpp). Deliberate differences:
//!   - `\x`, `\v` and `\0` escapes and `Infinity` / `-Infinity` are accepted,
//!     as JSON5 has them (json5pp rejected them);
//!   - nesting deeper than `MAX_DEPTH` is rejected (json5pp recursed until
//!     the stack ended).
//!
//! Values live in one arena behind a lock. A handle is an index plus one;
//! 0 is the null handle. An owned handle is a root with its subtree, and its
//! children are borrowed handles that stay valid while the root lives.
//! Strings are byte strings: `\uD83D` escapes are kept as the three-byte
//! encoding json5pp produced, not combined.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// JSON5 nesting limit: deeper input is rejected instead of exhausting the stack.
const MAX_DEPTH: usize = 512;

/// The end of input, as the stream reads report it.
const EOF: i32 = -1;

/// `MkxpzJsonValue` type numbering (the old host ABI).
const KIND_NULL: c_int = 0;
const KIND_BOOLEAN: c_int = 1;
const KIND_NUMBER: c_int = 2;
const KIND_STRING: c_int = 3;
const KIND_ARRAY: c_int = 4;
const KIND_OBJECT: c_int = 5;
const KIND_INTEGER: c_int = 6;

/// An object key: its bytes followed by a NUL, so `memberAt` can hand out a
/// C string. Ordering and equality use the bytes alone (as `std::string` does).
#[derive(Clone)]
struct Key(Box<[u8]>);

impl Key {
    fn new(bytes: &[u8]) -> Self {
        let mut stored = Vec::with_capacity(bytes.len() + 1);
        stored.extend_from_slice(bytes);
        stored.push(0);
        Self(stored.into_boxed_slice())
    }

    fn bytes(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.bytes().cmp(other.bytes())
    }
}

impl Borrow<[u8]> for Key {
    fn borrow(&self) -> &[u8] {
        self.bytes()
    }
}

/// A stored value; children are handles into the arena.
#[derive(Clone)]
enum Node {
    Null,
    Boolean(bool),
    Number(f64),
    Integer(i32),
    String(Vec<u8>),
    Array(Vec<u64>),
    Object(BTreeMap<Key, u64>),
}

/// A parsed value before it enters the arena.
#[derive(Debug)]
enum Tree {
    Null,
    Boolean(bool),
    Number(f64),
    Integer(i32),
    String(Vec<u8>),
    Array(Vec<Tree>),
    Object(BTreeMap<Key, Tree>),
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", String::from_utf8_lossy(self.bytes()))
    }
}

/// The arena. Slots are reused; a freed slot's index goes on `free`.
struct Store {
    slots: Vec<Option<Node>>,
    free: Vec<usize>,
}

static STORE: Mutex<Store> = Mutex::new(Store::new());

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    const fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    /// Live nodes, for tests and leak checks.
    #[cfg(test)]
    fn live(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }

    fn insert(&mut self, node: Node) -> u64 {
        let index = match self.free.pop() {
            Some(index) => {
                self.slots[index] = Some(node);
                index
            }
            None => {
                self.slots.push(Some(node));
                self.slots.len() - 1
            }
        };
        index as u64 + 1
    }

    fn node(&self, handle: u64) -> Option<&Node> {
        let index = usize::try_from(handle.checked_sub(1)?).ok()?;
        self.slots.get(index)?.as_ref()
    }

    fn node_mut(&mut self, handle: u64) -> Option<&mut Node> {
        let index = usize::try_from(handle.checked_sub(1)?).ok()?;
        self.slots.get_mut(index)?.as_mut()
    }

    fn kind(&self, handle: u64) -> c_int {
        match self.node(handle) {
            None | Some(Node::Null) => KIND_NULL,
            Some(Node::Boolean(_)) => KIND_BOOLEAN,
            Some(Node::Number(_)) => KIND_NUMBER,
            Some(Node::Integer(_)) => KIND_INTEGER,
            Some(Node::String(_)) => KIND_STRING,
            Some(Node::Array(_)) => KIND_ARRAY,
            Some(Node::Object(_)) => KIND_OBJECT,
        }
    }

    /// Removes a node and frees its slot, handing the node back.
    fn take(&mut self, handle: u64) -> Option<Node> {
        let index = usize::try_from(handle.checked_sub(1)?).ok()?;
        let node = self.slots.get_mut(index)?.take()?;
        self.free.push(index);
        Some(node)
    }

    /// Frees a value and everything below it. Iterative: no recursion on depth.
    fn release(&mut self, handle: u64) {
        let mut pending = vec![handle];
        while let Some(current) = pending.pop() {
            match self.take(current) {
                Some(Node::Array(items)) => pending.extend(items),
                Some(Node::Object(members)) => pending.extend(members.into_values()),
                _ => {}
            }
        }
    }

    /// A deep copy, as a new owned handle; 0 stays 0.
    fn duplicate(&mut self, handle: u64) -> u64 {
        let Some(node) = self.node(handle).cloned() else {
            return 0;
        };
        let copied = match node {
            Node::Array(items) => {
                Node::Array(items.into_iter().map(|item| self.duplicate(item)).collect())
            }
            Node::Object(members) => Node::Object(
                members
                    .into_iter()
                    .map(|(key, item)| (key, self.duplicate(item)))
                    .collect(),
            ),
            other => other,
        };
        self.insert(copied)
    }

    /// Moves a parsed tree into the arena.
    fn adopt(&mut self, tree: Tree) -> u64 {
        let node = match tree {
            Tree::Null => Node::Null,
            Tree::Boolean(value) => Node::Boolean(value),
            Tree::Number(value) => Node::Number(value),
            Tree::Integer(value) => Node::Integer(value),
            Tree::String(bytes) => Node::String(bytes),
            Tree::Array(items) => Node::Array(items.into_iter().map(|t| self.adopt(t)).collect()),
            Tree::Object(members) => Node::Object(
                members
                    .into_iter()
                    .map(|(key, t)| (key, self.adopt(t)))
                    .collect(),
            ),
        };
        self.insert(node)
    }

    /// Parses JSON5 text into an owned handle, or the reason it was refused.
    fn parse(&mut self, text: &[u8]) -> Result<u64, String> {
        let mut parser = Parser {
            src: text,
            pos: 0,
            eof: false,
            depth: 0,
        };
        let tree = parser.parse_document()?;
        Ok(self.adopt(tree))
    }

    /// The members of an object, or an array's elements, as handles.
    fn size(&self, handle: u64) -> usize {
        match self.node(handle) {
            Some(Node::Array(items)) => items.len(),
            Some(Node::Object(members)) => members.len(),
            _ => 0,
        }
    }

    /// Replaces the member `key` of object `object` with `value` (owned).
    fn set_member(&mut self, object: u64, key: &[u8], value: u64) {
        if !matches!(self.node(object), Some(Node::Object(_))) {
            self.release(value);
            return;
        }
        let previous = match self.node_mut(object) {
            Some(Node::Object(members)) => members.insert(Key::new(key), value),
            _ => None,
        };
        if let Some(previous) = previous {
            self.release(previous);
        }
    }

    /// A member of an object; with `insert`, a missing member is created as null.
    fn member(&mut self, object: u64, key: &[u8], insert: bool) -> u64 {
        let found = match self.node(object) {
            Some(Node::Object(members)) => members.get(key).copied(),
            _ => return 0,
        };
        match found {
            Some(child) => child,
            None if insert => {
                let child = self.insert(Node::Null);
                self.set_member(object, key, child);
                child
            }
            None => 0,
        }
    }

    /// The `index`th member of an object in key order: its value and its key
    /// (NUL-terminated, valid while the object lives).
    fn member_at(&self, object: u64, index: usize) -> Option<(u64, *const c_char)> {
        match self.node(object) {
            Some(Node::Object(members)) => members
                .iter()
                .nth(index)
                .map(|(key, child)| (*child, key.0.as_ptr().cast::<c_char>())),
            _ => None,
        }
    }

    fn element(&self, array: u64, index: usize) -> u64 {
        match self.node(array) {
            Some(Node::Array(items)) => items.get(index).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn set_element(&mut self, array: u64, index: usize, value: u64) {
        let previous = match self.node_mut(array) {
            Some(Node::Array(items)) if index < items.len() => {
                Some(std::mem::replace(&mut items[index], value))
            }
            _ => None,
        };
        match previous {
            Some(previous) => self.release(previous),
            None => self.release(value),
        }
    }

    fn push(&mut self, array: u64, value: u64) {
        match self.node_mut(array) {
            Some(Node::Array(items)) => items.push(value),
            _ => self.release(value),
        }
    }

    /// `copyObject` of config.cpp: every member of `src` replaces the member
    /// of `dest` with the same key when the types match (or the member of
    /// `dest` is null or missing). Members that are objects on both sides are
    /// left out, the engine merges those separately. Returns the rejected keys
    /// joined by ", ", or `None` when `src` or `dest` is not an object.
    fn merge(&mut self, dest: u64, src: u64) -> Option<Vec<u8>> {
        if self.kind(src) != KIND_OBJECT || self.kind(dest) != KIND_OBJECT {
            return None;
        }
        // A copy first: `src` may be `dest`, or inside it.
        let snapshot = self.duplicate(src);
        let members = match self.take(snapshot) {
            Some(Node::Object(members)) => members,
            _ => return None,
        };

        let mut rejected: Vec<Vec<u8>> = Vec::new();
        for (key, incoming) in members {
            let existing = self.member(dest, key.bytes(), false);
            let incoming_kind = self.kind(incoming);
            let existing_kind = self.kind(existing);

            if incoming_kind == KIND_OBJECT && existing_kind == KIND_OBJECT {
                self.release(incoming);
                continue;
            }
            let same_type = (incoming_kind == KIND_ARRAY && existing_kind == KIND_ARRAY)
                || (is_number_kind(incoming_kind) && is_number_kind(existing_kind))
                || (incoming_kind == KIND_STRING && existing_kind == KIND_STRING)
                || (incoming_kind == KIND_BOOLEAN && existing_kind == KIND_BOOLEAN);
            if same_type || existing_kind == KIND_NULL {
                self.set_member(dest, key.bytes(), incoming);
            } else {
                rejected.push(key.bytes().to_vec());
                self.release(incoming);
            }
        }
        Some(rejected.join(&b", "[..]))
    }

    /// The value as JSON5 text: `indent` spaces per level (tabs when negative,
    /// one line at 0), with the output of `stringify5(rule::space_indent<>)`.
    fn stringify(&self, handle: u64, indent: i32) -> Vec<u8> {
        let unit: Vec<u8> = if indent > 0 {
            vec![b' '; indent as usize]
        } else if indent < 0 {
            vec![b'\t'; indent.unsigned_abs() as usize]
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        self.write_value(handle, &unit, &[], &mut out);
        out
    }

    fn write_value(&self, handle: u64, unit: &[u8], indent: &[u8], out: &mut Vec<u8>) {
        match self.node(handle) {
            None | Some(Node::Null) => out.extend_from_slice(b"null"),
            Some(Node::Boolean(true)) => out.extend_from_slice(b"true"),
            Some(Node::Boolean(false)) => out.extend_from_slice(b"false"),
            Some(Node::Integer(value)) => out.extend_from_slice(value.to_string().as_bytes()),
            Some(Node::Number(value)) => {
                let text = if value.is_nan() {
                    "NaN".to_owned()
                } else if value.is_infinite() {
                    (if *value > 0.0 {
                        "infinity"
                    } else {
                        "-infinity"
                    })
                    .to_owned()
                } else {
                    format_g6(*value)
                };
                out.extend_from_slice(text.as_bytes());
            }
            Some(Node::String(bytes)) => write_string(bytes, out),
            Some(Node::Array(items)) => {
                if items.is_empty() {
                    out.extend_from_slice(b"[]");
                    return;
                }
                let pretty = !unit.is_empty();
                let inner = [indent, unit].concat();
                out.push(b'[');
                for (position, item) in items.iter().enumerate() {
                    if position > 0 {
                        out.push(b',');
                    }
                    if pretty {
                        out.push(b'\n');
                        out.extend_from_slice(&inner);
                    }
                    self.write_value(*item, unit, &inner, out);
                }
                if pretty {
                    out.push(b'\n');
                    out.extend_from_slice(indent);
                }
                out.push(b']');
            }
            Some(Node::Object(members)) => {
                if members.is_empty() {
                    out.extend_from_slice(b"{}");
                    return;
                }
                let pretty = !unit.is_empty();
                let inner = [indent, unit].concat();
                out.push(b'{');
                for (position, (key, item)) in members.iter().enumerate() {
                    if position > 0 {
                        out.push(b',');
                    }
                    if pretty {
                        out.push(b'\n');
                        out.extend_from_slice(&inner);
                    }
                    write_string(key.bytes(), out);
                    out.extend_from_slice(if pretty { &b": "[..] } else { &b":"[..] });
                    self.write_value(*item, unit, &inner, out);
                }
                if pretty {
                    out.push(b'\n');
                    out.extend_from_slice(indent);
                }
                out.push(b'}');
            }
        }
    }
}

fn is_number_kind(kind: c_int) -> bool {
    kind == KIND_NUMBER || kind == KIND_INTEGER
}

/// A JSON string: the escapes json5pp wrote; other bytes as they are.
fn write_string(bytes: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    for &byte in bytes {
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0c => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0..0x20 => {
                out.extend_from_slice(b"\\u00");
                out.push(HEX[usize::from(byte >> 4)]);
                out.push(HEX[usize::from(byte & 0xf)]);
            }
            other => out.push(other),
        }
    }
    out.push(b'"');
}

/// `ostream << double` with its default precision: C's `%.6g`.
fn format_g6(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let magnitude = value.abs();
    // The exponent after rounding to six significant digits decides the form.
    let scientific = format!("{magnitude:.5e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let body = if (-4..6).contains(&exponent) {
        let decimals = usize::try_from(5 - exponent).unwrap_or(0);
        trim_fraction(&format!("{:.*}", decimals, magnitude))
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{}e{sign}{:02}",
            trim_fraction(mantissa),
            exponent.unsigned_abs()
        )
    };
    if value.is_sign_negative() {
        format!("-{body}")
    } else {
        body
    }
}

/// Drops the zeros after a decimal point, and the point when nothing follows.
fn trim_fraction(text: &str) -> String {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text.to_owned()
    }
}

/// Text for a syntax error, as json5pp's `syntax_error` words it.
fn syntax_error(ch: i32, context: &str) -> String {
    if ch == EOF {
        return format!("JSON syntax error: unexpected EOS in {context}");
    }
    let shown = match u8::try_from(ch) {
        Ok(byte) if (0x20..0x7f).contains(&byte) => char::from(byte).to_string(),
        _ => format!("\\x{ch:02x}"),
    };
    format!("JSON syntax error: illegal character `{shown}' in {context}")
}

fn hex_value(ch: i32) -> i32 {
    match u8::try_from(ch) {
        Ok(byte @ b'0'..=b'9') => i32::from(byte - b'0'),
        Ok(byte @ b'A'..=b'F') => i32::from(byte - b'A') + 10,
        Ok(byte @ b'a'..=b'f') => i32::from(byte - b'a') + 10,
        _ => -1,
    }
}

fn is_digit(ch: i32) -> bool {
    (i32::from(b'0')..=i32::from(b'9')).contains(&ch)
}

fn is_alpha(ch: i32) -> bool {
    (i32::from(b'A')..=i32::from(b'Z')).contains(&ch)
        || (i32::from(b'a')..=i32::from(b'z')).contains(&ch)
}

/// Appends a code point as UTF-8, the way json5pp encoded `\u`: a surrogate
/// is encoded as it is (three bytes), not combined with its pair.
fn push_code(code: u32, out: &mut Vec<u8>) {
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.push((0xc0 | (code >> 6)) as u8);
        out.push((0x80 | (code & 0x3f)) as u8);
    } else {
        out.push((0xe0 | (code >> 12)) as u8);
        out.push((0x80 | ((code >> 6) & 0x3f)) as u8);
        out.push((0x80 | (code & 0x3f)) as u8);
    }
}

/// The JSON5 reader. It mirrors json5pp's `parser<json5_rules|finished>`
/// operation for operation, including where it steps back (`unget`), so the
/// accepted inputs and their values match.
struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    /// Set once a read found the end: after that, `unget` does nothing
    /// (what the C++ stream does with its end-of-file state).
    eof: bool,
    depth: usize,
}

type Parsed<T> = Result<T, String>;

impl Parser<'_> {
    fn get(&mut self) -> i32 {
        match self.src.get(self.pos) {
            Some(&byte) => {
                self.pos += 1;
                i32::from(byte)
            }
            None => {
                self.eof = true;
                EOF
            }
        }
    }

    fn unget(&mut self) {
        if !self.eof {
            self.pos -= 1;
        }
    }

    /// Reads the expected bytes; on a mismatch, the offending character is
    /// the error.
    fn expect(&mut self, sequence: &[u8], context: &str) -> Parsed<()> {
        for &expected in sequence {
            let ch = self.get();
            if ch != i32::from(expected) {
                return Err(syntax_error(ch, context));
            }
        }
        Ok(())
    }

    fn parse_document(&mut self) -> Parsed<Tree> {
        let tree = self.parse_value("value")?;
        let ch = self.skip_spaces()?;
        if ch != EOF {
            return Err(syntax_error(ch, "value"));
        }
        Ok(tree)
    }

    /// Whitespace and comments; returns the first other character.
    fn skip_spaces(&mut self) -> Parsed<i32> {
        loop {
            let ch = self.get();
            match ch {
                0x09 | 0x0a | 0x0d | 0x20 => continue,
                0x2f => {
                    // '/': a comment, or else json5pp returns the character
                    // after the slash (the slash itself is dropped).
                    let next = self.get();
                    if next == i32::from(b'/') {
                        let terminator = loop {
                            let c = self.get();
                            if c == EOF || c == 0x0d || c == 0x0a {
                                break c;
                            }
                        };
                        if terminator == EOF {
                            return Ok(EOF);
                        }
                        continue;
                    }
                    if next == i32::from(b'*') {
                        self.skip_block_comment()?;
                        continue;
                    }
                    return Ok(next);
                }
                _ => return Ok(ch),
            }
        }
    }

    /// Reads up to and including `*/`; the opening `/*` is read.
    fn skip_block_comment(&mut self) -> Parsed<()> {
        loop {
            let mut ch = self.get();
            if ch == EOF {
                return Err(syntax_error(ch, "comment"));
            }
            if ch != i32::from(b'*') {
                continue;
            }
            ch = self.get();
            while ch == i32::from(b'*') {
                ch = self.get();
            }
            if ch == EOF {
                return Err(syntax_error(ch, "comment"));
            }
            if ch == i32::from(b'/') {
                return Ok(());
            }
        }
    }

    fn parse_value(&mut self, context: &str) -> Parsed<Tree> {
        let ch = self.skip_spaces()?;
        match u8::try_from(ch).ok() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(quote @ (b'"' | b'\'')) => Ok(Tree::String(
                self.parse_string_body(i32::from(quote), "string")?,
            )),
            Some(b'n') => {
                self.expect(b"ull", "null")?;
                Ok(Tree::Null)
            }
            Some(b't') => {
                self.expect(b"rue", "boolean")?;
                Ok(Tree::Boolean(true))
            }
            Some(b'f') => {
                self.expect(b"alse", "boolean")?;
                Ok(Tree::Boolean(false))
            }
            Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'i' | b'I' | b'N') => self.parse_number(ch),
            _ => Err(syntax_error(ch, context)),
        }
    }

    fn parse_number(&mut self, first: i32) -> Parsed<Tree> {
        const CONTEXT: &str = "number";
        let mut ch = first;
        let mut int_part: u64 = 0;
        let mut frac_part: u64 = 0;
        let mut frac_divs: i32 = 0;
        let mut exp_part: i32 = 0;
        let mut exp_negative = false;
        let mut negative = false;

        if ch == i32::from(b'-') {
            negative = true;
            ch = self.get();
        } else if ch == i32::from(b'+') {
            ch = self.get();
        }

        if ch == i32::from(b'0') {
            ch = self.get();
            if ch == i32::from(b'x') || ch == i32::from(b'X') {
                let mut no_digit = true;
                loop {
                    ch = self.get();
                    let digit = hex_value(ch);
                    if digit < 0 {
                        self.unget();
                        break;
                    }
                    int_part = (int_part << 4) | digit as u64;
                    no_digit = false;
                }
                if no_digit {
                    return Err(syntax_error(ch, CONTEXT));
                }
                // Hexadecimal is a floating point number, as json5pp had it.
                let value = if negative {
                    (int_part as i64).wrapping_neg() as f64
                } else {
                    int_part as f64
                };
                return Ok(Tree::Number(value));
            }
        } else if is_digit(ch) {
            int_part = u64::from((ch - i32::from(b'0')) as u32);
            loop {
                ch = self.get();
                if !is_digit(ch) {
                    break;
                }
                int_part = int_part
                    .wrapping_mul(10)
                    .wrapping_add((ch - i32::from(b'0')) as u64);
            }
        } else if ch == i32::from(b'.') {
            // A number that starts with the point.
        } else if ch == i32::from(b'i') || ch == i32::from(b'I') {
            self.expect(b"nfinity", CONTEXT)?;
            return Ok(Tree::Number(if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }));
        } else if ch == i32::from(b'N') {
            self.expect(b"aN", CONTEXT)?;
            return Ok(Tree::Number(f64::NAN));
        } else {
            return Err(syntax_error(ch, CONTEXT));
        }

        if ch == i32::from(b'.') {
            loop {
                ch = self.get();
                if !is_digit(ch) {
                    break;
                }
                frac_part = frac_part
                    .wrapping_mul(10)
                    .wrapping_add((ch - i32::from(b'0')) as u64);
                frac_divs += 1;
            }
        }

        if ch == i32::from(b'e') || ch == i32::from(b'E') {
            ch = self.get();
            if ch == i32::from(b'-') {
                exp_negative = true;
                ch = self.get();
            } else if ch == i32::from(b'+') {
                ch = self.get();
            }
            let mut no_digit = true;
            while is_digit(ch) {
                no_digit = false;
                exp_part = exp_part.wrapping_mul(10).wrapping_add(ch - i32::from(b'0'));
                ch = self.get();
            }
            if no_digit {
                return Err(syntax_error(ch, CONTEXT));
            }
        }
        self.unget();

        if frac_part == 0 && exp_part == 0 {
            // An integer, when it fits: "1.0" and "1e0" are integers too.
            if negative {
                let magnitude = 0u64.wrapping_sub(int_part);
                let narrowed = magnitude as i32;
                if narrowed as u64 == magnitude {
                    return Ok(Tree::Integer(narrowed));
                }
            } else {
                let narrowed = int_part as i32;
                if narrowed as u64 == int_part {
                    return Ok(Tree::Integer(narrowed));
                }
            }
        }

        let mut value = int_part as f64;
        if frac_part > 0 {
            value += frac_part as f64 * 10f64.powf(-f64::from(frac_divs));
        }
        if exp_part > 0 {
            let exponent = if exp_negative {
                -f64::from(exp_part)
            } else {
                f64::from(exp_part)
            };
            value *= 10f64.powf(exponent);
        }
        Ok(Tree::Number(if negative { -value } else { value }))
    }

    /// A string whose opening quote was read; returns its bytes.
    fn parse_string_body(&mut self, quote: i32, context: &str) -> Parsed<Vec<u8>> {
        if quote != i32::from(b'"') && quote != i32::from(b'\'') {
            return Err(syntax_error(quote, context));
        }
        let mut buffer = Vec::new();
        loop {
            let ch = self.get();
            if ch == quote {
                return Ok(buffer);
            }
            if ch < i32::from(b' ') {
                return Err(syntax_error(ch, context));
            }
            if ch != i32::from(b'\\') {
                buffer.push(ch as u8);
                continue;
            }

            let escaped = self.get();
            let byte = match u8::try_from(escaped).ok() {
                Some(b'\'' | b'"' | b'\\' | b'/') => escaped as u8,
                Some(b'b') => 0x08,
                Some(b'f') => 0x0c,
                Some(b'n') => b'\n',
                Some(b'r') => b'\r',
                Some(b't') => b'\t',
                Some(b'v') => 0x0b,
                Some(b'0') => {
                    // \0 is NUL only when no digit follows (as in JSON5).
                    let next = self.get();
                    self.unget();
                    if is_digit(next) {
                        return Err(syntax_error(next, context));
                    }
                    0
                }
                Some(b'x') => {
                    let code = self.hex_digits(2, context)?;
                    push_code(code, &mut buffer);
                    continue;
                }
                Some(b'u') => {
                    let code = self.hex_digits(4, context)?;
                    push_code(code, &mut buffer);
                    continue;
                }
                Some(b'\r') => {
                    // A line continuation; a CRLF is one break.
                    let next = self.get();
                    if next != i32::from(b'\n') {
                        self.unget();
                    }
                    continue;
                }
                Some(b'\n') => continue,
                _ => return Err(syntax_error(escaped, context)),
            };
            buffer.push(byte);
        }
    }

    /// `count` hexadecimal digits, as a number.
    fn hex_digits(&mut self, count: u32, context: &str) -> Parsed<u32> {
        let mut code: u32 = 0;
        for _ in 0..count {
            let ch = self.get();
            let digit = hex_value(ch);
            if digit < 0 {
                return Err(syntax_error(ch, context));
            }
            code = (code << 4) | digit as u32;
        }
        Ok(code)
    }

    fn parse_key(&mut self) -> Parsed<Vec<u8>> {
        const CONTEXT: &str = "object-key";
        let mut ch = self.skip_spaces()?;
        if ch != i32::from(b'"') && ch != i32::from(b'\'') {
            // An unquoted key: identifier characters up to the colon, with
            // no space before the colon (as json5pp reads it).
            let mut buffer = Vec::new();
            loop {
                if ch == i32::from(b'_') || ch == i32::from(b'$') || is_alpha(ch) {
                    // identifier start
                } else if is_digit(ch) && !buffer.is_empty() {
                    // identifier part
                } else if ch == i32::from(b':') {
                    break;
                } else {
                    return Err(syntax_error(ch, CONTEXT));
                }
                buffer.push(ch as u8);
                ch = self.get();
            }
            self.unget();
            return Ok(buffer);
        }
        self.parse_string_body(ch, CONTEXT)
    }

    fn enter(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "JSON syntax error: nested deeper than {MAX_DEPTH} levels"
            ));
        }
        Ok(())
    }

    fn parse_array(&mut self) -> Parsed<Tree> {
        const CONTEXT: &str = "array";
        self.enter()?;
        let mut elements = Vec::new();
        loop {
            let ch = self.skip_spaces()?;
            if ch == i32::from(b']') {
                break;
            }
            if elements.is_empty() {
                self.unget();
            } else if ch != i32::from(b',') {
                return Err(syntax_error(ch, CONTEXT));
            } else {
                // A trailing comma ends the array.
                let next = self.skip_spaces()?;
                if next == i32::from(b']') {
                    break;
                }
                self.unget();
            }
            elements.push(self.parse_value(CONTEXT)?);
        }
        self.depth -= 1;
        Ok(Tree::Array(elements))
    }

    fn parse_object(&mut self) -> Parsed<Tree> {
        const CONTEXT: &str = "object";
        self.enter()?;
        let mut members: BTreeMap<Key, Tree> = BTreeMap::new();
        loop {
            let ch = self.skip_spaces()?;
            if ch == i32::from(b'}') {
                break;
            }
            if members.is_empty() {
                self.unget();
            } else if ch != i32::from(b',') {
                return Err(syntax_error(ch, CONTEXT));
            } else {
                let next = self.skip_spaces()?;
                if next == i32::from(b'}') {
                    break;
                }
                self.unget();
            }
            let key = self.parse_key()?;
            let colon = self.skip_spaces()?;
            if colon != i32::from(b':') {
                return Err(syntax_error(colon, CONTEXT));
            }
            // A repeated key: the later value wins.
            let value = self.parse_value(CONTEXT)?;
            members.insert(Key::new(&key), value);
        }
        self.depth -= 1;
        Ok(Tree::Object(members))
    }
}

// ---------------------------------------------------------------------------
// The C ABI (susanoo-host-json.h).

/// Borrows `size` bytes from a C pointer; a null pointer is empty.
///
/// # Safety
/// `text` must be valid for `size` bytes when it is not null.
unsafe fn bytes_of<'a>(text: *const c_char, size: usize) -> &'a [u8] {
    if text.is_null() || size == 0 {
        &[]
    } else {
        // SAFETY: the caller promises `size` readable bytes at `text`.
        unsafe { std::slice::from_raw_parts(text.cast::<u8>(), size) }
    }
}

/// A C string's bytes up to its NUL; null is the empty key.
///
/// # Safety
/// `key` must be a NUL-terminated string when it is not null.
unsafe fn key_of<'a>(key: *const c_char) -> &'a [u8] {
    if key.is_null() {
        &[]
    } else {
        // SAFETY: the caller promises a NUL-terminated string.
        unsafe { CStr::from_ptr(key) }.to_bytes()
    }
}

/// A C string the caller frees with `freeString`; interior NULs are cut to
/// `\0` text (no value written here contains one).
fn c_string(bytes: Vec<u8>) -> *mut c_char {
    let safe: Vec<u8> = bytes
        .into_iter()
        .flat_map(|byte| {
            if byte == 0 {
                b"\\0".to_vec()
            } else {
                vec![byte]
            }
        })
        .collect();
    CString::new(safe).unwrap_or_default().into_raw()
}

unsafe extern "C" fn parse(
    _user: *mut c_void,
    text: *const c_char,
    size: usize,
    error: *mut *mut c_char,
) -> u64 {
    // SAFETY: the caller passes `size` bytes at `text`.
    let bytes = unsafe { bytes_of(text, size) };
    match store().parse(bytes) {
        Ok(handle) => handle,
        Err(message) => {
            if !error.is_null() {
                // SAFETY: the caller passes a writable slot for the message.
                unsafe { *error = c_string(message.into_bytes()) };
            }
            0
        }
    }
}

unsafe extern "C" fn null_value(_user: *mut c_void) -> u64 {
    store().insert(Node::Null)
}

unsafe extern "C" fn boolean(_user: *mut c_void, value: c_int) -> u64 {
    store().insert(Node::Boolean(value != 0))
}

unsafe extern "C" fn number(_user: *mut c_void, value: f64) -> u64 {
    store().insert(Node::Number(value))
}

unsafe extern "C" fn integer(_user: *mut c_void, value: i32) -> u64 {
    store().insert(Node::Integer(value))
}

unsafe extern "C" fn string(_user: *mut c_void, text: *const c_char, size: usize) -> u64 {
    // SAFETY: the caller passes `size` bytes at `text`.
    let bytes = unsafe { bytes_of(text, size) }.to_vec();
    store().insert(Node::String(bytes))
}

unsafe extern "C" fn array(_user: *mut c_void) -> u64 {
    store().insert(Node::Array(Vec::new()))
}

unsafe extern "C" fn object(_user: *mut c_void) -> u64 {
    store().insert(Node::Object(BTreeMap::new()))
}

unsafe extern "C" fn release(_user: *mut c_void, value: u64) {
    store().release(value);
}

unsafe extern "C" fn duplicate(_user: *mut c_void, value: u64) -> u64 {
    store().duplicate(value)
}

unsafe extern "C" fn kind(_user: *mut c_void, value: u64) -> c_int {
    store().kind(value)
}

unsafe extern "C" fn boolean_value(_user: *mut c_void, value: u64) -> c_int {
    match store().node(value) {
        Some(Node::Boolean(true)) => 1,
        _ => 0,
    }
}

unsafe extern "C" fn number_value(_user: *mut c_void, value: u64) -> f64 {
    match store().node(value) {
        Some(Node::Number(number)) => *number,
        Some(Node::Integer(integer)) => f64::from(*integer),
        _ => 0.0,
    }
}

unsafe extern "C" fn integer_value(_user: *mut c_void, value: u64) -> i32 {
    match store().node(value) {
        Some(Node::Integer(integer)) => *integer,
        // Truncates, as the engine's option reading always did (saturating).
        Some(Node::Number(number)) => *number as i32,
        _ => 0,
    }
}

unsafe extern "C" fn string_value(
    _user: *mut c_void,
    value: u64,
    size: *mut usize,
) -> *const c_char {
    match store().node(value) {
        Some(Node::String(bytes)) => {
            if !size.is_null() {
                // SAFETY: the caller passes a writable slot for the length.
                unsafe { *size = bytes.len() };
            }
            // Valid while the value lives: the arena keeps the bytes in place.
            bytes.as_ptr().cast::<c_char>()
        }
        _ => std::ptr::null(),
    }
}

unsafe extern "C" fn size(_user: *mut c_void, value: u64) -> c_int {
    c_int::try_from(store().size(value)).unwrap_or(c_int::MAX)
}

unsafe extern "C" fn member(
    _user: *mut c_void,
    object: u64,
    key: *const c_char,
    insert: c_int,
) -> u64 {
    // SAFETY: the caller passes a NUL-terminated key.
    let key = unsafe { key_of(key) };
    store().member(object, key, insert != 0)
}

unsafe extern "C" fn set_member(_user: *mut c_void, object: u64, key: *const c_char, value: u64) {
    // SAFETY: the caller passes a NUL-terminated key.
    let key = unsafe { key_of(key) };
    store().set_member(object, key, value);
}

unsafe extern "C" fn member_at(
    _user: *mut c_void,
    object: u64,
    index: c_int,
    key: *mut *const c_char,
) -> u64 {
    let found = usize::try_from(index)
        .ok()
        .and_then(|index| store().member_at(object, index));
    match found {
        Some((value, name)) => {
            if !key.is_null() {
                // SAFETY: the caller passes a writable slot for the key.
                unsafe { *key = name };
            }
            value
        }
        None => {
            if !key.is_null() {
                // SAFETY: the caller passes a writable slot for the key.
                unsafe { *key = std::ptr::null() };
            }
            0
        }
    }
}

unsafe extern "C" fn element(_user: *mut c_void, array: u64, index: c_int) -> u64 {
    match usize::try_from(index) {
        Ok(index) => store().element(array, index),
        Err(_) => 0,
    }
}

unsafe extern "C" fn set_element(_user: *mut c_void, array: u64, index: c_int, value: u64) {
    match usize::try_from(index) {
        Ok(index) => store().set_element(array, index, value),
        Err(_) => store().release(value),
    }
}

unsafe extern "C" fn push(_user: *mut c_void, array: u64, value: u64) {
    store().push(array, value);
}

unsafe extern "C" fn merge(_user: *mut c_void, dest: u64, src: u64) -> *mut c_char {
    match store().merge(dest, src) {
        Some(rejected) => c_string(rejected),
        None => std::ptr::null_mut(),
    }
}

unsafe extern "C" fn stringify(_user: *mut c_void, value: u64, indent: c_int) -> *mut c_char {
    c_string(store().stringify(value, indent))
}

unsafe extern "C" fn free_string(_user: *mut c_void, text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller promises a string from this module.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// The engine's view of this table.
pub const HOST_JSON: HostJson = HostJson {
    parse,
    null_value,
    boolean,
    number,
    integer,
    string,
    array,
    object,
    release,
    duplicate,
    kind,
    boolean_value,
    number_value,
    integer_value,
    string_value,
    size,
    member,
    set_member,
    member_at,
    element,
    set_element,
    push,
    merge,
    stringify,
    free_string,
    user: std::ptr::null_mut(),
};

pub use abi::HostJson;

mod abi {
    use std::ffi::{c_char, c_int, c_void};

    /// The C layout of `MkxpzHostJson` in the old host ABI.
    #[repr(C)]
    pub struct HostJson {
        pub parse: unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut *mut c_char) -> u64,
        pub null_value: unsafe extern "C" fn(*mut c_void) -> u64,
        pub boolean: unsafe extern "C" fn(*mut c_void, c_int) -> u64,
        pub number: unsafe extern "C" fn(*mut c_void, f64) -> u64,
        pub integer: unsafe extern "C" fn(*mut c_void, i32) -> u64,
        pub string: unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> u64,
        pub array: unsafe extern "C" fn(*mut c_void) -> u64,
        pub object: unsafe extern "C" fn(*mut c_void) -> u64,
        pub release: unsafe extern "C" fn(*mut c_void, u64),
        pub duplicate: unsafe extern "C" fn(*mut c_void, u64) -> u64,
        pub kind: unsafe extern "C" fn(*mut c_void, u64) -> c_int,
        pub boolean_value: unsafe extern "C" fn(*mut c_void, u64) -> c_int,
        pub number_value: unsafe extern "C" fn(*mut c_void, u64) -> f64,
        pub integer_value: unsafe extern "C" fn(*mut c_void, u64) -> i32,
        pub string_value: unsafe extern "C" fn(*mut c_void, u64, *mut usize) -> *const c_char,
        pub size: unsafe extern "C" fn(*mut c_void, u64) -> c_int,
        pub member: unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> u64,
        pub set_member: unsafe extern "C" fn(*mut c_void, u64, *const c_char, u64),
        pub member_at: unsafe extern "C" fn(*mut c_void, u64, c_int, *mut *const c_char) -> u64,
        pub element: unsafe extern "C" fn(*mut c_void, u64, c_int) -> u64,
        pub set_element: unsafe extern "C" fn(*mut c_void, u64, c_int, u64),
        pub push: unsafe extern "C" fn(*mut c_void, u64, u64),
        pub merge: unsafe extern "C" fn(*mut c_void, u64, u64) -> *mut c_char,
        pub stringify: unsafe extern "C" fn(*mut c_void, u64, c_int) -> *mut c_char,
        pub free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
        pub user: *mut c_void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_text(text: &str) -> Result<(Store, u64), String> {
        let mut store = Store::new();
        let handle = store.parse(text.as_bytes())?;
        Ok((store, handle))
    }

    /// stringify5(space_indent<>) of the text, or "ERROR".
    fn round(text: &str) -> String {
        match parse_text(text) {
            Ok((store, handle)) => text_of(&store, handle, 2),
            Err(_) => "ERROR".to_owned(),
        }
    }

    /// One-line output of the text, or "ERROR".
    fn compact(text: &str) -> String {
        match parse_text(text) {
            Ok((store, handle)) => text_of(&store, handle, 0),
            Err(_) => "ERROR".to_owned(),
        }
    }

    fn text_of(store: &Store, handle: u64, indent: i32) -> String {
        String::from_utf8(store.stringify(handle, indent)).expect("utf-8 output")
    }

    fn number_of(store: &Store, handle: u64) -> f64 {
        match store.node(handle) {
            Some(Node::Number(number)) => *number,
            Some(Node::Integer(integer)) => f64::from(*integer),
            _ => 0.0,
        }
    }

    fn integer_of(store: &Store, handle: u64) -> i32 {
        match store.node(handle) {
            Some(Node::Integer(integer)) => *integer,
            Some(Node::Number(number)) => *number as i32,
            _ => 0,
        }
    }

    fn kind_of(text: &str) -> c_int {
        let (store, handle) = parse_text(text).expect("parses");
        store.kind(handle)
    }

    #[test]
    fn number_kinds_follow_json5pp() {
        // Integers: no fraction, and the value fits in 32 bits.
        assert_eq!(kind_of("1"), KIND_INTEGER);
        assert_eq!(kind_of("1.0"), KIND_INTEGER);
        assert_eq!(kind_of("1e0"), KIND_INTEGER);
        assert_eq!(kind_of("-0"), KIND_INTEGER);
        assert_eq!(kind_of("-2147483648"), KIND_INTEGER);
        assert_eq!(kind_of("."), KIND_INTEGER);
        // Doubles.
        assert_eq!(kind_of("2147483648"), KIND_NUMBER);
        assert_eq!(kind_of("0.5"), KIND_NUMBER);
        assert_eq!(kind_of("1e3"), KIND_NUMBER);
        assert_eq!(kind_of("0x10"), KIND_NUMBER);
        assert_eq!(kind_of("NaN"), KIND_NUMBER);
        assert_eq!(kind_of("-infinity"), KIND_NUMBER);
    }

    #[test]
    fn number_values() {
        let (store, h) = parse_text("[0.5, .5, 5., +7, -0x1F, 1e-5, 1.25e2]").unwrap();
        let values: Vec<f64> = (0..7)
            .map(|i| number_of(&store, store.element(h, i)))
            .collect();
        assert_eq!(values, vec![0.5, 0.5, 5.0, 7.0, -31.0, 1e-5, 125.0]);
        assert_eq!(integer_of(&store, store.element(h, 0)), 0, "0.5 truncates");
        let (store, h) = parse_text("[1.05]").unwrap();
        assert!((number_of(&store, store.element(h, 0)) - 1.05).abs() < 1e-12);
        assert_eq!(
            integer_of(&store, store.element(h, 0)),
            1,
            "1.05 truncates to 1"
        );
        assert_eq!(compact("[1e400, -1e400]"), "[infinity,-infinity]");
        assert_eq!(compact("[NaN]"), "[NaN]");
        assert_eq!(
            compact("[Infinity, -Infinity, infinity]"),
            "[infinity,-infinity,infinity]"
        );
    }

    #[test]
    fn large_integers_wrap_the_mantissa_like_json5pp() {
        // json5pp accumulates in unsigned 64-bit and wraps: 1e20 prints as 7.76628e+18.
        assert_eq!(compact("100000000000000000000"), "7.76628e+18");
        assert_eq!(compact("2147483648"), "2.14748e+09");
        assert_eq!(compact("-2147483648"), "-2147483648");
    }

    #[test]
    fn g6_formatting_matches_printf() {
        let cases: &[(f64, &str)] = &[
            (0.1, "0.1"),
            (1.5, "1.5"),
            (100000.0, "100000"),
            (1e6, "1e+06"),
            (1234567.0, "1.23457e+06"),
            (999999.9, "1e+06"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (-0.0, "-0"),
            (-2.5, "-2.5"),
            (1e100, "1e+100"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.333333"),
        ];
        for (value, expected) in cases {
            assert_eq!(format_g6(*value), *expected, "{value:?}");
        }
    }

    #[test]
    fn strings_and_escapes() {
        assert_eq!(compact(r#"["a\"b\\c\/d"]"#), r#"["a\"b\\c/d"]"#);
        assert_eq!(compact(r#"["\b\f\n\r\t"]"#), r#"["\b\f\n\r\t"]"#);
        assert_eq!(compact(r#"["\u00e9"]"#), "[\"\u{e9}\"]");
        assert_eq!(compact(r#"['it\'s']"#), r#"["it's"]"#);
        assert_eq!(compact(r#"["\x41\x7f"]"#), "[\"A\u{7f}\"]");
        assert_eq!(compact(r#"["\v"]"#), r#"["\u000b"]"#);
        assert_eq!(compact(r#"["a\0b"]"#), r#"["a\u0000b"]"#);
        assert_eq!(compact("[\"a\\\nb\"]"), "[\"ab\"]");
        assert_eq!(compact("[\"a\\\r\nb\"]"), "[\"ab\"]");
        assert_eq!(compact(r#"["\u0001"]"#), r#"["\u0001"]"#);
        assert_eq!(round("[\"\x01\"]"), "ERROR", "raw control byte");
    }

    #[test]
    fn surrogate_escapes_stay_three_byte_sequences() {
        let (store, h) = parse_text(r#"["\uD83D\uDE00"]"#).unwrap();
        let bytes = match store.node(store.element(h, 0)) {
            Some(Node::String(bytes)) => bytes.clone(),
            _ => panic!("expected a string"),
        };
        // Each surrogate becomes its own three-byte sequence, as json5pp wrote it.
        assert_eq!(bytes, vec![0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]);
    }

    #[test]
    fn string_quotes_and_control_characters() {
        assert_eq!(round("'single'"), "\"single\"");
        assert_eq!(round("\"tab\there\""), "ERROR", "raw tab in a string");
        assert_eq!(round("\"line\nbreak\""), "ERROR", "raw newline in a string");
        assert_eq!(round("\"unterminated"), "ERROR");
        assert_eq!(round("\"\\q\""), "ERROR", "unknown escape");
        assert_eq!(round("\"\\08\""), "ERROR", "\\0 before a digit");
        assert_eq!(round("\"\\x4\""), "ERROR", "short \\x");
        assert_eq!(round("\"\\u12G4\""), "ERROR", "bad hex digit");
    }

    #[test]
    fn comments_and_whitespace() {
        assert_eq!(compact("/* a */ [1 /* b */, 2] // c"), "[1,2]");
        assert_eq!(compact("// only\n[1]"), "[1]");
        assert_eq!(compact("/*\n * multi\n */[1]"), "[1]");
        assert_eq!(compact("/* ** stars **/ 1"), "1");
        assert_eq!(round("/* open"), "ERROR");
        assert_eq!(round("// no newline at the end"), "ERROR", "no value");
        assert_eq!(compact("\t\r\n [ ] "), "[]");
    }

    #[test]
    fn structure_and_trailing_commas() {
        assert_eq!(compact("[1,2,]"), "[1,2]");
        assert_eq!(compact("{a:1,}"), "{\"a\":1}");
        assert_eq!(compact("[]"), "[]");
        assert_eq!(compact("{}"), "{}");
        assert_eq!(round("[,]"), "ERROR");
        assert_eq!(round("[1,,2]"), "ERROR");
        assert_eq!(round("[1 2]"), "ERROR");
        assert_eq!(round("{a:1 b:2}"), "ERROR");
        assert_eq!(round("{\"a\" 1}"), "ERROR");
        assert_eq!(round("[1"), "ERROR");
        assert_eq!(round("["), "ERROR", "no runaway recursion");
        assert_eq!(round("{"), "ERROR");
        assert_eq!(round(""), "ERROR");
        assert_eq!(round("1 2"), "ERROR", "trailing garbage");
        assert_eq!(round("1 // ok\n"), "1");
        assert_eq!(round("nul"), "ERROR");
        assert_eq!(round("truex"), "ERROR");
        assert_eq!(
            round("[true, false, null]"),
            "[\n  true,\n  false,\n  null\n]"
        );
    }

    #[test]
    fn nesting_is_limited() {
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse_text(&deep).is_ok());
        let too_deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(parse_text(&too_deep).is_err());
    }

    #[test]
    fn unquoted_keys() {
        assert_eq!(
            compact("{$a_1: 1, _b: 2, C3: 3}"),
            "{\"$a_1\":1,\"C3\":3,\"_b\":2}"
        );
        assert_eq!(compact("{:1}"), "{\"\":1}", "json5pp accepts an empty key");
        assert_eq!(round("{1a: 2}"), "ERROR", "a key cannot start with a digit");
        assert_eq!(round("{a b: 2}"), "ERROR");
        assert_eq!(
            round("{a :1}"),
            "ERROR",
            "json5pp reads no space before the colon"
        );
        assert_eq!(
            compact("{'quoted key': 1, \"dq\": 2}"),
            "{\"dq\":2,\"quoted key\":1}"
        );
    }

    #[test]
    fn duplicate_keys_keep_the_last_value() {
        assert_eq!(compact("{a:1, a:2}"), "{\"a\":2}");
        assert_eq!(compact("{a:{b:1}, a:[3]}"), "{\"a\":[3]}");
    }

    #[test]
    fn keys_are_sorted_bytewise() {
        assert_eq!(
            compact("{b:1, a:2, B:3, aa:4, \"\\u00e9\":5, z:6}"),
            "{\"B\":3,\"a\":2,\"aa\":4,\"b\":1,\"z\":6,\"\u{e9}\":5}"
        );
    }

    #[test]
    fn stringify_layout_matches_json5pp() {
        let text = r#"{"a": [1, {"b": null}], "c": {}, "d": [], "e": "x"}"#;
        assert_eq!(
            round(text),
            "{\n  \"a\": [\n    1,\n    {\n      \"b\": null\n    }\n  ],\n  \"c\": {},\n  \"d\": [],\n  \"e\": \"x\"\n}"
        );
        assert_eq!(
            compact(text),
            "{\"a\":[1,{\"b\":null}],\"c\":{},\"d\":[],\"e\":\"x\"}"
        );
    }

    #[test]
    fn tabs_for_negative_indent() {
        let (store, h) = parse_text("{a:[1]}").unwrap();
        assert_eq!(text_of(&store, h, -1), "{\n\t\"a\": [\n\t\t1\n\t]\n}");
    }

    #[test]
    fn null_handle_writes_null() {
        let store = Store::new();
        assert_eq!(store.stringify(0, 2), b"null");
        assert_eq!(store.kind(0), KIND_NULL);
        assert_eq!(store.size(0), 0);
    }

    #[test]
    fn stringify_of_a_parsed_document_round_trips() {
        let text = "{\"name\": \"x\\ty\", \"list\": [1, 2.5, -3, true, false, null], \"nested\": {\"k\": \"\\u0001\"}}";
        let once = round(text);
        assert_eq!(round(&once), once);
    }

    #[test]
    fn merge_rules_follow_copy_object() {
        let mut store = Store::new();
        let dest = store
            .parse(br#"{a: 1, b: "s", c: [1], d: {x: 1}, e: null, f: true}"#)
            .unwrap();
        let src = store
            .parse(br#"{a: 2.5, b: 7, c: [9], d: {y: 2}, e: "now", f: false, g: null, h: {z: 1}, i: "new"}"#)
            .unwrap();
        let rejected = store.merge(dest, src).expect("object merge");
        // The object on both sides is skipped; a string over a number is
        // rejected; a number over a number is taken; missing and null
        // members are taken.
        assert_eq!(rejected, b"b");
        assert_eq!(
            text_of(&store, dest, 0),
            "{\"a\":2.5,\"b\":\"s\",\"c\":[9],\"d\":{\"x\":1},\"e\":\"now\",\"f\":false,\"g\":null,\"h\":{\"z\":1},\"i\":\"new\"}"
        );
    }

    #[test]
    fn merge_reports_rejected_keys_in_order() {
        let mut store = Store::new();
        let dest = store
            .parse(br#"{s: "x", n: 1, b: true, a: [], o: {}}"#)
            .unwrap();
        let src = store
            .parse(br#"{s: 1, n: "y", b: 0, a: {}, o: [], z: null}"#)
            .unwrap();
        let rejected = store.merge(dest, src).unwrap();
        assert_eq!(rejected, b"a, b, n, o, s");
    }

    #[test]
    fn merge_with_nothing_rejected_is_empty() {
        let mut store = Store::new();
        let dest = store.parse(b"{a: 1}").unwrap();
        let src = store.parse(b"{a: 2}").unwrap();
        assert_eq!(store.merge(dest, src), Some(Vec::new()));
    }

    #[test]
    fn merge_refuses_a_non_object_source_or_dest() {
        let mut store = Store::new();
        let dest = store.parse(b"{a: 1}").unwrap();
        let array = store.parse(b"[1]").unwrap();
        assert_eq!(store.merge(dest, array), None);
        assert_eq!(store.merge(dest, 0), None);
        assert_eq!(store.merge(array, dest), None);
    }

    #[test]
    fn merge_copies_the_source() {
        let mut store = Store::new();
        let dest = store.parse(b"{}").unwrap();
        let src = store.parse(b"{list: [1, {k: 2}]}").unwrap();
        store.merge(dest, src).unwrap();
        // The source is still whole, and the destination holds its own copy.
        assert_eq!(text_of(&store, src, 0), "{\"list\":[1,{\"k\":2}]}");
        assert_ne!(
            store.member(dest, b"list", false),
            store.member(src, b"list", false)
        );
    }

    #[test]
    fn merge_with_itself_is_a_no_op() {
        let mut store = Store::new();
        let object = store.parse(b"{a: 1, b: {c: 2}}").unwrap();
        assert_eq!(store.merge(object, object), Some(Vec::new()));
        assert_eq!(text_of(&store, object, 0), "{\"a\":1,\"b\":{\"c\":2}}");
    }

    #[test]
    fn set_member_replaces_and_frees_the_old_subtree() {
        let mut store = Store::new();
        let object = store.insert(Node::Object(BTreeMap::new()));
        let first = store.parse(b"[1, [2, 3]]").unwrap();
        store.set_member(object, b"k", first);
        let before = store.live();
        let second = store.parse(b"\"new\"").unwrap();
        store.set_member(object, b"k", second);
        // The old array, its inner array and their four numbers are freed.
        assert_eq!(store.live(), before - 5 + 1);
        assert_eq!(text_of(&store, object, 0), "{\"k\":\"new\"}");
    }

    #[test]
    fn set_member_on_a_non_object_frees_the_value() {
        let mut store = Store::new();
        let array = store.parse(b"[]").unwrap();
        let value = store.parse(b"[1, 2]").unwrap();
        let before = store.live();
        store.set_member(array, b"k", value);
        assert_eq!(store.live(), before - 3);
    }

    #[test]
    fn release_frees_the_whole_subtree_once() {
        let mut store = Store::new();
        let root = store.parse(b"{a: [1, {b: [2, 3]}], c: \"x\"}").unwrap();
        assert!(store.live() > 0);
        store.release(root);
        assert_eq!(store.live(), 0);
        // A second release of the same handle, and of the null handle, is harmless.
        store.release(root);
        store.release(0);
        assert_eq!(store.live(), 0);
    }

    #[test]
    fn slots_are_reused_after_release() {
        let mut store = Store::new();
        let first = store.parse(b"[1]").unwrap();
        store.release(first);
        let second = store.parse(b"[2]").unwrap();
        assert_eq!(second, first, "the freed slot is reused");
    }

    #[test]
    fn duplicate_is_deep() {
        let mut store = Store::new();
        let original = store.parse(b"{a: [1, 2]}").unwrap();
        let copy = store.duplicate(original);
        assert_ne!(copy, original);
        store.release(original);
        assert_eq!(text_of(&store, copy, 0), "{\"a\":[1,2]}");
    }

    #[test]
    fn member_and_element_are_borrowed_and_bounded() {
        let mut store = Store::new();
        let object = store.parse(b"{b: 1, a: [5]}").unwrap();
        // Key order: a before b.
        let (first, key) = store.member_at(object, 0).unwrap();
        assert_eq!(unsafe { CStr::from_ptr(key) }.to_bytes(), b"a");
        assert_eq!(store.size(first), 1);
        assert!(store.member_at(object, 2).is_none());
        assert_eq!(store.member(object, b"missing", false), 0);
        let inserted = store.member(object, b"missing", true);
        assert_ne!(inserted, 0);
        assert_eq!(store.kind(inserted), KIND_NULL);
        assert_eq!(store.member(object, b"a", false), first);
        assert_eq!(store.element(first, 1), 0);
        assert_eq!(store.kind(store.element(first, 0)), KIND_INTEGER);
        assert_eq!(store.member(first, b"x", true), 0, "not an object");
    }

    #[test]
    fn element_writes_stay_in_bounds() {
        let mut store = Store::new();
        let array = store.parse(b"[1, 2]").unwrap();
        let replacement = store.insert(Node::String(b"r".to_vec()));
        store.set_element(array, 1, replacement);
        assert_eq!(text_of(&store, array, 0), "[1,\"r\"]");
        let extra = store.insert(Node::Null);
        store.set_element(array, 5, extra);
        assert_eq!(
            text_of(&store, array, 0),
            "[1,\"r\"]",
            "out of range is dropped"
        );
        let pushed = store.insert(Node::Boolean(true));
        store.push(array, pushed);
        assert_eq!(text_of(&store, array, 0), "[1,\"r\",true]");
        let ignored = store.insert(Node::Null);
        let before = store.live();
        store.push(0, ignored);
        assert_eq!(
            store.live(),
            before - 1,
            "a push onto a non-array frees the value"
        );
    }

    #[test]
    fn errors_name_the_character_and_context() {
        assert_eq!(
            parse_text("[1 2]").err().unwrap(),
            "JSON syntax error: illegal character `2' in array"
        );
        assert_eq!(
            parse_text("\"abc").err().unwrap(),
            "JSON syntax error: unexpected EOS in string"
        );
        assert_eq!(
            parse_text("\u{1}").err().unwrap(),
            "JSON syntax error: illegal character `\\x01' in value"
        );
    }

    #[test]
    fn abi_round_trip_through_the_global_store() {
        let text = b"{a: 1, b: [true]}";
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: the functions are this module's own; the pointers come from live values.
        let root = unsafe {
            parse(
                std::ptr::null_mut(),
                text.as_ptr().cast(),
                text.len(),
                &mut error,
            )
        };
        assert_ne!(root, 0);
        assert!(error.is_null());
        // SAFETY: as above.
        let out = unsafe { stringify(std::ptr::null_mut(), root, 0) };
        // SAFETY: stringify returns a NUL-terminated string until freed.
        let rendered = unsafe { CStr::from_ptr(out) }.to_str().unwrap().to_owned();
        assert_eq!(rendered, "{\"a\":1,\"b\":[true]}");
        // SAFETY: both were returned by this module and are released once.
        unsafe {
            free_string(std::ptr::null_mut(), out);
            release(std::ptr::null_mut(), root);
        }
    }

    #[test]
    fn abi_reports_parse_errors_as_strings() {
        let text = b"[";
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: as above.
        let root = unsafe {
            parse(
                std::ptr::null_mut(),
                text.as_ptr().cast(),
                text.len(),
                &mut error,
            )
        };
        assert_eq!(root, 0);
        assert!(!error.is_null());
        // SAFETY: the error string is NUL-terminated until freed.
        let message = unsafe { CStr::from_ptr(error) }
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(message, "JSON syntax error: unexpected EOS in array");
        // SAFETY: returned by this module, freed once.
        unsafe { free_string(std::ptr::null_mut(), error) };
    }
}
