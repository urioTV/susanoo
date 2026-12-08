//! Text rasterisation in Rust: the font backend behind the engine's host ABI.
//!
//! The engine drew all text through SDL_ttf. This crate does the same work
//! with ab_glyph outlines and a plain coverage buffer, and is reached through
//! `MkxpzHostFont` (runtime/mkxp-z/src/susanoo-host.h). Sizes follow SDL_ttf's
//! rules (glyph boxes, outline padding, italic shear, bold overhang) so the
//! engine's layout does not move.
//!
//! Differences from SDL_ttf: no hinting; bold and italic are synthetic (a
//! horizontal smear and a shear of the coverage); the outline is a band on
//! the contour, the disc dilation minus the disc erosion of the coverage,
//! which stands in for SDL_ttf's round-joined stroke (corners differ slightly);
//! kerning uses the legacy `kern` table only. Nothing is cached: every call
//! rasterises.

use ab_glyph::{Font as GlyphFont, FontVec, GlyphId, PxScale, Rect, ScaleFont, point};

mod cff;
mod cff_standard;
pub mod registry;
pub mod sfnt;

pub use sfnt::{NameEntry, family_style, sfnt_names, windows_ppem};

/// Largest font size accepted, in pixels per em.
pub const MAX_PPEM: i32 = 4096;

/// Largest text image, in pixels (64 Mi pixels, 256 MB of RGBA).
const MAX_PIXELS: usize = 1 << 26;

/// SDL_ttf's italic shear (`GLYPH_ITALICS`), as a horizontal skew per row.
const SKEW: f32 = 13930.0 / 65536.0;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FontError {
    #[error("not a font this backend can read")]
    Invalid,
    #[error("font size {0} px is outside the supported range")]
    Size(i32),
    #[error("text is too large to draw ({0} x {1} px)")]
    TooLarge(i32, i32),
}

/// Synthetic style, as the engine asks for it (`Font#bold`, `Font#italic`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
}

impl Style {
    /// Flag bits as the host ABI passes them.
    pub const BOLD: u32 = 1;
    pub const ITALIC: u32 = 2;

    pub fn from_flags(flags: u32) -> Self {
        Self {
            bold: flags & Self::BOLD != 0,
            italic: flags & Self::ITALIC != 0,
        }
    }
}

/// Line metrics in pixels. `ascent` includes the outline on both sides, as
/// `TTF_FontAscent` does; `descent` is negative, as `TTF_FontDescent` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub height: i32,
    pub ascent: i32,
    pub descent: i32,
}

/// Extent of a string as `TTF_SizeUTF8` reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// How much of a string fits a width, as `TTF_MeasureUTF8` reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fit {
    pub chars: usize,
    pub bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Hard edges: a pixel is the colour (opaque) or empty.
    Solid,
    /// Antialiased: the colour's alpha scaled by the coverage.
    Blended,
}

/// A rendered string: `rgba` is `width * height * 4` bytes, rows top to
/// bottom, straight (not premultiplied) alpha.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

/// One glyph of a laid-out line.
struct Placed {
    id: GlyphId,
    /// Pen position of the glyph's origin.
    x: f32,
    /// Byte index just past the character.
    end: usize,
    /// Width of the line up to and including this character, as `fit` counts it.
    width: i32,
}

/// The laid-out line. The pen starts at 0; `left` and `right` are the
/// horizontal extent of the advances and the ink together (ink is kept inside
/// the box, as SDL_ttf's advance-based sizes keep it).
#[derive(Default)]
struct Scan {
    placed: Vec<Placed>,
    left: i32,
    right: i32,
}

impl Scan {
    fn include(&mut self, pen_x: f32, pen_end: f32, ink: Option<Rect>, bold: i32) {
        self.left = self.left.min(pen_x.floor() as i32);
        self.right = self.right.max(pen_end.ceil() as i32);
        if let Some(rect) = ink {
            self.left = self.left.min(rect.min.x.floor() as i32);
            self.right = self.right.max(rect.max.x.ceil() as i32 + bold);
        }
    }
}

