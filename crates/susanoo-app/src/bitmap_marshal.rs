//! The Bitmap facade's text marshalling, moved out of
//! `runtime/mkxp-z/src/display/bitmap-marshal.inc` (deleted): the packet
//! `Bitmap::drawText` and `Bitmap::textSize` used to build there is built
//! here, from the `Font` objects and the bitmap's own state.
//!
//! The engine's facade no longer copies the `Font` getters and the opaque
//! face handles; it names the two `Font` objects (the bitmap's font and, for
//! a hires bitmap, its counterpart's) and hands over the values only the
//! engine still holds: the two `Color` objects, the rectangle, the alignment,
//! the three config values the style depends on (`fontOutlineCrop`,
//! `fontKerning`, `fontHeightReporting`) and whether the font is the engine's
//! default font. Everything that is a rule — which faces to resolve, the
//! `FLAG_*` bits, the hires multiplier, the colour channels clamped to bytes —
//! is decided here.
//!
//! The request carries (`MKXPZ_BITMAP_TEXT` / `MKXPZ_BITMAP_TEXT_SIZE` in
//! the old host ABI):
//!
//! | field        | meaning                                            |
//! |--------------|----------------------------------------------------|
//! | `source`     | the bitmap's `Font` object id                      |
//! | `rect`       | the target rectangle x, y, w, h                    |
//! | `other[0]`   | the hires `Font` object id (0: no hires, textSize) |
//! | `other[1]`   | the alignment (0 left, 1 center, 2 right)          |
//! | `other[2]`   | `MKXPZ_TEXT_*` bits                                |
//! | `other[3]`   | `config().fontHeightReporting`                     |
//! | `values[0..4]`  | the font's colour (red, green, blue, alpha)     |
//! | `values[4..8]`  | its outline colour                              |

use std::ffi::c_void;

use crate::bitmap_host::Request;
use crate::bitmap_text::{
    FLAG_BOLD, FLAG_FONT_KERNING, FLAG_FONT_OUTLINE_CROP, FLAG_HIRES, FLAG_ITALIC, FLAG_OUTLINE,
    FLAG_SHADOW, FLAG_SOLID, OUTLINE_SIZE, TextStyle,
};
use crate::font_host::{STYLE_BOLD, STYLE_ITALIC, STYLE_OUTLINE, STYLE_SHADOW, STYLE_SOLID};

/// The primary font is `shState->defaultFont()`: its hires multiplier is left
/// alone, as the engine never changed the default font's.
pub const DEFAULT_FONT: i32 = 1 << 0;
/// The hires font is `shState->defaultFont()`, with the same consequence.
pub const HIRES_DEFAULT_FONT: i32 = 1 << 1;
/// `config().fontOutlineCrop`.
pub const OUTLINE_CROP: i32 = 1 << 2;
/// `config().fontKerning` (informational: kerning is fixed when a face opens).
pub const KERNING: i32 = 1 << 3;

/// The `Font` objects the packet needs, as `font_host` resolves them. A
/// trait so the packet can be tested without a registry, and so the bitmap
/// host depends on no font internals.
pub trait FontSource {
    /// The `Font` object's style: `font_host`'s `STYLE_*` bits.
    fn style(&self, object: i32) -> Result<i32, String>;
    /// `Font::setHiresMult`, which drops the faces the object resolved.
    fn set_hires_mult(&self, object: i32, mult: f32) -> Result<(), String>;
    /// `Font#getFaceHandle(outline)`: the face handle.
    fn face(&self, object: i32, outline: i32) -> Result<usize, String>;
}

/// The hires counterpart of the bitmap the text goes on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hires {
    /// Its width and height.
    pub size: [i32; 2],
    /// `info()[10]` of it: its width over its lores counterpart's.
    pub mult: f32,
}

/// Everything one `drawText` or `textSize` hands over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRequest {
    /// The bitmap's `Font` object.
    pub font: i32,
    /// The hires bitmap's `Font` object, 0 when there is no hires text.
    pub hires_font: i32,
    /// `MKXPZ_TEXT_*` bits.
    pub flags: i32,
    /// `config().fontHeightReporting`.
    pub height_reporting: i32,
    /// The target rectangle x, y, w, h.
    pub rect: [i32; 4],
    /// 0 left, 1 center, 2 right.
    pub align: i32,
    /// The font's colour, as the `Color` object holds it.
    pub color: [f64; 4],
    /// Its outline colour.
    pub outline_color: [f64; 4],
    /// The bitmap's size.
    pub size: [i32; 2],
    /// Its lores counterpart's width, 0 when it has none.
    pub lores_width: i32,
    /// `info()[10]` of the bitmap: its width over its lores counterpart's.
    pub mult: f32,
    /// The hires counterpart, for a draw (never for a `textSize`).
    pub hires: Option<Hires>,
}

