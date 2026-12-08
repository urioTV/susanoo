//! `Bitmap#draw_text` and `Bitmap#text_size`, ported from `Bitmap::drawText`,
//! `Bitmap::textSize`, `applyShadow`, `blendText` and `utf8_to_ucs2` in
//! `runtime/mkxp-z/src/display/bitmap.cpp` (evidence: `text.cpp`).
//!
//! The C++ facade computes no text and no longer fills a [`TextStyle`] from
//! the `Font` getters: it names the two `Font` objects and the values it still
//! holds, and `bitmap_marshal` builds the packet. This module then does
//! [`draw`] or [`size`], and the bitmap host performs the final `stretchBlt`
//! of the returned [`TextDraw`]. All layout, trim, shadow, outline composite,
//! italic measurement and squeeze happen here, on `susanoo_font::Font`
//! directly.
//!
//! # Layout (`repr(C)`, 88 bytes, align 8, 64-bit pointers)
//!
//! | offset | field               | C type                |
//! |-------:|---------------------|-----------------------|
//! |      0 | `font0`             | `void *`              |
//! |      8 | `font_outline`      | `void *`              |
//! |     16 | `hires_font0`       | `void *`              |
//! |     24 | `hires_font_outline`| `void *`              |
//! |     32 | `bitmap_width`      | `int32_t`             |
//! |     36 | `bitmap_height`     | `int32_t`             |
//! |     40 | `lores_width`       | `int32_t`             |
//! |     44 | `hires_width`       | `int32_t`             |
//! |     48 | `hires_height`      | `int32_t`             |
//! |     52 | `height_reporting`  | `int32_t`             |
//! |     56 | `rect[4]`           | `int32_t[4]` x,y,w,h  |
//! |     72 | `align`             | `int32_t`             |
//! |     76 | `flags`             | `uint32_t` (`FLAG_*`) |
//! |     80 | `rgba[4]`           | `uint8_t[4]`          |
//! |     84 | `outline_rgba[4]`   | `uint8_t[4]`          |
//!
//! Offsets and size are asserted in the tests.
//!
//! # Who fills the packet
//!
//! `bitmap_marshal::text_style` (the inc's `textStyle`, in Rust), asked by
//! `bitmap_host` for `MKXPZ_BITMAP_TEXT` and `MKXPZ_BITMAP_TEXT_SIZE`:
//!
//! * `font0` = the bitmap's `Font` object's plain face (`font_host`'s
//!   `resolve`, a `Box<susanoo_font::Font>`), after its hires multiplier was
//!   set to `info()[10]` — unless the font is `shState->defaultFont()`, which
//!   the engine never changed.
//! * `font_outline` = its outline face when the object's outline flag is set,
//!   else null. The actual outline width is computed here and written into
//!   the font, so the handle is only the face.
//! * `flags`: `FLAG_BOLD`, `FLAG_ITALIC`, `FLAG_SHADOW`, `FLAG_OUTLINE` and
//!   `FLAG_SOLID` from the object's style; `FLAG_FONT_OUTLINE_CROP` and
//!   `FLAG_FONT_KERNING` from the config bits the facade passes
//!   (`MKXPZ_TEXT_*`); `FLAG_HIRES` when the packet carries a hires
//!   counterpart.
//! * `rgba`/`outline_rgba` = the two `Color` objects the facade passes,
//!   clamped to bytes.
//! * `bitmap_width/height` and `lores_width` = the bitmap's size and its
//!   lores counterpart's width (both the host's).
//! * `hires_*`: for a draw on a bitmap with a hires counterpart, that
//!   bitmap's own faces (resolved after its own multiplier was set), its
//!   size, and the redirect is done here.
//! * `height_reporting` = `config().fontHeightReporting`, from the facade.
//! * `rect` and `align` = the rectangle and the `TextAlign` value (0 left,
//!   1 center, 2 right) the caller passed.
//!
//! Result: `Ok(Some(TextDraw))` → upload `pixels` to the renderer store
//! (`width x height`, RGBA8, straight alpha, rows top to bottom), then
//! `stretchBlt(IntRect(dst), tex, IntRect(src), 255, smooth)`.
//! `Ok(None)` → nothing to draw. `Err` → the C++ `throw` (`Exception`).
//!
//! # Deliberate fidelity notes
//!
//! * The blue channel of the outline text colour in step 3 uses the outline's
//!   **green** component (`co.g`), as the C++ does (`c.b = ... co.g * co4`).
//!   Preserved on purpose for pixel exactness.
//! * Float arithmetic is plain `f32` in C++ evaluation order. Builds where the
//!   compiler contracts `a*b + c` into FMA may differ in the last bit.
//! * `OUTLINE_SIZE` is 1; `SQUEEZE_LIMIT` is 0.5.
//! * The `BUG: ... translucent text is broken` debug message is not reproduced
//!   (no logger in this module).
//!
//! # Safety
//!
//! The font pointers in [`TextStyle`] must be null or live `susanoo_font::Font`
//! boxes that nothing else borrows during the call. Within one call the module
//! takes `&mut` only through `configure`, and never holds two references to
//! the same font; `font_outline == font0` is rejected.

use std::ffi::c_void;

use susanoo_font::{Font, Mode, Style};

