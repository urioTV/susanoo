//! Decoder for a Marshal 4.8 stream.
//!
//! The implementation mirrors the reader in `marshal.c` (Ruby 1.8 and 3.x)
//! directly: the same type bytes, the same `long` semantics, the same order of
//! registering symbols and objects (needed to resolve `'@'` and `';'`
//! references correctly).

use crate::{Error, MAX_DEPTH, MAX_NODES, Value};

/// Maximum initial capacity allocated from a counter in the data.
///
/// The counter is validated against the remaining bytes, but even so we do not
/// reserve room for the whole declared array up front — `Vec` will grow on its
/// own, and we avoid a huge allocation driven by a single header byte.
const CAPACITY_HINT: usize = 1024;

/// Decoder for a single Marshal stream.
pub(crate) struct Reader<'a> {
    /// The whole input (including the header) — positions in errors correspond
    /// to file offsets.
    data: &'a [u8],
    /// Current read position.
    pos: usize,
    /// Symbol table in order of appearance; the index is the value in `';'`.
    symbols: Vec<String>,
    /// Object table in order of appearance; the index is the value in `'@'`.
    objects: Vec<Value>,
    /// Counter of values read — bounds memory use.
    nodes: usize,
}

impl<'a> Reader<'a> {
    /// Creates a decoder positioned right after the 2-byte header.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 2,
            symbols: Vec::new(),
            objects: Vec::new(),
            nodes: 0,
        }
    }

    /// Reads a single top-level value.
    pub(crate) fn read(&mut self) -> Result<Value, Error> {
        self.read_value(0)
    }

    /// Number of bytes remaining until the end of the data.
    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Returns the next byte.
    fn next_byte(&mut self) -> Result<u8, Error> {
        let byte = *self.data.get(self.pos).ok_or(Error::UnexpectedEof {
            offset: self.pos,
            needed: 1,
        })?;
        self.pos += 1;
        Ok(byte)
    }

    /// Returns the next `len` bytes.
    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(len).ok_or(Error::UnexpectedEof {
            offset: self.pos,
            needed: len,
        })?;
        let slice = self.data.get(self.pos..end).ok_or(Error::UnexpectedEof {
            offset: self.pos,
            needed: len,
        })?;
        self.pos = end;
        Ok(slice)
    }

    /// Reads a `long` in the Marshal encoding.
    ///
    /// The first byte is a signed continuation count: `0` means zero, `1..=4` a
    /// little-endian value of that many bytes, `5..=127` the small value
    /// `byte - 5`, `-4..=-1` a negative little-endian value, and `-128..=-5` the
    /// small negative value `byte + 5`.
    fn read_long(&mut self) -> Result<i64, Error> {
        let count = self.next_byte()? as i8;
        match count {
            0 => Ok(0),
            1..=4 => {
                let mut value = 0_i64;
                for index in 0..u32::from(count as u8) {
                    value |= i64::from(self.next_byte()?) << (8 * index);
                }
                Ok(value)
            }
            5..=127 => Ok(i64::from(count) - 5),
            -4..=-1 => {
                let mut value = -1_i64;
                for index in 0..u32::from(count.unsigned_abs()) {
                    value &= !(0xff_i64 << (8 * index));
                    value |= i64::from(self.next_byte()?) << (8 * index);
                }
                Ok(value)
            }
            -128..=-5 => Ok(i64::from(count) + 5),
        }
    }

    /// Reads a non-negative element count.
    ///
    /// The counter is rejected if it exceeds the number of remaining bytes —
    /// every element takes at least one byte, so such a declaration always
    /// means corrupted or crafted data.
    fn read_count(&mut self) -> Result<usize, Error> {
        let offset = self.pos;
        let count = self.read_long()?;
        if count < 0 {
            return Err(Error::NegativeLength { offset });
        }
        let declared = u64::try_from(count).unwrap_or(u64::MAX);
        let count = usize::try_from(count).map_err(|_| Error::LengthExceedsInput {
            offset,
            length: declared,
        })?;
        if count > self.remaining() {
            return Err(Error::LengthExceedsInput {
                offset,
                length: declared,
            });
        }
        Ok(count)
    }

    /// Reads a `long` length followed by that many bytes.
    fn read_bytes(&mut self) -> Result<&'a [u8], Error> {
        let len = self.read_count()?;
        self.take(len)
    }

    /// Reads a value at the given nesting depth.
    fn read_value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::DepthLimit { limit: MAX_DEPTH });
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(Error::NodeLimit { limit: MAX_NODES });
        }

        let offset = self.pos;
        let tag = self.next_byte()?;
        match tag {
            b'0' => Ok(Value::Nil),
            b'T' => Ok(Value::Bool(true)),
            b'F' => Ok(Value::Bool(false)),
            b'i' => Ok(Value::Integer(self.read_long()?)),
            b'f' => {
                let raw = self.read_bytes()?;
                let value = Value::Float(parse_float(raw)?);
                self.register(value.clone());
                Ok(value)
            }
            b'l' => self.read_bignum(),
            b':' => {
                let name = self.read_symbol_definition()?;
                Ok(Value::Symbol(name))
            }
            b';' => Ok(Value::Symbol(self.read_symbol_link()?)),
            b'@' => self.read_object_link(),
            b'"' => {
                let text = bytes_to_string(self.read_bytes()?);
                let value = Value::String(text);
                self.register(value.clone());
                Ok(value)
            }
            b'[' => self.read_array(depth),
            b'{' => self.read_hash(depth, false),
            b'}' => self.read_hash(depth, true),
            b'o' => self.read_object(depth),
            b'S' => self.read_struct(depth),
            b'I' => self.read_instance_variables(depth),
            b'u' => self.read_user_defined(depth),
            b'U' => self.read_user_marshal(depth),
            b'd' => self.read_user_data(depth),
            b'/' => self.read_regexp(),
            b'e' => {
                // 'e' extends an object with a module — the module name has no
                // counterpart in `Value`, so it is skipped.
                let _module = self.read_symbol(depth)?;
                self.read_value(depth + 1)
            }
            b'C' => {
                let class = self.read_symbol(depth)?;
                let mut value = self.read_value(depth + 1)?;
                if let Value::Object {
                    class: inner_class, ..
                } = &mut value
                {
                    *inner_class = class;
                }
                Ok(value)
            }
            b'c' => {
                let name = bytes_to_string(self.read_bytes()?);
                let value = named_type("Class", name);
                self.register(value.clone());
                Ok(value)
            }
            b'm' | b'M' => {
                let name = bytes_to_string(self.read_bytes()?);
                let value = named_type("Module", name);
                self.register(value.clone());
                Ok(value)
            }
            _ => Err(Error::UnknownType { tag, offset }),
        }
    }

    /// `'['` — array.
    fn read_array(&mut self, depth: usize) -> Result<Value, Error> {
        let index = self.reserve();
        let count = self.read_count()?;
        let mut items = Vec::with_capacity(count.min(CAPACITY_HINT));
        for _ in 0..count {
            items.push(self.read_value(depth + 1)?);
        }
        let value = Value::Array(items);
        self.fill(index, &value);
        Ok(value)
    }

    /// `'{'` and `'}'` — associative array, optionally with a default value.
    fn read_hash(&mut self, depth: usize, with_default: bool) -> Result<Value, Error> {
        let index = self.reserve();
        let count = self.read_count()?;
        let mut pairs = Vec::with_capacity(count.min(CAPACITY_HINT));
        for _ in 0..count {
            let key = self.read_value(depth + 1)?;
            let value = self.read_value(depth + 1)?;
            pairs.push((key, value));
        }
        if with_default {
            // `Value::Hash` does not store the default value; we read it to
            // advance the position and discard it.
            let _default = self.read_value(depth + 1)?;
        }
        let value = Value::Hash(pairs);
        self.fill(index, &value);
        Ok(value)
    }

    /// `'o'` — object with instance variables.
    fn read_object(&mut self, depth: usize) -> Result<Value, Error> {
        let index = self.reserve();
        let class = self.read_symbol(depth)?;
        let count = self.read_count()?;
        let ivars = self.read_ivars(count, depth)?;
        let value = Value::Object { class, ivars };
        self.fill(index, &value);
        Ok(value)
    }

    /// `'S'` — struct; field names go into `ivars` unchanged.
    fn read_struct(&mut self, depth: usize) -> Result<Value, Error> {
        let index = self.reserve();
        let class = self.read_symbol(depth)?;
        let count = self.read_count()?;
        let ivars = self.read_ivars(count, depth)?;
        let value = Value::Object { class, ivars };
        self.fill(index, &value);
        Ok(value)
    }

    /// `'I'` — an object wrapped together with extra instance variables.
    ///
    /// When the object is a [`Value::Object`], the variables are appended to it.
    /// For other types (for example a `String` with the `:E` encoding ivar) the
    /// variables are dropped — `Value` has nowhere to store them.
    fn read_instance_variables(&mut self, depth: usize) -> Result<Value, Error> {
        let value = self.read_value(depth + 1)?;
        let count = self.read_count()?;
        let extra = self.read_ivars(count, depth)?;
        match value {
            Value::Object { class, mut ivars } => {
                ivars.extend(extra);
                Ok(Value::Object { class, ivars })
            }
            other => Ok(other),
        }
    }

    /// `'u'` — object serialised by `_dump`; the raw bytes go into the `_dump`
    /// variable.
    fn read_user_defined(&mut self, depth: usize) -> Result<Value, Error> {
        let index = self.reserve();
        let class = self.read_symbol(depth)?;
        let dump = bytes_to_string(self.read_bytes()?);
        let value = Value::Object {
            class,
            ivars: vec![("_dump".to_string(), Value::String(dump))],
        };
        self.fill(index, &value);
        Ok(value)
    }

    /// `'U'` — object serialised by `marshal_dump`; the result goes into the
    /// `data` variable.
    fn read_user_marshal(&mut self, depth: usize) -> Result<Value, Error> {
        let index = self.reserve();
        let class = self.read_symbol(depth)?;
        let data = self.read_value(depth + 1)?;
        let value = Value::Object {
            class,
            ivars: vec![("data".to_string(), data)],
        };
        self.fill(index, &value);
        Ok(value)
    }

    /// `'d'` — `T_DATA` object; the `_dump_data` result goes into the `data`
    /// variable.
    fn read_user_data(&mut self, depth: usize) -> Result<Value, Error> {
        self.read_user_marshal(depth)
    }

    /// `'/'` — regular expression: source, options byte.
    fn read_regexp(&mut self) -> Result<Value, Error> {
        let index = self.reserve();
        let source = bytes_to_string(self.read_bytes()?);
        let options = self.next_byte()?;
        let value = Value::Object {
            class: "Regexp".to_string(),
            ivars: vec![
                ("source".to_string(), Value::String(source)),
                ("options".to_string(), Value::Integer(i64::from(options))),
            ],
        };
        self.fill(index, &value);
        Ok(value)
    }

    /// `'l'` — arbitrary-precision integer; we support the `i64` range.
    fn read_bignum(&mut self) -> Result<Value, Error> {
        let offset = self.pos;
        let negative = match self.next_byte()? {
            b'+' => false,
            b'-' => true,
            _ => return Err(Error::Malformed("bignum without a '+' or '-' sign")),
        };
        // Number of 16-bit groups; `read_count` validates it against the
        // remaining bytes, so a potentially huge counter is rejected before
        // anything is allocated.
        let words = self.read_count()?;
        let byte_len = words.checked_mul(2).ok_or(Error::LengthExceedsInput {
            offset,
            length: u64::try_from(words).unwrap_or(u64::MAX),
        })?;
        let bytes = self.take(byte_len)?;
        if bytes.len() > 16 {
            return Err(Error::IntegerOutOfRange);
        }
        let mut magnitude: u128 = 0;
        for (index, byte) in bytes.iter().enumerate() {
            magnitude |= u128::from(*byte) << (8 * index as u32);
        }
        let magnitude = i128::try_from(magnitude).map_err(|_| Error::IntegerOutOfRange)?;
        let signed = if negative { -magnitude } else { magnitude };
        let number = i64::try_from(signed).map_err(|_| Error::IntegerOutOfRange)?;
        let value = Value::Integer(number);
        self.register(value.clone());
        Ok(value)
    }

    /// Reads a `(variable name, value)` pair `count` times.
    fn read_ivars(&mut self, count: usize, depth: usize) -> Result<Vec<(String, Value)>, Error> {
        let mut ivars = Vec::with_capacity(count.min(CAPACITY_HINT));
        for _ in 0..count {
            let name = self.read_symbol(depth)?;
            let value = self.read_value(depth + 1)?;
            ivars.push((name, value));
        }
        Ok(ivars)
    }

    /// Reads a symbol: a definition (`':'`), a reference (`';'`), or a
    /// definition with encoding ivars (`'I'` before the symbol).
    fn read_symbol(&mut self, depth: usize) -> Result<String, Error> {
        let mut with_ivars = false;
        loop {
            let offset = self.pos;
            match self.next_byte()? {
                b'I' => with_ivars = true,
                b':' => {
                    let name = self.read_symbol_definition()?;
                    if with_ivars {
                        let count = self.read_count()?;
                        let _ivars = self.read_ivars(count, depth)?;
                    }
                    return Ok(name);
                }
                b';' => {
                    if with_ivars {
                        return Err(Error::Malformed("symbol reference with ivars"));
                    }
                    return self.read_symbol_link();
                }
                tag => return Err(Error::UnknownType { tag, offset }),
            }
        }
    }

    /// Defines a new symbol and appends it to the symbol table.
    fn read_symbol_definition(&mut self) -> Result<String, Error> {
        let name = bytes_to_string(self.read_bytes()?);
        self.symbols.push(name.clone());
        Ok(name)
    }

    /// Reads a reference to a previously defined symbol.
    fn read_symbol_link(&mut self) -> Result<String, Error> {
        let index = self.read_long()?;
        let slot = usize::try_from(index).ok();
        slot.and_then(|slot| self.symbols.get(slot))
            .cloned()
            .ok_or(Error::BadSymbolIndex { index })
    }

    /// Reads a reference to a previously read object.
    fn read_object_link(&mut self) -> Result<Value, Error> {
        let index = self.read_long()?;
        let slot = usize::try_from(index).ok();
        slot.and_then(|slot| self.objects.get(slot))
            .cloned()
            .ok_or(Error::BadObjectIndex { index })
    }

    /// Appends a value to the object table (`'@'` references).
    fn register(&mut self, value: Value) {
        self.objects.push(value);
    }

    /// Reserves a slot in the object table and returns its index.
    ///
    /// Reserving before reading the contents matches Ruby's ordering: an
    /// object's index is the number of objects registered before it.
    fn reserve(&mut self) -> usize {
        let index = self.objects.len();
        self.objects.push(Value::Nil);
        index
    }

    /// Writes a value into a reserved slot of the object table.
    fn fill(&mut self, index: usize, value: &Value) {
        if let Some(slot) = self.objects.get_mut(index) {
            *slot = value.clone();
        }
    }
}

/// Turns bytes into a `String`; invalid UTF-8 is replaced with `U+FFFD`.
fn bytes_to_string(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Builds an object describing a class or module (no counterpart in `Value`).
fn named_type(kind: &str, name: String) -> Value {
    Value::Object {
        class: kind.to_string(),
        ivars: vec![("name".to_string(), Value::String(name))],
    }
}

/// Interprets the textual representation of a floating-point number.
///
/// Ruby writes the special values as `nan`, `inf` and `-inf` — [`str::parse`]
/// does not accept those spellings, so they are handled separately.
fn parse_float(raw: &[u8]) -> Result<f64, Error> {
    let text = bytes_to_string(raw);
    match text.as_str() {
        "nan" => Ok(f64::NAN),
        "inf" => Ok(f64::INFINITY),
        "-inf" => Ok(f64::NEG_INFINITY),
        _ => text.parse::<f64>().map_err(|_| Error::InvalidFloat(text)),
    }
}