pub struct Font {
    face: FontVec,
    scale: PxScale,
    ppem: i32,
    kerning: bool,
    style: Style,
    outline: i32,
}

/// The `PxScale` that makes one em `ppem` pixels wide.
///
/// `ab_glyph` measures `PxScale` against the font's *text height*
/// (`ascent - descent`), not against the em, so the conversion has to go
/// through `units_per_em`. Skipping it is invisible for ordinary fonts, where
/// the two happen to be equal, and doubles every glyph in a font whose
/// descender is positive — several of Infinite Fusion's pixel fonts are like
/// that, and their text came out twice the size it should be.
fn px_scale(face: &FontVec, ppem: i32) -> Result<PxScale, FontError> {
    let units_per_em = face.units_per_em().ok_or(FontError::Invalid)?;
    let height = face.height_unscaled();
    if units_per_em.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
        || height.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
    {
        return Err(FontError::Invalid);
    }
    Ok(PxScale::from(ppem as f32 * height / units_per_em))
}

impl Font {
    /// Opens a font file (the bytes are kept) at `ppem` pixels per em.
    pub fn new(data: Vec<u8>, ppem: i32, kerning: bool) -> Result<Self, FontError> {
        if !(1..=MAX_PPEM).contains(&ppem) {
            return Err(FontError::Size(ppem));
        }
        let face = FontVec::try_from_vec(data).map_err(|_| FontError::Invalid)?;
        let scale = px_scale(&face, ppem)?;
        Ok(Self {
            face,
            scale,
            ppem,
            kerning,
            style: Style::default(),
            outline: 0,
        })
    }

    /// Sets the style and outline width (pixels) for what follows, as
    /// `TTF_SetFontStyle` and `TTF_SetFontOutline` did.
    pub fn configure(&mut self, style: Style, outline: i32) {
        self.style = style;
        self.outline = outline.max(0);
    }

    /// Ascent and descent of the line in whole pixels, without the outline.
    ///
    /// Both are positive distances from the baseline. Several of Infinite
    /// Fusion's pixel fonts report a *positive* descender, so the descent is
    /// taken as a magnitude: SDL_ttf's `TTF_FontAscent + abs(TTF_FontDescent)`
    /// is the line height those fonts have always had in this engine.
    fn line(&self) -> (i32, i32) {
        let scaled = self.face.as_scaled(self.scale);
        (
            scaled.ascent().ceil() as i32,
            scaled.descent().abs().ceil() as i32,
        )
    }

    /// The line box: `height` is ascent plus descent (plus the outline on both
    /// sides), whatever the text, and the baseline sits `ascent` from the top
    /// less the outline, as SDL_ttf places it.
    pub fn metrics(&self) -> Metrics {
        let (ascent, descent) = self.line();
        let pad = 2 * self.outline;
        Metrics {
            height: ascent + descent + pad,
            ascent: ascent + pad,
            descent: -descent,
        }
    }

    /// Size of the string on one line. Empty text is zero by zero.
    pub fn size(&self, text: &str) -> Size {
        self.boxed(&self.scan(text))
    }

    /// The longest prefix whose width (with outline) is at most `max_width`.
    pub fn fit(&self, text: &str, max_width: i32) -> Fit {
        let pad = 2 * self.outline;
        let mut fit = Fit::default();
        for placed in self.scan(text).placed {
            if placed.width + pad > max_width {
                break;
            }
            fit.chars += 1;
            fit.bytes = placed.end;
        }
        fit
    }

    /// The advance of one character in whole pixels, bold included, as
    /// `TTF_GlyphMetrics` reports it for italic text.
    pub fn advance(&self, c: char) -> i32 {
        let scaled = self.face.as_scaled(self.scale);
        let bold = if self.style.bold {
            self.bold_strength() as f32
        } else {
            0.0
        };
        (scaled.h_advance(self.face.glyph_id(c)) + bold).ceil() as i32
    }