/// Bold (`Font#bold`).
pub const FLAG_BOLD: u32 = 1 << 0;
/// Italic (`Font#italic`).
pub const FLAG_ITALIC: u32 = 1 << 1;
/// Shadow (`Font#shadow`).
pub const FLAG_SHADOW: u32 = 1 << 2;
/// Outline (`Font#outline`).
pub const FLAG_OUTLINE: u32 = 1 << 3;
/// Solid (hard-edged) text (`Font#isSolid`).
pub const FLAG_SOLID: u32 = 1 << 4;
/// `config().fontOutlineCrop` is true: the top row and left column of the text
/// are cropped when blitted onto the outline (the C++ `outlineCropUndo = 0`).
pub const FLAG_FONT_OUTLINE_CROP: u32 = 1 << 5;
/// `config().fontKerning` (informational here; kerning is set on open).
pub const FLAG_FONT_KERNING: u32 = 1 << 6;
/// The bitmap has a hires counterpart: the text is drawn there instead.
pub const FLAG_HIRES: u32 = 1 << 7;

/// `TextAlign` values.
pub const ALIGN_LEFT: i32 = 0;
pub const ALIGN_CENTER: i32 = 1;
pub const ALIGN_RIGHT: i32 = 2;

/// `OUTLINE_SIZE` in bitmap.cpp.
pub const OUTLINE_SIZE: i32 = 1;
/// `squeezeLimit` in `drawText`.
pub const SQUEEZE_LIMIT: f32 = 0.5;

/// Everything `drawText` and `textSize` read from the bitmap and its font,
/// as `bitmap_marshal` builds it. See the module docs for the layout and for
/// who fills each field.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TextStyle {
    /// `Box<susanoo_font::Font>` for `getFaceHandle(0)`.
    pub font0: *mut c_void,
    /// Font handle for the outline, or null.
    pub font_outline: *mut c_void,
    /// Hires bitmap's font handles, used when `FLAG_HIRES` is set.
    pub hires_font0: *mut c_void,
    pub hires_font_outline: *mut c_void,
    pub bitmap_width: i32,
    pub bitmap_height: i32,
    /// Width of the lores counterpart (`selfLores`), 0 when there is none.
    /// Outline and shadow sizes scale by `bitmap_width / lores_width`.
    pub lores_width: i32,
    pub hires_width: i32,
    pub hires_height: i32,
    /// `config().fontHeightReporting`; 0 uses the normalised line height.
    pub height_reporting: i32,
    /// x, y, w, h of the target rectangle.
    pub rect: [i32; 4],
    /// `TextAlign`: 0 left, 1 center, 2 right.
    pub align: i32,
    /// `FLAG_*` bits.
    pub flags: u32,
    /// Text colour (`colorBytes`), straight RGBA.
    pub rgba: [u8; 4],
    /// Outline colour (`colorBytes`), straight RGBA.
    pub outline_rgba: [u8; 4],
}

/// A text image to upload and blit with `stretchBlt(dst, tex, src, 255, smooth)`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextDraw {
    /// `width * height * 4` bytes, RGBA8, straight alpha, rows top to bottom.
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Destination rectangle x, y, w, h.
    pub dst: [f32; 4],
    /// Source rectangle x, y, w, h inside `pixels`.
    pub src: [f32; 4],
    /// Whether to filter (`squeeze != 1`).
    pub smooth: bool,
}

/// An RGBA image the layout code works on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pixels {
    w: i32,
    h: i32,
    rgba: Vec<u8>,
}

impl Pixels {
    fn at(&self, x: i32, y: i32) -> Option<[u8; 4]> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        Some([
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ])
    }

    fn set(&mut self, x: i32, y: i32, px: [u8; 4]) {
        let i = (y as usize * self.w as usize + x as usize) * 4;
        self.rgba[i..i + 4].copy_from_slice(&px);
    }

    fn blank(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            rgba: vec![0; w as usize * h as usize * 4],
        }
    }
}

impl From<susanoo_font::Image> for Pixels {
    fn from(image: susanoo_font::Image) -> Self {
        Self {
            w: image.width,
            h: image.height,
            rgba: image.rgba,
        }
    }
}

/// Draws `text` into the rectangle of `style`, as `Bitmap::drawText` does.
///
/// # Safety
/// See the module docs: the font pointers must be null or live, unaliased
/// `Font` boxes for the duration of the call.
pub unsafe fn draw(style: &TextStyle, text: &str) -> Result<Option<TextDraw>, String> {
    if !rect_visible(style.bitmap_width, style.bitmap_height, style.rect) {
        return Ok(None);
    }
    if style.flags & FLAG_HIRES != 0 {
        // The hires path: the same call on the hires bitmap, with its rect,
        // dimensions and fonts. `lores_width` points back at this bitmap, as
        // its `selfLores` does, so outline and shadow scale the same way.
        let hires = hires_style(style);
        // SAFETY: forwarded from the caller's contract.
        return unsafe { draw_plain(&hires, text) };
    }
    // SAFETY: forwarded from the caller's contract.
    unsafe { draw_plain(style, text) }
}

/// `Bitmap::textSize`: the box of `text` as `[0, 0, width, height]`.
/// Null font handles give `[0, 0, 0, 0]`.
///
/// # Safety
/// See the module docs.
pub unsafe fn size(style: &TextStyle, text: &str) -> [i32; 4] {
    let flags = style.flags;
    // SAFETY: forwarded from the caller's contract.
    let Ok(font) = (unsafe { font_at(style.font0, flags, 0) }) else {
        return [0; 4];
    };
    let raw = c_string(text);
    let fixed = fixup(text);
    measure(font, flags, style.height_reporting, raw.as_bytes(), &fixed)
}

