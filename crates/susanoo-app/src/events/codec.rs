//! The binary encoding of [`Event`]s for a host that cannot hand over Rust
//! values: the WASI guest (`guest.rs`), whose host writes each event into the
//! module's memory and calls `susanoo_guest_event_v1`.
//!
//! Version 1, one event per message, all integers little-endian:
//!
//! ```text
//! byte 0      version (1)
//! byte 1      kind
//! ...         payload for the kind (below), and nothing after it
//! ```
//!
//! | kind | event        | payload                                                        |
//! |------|--------------|----------------------------------------------------------------|
//! | 0x01 | `Quit`       | none                                                           |
//! | 0x02 | `Background` | u8: 1 into the background, 0 back to the foreground            |
//! | 0x03 | `Focus`      | u8: 1 gained, 0 lost                                           |
//! | 0x04 | `Resized`    | u32 width, u32 height (physical pixels)                        |
//! | 0x05 | `Key`        | i32 scancode (1..`KEY_COUNT`), u8 flags (bit 0 pressed, bit 1 repeat), u32 modifiers |
//! | 0x06 | `Text`       | u16 length, UTF-8 bytes                                        |
//! | 0x07 | `Touch`      | u64 id, u8 phase (0 down, 1 motion, 2 up), f32 x, f32 y        |
//! | 0x08 | `PadButton`  | u8 button, u8 pressed (0/1)                                    |
//! | 0x09 | `PadAxis`    | u8 axis, i16 value                                             |
//! | 0x0A | `PadAdded`   | u8 length, UTF-8 name                                          |
//! | 0x0B | `PadRemoved` | none                                                           |
//! | 0x0C | `Back`       | none                                                           |
//!
//! The modifiers of a key are the engine's `MKXPZ_MOD_*` mask (`window.rs`,
//! `engine_jni::modifier_mask`), not Android's meta state: the host converts
//! once, on its side. Only the bits in [`KNOWN_MODIFIERS`] exist.
//!
//! The decoder is strict. A message with the wrong version, an unknown kind,
//! a short or long payload, a flag or modifier bit nobody defined, a scancode
//! the key latch does not have, a text that is not UTF-8, or a non-finite
//! touch is rejected with a [`CodecError`]; nothing is guessed. The version
//! byte is what lets a later layout be added without reading old messages as
//! new ones: a version the decoder does not know is an error, never a
//! fallback.

use super::{Event, TouchPhase};

/// The only version this module reads and writes.
pub const VERSION: u8 = 1;

/// The longest text a message may carry (`Event::Text`). The engine's own
/// queue holds 31 bytes per text event; a longer text is split by
/// [`split_text`] on the host side of the queue, not here.
pub const MAX_TEXT_BYTES: usize = 4096;

/// The longest pad name the engine's queue keeps (`MkxpzEvent::text`).
pub const MAX_PAD_NAME_BYTES: usize = 31;

/// The modifier bits the engine defines (`window.rs`'s `MOD_LSHIFT`,
/// `MOD_RSHIFT`, `MOD_LALT`, `MOD_RALT`, and `engine_jni`'s `MOD_LCTRL` (4) and
/// `MOD_LGUI` (64)). Any other bit is malformed.
pub const KNOWN_MODIFIERS: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20 | 0x40;

/// `KeyEvent` flags, bit 0 and bit 1 of the flags byte.
const FLAG_PRESSED: u8 = 0x1;
const FLAG_REPEAT: u8 = 0x2;
const KNOWN_FLAGS: u8 = FLAG_PRESSED | FLAG_REPEAT;

/// Kind bytes (see the table above).
const KIND_QUIT: u8 = 0x01;
const KIND_BACKGROUND: u8 = 0x02;
const KIND_FOCUS: u8 = 0x03;
const KIND_RESIZED: u8 = 0x04;
const KIND_KEY: u8 = 0x05;
const KIND_TEXT: u8 = 0x06;
const KIND_TOUCH: u8 = 0x07;
const KIND_PAD_BUTTON: u8 = 0x08;
const KIND_PAD_AXIS: u8 = 0x09;
const KIND_PAD_ADDED: u8 = 0x0A;
const KIND_PAD_REMOVED: u8 = 0x0B;
const KIND_BACK: u8 = 0x0C;

/// An event as it came off the wire: the event, and for a key the modifiers
/// that were held (0 for every other kind).
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub event: Event,
    pub modifiers: u32,
}

