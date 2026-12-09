//! The frame description a Ruby guest hands the scene module at a frame
//! boundary, and the checks that make a malformed one a refusal instead of a
//! picture.
//!
//! The wire format is little-endian and deliberately boring: a header, one
//! record per sprite, a trailer. Every count and every offset is checked
//! against the buffer, the trailer has to sit exactly at the end, unknown
//! property ids are an error (the scene record would silently ignore them) and
//! ids are ranges, not "whatever the guest felt like". A `DecodeError` is
//! fail-closed: the caller draws nothing for the frame.
//!
//! ```text
//! header:  u32 magic "SFRM", u32 version, u32 frame (0 = seed), u32 rgss_version,
//!          u32 sprite_count, f64 geometry[6]
//! sprite:  i32 id, u32 prop_count, prop_count * (i32 prop, f64 value),
//!          i32 resource_id, i32 bitmap_w, i32 bitmap_h, i32 src_rect[4],
//!          f64 color[4], f64 tone[4], u32 pattern, i32 smooth[2],
//!          u32 flash, f32 flash_color[4], u32 flash_hides
//! trailer: u32 magic "SEND"
//! ```
//!
//! `frame == SEED` describes no frame at all: it creates whatever sprites are
//! missing and applies their properties. A restore uses it to rebuild the
//! host-owned scene state after the guest was reloaded from a snapshot.

use susanoo_scene::flashable::Face;
use susanoo_scene::refs::{Bitmap, Resolved};
use susanoo_scene::sprite::Prop;

/// `SFRM` in a little-endian word (the bytes on the wire are `S F R M`).
pub const MAGIC: u32 = 0x4D52_4653;
/// `SEND` in a little-endian word.
pub const TRAILER: u32 = 0x444E_4553;
/// The only description version this module understands.
pub const VERSION: u32 = 1;
/// One frame's description is small; anything larger is not one.
pub const MAX_DESC_BYTES: usize = 64 * 1024;
pub const MAX_SPRITES: u32 = 64;
pub const MAX_PROPS: u32 = 96;
pub const MAX_SPRITE_ID: i32 = 4096;
pub const MAX_BITMAP_SIDE: i32 = 8192;
/// `frame` value meaning "seed the scene state, describe nothing".
pub const SEED: u32 = 0;

/// One sprite as the guest describes it: an id the *host* hands out, the
/// properties that changed since the last frame, and the frame the host
/// resolved for it this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteDesc {
    pub id: i32,
    pub props: Vec<(i32, f64)>,
    pub resolved: Resolved,
    pub face: Face,
}

/// One frame: the number, the scene geometry the host laid the sprites out in,
/// and every sprite drawn in it.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameDesc {
    pub frame: u32,
    pub rgss_version: i32,
    pub geometry: [f64; 6],
    pub sprites: Vec<SpriteDesc>,
}

impl FrameDesc {
    /// Whether this description asks for no picture (a seed).
    pub fn is_seed(&self) -> bool {
        self.frame == SEED
    }
}

/// Why a description was refused. Each variant has a stable status code the
/// host receives, so a refusal says which check failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Longer than [`MAX_DESC_BYTES`].
    TooLong {
        len: usize,
    },
    /// The buffer ended before the field at `at` could be read.
    Short {
        at: usize,
        need: usize,
        left: usize,
    },
    BadMagic {
        got: u32,
    },
    BadTrailer {
        got: u32,
    },
    UnsupportedVersion {
        got: u32,
    },
    /// Bytes after the trailer.
    TrailingBytes {
        left: usize,
    },
    /// A count outside its range.
    Count {
        what: &'static str,
        got: u32,
        max: u32,
    },
    /// A numeric id outside its range.
    Id {
        what: &'static str,
        got: i32,
    },
    /// A property id the scene record does not know; `Object::set` would drop
    /// it silently, so the frame is refused instead.
    UnknownProp {
        got: i32,
    },
    /// A `0`/`1` flag that is neither.
    Flag {
        what: &'static str,
        got: u32,
    },
}