/// Rejects rectangles `drawText` ignores (the early return at its top).
fn rect_visible(width: i32, height: i32, rect: [i32; 4]) -> bool {
    let [x, y, w, h] = rect;
    !(w <= 0 || h <= 0 || x >= width || y >= height || w < -x || h < -y)
}

/// The text up to its first NUL, as the C string the caller passes.
fn c_string(text: &str) -> &str {
    text.split('\0').next().unwrap_or("")
}

/// `fixupString`: the C string with CR and LF turned into spaces.
fn fixup(text: &str) -> String {
    c_string(text)
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect()
}

/// The hires style, as the C++ redirect computes it (integer arithmetic).
fn hires_style(style: &TextStyle) -> TextStyle {
    let bw = i64::from(style.bitmap_width);
    let bh = i64::from(style.bitmap_height);
    let hw = i64::from(style.hires_width);
    let hh = i64::from(style.hires_height);
    let [x, y, w, h] = style.rect;
    let scale = |v: i32, from: i64, to: i64| (i64::from(v) * to / from) as i32;
    TextStyle {
        font0: style.hires_font0,
        font_outline: style.hires_font_outline,
        hires_font0: std::ptr::null_mut(),
        hires_font_outline: std::ptr::null_mut(),
        bitmap_width: style.hires_width,
        bitmap_height: style.hires_height,
        lores_width: style.bitmap_width,
        hires_width: 0,
        hires_height: 0,
        height_reporting: style.height_reporting,
        rect: [
            scale(x, bw, hw),
            scale(y, bh, hh),
            scale(w, bw, hw),
            scale(h, bh, hh),
        ],
        align: style.align,
        flags: style.flags & !FLAG_HIRES,
        rgba: style.rgba,
        outline_rgba: style.outline_rgba,
    }
}

/// Configures the font with its style and outline, then returns it shared.
/// This mirrors `getFaceHandle` + `setStyle` + `setOutline` in C++.
///
/// # Safety
/// `handle` must be null or a live `Font` box not borrowed elsewhere now.
unsafe fn font_at<'a>(handle: *mut c_void, flags: u32, outline: i32) -> Result<&'a Font, String> {
    if handle.is_null() {
        return Err("bitmap text: no font".to_string());
    }
    // SAFETY: the caller's contract (see above).
    let font = unsafe { &mut *handle.cast::<Font>() };
    font.configure(
        Style {
            bold: flags & FLAG_BOLD != 0,
            italic: flags & FLAG_ITALIC != 0,
        },
        outline,
    );
    Ok(font)
}

/// `utf8_to_ucs2`: the UCS-2 value of the first character, and the byte index
/// just past it. The quirks are kept: a 4-byte lead is read as three bytes,
/// and a failed decode returns 0xFFFF with the end at the start.
fn utf8_to_ucs2(input: &[u8]) -> (u16, usize) {
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let b0 = at(0);
    if b0 == 0 {
        return (0xFFFF, 0);
    }
    if b0 < 0x80 {
        return (u16::from(b0), 1);
    }
    if b0 & 0xE0 == 0xE0 {
        if at(1) == 0 || at(2) == 0 {
            return (0xFFFF, 0);
        }
        let value =
            (u32::from(b0 & 0x0F) << 12) | (u32::from(at(1) & 0x3F) << 6) | u32::from(at(2) & 0x3F);
        return (value as u16, 3);
    }
    if b0 & 0xC0 == 0xC0 {
        if at(1) == 0 {
            return (0xFFFF, 0);
        }
        let value = (u32::from(b0 & 0x1F) << 6) | u32::from(at(1) & 0x3F);
        return (value as u16, 2);
    }
    (0xFFFF, 0)
}

/// `Bitmap::textSize` on the font already configured with `flags`.
/// `ucs_source` is the string whose first character decides the italic advance
/// (the raw text for `size`, the fixed text inside `drawText`).
fn measure(
    font: &Font,
    flags: u32,
    height_reporting: i32,
    ucs_source: &[u8],
    fixed: &str,
) -> [i32; 4] {
    let spaced = format!("{fixed} ");
    let whole = font.size(&spaced);
    let mut w = whole.width;
    let mut h = whole.height;
    w -= font.size(" ").width;

    let (ucs2, end) = utf8_to_ucs2(ucs_source);
    let single = ucs_source.get(end).copied().unwrap_or(0) == 0;
    if flags & FLAG_ITALIC != 0 && single {
        let c = char::from_u32(u32::from(ucs2)).unwrap_or('\u{FFFD}');
        let advance = font.advance(c);
        if advance >= 0 {
            w = advance;
        }
    }

    if height_reporting == 0 {
        if w == 0 {
            h = 0;
        } else {
            let m = font.metrics();
            h = m.height;
            let metric = m.ascent + m.descent.abs();
            if metric > h {
                h = metric;
            }
        }
    }
    [0, 0, w, h]
}

/// The outline or shadow size at this bitmap's scale: `value * width / lores`,
/// or `value` when there is no lores counterpart.
fn scaled(value: i32, style: &TextStyle) -> i32 {
    if style.lores_width > 0 {
        (i64::from(value) * i64::from(style.bitmap_width) / i64::from(style.lores_width)) as i32
    } else {
        value
    }
}