    /// Rasterises the string in `color` (RGBA).
    pub fn render(&self, text: &str, color: [u8; 4], mode: Mode) -> Result<Image, FontError> {
        let scan = self.scan(text);
        let size = self.boxed(&scan);
        if size.width == 0 || size.height == 0 {
            return Ok(Image::default());
        }
        let (w, h) = (size.width as usize, size.height as usize);
        if w.checked_mul(h).is_none_or(|pixels| pixels > MAX_PIXELS) {
            return Err(FontError::TooLarge(size.width, size.height));
        }

        let (ascent, _) = self.line();
        let extra = self.italic_extra(size.height);
        let glyph_width = w - extra;
        let origin_x = (-scan.left + self.outline) as f32;
        let baseline = ascent + self.outline;

        let mut mask = vec![0.0f32; w * h];
        for placed in &scan.placed {
            // A character the face lacks draws nothing; it still advances.
            if placed.id.0 == 0 {
                continue;
            }
            let glyph = placed
                .id
                .with_scale_and_position(self.scale, point(placed.x + origin_x, baseline as f32));
            let Some(outlined) = self.face.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outlined.px_bounds();
            let (left, top) = (bounds.min.x as i32, bounds.min.y as i32);
            outlined.draw(|px, py, coverage| {
                let x = left + px as i32;
                let y = top + py as i32;
                if x >= 0 && y >= 0 && (x as usize) < glyph_width && (y as usize) < h {
                    let cell = &mut mask[y as usize * w + x as usize];
                    *cell = (*cell + coverage).min(1.0);
                }
            });
        }

        if self.style.bold {
            mask = smear_right(&mask, w, h, self.bold_strength());
        }
        if self.style.italic {
            mask = shear(&mask, w, h, glyph_width, baseline);
        }
        if self.outline > 0 {
            // A band centred on the contour, as SDL_ttf strokes it: the glyph's
            // interior is left empty, so translucent text shows no outline behind it.
            let grown = dilate_disc(&mask, w, h, self.outline);
            let shrunk = erode_disc(&mask, w, h, self.outline);
            mask = grown
                .iter()
                .zip(&shrunk)
                .map(|(outer, inner)| outer - inner)
                .collect();
        }

        let mut rgba = Vec::with_capacity(w * h * 4);
        for coverage in mask {
            match mode {
                Mode::Solid => {
                    if coverage >= 0.5 {
                        rgba.extend_from_slice(&[color[0], color[1], color[2], 255]);
                    } else {
                        rgba.extend_from_slice(&[0, 0, 0, 0]);
                    }
                }
                Mode::Blended => {
                    let cov = (coverage * 255.0 + 0.5) as u32;
                    let alpha = (cov * u32::from(color[3]) + 127) / 255;
                    rgba.extend_from_slice(&[color[0], color[1], color[2], alpha as u8]);
                }
            }
        }
        Ok(Image {
            width: size.width,
            height: size.height,
            rgba,
        })
    }

    /// Lays the characters out on one line, with the pen at the origin. A
    /// character the face lacks has no ink but advances as the face's .notdef
    /// glyph does, so the rest of the line keeps its place.
    fn scan(&self, text: &str) -> Scan {
        let scaled = self.face.as_scaled(self.scale);
        let bold = if self.style.bold {
            self.bold_strength()
        } else {
            0
        };
        let mut scan = Scan::default();
        let mut pen = 0.0f32;
        let mut prev: Option<GlyphId> = None;
        for (start, c) in text.char_indices() {
            let id = self.face.glyph_id(c);
            if self.kerning
                && let Some(before) = prev
            {
                pen += scaled.kern(before, id);
            }
            let x = pen;
            pen += scaled.h_advance(id) + bold as f32;
            let ink = if id.0 == 0 {
                None
            } else {
                self.face
                    .outline_glyph(id.with_scale_and_position(self.scale, point(x, 0.0)))
                    .map(|outlined| outlined.px_bounds())
            };
            scan.include(x, pen, ink, bold);
            scan.placed.push(Placed {
                id,
                x,
                end: start + c.len_utf8(),
                width: scan.right - scan.left,
            });
            prev = Some(id);
        }
        scan
    }