/// Why a message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecError {
    /// The first byte is not [`VERSION`].
    UnsupportedVersion(u8),
    /// The kind byte names no event of this version.
    UnknownKind(u8),
    /// The message is cut short, has bytes after its payload, or a field
    /// holds a value this version does not allow.
    Malformed(&'static str),
    /// The event cannot be written in this version (`encode` only).
    Unencodable(&'static str),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => {
                write!(f, "event message version {version} is not {VERSION}")
            }
            Self::UnknownKind(kind) => write!(f, "unknown event kind {kind:#04x}"),
            Self::Malformed(why) => write!(f, "malformed event message: {why}"),
            Self::Unencodable(why) => write!(f, "event cannot be encoded: {why}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// Writes one event (with the key modifiers, 0 for other kinds) as a message.
pub fn encode(event: &Event, modifiers: u32) -> Result<Vec<u8>, CodecError> {
    let mut out = vec![VERSION];
    match event {
        Event::Quit => out.push(KIND_QUIT),
        Event::Background(into) => out.extend([KIND_BACKGROUND, u8::from(*into)]),
        Event::Focus(gained) => out.extend([KIND_FOCUS, u8::from(*gained)]),
        Event::Resized { width, height } => {
            out.push(KIND_RESIZED);
            out.extend(width.to_le_bytes());
            out.extend(height.to_le_bytes());
        }
        Event::Key {
            scancode,
            pressed,
            repeat,
        } => {
            if modifiers & !KNOWN_MODIFIERS != 0 {
                return Err(CodecError::Unencodable("unknown modifier bit"));
            }
            if !valid_scancode(*scancode) {
                return Err(CodecError::Unencodable("scancode out of the key latch"));
            }
            let mut flags = 0;
            if *pressed {
                flags |= FLAG_PRESSED;
            }
            if *repeat {
                flags |= FLAG_REPEAT;
            }
            out.push(KIND_KEY);
            out.extend(scancode.to_le_bytes());
            out.push(flags);
            out.extend(modifiers.to_le_bytes());
        }
        Event::Text(text) => {
            let length = u16::try_from(text.len())
                .ok()
                .filter(|_| text.len() <= MAX_TEXT_BYTES)
                .ok_or(CodecError::Unencodable("text too long"))?;
            out.push(KIND_TEXT);
            out.extend(length.to_le_bytes());
            out.extend(text.as_bytes());
        }
        Event::Touch { id, phase, x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(CodecError::Unencodable("touch position is not finite"));
            }
            out.push(KIND_TOUCH);
            out.extend(id.to_le_bytes());
            out.push(match phase {
                TouchPhase::Down => 0,
                TouchPhase::Motion => 1,
                TouchPhase::Up => 2,
            });
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
        }
        Event::PadButton { button, pressed } => {
            out.extend([KIND_PAD_BUTTON, *button, u8::from(*pressed)]);
        }
        Event::PadAxis { axis, value } => {
            out.extend([KIND_PAD_AXIS, *axis]);
            out.extend(value.to_le_bytes());
        }
        Event::PadAdded { name } => {
            let length = u8::try_from(name.len())
                .ok()
                .filter(|_| name.len() <= MAX_PAD_NAME_BYTES)
                .ok_or(CodecError::Unencodable("pad name too long"))?;
            out.extend([KIND_PAD_ADDED, length]);
            out.extend(name.as_bytes());
        }
        Event::PadRemoved => out.push(KIND_PAD_REMOVED),
        Event::Back => out.push(KIND_BACK),
    }
    // Only a key carries modifiers; anything else is written without them.
    if !matches!(event, Event::Key { .. }) && modifiers != 0 {
        return Err(CodecError::Unencodable("modifiers belong to keys only"));
    }
    Ok(out)
}

/// Reads one message. Every byte must belong to the event it describes.
pub fn decode(bytes: &[u8]) -> Result<Decoded, CodecError> {
    let mut reader = Reader { bytes };
    let version = reader.u8("missing version")?;
    if version != VERSION {
        return Err(CodecError::UnsupportedVersion(version));
    }
    let kind = reader.u8("missing kind")?;
    let mut modifiers = 0;
    let event = match kind {
        KIND_QUIT => Event::Quit,
        KIND_BACKGROUND => Event::Background(reader.boolean("background")?),
        KIND_FOCUS => Event::Focus(reader.boolean("focus")?),
        KIND_RESIZED => Event::Resized {
            width: reader.u32("width")?,
            height: reader.u32("height")?,
        },
        KIND_KEY => {
            let scancode = reader.i32("scancode")?;
            if !valid_scancode(scancode) {
                return Err(CodecError::Malformed("scancode out of the key latch"));
            }
            let flags = reader.u8("key flags")?;
            if flags & !KNOWN_FLAGS != 0 {
                return Err(CodecError::Malformed("unknown key flag"));
            }
            modifiers = reader.u32("modifiers")?;
            if modifiers & !KNOWN_MODIFIERS != 0 {
                return Err(CodecError::Malformed("unknown modifier bit"));
            }
            Event::Key {
                scancode,
                pressed: flags & FLAG_PRESSED != 0,
                repeat: flags & FLAG_REPEAT != 0,
            }
        }
        KIND_TEXT => {
            let length = usize::from(reader.u16("text length")?);
            if length > MAX_TEXT_BYTES {
                return Err(CodecError::Malformed("text too long"));
            }
            Event::Text(reader.utf8(length, "text")?)
        }
        KIND_TOUCH => {
            let id = reader.u64("touch id")?;
            let phase = match reader.u8("touch phase")? {
                0 => TouchPhase::Down,
                1 => TouchPhase::Motion,
                2 => TouchPhase::Up,
                _ => return Err(CodecError::Malformed("unknown touch phase")),
            };
            let x = reader.f32("touch x")?;
            let y = reader.f32("touch y")?;
            if !x.is_finite() || !y.is_finite() {
                return Err(CodecError::Malformed("touch position is not finite"));
            }
            Event::Touch { id, phase, x, y }
        }
        KIND_PAD_BUTTON => Event::PadButton {
            button: reader.u8("pad button")?,
            pressed: reader.boolean("pad button state")?,
        },
        KIND_PAD_AXIS => Event::PadAxis {
            axis: reader.u8("pad axis")?,
            value: reader.i16("pad axis value")?,
        },
        KIND_PAD_ADDED => {
            let length = usize::from(reader.u8("pad name length")?);
            if length > MAX_PAD_NAME_BYTES {
                return Err(CodecError::Malformed("pad name too long"));
            }
            Event::PadAdded {
                name: reader.utf8(length, "pad name")?,
            }
        }
        KIND_PAD_REMOVED => Event::PadRemoved,
        KIND_BACK => Event::Back,
        other => return Err(CodecError::UnknownKind(other)),
    };
    if !reader.bytes.is_empty() {
        return Err(CodecError::Malformed("bytes after the payload"));
    }
    Ok(Decoded { event, modifiers })
}

/// The scancodes the key latch has a slot for, but not 0 ("no key").
fn valid_scancode(scancode: i32) -> bool {
    usize::try_from(scancode)
        .is_ok_and(|code| code > 0 && code < susanoo_core::key_latch::KEY_COUNT)
}

/// Splits text into pieces of at most `limit` bytes, each a whole UTF-8
/// character, so each piece fits one engine text event. A character longer
/// than `limit` is returned alone (the caller's limit is at least 4 bytes in
/// practice; a shorter one cannot hold any character).
pub fn split_text(text: &str, limit: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for (index, character) in text.char_indices() {
        let next = index + character.len_utf8();
        if next - start > limit && index > start {
            pieces.push(&text[start..index]);
            start = index;
        }
        end = next;
    }
    if end > start {
        pieces.push(&text[start..end]);
    }
    pieces
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize, what: &'static str) -> Result<&'a [u8], CodecError> {
        if self.bytes.len() < count {
            return Err(CodecError::Malformed(what));
        }
        let (head, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Ok(head)
    }

    fn u8(&mut self, what: &'static str) -> Result<u8, CodecError> {
        Ok(self.take(1, what)?[0])
    }

    fn boolean(&mut self, what: &'static str) -> Result<bool, CodecError> {
        match self.u8(what)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CodecError::Malformed(what)),
        }
    }

    fn u16(&mut self, what: &'static str) -> Result<u16, CodecError> {
        Ok(u16::from_le_bytes(array(self.take(2, what)?)))
    }

    fn i16(&mut self, what: &'static str) -> Result<i16, CodecError> {
        Ok(i16::from_le_bytes(array(self.take(2, what)?)))
    }

    fn u32(&mut self, what: &'static str) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(array(self.take(4, what)?)))
    }

    fn i32(&mut self, what: &'static str) -> Result<i32, CodecError> {
        Ok(i32::from_le_bytes(array(self.take(4, what)?)))
    }

    fn u64(&mut self, what: &'static str) -> Result<u64, CodecError> {
        Ok(u64::from_le_bytes(array(self.take(8, what)?)))
    }

    fn f32(&mut self, what: &'static str) -> Result<f32, CodecError> {
        Ok(f32::from_le_bytes(array(self.take(4, what)?)))
    }

    fn utf8(&mut self, length: usize, what: &'static str) -> Result<String, CodecError> {
        let bytes = self.take(length, what)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| CodecError::Malformed(what))
    }
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    out
}

#[cfg(test)]
mod tests;