/// The body of `Bitmap::drawText` after the hires redirect.
///
/// # Safety
/// See the module docs.
unsafe fn draw_plain(style: &TextStyle, text: &str) -> Result<Option<TextDraw>, String> {
    let flags = style.flags;
    let [rx, ry, rw, rh] = style.rect;
    let (bw, bh) = (style.bitmap_width, style.bitmap_height);

    let fixed = fixup(text);
    if fixed.is_empty() || fixed == " " {
        return Ok(None);
    }

    let mut c = style.rgba;
    if c[3] == 0 {
        return Ok(None);
    }

    let has_outline = flags & FLAG_OUTLINE != 0;
    let outline = if has_outline {
        scaled(OUTLINE_SIZE, style)
    } else {
        0
    };
    let mut co = style.outline_rgba;
    if has_outline && (c[3] != 255 || co[3] != 255) {
        compose_outline_alpha(&mut co, &mut c);
    }
    let double_outline = 2 * outline;

    if style.font_outline == style.font0 && outline > 0 {
        return Err("bitmap text: the outline font is the text font".to_string());
    }
    // SAFETY: the caller's contract; font0 is held shared for this call.
    let font0 = unsafe { font_at(style.font0, flags, 0)? };

    // Squeezing and placement come from textSize, since it tends to fit rects.
    let (align_w, align_h) = {
        let [_, _, w, h] = measure(
            font0,
            flags,
            style.height_reporting,
            fixed.as_bytes(),
            &fixed,
        );
        (w, h)
    };
    if align_w == 0 {
        return Ok(None);
    }

    // Trim to about double the rect width, as the squeeze would show it.
    let visible = (bw - rx).min(rw);
    let fit_width = (visible as f32 / SQUEEZE_LIMIT) as i32;
    let chars = font0.fit(&fixed, fit_width).chars;
    let trimmed = trim_to(&fixed, chars);

    let mode = if flags & FLAG_SOLID != 0 {
        Mode::Solid
    } else {
        Mode::Blended
    };
    let mut txt = render(font0, trimmed, c, mode)?;

    if flags & FLAG_SHADOW != 0 {
        let offset = scaled(1, style);
        txt = apply_shadow(&txt, c, offset);
    }

    let mut align_x = rx;
    match style.align {
        ALIGN_CENTER => align_x += (rw - (align_w + outline)) / 2,
        ALIGN_RIGHT => align_x += rw - align_w - double_outline,
        _ => {}
    }
    if align_x < rx {
        align_x = rx;
    }
    let mut align_y = ry + ((rh - align_h) / 2) - outline;
    align_y = align_y.max(ry);

    let squeeze = clamp_f32(rw as f32 / align_w as f32, SQUEEZE_LIMIT, 1.0);

    if outline > 0 {
        // SAFETY: the caller's contract; a different object from font0.
        let outline_font = unsafe { font_at(style.font_outline, flags, outline)? };
        let outline_img = render(outline_font, trimmed, co, mode)?;

        let undo = if flags & FLAG_FONT_OUTLINE_CROP != 0 {
            0
        } else {
            outline
        };
        let in_rect = Rect {
            x: outline - undo,
            y: outline - undo,
            w: min3(
                (rw as f32 / squeeze) as i32 - double_outline,
                txt.w - outline,
                outline_img.w - double_outline,
            ) + undo,
            h: min3(
                rh - double_outline,
                txt.h - outline,
                outline_img.h - double_outline,
            ) + undo,
        };
        let out_origin = (double_outline - undo, double_outline - undo);
        let mut out = outline_img;
        blend(
            &txt,
            in_rect,
            c,
            &mut out,
            out_origin,
            co,
            flags & FLAG_SHADOW != 0,
        )?;
        txt = out;
    }

    let mut dest_w = rw.min((txt.w as f32 * squeeze) as i32);
    let mut dest_h = rh.min(txt.h);
    dest_w = dest_w.min(bw - align_x);
    dest_h = dest_h.min(bh - align_y);

    let src_w = (dest_w as f32 / squeeze) as i32;
    let src = [outline, outline, src_w, dest_h];

    Ok(Some(TextDraw {
        width: txt.w as u32,
        height: txt.h as u32,
        pixels: txt.rgba,
        dst: [align_x as f32, align_y as f32, dest_w as f32, dest_h as f32],
        src: [src[0] as f32, src[1] as f32, src[2] as f32, src[3] as f32],
        smooth: squeeze != 1.0,
    }))
}