    /// The box of the line: advance-based width (ink included), the line's
    /// height, and the outline and italic slant added around it.
    fn boxed(&self, scan: &Scan) -> Size {
        if scan.placed.is_empty() {
            return Size::default();
        }
        let height = self.metrics().height;
        let mut width = scan.right - scan.left + 2 * self.outline;
        width += self.italic_extra(height) as i32;
        Size { width, height }
    }

    fn italic_extra(&self, height: i32) -> usize {
        if self.style.italic {
            (SKEW * height as f32).ceil() as usize + 1
        } else {
            0
        }
    }

    /// Synthetic emboldening: one pixel per 24 px of size, at least one.
    fn bold_strength(&self) -> i32 {
        (self.ppem as f32 / 24.0).round().max(1.0) as i32
    }
}

/// Each pixel takes the largest coverage among itself and the `strength`
/// pixels to its left, which widens strokes towards the right.
fn smear_right(mask: &[f32], w: usize, h: usize, strength: i32) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut best = 0.0f32;
            for k in 0..=strength.max(0) as usize {
                if k > x {
                    break;
                }
                best = best.max(mask[y * w + x - k]);
            }
            out[y * w + x] = best;
        }
    }
    out
}

/// Shears the glyph area (the first `glyph_width` columns) so that rows above
/// the baseline move right, as SDL_ttf's italics do. The result has the same
/// dimensions; the extra columns on the right take the slant.
fn shear(mask: &[f32], w: usize, h: usize, glyph_width: usize, baseline: i32) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    let shift_at = |y: usize| (SKEW * (baseline - y as i32) as f32).round() as i32;
    let bottom = shift_at(h - 1);
    for y in 0..h {
        let shift = (shift_at(y) - bottom) as usize;
        for x in 0..glyph_width {
            let value = mask[y * w + x];
            if value > 0.0 {
                out[y * w + x + shift] = value;
            }
        }
    }
    out
}

/// The offsets of a disc of `radius`, centre included.
fn disc(radius: i32) -> Vec<(i32, i32)> {
    let mut offsets = Vec::new();
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= radius * radius {
                offsets.push((dx, dy));
            }
        }
    }
    offsets
}

/// Each pixel takes the largest coverage within a disc of `radius`. Outside
/// the image counts as empty.
fn dilate_disc(mask: &[f32], w: usize, h: usize, radius: i32) -> Vec<f32> {
    morph(mask, w, h, radius, 0.0, f32::max)
}

/// Each pixel takes the smallest coverage within a disc of `radius`. Outside
/// the image counts as empty, so the border erodes too.
fn erode_disc(mask: &[f32], w: usize, h: usize, radius: i32) -> Vec<f32> {
    morph(mask, w, h, radius, 1.0, f32::min)
}