impl DecodeError {
    /// The status word `scene_frame` returns; `0` is success, so every code
    /// here is non-zero.
    pub fn status(&self) -> i32 {
        use DecodeError::*;
        match self {
            TooLong { .. } => 1,
            Short { .. } => 2,
            BadMagic { .. } => 3,
            BadTrailer { .. } => 4,
            UnsupportedVersion { .. } => 5,
            TrailingBytes { .. } => 6,
            Count { .. } => 7,
            Id { .. } => 8,
            UnknownProp { .. } => 9,
            Flag { .. } => 10,
        }
    }

    /// One line, for the host log and the refusal message.
    pub fn message(&self) -> String {
        use DecodeError::*;
        match self {
            TooLong { len } => format!("description is {len} bytes, limit {MAX_DESC_BYTES}"),
            Short { at, need, left } => {
                format!("truncated: {need} bytes at offset {at}, {left} left")
            }
            BadMagic { got } => format!("bad magic {got:#010x}, want {MAGIC:#010x}"),
            BadTrailer { got } => format!("bad trailer {got:#010x}, want {TRAILER:#010x}"),
            UnsupportedVersion { got } => format!("unsupported version {got}, want {VERSION}"),
            TrailingBytes { left } => format!("{left} bytes after the trailer"),
            Count { what, got, max } => format!("{what} {got} is outside 1..={max}"),
            Id { what, got } => format!("{what} {got} is outside its range"),
            UnknownProp { got } => format!("unknown property id {got}"),
            Flag { what, got } => format!("{what} is {got}, want 0 or 1"),
        }
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "status {}: {}", self.status(), self.message())
    }
}

impl std::error::Error for DecodeError {}

/// A bounds-checked reader: every `take` is checked against what is left, so a
/// truncated buffer is a `Short`, never a panic and never a read past the end.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let left = self.bytes.len() - self.at;
        if n > left {
            return Err(DecodeError::Short {
                at: self.at,
                need: n,
                left,
            });
        }
        let slice = &self.bytes[self.at..self.at + n];
        self.at += n;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, DecodeError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64(&mut self) -> Result<f64, DecodeError> {
        let b = self.take(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, DecodeError> {
        let b = self.take(4)?;
        Ok(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    }

    fn f64s<const N: usize>(&mut self) -> Result<[f64; N], DecodeError> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.f64()?;
        }
        Ok(out)
    }

    fn f32s<const N: usize>(&mut self) -> Result<[f32; N], DecodeError> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.f32()?;
        }
        Ok(out)
    }

    fn i32s<const N: usize>(&mut self) -> Result<[i32; N], DecodeError> {
        let mut out = [0; N];
        for slot in &mut out {
            *slot = self.i32()?;
        }
        Ok(out)
    }

    fn u32_flag(&mut self, what: &'static str) -> Result<u32, DecodeError> {
        let got = self.u32()?;
        if got > 1 {
            return Err(DecodeError::Flag { what, got });
        }
        Ok(got)
    }

    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }
}

/// The property ids the scene record accepts for a sprite: its own
/// (`sprite::Prop`) plus the six shared geometry values. Anything else is
/// refused, because `Object::set` would ignore it.
fn known_prop(id: i32) -> bool {
    Prop::from_raw(id).is_some()
        || (susanoo_scene::object::SCENE_GEOMETRY_BASE
            ..susanoo_scene::object::SCENE_GEOMETRY_BASE + 6)
            .contains(&id)
}