/// Step 1-3 of the outline colour composition in `drawText`. `co[3]` becomes
/// the outline's layered alpha; `c` takes the composited colour and alpha
/// when the text is translucent.
fn compose_outline_alpha(co: &mut [u8; 4], c: &mut [u8; 4]) {
    // Step 1: the outline alpha, layered onto itself.
    let out_alpha = ((co[3] as i32 * c[3] as i32) / 255) as u8;
    let fa = out_alpha as i32 * 255 + out_alpha as i32 * (255 - out_alpha as i32);
    co[3] = ((fa + 1 + (fa >> 8)) >> 8) as u8;

    if c[3] == 255 {
        return;
    }
    // Step 2: the outline opacity behind the text: four layers in total,
    // the step-1 value plus two more layers.
    let mut out_alpha_full = co[3];
    for _ in 0..2 {
        let fa = out_alpha as i32 * 255 + out_alpha_full as i32 * (255 - out_alpha as i32);
        out_alpha_full = ((fa + 1 + (fa >> 8)) >> 8) as u8;
    }

    // Step 3: the text colour over that outline.
    let co1 = c[3] as i32 * 255;
    let co2 = out_alpha_full as i32 * (255 - c[3] as i32);
    let fa = co1 + co2;
    let fa_inv = 1.0f32 / fa as f32;
    let co3 = co1 as f32 * fa_inv;
    let co4 = co2 as f32 * fa_inv;
    // The blue term reads the outline's green, as the C++ does.
    c[0] = mix(c[0], co[0], co3, co4);
    c[1] = mix(c[1], co[1], co3, co4);
    c[2] = mix(c[2], co[1], co3, co4);
    c[3] = ((fa + 1 + (fa >> 8)) >> 8) as u8;
}

/// `min<int>((a * co3 + b * co4) + 0.001f, 255)`, the float term truncated.
fn mix(a: u8, b: u8, co3: f32, co4: f32) -> u8 {
    let value = (a as f32 * co3 + b as f32 * co4) + 0.001f32;
    (value as i32).min(255) as u8
}