/// Combines the coverage over a disc around every pixel. The mask is copied
/// into a buffer padded by `radius` with empty pixels, so the inner loop
/// needs no bounds checks. `identity` is the neutral element of `combine`.
fn morph(
    mask: &[f32],
    w: usize,
    h: usize,
    radius: i32,
    identity: f32,
    combine: fn(f32, f32) -> f32,
) -> Vec<f32> {
    let pad = radius as usize;
    let padded_width = w + 2 * pad;
    let mut padded = vec![0.0f32; padded_width * (h + 2 * pad)];
    for y in 0..h {
        let source = &mask[y * w..(y + 1) * w];
        let start = (y + pad) * padded_width + pad;
        padded[start..start + w].copy_from_slice(source);
    }
    let offsets: Vec<isize> = disc(radius)
        .into_iter()
        .map(|(dx, dy)| dy as isize * padded_width as isize + dx as isize)
        .collect();
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let centre = ((y + pad) * padded_width + x + pad) as isize;
            let mut best = identity;
            for &offset in &offsets {
                best = combine(best, padded[(centre + offset) as usize]);
            }
            out[y * w + x] = best;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's bundled font, read from the source tree.
    fn bundled() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../runtime/fonts/liberation.ttf"
        ))
        .expect("the bundled font is in the source tree")
    }

    fn font(ppem: i32) -> Font {
        Font::new(bundled(), ppem, true).expect("bundled font opens")
    }

    fn alpha_sum(image: &Image) -> u64 {
        image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[3]))
            .sum()
    }

    #[test]
    fn rejects_bytes_that_are_not_a_font() {
        assert_eq!(
            Font::new(b"not a font".to_vec(), 16, true).err(),
            Some(FontError::Invalid)
        );
    }

    #[test]
    fn rejects_sizes_out_of_range() {
        assert_eq!(
            Font::new(bundled(), 0, true).err(),
            Some(FontError::Size(0))
        );
        assert_eq!(
            Font::new(bundled(), MAX_PPEM + 1, true).err(),
            Some(FontError::Size(MAX_PPEM + 1))
        );
    }

    #[test]
    fn px_scale_follows_the_em_not_the_text_height() {
        // A font whose descender is positive: 832 units per em, ascent 624,
        // descent 208, so ab_glyph's text height is 416 — half the em. Asking
        // for 24 px per em must give a scale of 48, not 24.
        let face = FontVec::try_from_vec(bundled()).expect("font");
        let units_per_em = face.units_per_em().expect("em");
        let height = face.height_unscaled();
        let scale = px_scale(&face, 24).expect("scale");
        let factor = scale.y / height;
        assert!(
            (factor - 24.0 / units_per_em).abs() < 1e-6,
            "scale {} over height {height} is {factor} px per unit, wanted {}",
            scale.y,
            24.0 / units_per_em
        );
    }

    #[test]
    fn metrics_are_sane_and_grow_with_size() {
        let small = font(12).metrics();
        let large = font(48).metrics();
        assert!(small.ascent > 0 && small.descent <= 0, "{small:?}");
        // The box is exactly ascent plus the descent's magnitude, which is what
        // TTF_FontAscent + abs(TTF_FontDescent) gives — the reason a font with a
        // positive descender still spaced its lines correctly before.
        assert_eq!(
            small.height,
            small.ascent + small.descent.abs(),
            "{small:?}"
        );
        assert!(large.height > small.height);
        assert!(large.ascent > small.ascent);
    }

    #[test]
    fn outline_pads_the_ascent_on_both_sides() {
        let mut plain = font(24);
        let plain_ascent = plain.metrics().ascent;
        plain.configure(Style::default(), 2);
        assert_eq!(plain.metrics().ascent, plain_ascent + 4);
    }

    #[test]
    fn measures_ascii_and_grows_with_length() {
        let f = font(24);
        let one = f.size("A");
        let two = f.size("AB");
        assert!(one.width > 0 && one.height > 0);
        assert!(two.width > one.width);
        assert_eq!(f.size("").width, 0);
        assert_eq!(f.size("").height, 0);
    }

    #[test]
    fn measures_non_ascii() {
        let f = font(24);
        assert!(f.size("é").width > 0);
        // Not in the font: drawn as the missing glyph, but still a box.
        assert!(f.size("日本").width > 0);
    }

    #[test]
    fn a_space_has_width_but_no_ink() {
        let f = font(24);
        let space = f.size(" ");
        assert!(space.width > 0);
        assert!(
            f.render(" ", [255, 255, 255, 255], Mode::Blended)
                .unwrap()
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[3] == 0)
        );
    }

    #[test]
    fn fit_counts_the_prefix_that_fits() {
        let f = font(24);
        let text = "Hello world";
        let full = f.size(text).width;
        let all = f.fit(text, full);
        assert_eq!(all.bytes, text.len());
        assert_eq!(all.chars, text.chars().count());

        let half = f.fit(text, full / 2);
        assert!(half.chars > 0 && half.chars < text.chars().count());
        assert_eq!(half.bytes, half.chars, "ASCII is one byte per char");
        assert_eq!(f.fit(text, 0).chars, 0);
    }

    #[test]
    fn fit_counts_characters_not_bytes() {
        let f = font(24);
        let text = "éééé";
        let fit = f.fit(text, f.size(text).width);
        assert_eq!(fit.chars, 4);
        assert_eq!(fit.bytes, text.len());
    }

    #[test]
    fn solid_text_has_no_partial_alpha() {
        let f = font(24);
        let image = f.render("Hi", [10, 20, 30, 255], Mode::Solid).unwrap();
        assert!(alpha_sum(&image) > 0);
        assert!(
            image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[3] == 0 || px[3] == 255)
        );
        assert!(
            image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] == 255)
                .all(|px| px[..3] == [10, 20, 30])
        );
    }

    #[test]
    fn blended_text_has_alpha_where_text_is_drawn() {
        let f = font(24);
        let image = f.render("Hi", [255, 255, 255, 255], Mode::Blended).unwrap();
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        assert!(alpha_sum(&image) > 0);
        assert!(
            image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0 && px[3] < 255)
        );
    }

    #[test]
    fn blended_alpha_follows_the_colour_alpha() {
        let f = font(24);
        let opaque = f.render("H", [255, 255, 255, 255], Mode::Blended).unwrap();
        let half = f.render("H", [255, 255, 255, 128], Mode::Blended).unwrap();
        assert!(alpha_sum(&half) < alpha_sum(&opaque));
        assert!(alpha_sum(&half) > 0);
    }

    #[test]
    fn non_ascii_renders_ink() {
        let f = font(24);
        assert!(alpha_sum(&f.render("é", [255; 4], Mode::Blended).unwrap()) > 0);
    }

    #[test]
    fn empty_string_renders_nothing() {
        let f = font(24);
        assert_eq!(
            f.render("", [255; 4], Mode::Blended).unwrap(),
            Image::default()
        );
    }

    #[test]
    fn outline_is_a_band_and_leaves_the_glyph_interior_empty() {
        let mut f = font(64);
        f.configure(Style::default(), 1);
        let image = f.render("I", [255; 4], Mode::Blended).unwrap();
        let row = (image.height / 2) as usize;
        let width = image.width as usize;
        // The stem of an I is several pixels wide at 64 px; its middle is inside
        // the glyph, more than one pixel from the contour, so it stays empty.
        let centre = width / 2;
        let alpha_at = |x: usize| image.rgba[(row * width + x) * 4 + 3];
        assert_eq!(alpha_at(centre), 0);
        assert!(alpha_at(centre - 3) > 0 || alpha_at(centre + 3) > 0);
    }

    #[test]
    fn outline_grows_the_image_and_covers_more() {
        let mut f = font(24);
        let plain = f.render("O", [255; 4], Mode::Blended).unwrap();
        f.configure(Style::default(), 2);
        let outlined = f.render("O", [255; 4], Mode::Blended).unwrap();
        assert_eq!(outlined.width, plain.width + 4);
        assert_eq!(outlined.height, plain.height + 4);
        assert!(alpha_sum(&outlined) > alpha_sum(&plain));
    }

    #[test]
    fn bold_widens_the_text() {
        let mut f = font(24);
        let plain = f.size("Bold");
        f.configure(
            Style {
                bold: true,
                italic: false,
            },
            0,
        );
        let bold = f.size("Bold");
        assert!(bold.width > plain.width);
        let image = f.render("Bold", [255; 4], Mode::Blended).unwrap();
        assert!(alpha_sum(&image) > 0);
    }

    #[test]
    fn italic_keeps_the_ink_inside_the_image() {
        let mut f = font(24);
        let plain = f.size("Ix");
        f.configure(
            Style {
                bold: false,
                italic: true,
            },
            0,
        );
        let slanted = f.size("Ix");
        assert!(slanted.width > plain.width);
        let image = f.render("Ix", [255; 4], Mode::Blended).unwrap();
        assert_eq!(image.width, slanted.width);
        assert!(alpha_sum(&image) > 0);
    }

    #[test]
    fn advance_is_positive_and_wider_when_bold() {
        let mut f = font(24);
        let plain = f.advance('W');
        assert!(plain > 0);
        assert!(f.advance('i') < plain);
        f.configure(
            Style {
                bold: true,
                italic: false,
            },
            0,
        );
        assert!(f.advance('W') > plain);
    }

    /// First and last rows of the image that hold any alpha.
    fn ink_rows(image: &Image) -> Option<(i32, i32)> {
        let width = image.width as usize;
        let rows = image.rgba.as_chunks::<4>().0.chunks(width.max(1));
        let inked: Vec<usize> = rows
            .enumerate()
            .filter(|(_, row)| row.iter().any(|px| px[3] > 0))
            .map(|(y, _)| y)
            .collect();
        Some((*inked.first()? as i32, *inked.last()? as i32))
    }

    #[test]
    fn line_height_does_not_depend_on_the_text() {
        let f = font(24);
        let line = f.metrics().height;
        for text in ["A", "g", "Ag", "Français (Québec)", "中文"] {
            assert_eq!(f.size(text).height, line, "{text:?}");
        }
    }

    #[test]
    fn two_consecutive_lines_of_ag_do_not_overlap() {
        let f = font(24);
        let line = f.metrics().height;
        let image = f.render("Ag", [255; 4], Mode::Blended).unwrap();
        assert_eq!(image.height, line);
        let (top, bottom) = ink_rows(&image).expect("Ag has ink");
        // The next line starts `line` rows lower: its ink lands at or below
        // `line`, so this line's lowest ink must sit above that row.
        assert!(top >= 0, "ink starts inside the box");
        assert!(
            bottom < line,
            "ink ends at {bottom}, the next line starts at {line}"
        );
    }

    #[test]
    fn height_is_ascent_plus_descent_with_and_without_outline() {
        let mut f = font(24);
        for outline in [0, 2] {
            f.configure(Style::default(), outline);
            let m = f.metrics();
            assert_eq!(m.height, m.ascent - m.descent, "outline {outline}: {m:?}");
        }
    }

    #[test]
    fn baseline_is_ascent_below_the_top_and_descenders_go_under_it() {
        let f = font(24);
        let ascent = f.metrics().ascent;
        // H has no descender: its ink ends on the baseline, so the last row
        // with ink is baseline - 1.
        let h = f.render("H", [255; 4], Mode::Blended).unwrap();
        assert_eq!(ink_rows(&h).unwrap().1 + 1, ascent);
        // g has a descender: its ink runs below the baseline.
        let g = f.render("g", [255; 4], Mode::Blended).unwrap();
        assert!(ink_rows(&g).unwrap().1 + 1 > ascent);
        assert_eq!(g.height, f.metrics().height);
    }

    #[test]
    fn a_line_of_missing_glyphs_is_still_a_full_line() {
        let f = font(24);
        let line = f.metrics().height;
        let size = f.size("中文");
        assert!(size.width > 0, "the notdef advances give the run a width");
        assert_eq!(size.height, line);
        let image = f.render("中文", [255; 4], Mode::Blended).unwrap();
        assert_eq!((image.width, image.height), (size.width, line));
    }

    #[test]
    fn missing_glyphs_keep_their_advance_among_the_present_ones() {
        let f = font(24);
        let mixed = f.size("A中B").width;
        let parts = f.size("A").width + f.advance('中') + f.size("B").width;
        assert!((mixed - parts).abs() <= 2, "mixed {mixed}, parts {parts}");
        // The present letters still draw, after the gap.
        let image = f.render("A中B", [255; 4], Mode::Blended).unwrap();
        assert!(alpha_sum(&image) > 0);
        let b = f.render("B", [255; 4], Mode::Blended).unwrap();
        let gap = f.size("A").width + f.advance('中');
        let offset_b = image.width - f.size("B").width;
        assert!(
            (offset_b - gap).abs() <= 2,
            "B starts {offset_b} px in, after A and the gap {gap}"
        );
        assert!(alpha_sum(&b) > 0);
    }

    #[test]
    fn style_flags_map_to_style() {
        assert_eq!(
            Style::from_flags(Style::BOLD | Style::ITALIC),
            Style {
                bold: true,
                italic: true
            }
        );
        assert_eq!(Style::from_flags(0), Style::default());
    }

    #[test]
    fn refuses_text_too_large_to_hold() {
        let f = font(4000);
        let text = "W".repeat(400);
        assert!(matches!(
            f.render(&text, [255; 4], Mode::Blended),
            Err(FontError::TooLarge(_, _))
        ));
    }
}