/// Decode and check one frame description. Every rejection is a
/// [`DecodeError`]; nothing is drawn for a refused description.
pub fn decode(bytes: &[u8]) -> Result<FrameDesc, DecodeError> {
    if bytes.len() > MAX_DESC_BYTES {
        return Err(DecodeError::TooLong { len: bytes.len() });
    }
    let mut c = Cursor::new(bytes);

    let magic = c.u32()?;
    if magic != MAGIC {
        return Err(DecodeError::BadMagic { got: magic });
    }
    let version = c.u32()?;
    if version != VERSION {
        return Err(DecodeError::UnsupportedVersion { got: version });
    }
    let frame = c.u32()?;
    let rgss_version = c.u32()?;
    if !(1..=3).contains(&rgss_version) {
        return Err(DecodeError::Count {
            what: "rgss_version",
            got: rgss_version,
            max: 3,
        });
    }
    let sprite_count = c.u32()?;
    if !(1..=MAX_SPRITES).contains(&sprite_count) {
        return Err(DecodeError::Count {
            what: "sprite_count",
            got: sprite_count,
            max: MAX_SPRITES,
        });
    }
    let geometry = c.f64s::<6>()?;

    let mut sprites: Vec<SpriteDesc> = Vec::with_capacity(sprite_count as usize);
    for _ in 0..sprite_count {
        let id = c.i32()?;
        if !(1..=MAX_SPRITE_ID).contains(&id) {
            return Err(DecodeError::Id {
                what: "sprite id",
                got: id,
            });
        }
        if sprites.iter().any(|s| s.id == id) {
            return Err(DecodeError::Id {
                what: "duplicate sprite id",
                got: id,
            });
        }
        let prop_count = c.u32()?;
        if prop_count > MAX_PROPS {
            return Err(DecodeError::Count {
                what: "prop_count",
                got: prop_count,
                max: MAX_PROPS,
            });
        }
        let mut props = Vec::with_capacity(prop_count as usize);
        for _ in 0..prop_count {
            let prop = c.i32()?;
            if !known_prop(prop) {
                return Err(DecodeError::UnknownProp { got: prop });
            }
            props.push((prop, c.f64()?));
        }
        let resource_id = c.i32()?;
        if resource_id < 1 {
            return Err(DecodeError::Id {
                what: "resource id",
                got: resource_id,
            });
        }
        let w = c.i32()?;
        let h = c.i32()?;
        if !(1..=MAX_BITMAP_SIDE).contains(&w) || !(1..=MAX_BITMAP_SIDE).contains(&h) {
            return Err(DecodeError::Id {
                what: "bitmap size",
                got: w.min(h),
            });
        }
        let src_rect = c.i32s::<4>()?;
        let color = c.f64s::<4>()?;
        let tone = c.f64s::<4>()?;
        let pattern = c.u32_flag("pattern")? == 1;
        let smooth = c.i32s::<2>()?;
        let flashing = c.u32_flag("flash")? == 1;
        let flash_color = c.f32s::<4>()?;
        let hides = c.u32_flag("flash_hides")? == 1;
        sprites.push(SpriteDesc {
            id,
            props,
            resolved: Resolved {
                bitmap: Some(Bitmap {
                    texture: resource_id,
                    size: [w, h],
                }),
                src_rect,
                color,
                tone,
                pattern,
                smooth,
            },
            face: Face {
                flashing,
                color: flash_color,
                hides,
            },
        });
    }

    let trailer = c.u32()?;
    if trailer != TRAILER {
        return Err(DecodeError::BadTrailer { got: trailer });
    }
    if c.left() != 0 {
        return Err(DecodeError::TrailingBytes { left: c.left() });
    }

    Ok(FrameDesc {
        frame,
        rgss_version: rgss_version as i32,
        geometry,
        sprites,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A byte writer that remembers where each named field started, so a test
    /// patches a field by name instead of by arithmetic on the layout.
    struct W {
        bytes: Vec<u8>,
        marks: std::collections::BTreeMap<&'static str, usize>,
    }

    impl W {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                marks: std::collections::BTreeMap::new(),
            }
        }

        fn mark(&mut self, name: &'static str) {
            self.marks.insert(name, self.bytes.len());
        }

        fn u32(&mut self, v: u32) {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        fn i32(&mut self, v: i32) {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        fn f64(&mut self, v: f64) {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        fn f32(&mut self, v: f32) {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        fn f32s(&mut self, v: [f32; 4]) {
            for x in v {
                self.f32(x);
            }
        }
        fn f64s(&mut self, v: [f64; 4]) {
            for x in v {
                self.f64(x);
            }
        }
        fn i32_at(&mut self, name: &'static str, v: i32) {
            let at = self.marks[name];
            self.bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        fn u32_at(&mut self, name: &'static str, v: u32) {
            let at = self.marks[name];
            self.bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }

    /// A two-sprite frame, built by hand: what the host encoder must produce.
    fn build(frame: u32) -> W {
        let mut w = W::new();
        w.u32(MAGIC);
        w.u32(VERSION);
        w.u32(frame);
        w.u32(3);
        w.mark("sprite_count");
        w.u32(2);
        for v in [0.0, 0.0, 640.0, 480.0, 0.0, 0.0] {
            w.f64(v);
        }
        // Sprite 1: moving, mirrored, fading.
        w.mark("sprite1.id");
        w.i32(1);
        w.u32(3);
        w.mark("sprite1.prop0");
        w.i32(0); // X
        w.f64(24.0);
        w.i32(7); // Mirror
        w.f64(1.0);
        w.i32(10); // Opacity
        w.f64(180.0);
        w.i32(101); // resource
        w.i32(64);
        w.i32(48);
        for v in [0, 0, 64, 48] {
            w.i32(v);
        }
        w.f64s([0.0, 0.0, 0.0, 0.0]);
        w.f64s([0.0, 0.0, 0.0, 0.0]);
        w.u32(0);
        w.i32(0);
        w.i32(0);
        w.u32(0);
        w.f32s([0.0; 4]);
        w.u32(0);
        // Sprite 2: bushed, flashed.
        w.mark("sprite2.id");
        w.i32(2);
        w.u32(2);
        w.i32(1); // Y
        w.f64(300.0);
        w.i32(8); // BushDepth
        w.f64(8.0);
        w.i32(102);
        w.i32(32);
        w.i32(32);
        for v in [4, 8, 32, 32] {
            w.i32(v);
        }
        w.f64s([255.0, 0.0, 0.0, 128.0]);
        w.f64s([-50.0, 20.0, 30.0, 128.0]);
        w.mark("sprite2.pattern");
        w.u32(1);
        w.i32(0);
        w.i32(1);
        w.mark("sprite2.flash");
        w.u32(1);
        w.f32s([0.0, 1.0, 0.0, 0.5]);
        w.u32(0);
        w.u32(TRAILER);
        w
    }

    /// The bytes of a good description.
    fn good(frame: u32) -> Vec<u8> {
        build(frame).bytes
    }

    #[test]
    fn a_well_formed_frame_decodes() {
        let desc = decode(&good(5)).expect("decodes");
        assert_eq!(desc.frame, 5);
        assert_eq!(desc.rgss_version, 3);
        assert_eq!(desc.geometry, [0.0, 0.0, 640.0, 480.0, 0.0, 0.0]);
        assert_eq!(desc.sprites.len(), 2);
        assert_eq!(desc.sprites[0].id, 1);
        assert_eq!(
            desc.sprites[0].props,
            vec![(0, 24.0), (7, 1.0), (10, 180.0)]
        );
        assert_eq!(
            desc.sprites[0].resolved.bitmap,
            Some(Bitmap {
                texture: 101,
                size: [64, 48]
            })
        );
        assert!(desc.sprites[1].resolved.pattern);
        assert_eq!(desc.sprites[1].resolved.smooth, [0, 1]);
        assert!(desc.sprites[1].face.flashing);
        assert_eq!(desc.sprites[1].face.color[3], 0.5);
    }

    #[test]
    fn a_seed_describes_no_frame() {
        let desc = decode(&good(SEED)).expect("decodes");
        assert!(desc.is_seed());
        assert_eq!(desc.sprites.len(), 2);
    }

    fn status(bytes: &[u8]) -> i32 {
        decode(bytes).expect_err("must be refused").status()
    }

    #[test]
    fn a_wrong_magic_is_refused() {
        let mut bytes = good(1);
        bytes[0] ^= 0xff;
        assert_eq!(status(&bytes), 3);
    }

    #[test]
    fn an_unknown_version_is_refused() {
        let mut bytes = good(1);
        bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(status(&bytes), 5);
    }

    #[test]
    fn an_unknown_property_id_is_refused() {
        let mut w = build(1);
        w.i32_at("sprite1.prop0", 999);
        assert_eq!(status(&w.bytes), 9);
    }

    #[test]
    fn a_zero_sprite_id_is_refused() {
        let mut w = build(1);
        w.i32_at("sprite1.id", 0);
        assert_eq!(status(&w.bytes), 8);
    }

    #[test]
    fn a_duplicate_sprite_id_is_refused() {
        let mut w = build(1);
        w.i32_at("sprite2.id", 1);
        assert_eq!(status(&w.bytes), 8);
    }

    #[test]
    fn an_empty_sprite_list_is_refused() {
        let mut w = build(1);
        w.u32_at("sprite_count", 0);
        assert_eq!(status(&w.bytes), 7);
    }

    #[test]
    fn a_truncated_description_is_refused() {
        let bytes = good(1);
        for cut in [4, 40, 72, bytes.len() - 8, bytes.len() - 1] {
            assert_eq!(status(&bytes[..cut]), 2, "cut at {cut}");
        }
    }

    #[test]
    fn trailing_bytes_are_refused() {
        let mut bytes = good(1);
        bytes.push(0);
        assert_eq!(status(&bytes), 6);
    }

    #[test]
    fn a_wrong_trailer_is_refused() {
        let mut bytes = good(1);
        let at = bytes.len() - 4;
        bytes[at..].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(status(&bytes), 4);
    }

    #[test]
    fn an_oversized_description_is_refused() {
        let mut bytes = good(1);
        bytes.resize(MAX_DESC_BYTES + 1, 0);
        assert_eq!(status(&bytes), 1);
    }

    #[test]
    fn a_bad_flag_is_refused() {
        let mut w = build(1);
        w.u32_at("sprite2.pattern", 2);
        assert_eq!(status(&w.bytes), 10);
        let mut w = build(1);
        w.u32_at("sprite2.flash", 7);
        assert_eq!(status(&w.bytes), 10);
    }

    #[test]
    fn every_property_id_the_record_knows_is_accepted() {
        for id in 0..24 {
            assert!(known_prop(id), "sprite prop {id}");
        }
        for id in 100..106 {
            assert!(known_prop(id), "geometry {id}");
        }
        assert!(!known_prop(24));
        assert!(!known_prop(99));
        assert!(!known_prop(106));
        assert!(!known_prop(-1));
    }

    #[test]
    fn a_frame_describes_its_items() {
        let text = crate::run_bytes(&good(7)).expect("runs");
        assert!(
            text.starts_with("frame 7 sprite 1 items=1\n  item 0: op=0"),
            "{text}"
        );
        assert!(text.contains("texture=101"), "{text}");
        assert!(text.contains("sprite 2 items=1"), "{text}");
        assert!(text.contains("texture=102"), "{text}");
        assert!(text.ends_with("frame 7 end sprites=2\n"), "{text}");
        assert_eq!(crate::sprite_ids(), vec![1, 2]);
    }

    #[test]
    fn a_seed_retains_but_describes_nothing() {
        let text = crate::run_bytes(&good(SEED)).expect("runs");
        assert_eq!(text, "");
        assert_eq!(crate::sprite_ids(), vec![1, 2]);
    }

    #[test]
    fn a_refused_frame_changes_nothing() {
        crate::run_bytes(&good(1)).expect("runs");
        let before = crate::sprite_ids();
        let mut w = build(2);
        w.i32_at("sprite1.prop0", 500);
        assert_eq!(crate::run_bytes(&w.bytes).expect_err("refused").status(), 9);
        assert_eq!(crate::sprite_ids(), before);
    }
}