/// `clamp(v, lo, hi)` as the C++ template.
fn clamp_f32(value: f32, lo: f32, hi: f32) -> f32 {
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

fn min3(a: i32, b: i32, c: i32) -> i32 {
    a.min(b).min(c)
}

/// The trimmed text: at most `chars` characters plus four more, as `drawText`
/// cuts a string that is wider than the squeeze limit.
fn trim_to(fixed: &str, chars: usize) -> &str {
    let bytes = fixed.as_bytes();
    if chars == bytes.len() {
        return fixed;
    }
    let mut limit = chars + 4;
    for (i, &b) in bytes.iter().enumerate() {
        if b & 0xC0 != 0x80 {
            if limit == 0 {
                return &fixed[..i];
            }
            limit -= 1;
        }
    }
    fixed
}

fn render(font: &Font, text: &str, color: [u8; 4], mode: Mode) -> Result<Pixels, String> {
    let image = font
        .render(text, color, mode)
        .map_err(|e| format!("Error creating text: {e}"))?;
    if image.width == 0 || image.height == 0 {
        return Err("Error creating text: nothing to draw".to_string());
    }
    Ok(image.into())
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// `applyShadow`: the text with a black shadow offset by `offset` pixels,
/// composed with the bitmap blit equation. The result is `offset` larger in
/// both directions.
fn apply_shadow(input: &Pixels, c: [u8; 4], offset: i32) -> Pixels {
    let (w, h) = (input.w, input.h);
    let mut out = Pixels::blank(w + offset, h + offset);
    let fr = c[0] as f32 / 255.0;
    let fg = c[1] as f32 / 255.0;
    let fb = c[2] as f32 / 255.0;

    for y in 0..h + offset {
        for x in 0..w + offset {
            let src = if y < h && x < w {
                input.at(x, y).unwrap_or([0; 4])
            } else {
                [0; 4]
            };
            // The shadow is the input moved by `offset`, black, keeping its alpha.
            let shd_alpha = if y >= offset && x >= offset {
                input.at(x - offset, y - offset).map_or(0, |p| p[3])
            } else {
                0
            };
            let shd = [0, 0, 0, shd_alpha];

            if x < offset || y < offset {
                out.set(x, y, src);
                continue;
            }
            if x >= w || y >= h {
                out.set(x, y, shd);
                continue;
            }

            let src_a = src[3];
            let shd_a = shd[3];
            if src_a == 255 || shd_a == 0 {
                out.set(x, y, src);
                continue;
            }
            if src_a == 0 && shd_a == 0 {
                out.set(x, y, [0; 4]);
                continue;
            }

            let f_src_a = src_a as f32 / 255.0;
            let f_shd_a = shd_a as f32 / 255.0;
            let co2 = f_shd_a * (1.0 - f_src_a);
            let fa = f_src_a + co2;
            let co3 = f_src_a / fa;

            let r = (clamp_f32(fr * co3, 0.0, 1.0) * 255.0) as u8;
            let g = (clamp_f32(fg * co3, 0.0, 1.0) * 255.0) as u8;
            let b = (clamp_f32(fb * co3, 0.0, 1.0) * 255.0) as u8;
            let a = (clamp_f32(fa, 0.0, 1.0) * 255.0) as u8;
            out.set(x, y, [r, g, b, a]);
        }
    }
    out
}

/// `blendText`: the text composed onto the outline image. `input` is read at
/// `in_rect`, `out` is written at `out_origin`. Errors when a rect leaves an
/// image (the C++ would read out of bounds).
fn blend(
    input: &Pixels,
    in_rect: Rect,
    in_color: [u8; 4],
    out: &mut Pixels,
    out_origin: (i32, i32),
    out_color: [u8; 4],
    has_shadow: bool,
) -> Result<(), String> {
    let (ox, oy) = out_origin;
    let full_txt = in_color;
    let full_out = out_color;

    for i in 0..in_rect.h {
        for j in 0..in_rect.w {
            let (dx, dy) = (ox + j, oy + i);
            let (Some(txt), Some(outp)) = (input.at(in_rect.x + j, in_rect.y + i), out.at(dx, dy))
            else {
                return Err("bitmap text: outline composite out of range".to_string());
            };

            let txt_a = txt[3];
            let out_a = outp[3];
            let new = if txt_a >= in_color[3] {
                if has_shadow { txt } else { full_txt }
            } else if out_a == 0 {
                txt
            } else if txt_a != 0 {
                let co1 = txt_a as i32 * in_color[3] as i32;
                let co2 = out_a.min(out_color[3]) as i32 * (in_color[3] as i32 - txt_a as i32);
                let fa = co1 + co2;
                let fa_inv = 1.0f32 / fa as f32;
                let co3 = co1 as f32 * fa_inv;
                let co4 = co2 as f32 * fa_inv;

                // Shadowed text keeps its own colour; otherwise the text colour.
                let t = if has_shadow { txt } else { in_color };
                let r = mix(t[0], out_color[0], co3, co4);
                let g = mix(t[1], out_color[1], co3, co4);
                let b = mix(t[2], out_color[2], co3, co4);
                let a = (fa / in_color[3] as i32) as u8;
                [r, g, b, a]
            } else if out_a > out_color[3] {
                full_out
            } else {
                outp
            };
            out.set(dx, dy, new);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The engine's bundled font, read from the source tree.
    fn bundled() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../runtime/fonts/liberation.ttf"
        ))
        .expect("the bundled font is in the source tree")
    }

    /// A boxed font the style points at; freed by `Owned::drop`.
    struct Owned(*mut c_void);

    impl Owned {
        fn new(ppem: i32) -> Self {
            let font = Font::new(bundled(), ppem, true).expect("bundled font opens");
            Self(Box::into_raw(Box::new(font)).cast())
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: created by `Box::into_raw` in `new`, freed once.
            drop(unsafe { Box::from_raw(self.0.cast::<Font>()) });
        }
    }

    fn style(font: &Owned, outline: &Owned, bw: i32, bh: i32, rect: [i32; 4]) -> TextStyle {
        TextStyle {
            font0: font.0,
            font_outline: outline.0,
            hires_font0: std::ptr::null_mut(),
            hires_font_outline: std::ptr::null_mut(),
            bitmap_width: bw,
            bitmap_height: bh,
            lores_width: 0,
            hires_width: 0,
            hires_height: 0,
            height_reporting: 0,
            rect,
            align: ALIGN_LEFT,
            flags: 0,
            rgba: [255, 255, 255, 255],
            outline_rgba: [0, 0, 0, 255],
        }
    }

    #[test]
    fn c_layout_matches_the_header() {
        assert_eq!(size_of::<TextStyle>(), 88);
        assert_eq!(offset_of!(TextStyle, font0), 0);
        assert_eq!(offset_of!(TextStyle, font_outline), 8);
        assert_eq!(offset_of!(TextStyle, hires_font0), 16);
        assert_eq!(offset_of!(TextStyle, hires_font_outline), 24);
        assert_eq!(offset_of!(TextStyle, bitmap_width), 32);
        assert_eq!(offset_of!(TextStyle, bitmap_height), 36);
        assert_eq!(offset_of!(TextStyle, lores_width), 40);
        assert_eq!(offset_of!(TextStyle, hires_width), 44);
        assert_eq!(offset_of!(TextStyle, hires_height), 48);
        assert_eq!(offset_of!(TextStyle, height_reporting), 52);
        assert_eq!(offset_of!(TextStyle, rect), 56);
        assert_eq!(offset_of!(TextStyle, align), 72);
        assert_eq!(offset_of!(TextStyle, flags), 76);
        assert_eq!(offset_of!(TextStyle, rgba), 80);
        assert_eq!(offset_of!(TextStyle, outline_rgba), 84);
    }

    #[test]
    fn utf8_to_ucs2_follows_the_c_quirks() {
        assert_eq!(utf8_to_ucs2(b"A"), (0x41, 1));
        assert_eq!(utf8_to_ucs2("é".as_bytes()), (0xE9, 2));
        assert_eq!(utf8_to_ucs2("中".as_bytes()), (0x4E2D, 3));
        // A 4-byte lead is read as three bytes: end lands on the fourth byte.
        let (_, end) = utf8_to_ucs2("😀".as_bytes());
        assert_eq!(end, 3);
        assert_eq!(utf8_to_ucs2(b""), (0xFFFF, 0));
        assert_eq!(utf8_to_ucs2(&[0x80]), (0xFFFF, 0));
    }

    #[test]
    fn fixup_turns_newlines_into_spaces_and_stops_at_nul() {
        assert_eq!(fixup("a\nb\rc"), "a b c");
        assert_eq!(fixup("ab\0cd"), "ab");
    }

    #[test]
    fn trim_keeps_four_extra_characters_when_cut() {
        assert_eq!(trim_to("abcdefgh", 2), "abcdef");
        assert_eq!(trim_to("abc", 3), "abc");
        // Five characters after the four extra: the C counter never reaches zero
        // at a lead byte, so nothing is cut.
        assert_eq!(trim_to("ééééé", 1), "ééééé");
        // Six: the sixth lead byte finds the counter at zero and cuts there.
        assert_eq!(trim_to("éééééé", 1), "ééééé");
    }

    #[test]
    fn visibility_matches_the_early_return() {
        assert!(rect_visible(100, 100, [0, 0, 10, 10]));
        assert!(!rect_visible(100, 100, [0, 0, 0, 10]));
        assert!(!rect_visible(100, 100, [100, 0, 10, 10]));
        assert!(!rect_visible(100, 100, [-5, 0, 3, 10]));
        assert!(rect_visible(100, 100, [-5, 0, 6, 10]));
    }

    #[test]
    fn spaces_and_empty_text_draw_nothing() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let s = style(&f, &o, 200, 50, [0, 0, 100, 24]);
        unsafe {
            assert_eq!(draw(&s, ""), Ok(None));
            assert_eq!(draw(&s, " "), Ok(None));
            assert_eq!(draw(&s, "\n"), Ok(None));
        }
    }

    #[test]
    fn transparent_colour_draws_nothing() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let mut s = style(&f, &o, 200, 50, [0, 0, 100, 24]);
        s.rgba[3] = 0;
        assert_eq!(unsafe { draw(&s, "Hi") }, Ok(None));
    }

    #[test]
    fn size_is_origin_based_and_grows_with_text() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let s = style(&f, &o, 200, 50, [0, 0, 100, 24]);
        let one = unsafe { size(&s, "A") };
        let two = unsafe { size(&s, "AB") };
        assert_eq!(one[0], 0);
        assert_eq!(one[1], 0);
        assert!(one[2] > 0 && one[3] > 0);
        assert!(two[2] > one[2]);
        assert_eq!(unsafe { size(&s, "") }[2], 0);
    }

    #[test]
    fn size_height_uses_the_metrics_floor() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let s = style(&f, &o, 200, 50, [0, 0, 100, 24]);
        let got = unsafe { size(&s, "Ag") }[3];
        let line = unsafe { font_at(f.0, 0, 0) }.unwrap().metrics().height;
        assert_eq!(got, line);
        let mut report = s;
        report.height_reporting = 1;
        // With raw reporting the height is the sized line of the text itself.
        assert_eq!(unsafe { size(&report, "Ag") }[3], line);
    }

    #[test]
    fn italic_single_character_uses_the_advance() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let mut s = style(&f, &o, 200, 50, [0, 0, 100, 24]);
        let font = unsafe { font_at(f.0, 0, 0) }.unwrap();
        let plain = unsafe { size(&s, "W") }[2];
        s.flags |= FLAG_ITALIC;
        let italic = unsafe { size(&s, "W") }[2];
        assert_eq!(italic, font.advance('W'));
        // Without italics, the width is the box of "W " less the space.
        assert_eq!(plain, font.size("W ").width - font.size(" ").width);
    }

    #[test]
    fn draw_produces_a_text_image_inside_the_bitmap() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let s = style(&f, &o, 200, 60, [10, 5, 150, 30]);
        let d = unsafe { draw(&s, "Hello") }.unwrap().expect("text drawn");
        assert_eq!(d.pixels.len(), (d.width * d.height * 4) as usize);
        assert!(d.pixels.chunks(4).any(|px| px[3] > 0));
        // 150 px is wider than "Hello" at 24 px: no squeeze, no smoothing.
        assert!(!d.smooth);
        assert!(d.dst[0] >= 10.0);
        assert!(d.dst[1] >= 5.0);
    }

    #[test]
    fn centre_and_right_move_the_text_right() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let mut s = style(&f, &o, 300, 60, [0, 0, 200, 30]);
        let left = unsafe { draw(&s, "Hi") }.unwrap().unwrap().dst[0];
        s.align = ALIGN_CENTER;
        let centre = unsafe { draw(&s, "Hi") }.unwrap().unwrap().dst[0];
        s.align = ALIGN_RIGHT;
        let right = unsafe { draw(&s, "Hi") }.unwrap().unwrap().dst[0];
        assert!(left < centre && centre < right, "{left} {centre} {right}");
    }

    #[test]
    fn squeeze_applies_when_text_is_wider_than_the_rect() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let s = style(&f, &o, 300, 60, [0, 0, 40, 30]);
        let d = unsafe { draw(&s, "A much longer line of text") }
            .unwrap()
            .unwrap();
        assert!(d.smooth);
        assert!(d.dst[2] <= 40.0);
    }

    #[test]
    fn shadow_grows_the_image_by_its_offset() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let plain = style(&f, &o, 300, 60, [0, 0, 200, 30]);
        let mut shadowed = plain;
        shadowed.flags |= FLAG_SHADOW;
        let a = unsafe { draw(&plain, "Hi") }.unwrap().unwrap();
        let b = unsafe { draw(&shadowed, "Hi") }.unwrap().unwrap();
        assert_eq!(b.width, a.width + 1);
        assert_eq!(b.height, a.height + 1);
    }

    #[test]
    fn outline_adds_its_padding_and_crops_by_default() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let plain = style(&f, &o, 300, 60, [0, 0, 200, 30]);
        let mut outlined = plain;
        outlined.flags |= FLAG_OUTLINE;
        let a = unsafe { draw(&plain, "Hi") }.unwrap().unwrap();
        let b = unsafe { draw(&outlined, "Hi") }.unwrap().unwrap();
        assert_eq!(b.width, a.width + 2 * OUTLINE_SIZE as u32);
        assert_eq!(b.height, a.height + 2 * OUTLINE_SIZE as u32);
        // The source rect starts one outline in, cropped or not; the crop only
        // changes how the text is composed, not the size.
        assert_eq!(b.src[0], OUTLINE_SIZE as f32);
        let mut uncropped = outlined;
        uncropped.flags |= FLAG_FONT_OUTLINE_CROP;
        let c = unsafe { draw(&uncropped, "Hi") }.unwrap().unwrap();
        assert_eq!((c.width, c.height), (b.width, b.height));
    }

    #[test]
    fn hires_redirect_draws_at_the_hires_scale() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let hf = Owned::new(48);
        let ho = Owned::new(48);
        let mut s = style(&f, &o, 100, 30, [0, 0, 100, 30]);
        s.flags |= FLAG_HIRES;
        s.hires_font0 = hf.0;
        s.hires_font_outline = ho.0;
        s.hires_width = 200;
        s.hires_height = 60;
        let d = unsafe { draw(&s, "Hi") }.unwrap().unwrap();
        // Exactly what drawing on the hires bitmap directly gives: its own
        // 48 px font, a 200 x 60 bitmap, the whole rect, and the lores width
        // as the outline's scale reference.
        let mut direct = s;
        direct.font0 = hf.0;
        direct.font_outline = ho.0;
        direct.bitmap_width = 200;
        direct.bitmap_height = 60;
        direct.lores_width = 100;
        direct.rect = [0, 0, 200, 60];
        direct.flags &= !FLAG_HIRES;
        assert_eq!(d, unsafe { draw(&direct, "Hi") }.unwrap().unwrap());
    }

    #[test]
    fn solid_text_has_no_partial_alpha() {
        let f = Owned::new(24);
        let o = Owned::new(24);
        let mut s = style(&f, &o, 300, 60, [0, 0, 200, 30]);
        s.flags |= FLAG_SOLID;
        let d = unsafe { draw(&s, "Hi") }.unwrap().unwrap();
        assert!(d.pixels.chunks(4).all(|px| px[3] == 0 || px[3] == 255));
    }

    #[test]
    fn missing_font_is_an_error_for_draw_and_zero_for_size() {
        let o = Owned::new(24);
        let s = TextStyle {
            font0: std::ptr::null_mut(),
            ..style(&o, &o, 100, 30, [0, 0, 100, 30])
        };
        assert!(unsafe { draw(&s, "Hi") }.is_err());
        assert_eq!(unsafe { size(&s, "Hi") }, [0; 4]);
    }

    #[test]
    fn same_font_for_outline_is_rejected() {
        let f = Owned::new(24);
        let mut s = style(&f, &f, 300, 60, [0, 0, 200, 30]);
        s.flags |= FLAG_OUTLINE;
        assert!(unsafe { draw(&s, "Hi") }.is_err());
    }

    #[test]
    fn shadow_composite_matches_the_blit_equation() {
        // One opaque pixel at (1,1) in a 3x3 image; shadow offset 1.
        let mut input = Pixels::blank(3, 3);
        input.set(1, 1, [200, 100, 50, 255]);
        let out = apply_shadow(&input, [200, 100, 50, 255], 1);
        assert_eq!((out.w, out.h), (4, 4));
        // The input is opaque where it is drawn: copied as is.
        assert_eq!(out.at(1, 1), Some([200, 100, 50, 255]));
        // Outside the input, only the black shadow (alpha 255 at offset (2,2)).
        // (2,2): no input there, the shadow of (1,1) is opaque black.
        assert_eq!(out.at(2, 2), Some([0, 0, 0, 255]));
        // (3,3): beyond the input, the shadow of an empty pixel.
        assert_eq!(out.at(3, 3), Some([0, 0, 0, 0]));
    }

    #[test]
    fn blend_takes_the_text_where_it_is_opaque() {
        let mut txt = Pixels::blank(1, 1);
        txt.set(0, 0, [9, 9, 9, 255]);
        let mut out = Pixels::blank(1, 1);
        out.set(0, 0, [1, 2, 3, 255]);
        blend(
            &txt,
            Rect {
                x: 0,
                y: 0,
                w: 1,
                h: 1,
            },
            [255, 255, 255, 255],
            &mut out,
            (0, 0),
            [0, 0, 0, 255],
            false,
        )
        .unwrap();
        assert_eq!(out.at(0, 0), Some([255, 255, 255, 255]));
    }

    #[test]
    fn blend_out_of_range_is_an_error() {
        let txt = Pixels::blank(1, 1);
        let mut out = Pixels::blank(1, 1);
        let err = blend(
            &txt,
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 1,
            },
            [255; 4],
            &mut out,
            (0, 0),
            [0; 4],
            false,
        );
        assert!(err.is_err());
    }

    #[test]
    fn outline_alpha_composition_keeps_opaque_colours() {
        let mut co = [10, 20, 30, 255];
        let mut c = [200, 100, 50, 255];
        compose_outline_alpha(&mut co, &mut c);
        // Fully opaque text and outline: the text colour is untouched.
        assert_eq!(c, [200, 100, 50, 255]);
        assert_eq!(co[3], 255);
    }

    #[test]
    fn scaled_sizes_follow_integer_division() {
        let mut s = style(&Owned::new(24), &Owned::new(24), 300, 60, [0; 4]);
        assert_eq!(scaled(1, &s), 1);
        s.lores_width = 150;
        assert_eq!(scaled(1, &s), 2);
        s.bitmap_width = 250;
        assert_eq!(scaled(1, &s), 1);
    }
}