impl TextRequest {
    /// The request the facade sent, with the bitmap's own state filled in by
    /// the host: its size, its lores counterpart's width, its hires
    /// multiplier and — for a draw on a bitmap that has one — the hires
    /// counterpart's size and multiplier.
    pub fn from_packet(
        r: &Request,
        size: [i32; 2],
        lores_width: i32,
        mult: f32,
        hires: Option<Hires>,
    ) -> Self {
        Self {
            font: r.source,
            hires_font: r.other[0],
            flags: r.other[2],
            height_reporting: r.other[3],
            rect: r.rect,
            align: r.other[1],
            color: std::array::from_fn(|i| r.values[i]),
            outline_color: std::array::from_fn(|i| r.values[4 + i]),
            size,
            lores_width,
            mult,
            hires,
        }
    }

    /// Whether one of the `MKXPZ_TEXT_*` bits is set.
    fn has(&self, bit: i32) -> bool {
        self.flags & bit != 0
    }
}

/// Builds the packet `Bitmap::drawText` and `Bitmap::textSize` send, as
/// `textStyle` in the deleted inc did. Only `Err` for a `Font` object the
/// host does not have, which the engine raises as an exception (the facade's
/// font getters did the same).
pub fn text_style(request: &TextRequest, fonts: &dyn FontSource) -> Result<TextStyle, String> {
    let mut style = TextStyle {
        font0: std::ptr::null_mut(),
        font_outline: std::ptr::null_mut(),
        hires_font0: std::ptr::null_mut(),
        hires_font_outline: std::ptr::null_mut(),
        bitmap_width: request.size[0],
        bitmap_height: request.size[1],
        lores_width: request.lores_width,
        hires_width: 0,
        hires_height: 0,
        height_reporting: request.height_reporting,
        rect: request.rect,
        align: request.align,
        flags: 0,
        rgba: [0; 4],
        outline_rgba: [0; 4],
    };

    // fontFaces: the multiplier first (the faces are resolved at the new
    // one), then the plain face and, with an outline, the outline face.
    if !request.has(DEFAULT_FONT) {
        fonts.set_hires_mult(request.font, request.mult)?;
    }
    let style_bits = fonts.style(request.font)?;
    style.font0 = fonts.face(request.font, 0)? as *mut c_void;
    if style_bits & STYLE_OUTLINE != 0 {
        style.font_outline = fonts.face(request.font, OUTLINE_SIZE)? as *mut c_void;
    }

    let mut flags = 0;
    for (style_bit, flag) in [
        (STYLE_BOLD, FLAG_BOLD),
        (STYLE_ITALIC, FLAG_ITALIC),
        (STYLE_SHADOW, FLAG_SHADOW),
        (STYLE_OUTLINE, FLAG_OUTLINE),
        (STYLE_SOLID, FLAG_SOLID),
    ] {
        if style_bits & style_bit != 0 {
            flags |= flag;
        }
    }
    if request.has(OUTLINE_CROP) {
        flags |= FLAG_FONT_OUTLINE_CROP;
    }
    if request.has(KERNING) {
        flags |= FLAG_FONT_KERNING;
    }

    if let Some(hires) = request.hires {
        // The hires bitmap's font already holds this font's attributes (the
        // facade's `setFont`); its own multiplier and faces are still the
        // host's to set, as `fontFaces` did with the hires bitmap's id.
        if !request.has(HIRES_DEFAULT_FONT) {
            fonts.set_hires_mult(request.hires_font, hires.mult)?;
        }
        let hires_bits = fonts.style(request.hires_font)?;
        style.hires_font0 = fonts.face(request.hires_font, 0)? as *mut c_void;
        if hires_bits & STYLE_OUTLINE != 0 {
            style.hires_font_outline = fonts.face(request.hires_font, OUTLINE_SIZE)? as *mut c_void;
        }
        style.hires_width = hires.size[0];
        style.hires_height = hires.size[1];
        flags |= FLAG_HIRES;
    }
    style.flags = flags;

    style.rgba = color_bytes(request.color);
    style.outline_rgba = color_bytes(request.outline_color);

    Ok(style)
}

/// `colorBytes` in the inc: each channel clamped to 0..255 and truncated, as
/// the engine always converted a `Color` for the text module.
pub fn color_bytes(channels: [f64; 4]) -> [u8; 4] {
    channels.map(|channel| clamp_channel(channel) as u8)
}

/// The `clamp<double>(value, 0, 255)` of the inc. A NaN is incomparable to
/// both bounds, so it falls through — and the cast makes it 0, as the C
/// conversion of the same value did.
fn clamp_channel(value: f64) -> f64 {
    value.clamp(0.0, 255.0)
}

#[cfg(test)]
#[path = "bitmap_marshal_tests.rs"]
mod tests;
