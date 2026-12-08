//! Bitmap operations as pure Rust, ported from `runtime/mkxp-z/src/display/bitmap.cpp`.
//!
//! What is here: the argument handling of the blit, fill, gradient, clear and
//! blur calls (rect normalising and clipping, opacity, the blit plan), the kgl
//! CPU passes (invert, compress alpha, subtract, the two shadow shaders), and
//! the animation state of an animated bitmap.
//!
//! What is not here: the host store, the GPU, the tainted-area bookkeeping,
//! GIF decoding, and the hires forwarding. The facade reads pixels from the
//! store, passes slices in, and applies the results. Nothing here touches
//! global state or the clock; the animation takes `now` as an argument.
//!
//! Pixels are RGBA8, four bytes per pixel, row-major, top row first. Sizes are
//! `[width, height]`; rects are `[x, y, w, h]` (lengths may be negative, which
//! mirrors the blit, as in the engine).

/// `[x, y, w, h]`, the engine's `Rect`. A negative `w` or `h` mirrors.
pub type Rect = [i32; 4];

/// The blend modes of `Bitmap::stretchBlt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BltMode {
    /// Plain alpha blend (or copy).
    Normal,
    /// `dst.rgb -= opacity * src.rgb` (the kgl subtract shader).
    KglSubtract,
}

/// A blit after its arguments were clipped and normalised.
///
/// `src` and `dst` are the rects the host should sample and write. `opacity`
/// is the normalised factor from [`norm_opacity`]. `smooth` is passed on.
/// `subtract` selects the kgl pass instead of the GPU blend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlitPlan {
    pub src: Rect,
    pub dst: Rect,
    pub opacity: f32,
    pub smooth: bool,
    pub subtract: bool,
}

impl BlitPlan {
    /// The engine copies instead of blending: normal mode, full opacity, and
    /// the destination has no tainted pixels under it.
    ///
    /// `dest_tainted` is the facade's `touchesTaintedArea(dst)` answer.
    pub fn is_copy(&self, dest_tainted: bool) -> bool {
        !self.subtract && self.opacity == 1.0 && !dest_tainted
    }
}

/// The normalised rect: non-negative `w` and `h`, with `x`/`y` moved to the
/// corner (C++ `normalizedRect`).
pub fn normalise(rect: Rect) -> Rect {
    let [mut x, mut y, mut w, mut h] = rect;
    if w < 0 {
        w = w.saturating_neg();
        x = x.saturating_sub(w);
    }
    if h < 0 {
        h = h.saturating_neg();
        y = y.saturating_sub(h);
    }
    [x, y, w, h]
}

/// One axis of `shrinkRects(float &...)`, in `f32` as the engine computes it.
///
/// Returns `true` when the blit lies outside the bitmap. Outputs are written
/// only when the rect is clipped or `normalize` is set, as in the original.
fn shrink_f32(
    source_pos: &mut f32,
    source_len: &mut f32,
    s_bitmap_len: i32,
    dest_pos: &mut f32,
    dest_len: &mut f32,
    normalize: bool,
) -> bool {
    let s_bitmap = s_bitmap_len as f32;
    let mut s_start = if *source_len > 0.0 {
        *source_pos
    } else {
        *source_len + *source_pos
    };
    let mut s_end = if *source_len > 0.0 {
        *source_len + *source_pos
    } else {
        *source_pos
    };
    let mut s_length = s_end - s_start;

    if s_start >= 0.0 && s_end < s_bitmap {
        return false;
    }
    if s_start >= s_bitmap || s_end < 0.0 {
        return true;
    }

    let mut d_start = if *dest_len > 0.0 {
        *dest_pos
    } else {
        *dest_len + *dest_pos
    };
    let mut d_end = if *dest_len > 0.0 {
        *dest_len + *dest_pos
    } else {
        *dest_pos
    };
    let mut d_length = d_end - d_start;

    // Past the right edge: cut the source, and the matching share of the dest.
    let delta = s_end - s_bitmap;
    if delta > 0.0 {
        let d_delta = (delta / s_length) * d_length;
        s_length -= delta;
        s_end = s_bitmap;
        d_end -= d_delta;
        d_length -= d_delta;
    }
    // Past the left edge: the same, from the start.
    if s_start < 0.0 {
        let d_delta = (s_start / s_length) * d_length;
        s_length += s_start;
        s_start = 0.0;
        d_start -= d_delta;
        d_length += d_delta;
    }

    if !normalize {
        *source_pos = if *source_len > 0.0 { s_start } else { s_end };
        *source_len = if *source_len > 0.0 {
            s_length
        } else {
            -s_length
        };
        *dest_pos = if *dest_len > 0.0 { d_start } else { d_end };
        *dest_len = if *dest_len > 0.0 { d_length } else { -d_length };
    } else {
        // The source is made positive (it is sampled from a mega surface);
        // the dest keeps the mirror it had relative to the source.
        let same_sign = (*dest_len > 0.0) == (*source_len > 0.0);
        *dest_pos = if same_sign { d_start } else { d_end };
        *dest_len = if same_sign { d_length } else { -d_length };
        *source_pos = s_start;
        *source_len = s_length;
    }

    false
}

/// One axis of the integer `shrinkRects`: clip `source` to its bitmap, then
/// clip `dest` to its bitmap, both in `f32`, then round. Returns `true` to skip.
fn shrink_axis(
    source_pos: &mut i32,
    source_len: &mut i32,
    s_bitmap_len: i32,
    dest_pos: &mut i32,
    dest_len: &mut i32,
    d_bitmap_len: i32,
) -> bool {
    let mut fsp = *source_pos as f32;
    let mut fsl = *source_len as f32;
    let mut fdp = *dest_pos as f32;
    let mut fdl = *dest_len as f32;

    let mut skip = shrink_f32(&mut fsp, &mut fsl, s_bitmap_len, &mut fdp, &mut fdl, true);
    if !skip {
        skip = shrink_f32(&mut fdp, &mut fdl, d_bitmap_len, &mut fsp, &mut fsl, false);
    }

    *source_pos = fsp.round() as i32;
    *source_len = fsl.round() as i32;
    *dest_pos = fdp.round() as i32;
    *dest_len = fdl.round() as i32;

    skip || *source_len == 0 || *dest_len == 0
}

/// Clip a source rect and its dest rect to their bitmaps, in place, as
/// `Bitmap::stretchBlt` does. Returns `true` when nothing is to be drawn.
///
/// `source` is clipped to `src_size`, and `dest` to `dst_size`; the dest is
/// scaled by the same factor as the source. Each axis is done in turn (x, then
/// y), so `source[0..2]`, `dest[0..2]` and `src_size[0]` / `dst_size[0]` go
/// together, and likewise for y.
///
/// One addition to the engine: after rounding, a rect still outside its
/// bitmap (possible only past 2^24 pixels, where `f32` loses integers) makes
/// the call skip instead of sampling outside the buffer.
pub fn shrink_rects(
    source: &mut Rect,
    dest: &mut Rect,
    src_size: [i32; 2],
    dst_size: [i32; 2],
) -> bool {
    let [sx, sy, sw, sh] = source;
    let [dx, dy, dw, dh] = dest;

    if shrink_axis(sx, sw, src_size[0], dx, dw, dst_size[0]) {
        return true;
    }
    if shrink_axis(sy, sh, src_size[1], dy, dh, dst_size[1]) {
        return true;
    }

    !span_inside(source[0], source[2], src_size[0])
        || !span_inside(source[1], source[3], src_size[1])
        || !span_inside(dest[0], dest[2], dst_size[0])
        || !span_inside(dest[1], dest[3], dst_size[1])
}

/// Whether `pos, len` (either sign) covers only `0..bitmap`.
fn span_inside(pos: i32, len: i32, bitmap: i32) -> bool {
    let (lo, hi) = if len >= 0 {
        (pos as i64, pos as i64 + len as i64)
    } else {
        (pos as i64 + len as i64, pos as i64)
    };
    lo >= 0 && hi <= bitmap as i64
}

/// The factor of a blit of `opacity` (clamped to `0..=255`) in `mode`
/// (C++ `bltNormOpacity`). Normal mode divides by 255; kgl subtract by 256,
/// and is exactly 1 at 255.
pub fn norm_opacity(mode: BltMode, opacity: i32) -> f32 {
    let opacity = opacity.clamp(0, 255);
    match mode {
        BltMode::Normal => opacity as f32 / 255.0,
        BltMode::KglSubtract => {
            if opacity >= 255 {
                1.0
            } else {
                opacity as f32 / 256.0
            }
        }
    }
}

/// The argument side of `Bitmap::stretchBlt`: clamp the opacity, skip a
/// normal blit that would draw nothing, normalise the factor, and clip the
/// rects. `None` means the call draws nothing.
///
/// The facade still does the hires forwarding and the source sync before the
/// store is read, and chooses between copy and blend with
/// [`BlitPlan::is_copy`].
pub fn blit_plan(
    source: Rect,
    dest: Rect,
    src_size: [i32; 2],
    dst_size: [i32; 2],
    opacity: i32,
    smooth: bool,
    mode: BltMode,
) -> Option<BlitPlan> {
    let opacity = opacity.clamp(0, 255);
    if opacity == 0 && mode == BltMode::Normal {
        return None;
    }
    let factor = norm_opacity(mode, opacity);

    let (mut src, mut dst) = (source, dest);
    if shrink_rects(&mut src, &mut dst, src_size, dst_size) {
        return None;
    }

    Some(BlitPlan {
        src,
        dst,
        opacity: factor,
        smooth,
        subtract: mode == BltMode::KglSubtract,
    })
}

/// The colour of a fill, each channel clamped to `0..=1`.
pub fn fill_color(color: [f32; 4]) -> [f32; 4] {
    color.map(|c| c.clamp(0.0, 1.0))
}

/// Whether a fill clears the tainted area (alpha 0) rather than adding to it.
pub fn fill_clears_taint(color: [f32; 4]) -> bool {
    color[3] == 0.0
}

/// Whether `gradientFillRect` does nothing for this rect (the engine's test,
/// including its `w < -x` / `h < -y` clause, which is kept as written).
pub fn gradient_is_empty(rect: Rect, size: [i32; 2]) -> bool {
    let [x, y, w, h] = rect;
    w <= 0
        || h <= 0
        || x >= size[0]
        || y >= size[1]
        || w < x.saturating_neg()
        || h < y.saturating_neg()
}

/// The radial blur arguments, clamped as the engine does: angle `0..=359`,
/// divisions `2..=100`.
pub fn radial_blur_args(angle: i32, divisions: i32) -> (i32, i32) {
    (angle.clamp(0, 359), divisions.clamp(2, 100))
}

/// Maps a rect in this bitmap to the same area of its hires copy, using the
/// engine's integer arithmetic (`x * hires / size`). `None` when the size
/// has a zero dimension.
pub fn scale_rect_to_hires(rect: Rect, size: [i32; 2], hires: [i32; 2]) -> Option<Rect> {
    if size[0] == 0 || size[1] == 0 {
        return None;
    }
    let map = |v: i32, to: i32, from: i32| (v as i64 * to as i64 / from as i64) as i32;
    Some([
        map(rect[0], hires[0], size[0]),
        map(rect[1], hires[1], size[1]),
        map(rect[2], hires[0], size[0]),
        map(rect[3], hires[1], size[1]),
    ])
}

/// The bytes of a `w * h` RGBA buffer, or `None` if a size is negative or
/// the product overflows.
fn frame_bytes(size: [i32; 2]) -> Option<usize> {
    let [w, h] = size;
    if w < 0 || h < 0 {
        return None;
    }
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

/// Whether `pixels` holds at least `size` pixels.
fn buffer_fits(pixels: &[u8], size: [i32; 2]) -> bool {
    frame_bytes(size).is_some_and(|n| pixels.len() >= n)
}

/// Return code of the shadow passes: done.
pub const SHADOW_DONE: i32 = 1;
/// Return code of the shadow passes: the row or column is outside the bitmap,
/// or sits on its centre line.
pub const SHADOW_OUT_OF_RANGE: i32 = 111;
/// Return code of the shadow passes: the pixel slice is shorter than the size
/// says. Not in the engine; nothing is written.
pub const SHADOW_BAD_BUFFER: i32 = 0;

/// Bias the engine adds to the end of a shadow edge: a `float` literal
/// (`0.2f`) widened to `double`.
const SHADOW_BIAS: f64 = 0.2f32 as f64;

/// `clamp` from `util.h`: `min` wins below, `max` above.
fn clamp_f64(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// Byte offset of pixel `(x, y)` in a `w * h` RGBA buffer, if inside it.
fn px_offset(w: i64, h: i64, x: i64, y: i64) -> Option<usize> {
    if x < 0 || y < 0 || x >= w || y >= h {
        None
    } else {
        Some(((y * w + x) * 4) as usize)
    }
}

/// Zero a whole pixel (all four bytes, as the engine's `memset` does).
fn zero_px(pixels: &mut [u8], w: i64, h: i64, x: i64, y: i64) {
    if let Some(o) = px_offset(w, h, x, y) {
        pixels[o..o + 4].fill(0);
    }
}

/// Scale a pixel's RGB by `j / 4` (the soft shadow edge). Alpha is kept.
fn scale_px(pixels: &mut [u8], w: i64, h: i64, x: i64, y: i64, j: i64) {
    if let Some(o) = px_offset(w, h, x, y) {
        let factor = j as f64 / 4.0;
        for c in &mut pixels[o..o + 3] {
            *c = (*c as f64 * factor).round() as u8;
        }
    }
}

/// Invert the RGB of every pixel; alpha is kept. A trailing partial pixel is
/// left alone.
pub fn kgl_invert(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        for c in &mut px[..3] {
            *c = !*c;
        }
    }
}

/// Premultiply: each RGB channel becomes `round(alpha / 255 * channel)` in
/// `f32`, and alpha becomes 0.
pub fn kgl_compress_alpha(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3] as f32 / 255.0;
        for c in &mut px[..3] {
            *c = (a * *c as f32).round() as u8;
        }
        px[3] = 0;
    }
}

/// One pixel of the subtract pass: `dst.rgb = max(0, dst - factor * src)`,
/// rounded half away from zero, and alpha 255 (as `bltFilter`).
fn subtract_pixel(dst: &mut [u8], src: &[u8], factor: f32) {
    for i in 0..3 {
        let value = dst[i] as f32 - factor * src[i] as f32;
        dst[i] = if value > 0.0 {
            value.round().min(255.0) as u8
        } else {
            0
        };
    }
    dst[3] = 255;
}

/// The kgl subtract blit: for each pixel of `plan.dst`, subtract the sampled
/// pixel of `src` from `dst`, scaled by `plan.opacity`.
///
/// Sampling is nearest-neighbour at the centre of each dest pixel, as the
/// engine does. A dest pixel whose sample lies outside `src` is skipped. Both
/// buffers are checked for length; a short buffer draws nothing.
///
/// `src` and `dst` cannot alias (the borrow checker enforces it). For a
/// self-blit the facade passes a copy of the source.
pub fn kgl_subtract(
    dst: &mut [u8],
    dst_size: [i32; 2],
    src: &[u8],
    src_size: [i32; 2],
    plan: &BlitPlan,
) {
    if !buffer_fits(dst, dst_size) || !buffer_fits(src, src_size) {
        return;
    }
    let [dx0, dy0, dw, dh] = plan.dst;
    let [sx0, sy0, sw, sh] = plan.src;
    if dw <= 0 || dh <= 0 {
        return;
    }
    let (dwi, dhi) = (dst_size[0] as i64, dst_size[1] as i64);
    let (swi, shi) = (src_size[0] as i64, src_size[1] as i64);

    for y in 0..dh as i64 {
        for x in 0..dw as i64 {
            let tx = dx0 as i64 + x;
            let ty = dy0 as i64 + y;
            let sx = sx0 as i64 + ((x as f64 + 0.5) * sw as f64 / dw as f64).floor() as i64;
            let sy = sy0 as i64 + ((y as f64 + 0.5) * sh as f64 / dh as f64).floor() as i64;
            if sx < 0 || sy < 0 || sx >= swi || sy >= shi {
                continue;
            }
            let (Some(d), Some(s)) = (px_offset(dwi, dhi, tx, ty), px_offset(swi, shi, sx, sy))
            else {
                continue;
            };
            subtract_pixel(&mut dst[d..d + 4], &src[s..s + 4], plan.opacity);
        }
    }
}

/// Arguments of the horizontal shadow: the shadow runs along row `y` from
/// the edge at `x1` (top) to the edge at `x2` (bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowH {
    pub x1: i32,
    pub x2: i32,
    pub y: i32,
    pub soft: bool,
}

/// Arguments of the vertical shadow: the shadow runs along column `x` from
/// the edge at `y1` to the edge at `y2`. `wall` keeps the shadow off the
/// part that is on the wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowV {
    pub y1: i32,
    pub y2: i32,
    pub x: i32,
    pub wall: bool,
    pub soft: bool,
}

/// The kgl horizontal shadow shader on a `size` RGBA buffer.
///
/// Returns [`SHADOW_OUT_OF_RANGE`] when `y` is outside the bitmap or on its
/// centre row, [`SHADOW_DONE`] otherwise (including an empty bitmap), and
/// [`SHADOW_BAD_BUFFER`] when the slice is too short.
///
/// The edge bounds are copied from the shader, so some of them are looser than
/// the geometry (noted where they occur). They are not changed.
pub fn kgl_shadow_h(pixels: &mut [u8], size: [i32; 2], args: ShadowH) -> i32 {
    let ShadowH { x1, x2, y, soft } = args;
    let (w, h) = (size[0], size[1]);

    if y < 0 || y >= h || y == h / 2 {
        return SHADOW_OUT_OF_RANGE;
    }
    if w <= 0 || h <= 0 {
        return SHADOW_DONE;
    }
    if !buffer_fits(pixels, size) {
        return SHADOW_BAD_BUFFER;
    }

    let x1 = x1.clamp(0, w - 1) as i64;
    let x2 = x2.clamp(0, w - 1) as i64;
    let (wi, hi) = (w as i64, h as i64);
    let xc = wi / 2;
    let yc = hi / 2;
    let yi = y as i64;

    let dy = (yi - yc) as f64;
    let slope1 = (x1 - xc) as f64 / dy;
    let slope2 = (x2 - xc) as f64 / dy;

    let (row_start, row_end) = if yi < yc { (0, yi - 1) } else { (yi, hi - 1) };

    for i in row_start..=row_end {
        let di = (i - yc) as f64;
        let x_start_raw = (slope1 * di + xc as f64).round();
        let x_end_raw = (slope2 * di + xc as f64 + SHADOW_BIAS).round();

        let x_start = clamp_f64(x_start_raw, 0.0, wi as f64 + 3.0) as i64;
        // The upper bound is the shader's, not the geometry's (kept as is).
        let x_end_hi = if x2 < xc {
            x2 as f64 - 1.0
        } else {
            wi as f64 - 1.0
        };
        let x_end = clamp_f64(x_end_raw, -4.0, x_end_hi) as i64;

        if x_start <= x_end {
            for x in x_start..=x_end {
                zero_px(pixels, wi, hi, x, i);
            }
        }

        if soft {
            for j in (1..=3).rev() {
                let xs = x_start - j;
                let skip = (if x1 < xc { xs < 0 } else { xs < x1 })
                    || (if x2 < xc { xs >= x2 } else { xs >= wi });
                if !skip {
                    scale_px(pixels, wi, hi, xs, i, j);
                }
            }

            if x2 != xc {
                for j in 1..=3 {
                    let skip = (if x1 < xc { x_end < -j } else { x_end < x1 - j })
                        || (if x2 < xc {
                            x_end >= x2 - j
                        } else {
                            x_end >= wi - j
                        });
                    if !skip {
                        scale_px(pixels, wi, hi, x_end + j, i, j);
                    }
                }
            }
        }
    }

    SHADOW_DONE
}

/// The kgl vertical shadow shader on a `size` RGBA buffer.
///
/// Returns [`SHADOW_OUT_OF_RANGE`] when `x` is outside the bitmap or on its
/// centre column, [`SHADOW_DONE`] otherwise, and [`SHADOW_BAD_BUFFER`] when the
/// slice is too short.
///
/// The engine checks `x` against the height, not the width (`x >= h`). That
/// check is kept, so `x` in `w..h` returns `SHADOW_DONE` and changes nothing.
/// The column loop is empty there, so the result is the same as checking the
/// width.
pub fn kgl_shadow_v(pixels: &mut [u8], size: [i32; 2], args: ShadowV) -> i32 {
    let ShadowV {
        y1,
        y2,
        x,
        wall,
        soft,
    } = args;
    let (w, h) = (size[0], size[1]);

    if x < 0 || x >= h || x == w / 2 {
        return SHADOW_OUT_OF_RANGE;
    }
    if w <= 0 || h <= 0 {
        return SHADOW_DONE;
    }
    if !buffer_fits(pixels, size) {
        return SHADOW_BAD_BUFFER;
    }

    let y1 = y1.clamp(0, h - 1) as i64;
    let y2 = y2.clamp(0, h - 1) as i64;
    let (wi, hi) = (w as i64, h as i64);
    let xc = wi / 2;
    let yc = hi / 2;
    let xi = x as i64;

    let dx = (xi - xc) as f64;
    let slope1 = (y1 - yc) as f64 / dx;
    let slope2 = (y2 - yc) as f64 / dx;

    let (col_start, col_end) = if xi < xc { (0, xi - 1) } else { (xi, wi - 1) };

    for i in col_start..=col_end {
        let di = (i - xc) as f64;
        let y_start_raw = (slope1 * di + yc as f64).round();
        let y_end_raw = (slope2 * di + yc as f64 + SHADOW_BIAS).round();

        let y_start = if wall && y1 >= yc {
            y1
        } else {
            clamp_f64(y_start_raw, 0.0, hi as f64 + 3.0) as i64
        };
        // The upper bound is the shader's, not the geometry's (kept as is).
        let y_end = if wall && y2 >= yc {
            y2 - 1
        } else {
            let y_end_hi = if y2 < yc {
                y2 as f64 - 1.0
            } else {
                hi as f64 - 1.0
            };
            clamp_f64(y_end_raw, -4.0, y_end_hi) as i64
        };

        if y_start <= y_end {
            for j in y_start..=y_end {
                zero_px(pixels, wi, hi, i, j);
            }
        }

        if soft {
            if !wall || y1 < yc {
                for j in (1..=3).rev() {
                    let ys = y_start - j;
                    let skip = (if y1 < yc { ys < 0 } else { ys < y1 })
                        || (if y2 < yc { ys >= y2 } else { ys >= hi });
                    if !skip {
                        scale_px(pixels, wi, hi, i, ys, j);
                    }
                }
            }

            if y2 != yc && (!wall || y2 < yc) {
                for j in 1..=3 {
                    let skip = (if y1 < yc { y_end < -j } else { y_end < y1 - j })
                        || (if y2 < yc {
                            y_end >= y2 - j
                        } else {
                            y_end >= hi - j
                        });
                    if !skip {
                        scale_px(pixels, wi, hi, i, y_end + j, j);
                    }
                }
            }
        }
    }

    SHADOW_DONE
}

/// Errors of the animation operations. Each maps to an engine exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnimError {
    /// The bitmap is static; the operation needs an animation (the engine's
    /// `GUARD_UNANIMATED`).
    NotAnimated,
    /// The bitmap is already animated.
    AlreadyAnimated,
    /// The size has a negative side or its byte count overflows.
    BadSize([i32; 2]),
    /// A frame's size differs from the bitmap's.
    SizeMismatch { expected: [i32; 2], got: [i32; 2] },
    /// A pixel buffer is not `w * h * 4` bytes long.
    BadLength { expected: usize, got: usize },
    /// The last frame cannot be removed.
    LastFrame,
    /// An animation needs at least one frame.
    NoFrames,
}

/// The byte length of a frame, or an error if the size is unusable.
fn check_size(size: [i32; 2]) -> Result<usize, AnimError> {
    frame_bytes(size).ok_or(AnimError::BadSize(size))
}

/// Errors unless `len` is the byte length of a frame of `size`.
fn check_len(size: [i32; 2], len: usize) -> Result<(), AnimError> {
    let expected = check_size(size)?;
    if len == expected {
        Ok(())
    } else {
        Err(AnimError::BadLength { expected, got: len })
    }
}

/// The animation state of one bitmap, as `Bitmap::animation` holds it.
///
/// A bitmap starts static (one frame, held by the host store). It becomes
/// animated when its first frame is added, and goes back to static when only
/// one frame is left. `size` is the bitmap's size in both states.
///
/// Time is in seconds, as the caller's clock reads it. Frame positions are
/// advanced from elapsed time (`play_time`), not counted per call, so a late
/// [`Animation::update`] skips frames just as the engine does.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    size: [i32; 2],
    enabled: bool,
    playing: bool,
    needs_reset: bool,
    looping: bool,
    frames: Vec<Vec<u8>>,
    fps: f32,
    last_frame: i32,
    start_time: f64,
    play_time: f64,
}

impl Animation {
    /// A static bitmap of `size`: no frames, not playing, looping, fps 0.
    pub fn new(size: [i32; 2]) -> Self {
        Self {
            size,
            enabled: false,
            playing: false,
            needs_reset: false,
            looping: true,
            frames: Vec::new(),
            fps: 0.0,
            last_frame: 0,
            start_time: 0.0,
            play_time: 0.0,
        }
    }

    /// An animated bitmap from existing frames (the engine's copy of an
    /// animated bitmap). Stopped at frame 0.
    pub fn from_frames(
        size: [i32; 2],
        frames: Vec<Vec<u8>>,
        fps: f32,
        looping: bool,
    ) -> Result<Self, AnimError> {
        if frames.is_empty() {
            return Err(AnimError::NoFrames);
        }
        for frame in &frames {
            check_len(size, frame.len())?;
        }
        Ok(Self {
            enabled: true,
            frames,
            fps,
            looping,
            ..Self::new(size)
        })
    }

    /// The bitmap's size.
    pub fn size(&self) -> [i32; 2] {
        self.size
    }

    /// Whether the bitmap is animated (has frames of its own).
    pub fn is_animated(&self) -> bool {
        self.enabled
    }

    /// The frames' pixels. Empty while the bitmap is static.
    pub fn frames(&self) -> &[Vec<u8>] {
        &self.frames
    }

    /// `numFrames`: 1 while static, else the frame count.
    pub fn num_frames(&self) -> i32 {
        if self.enabled {
            self.frames.len() as i32
        } else {
            1
        }
    }

    /// Whether playback is running (the engine's `playing` flag, not the
    /// frame position).
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// The frame rate; 0 means the frame position does not move with time.
    pub fn fps(&self) -> f32 {
        self.fps
    }

    /// The loop flag. Set on static bitmaps too; it takes effect once they
    /// animate.
    pub fn looping(&self) -> bool {
        self.looping
    }

    /// Set the loop flag.
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Check that a frame of `frame_size` fits the bitmap. Call it before
    /// [`Animation::create_animated`] so a bad frame does not turn a static
    /// bitmap into an animated one.
    pub fn frame_fits(&self, frame_size: [i32; 2]) -> Result<(), AnimError> {
        if frame_size == self.size {
            Ok(())
        } else {
            Err(AnimError::SizeMismatch {
                expected: self.size,
                got: frame_size,
            })
        }
    }

    /// Make a static bitmap animated, with `base` (its current pixels) as
    /// frame 0. The frame rate becomes `frame_rate` if none was set.
    pub fn create_animated(&mut self, base: Vec<u8>, frame_rate: f32) -> Result<(), AnimError> {
        if self.enabled {
            return Err(AnimError::AlreadyAnimated);
        }
        check_len(self.size, base.len())?;
        self.frames = vec![base];
        self.enabled = true;
        self.last_frame = 0;
        self.play_time = 0.0;
        self.start_time = 0.0;
        if self.fps <= 0.0 {
            self.fps = frame_rate;
        }
        Ok(())
    }

    /// `addFrame`: insert `frame` at `position`. A negative position appends.
    ///
    /// Returns the engine's value: the new count for an append, and the
    /// requested `position` otherwise (even when it was clamped to the end).
    /// The bitmap must be animated (see [`Animation::create_animated`]).
    pub fn add_frame(
        &mut self,
        frame: Vec<u8>,
        frame_size: [i32; 2],
        position: i32,
    ) -> Result<i32, AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        self.frame_fits(frame_size)?;
        check_len(self.size, frame.len())?;

        let len = self.frames.len() as i32;
        let index = if position < 0 {
            len
        } else {
            position.clamp(0, len)
        };
        self.frames.insert(index as usize, frame);

        Ok(if position < 0 {
            self.frames.len() as i32
        } else {
            position
        })
    }

    /// `removeFrame`: remove the frame at `position` (negative: the last one).
    ///
    /// When one frame is left the bitmap goes back to static, and that frame's
    /// pixels are returned (`Some`) for the facade to write to the store.
    /// Otherwise the result is `None`.
    pub fn remove_frame(&mut self, position: i32) -> Result<Option<Vec<u8>>, AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        let len = self.frames.len() as i32;
        let index = if position < 0 {
            len - 1
        } else {
            position.clamp(0, len - 1)
        };
        if len == 1 {
            return Err(AnimError::LastFrame);
        }
        self.frames.remove(index as usize);

        let len = self.frames.len() as i32;
        self.last_frame = self.last_frame.clamp(0, len - 1);

        if len == 1 {
            self.enabled = false;
            self.playing = false;
            self.last_frame = 0;
            let base = self.frames.pop();
            self.frames.clear();
            return Ok(base);
        }
        Ok(None)
    }

    /// The frame position `lastFrame + elapsed * fps`, before wrapping or
    /// clamping. With fps 0 it is `lastFrame`.
    fn raw_frame(&self) -> i64 {
        if self.fps <= 0.0 {
            return self.last_frame as i64;
        }
        // The engine divides by `1 / fps` in `float` before widening.
        let period = 1.0f32 / self.fps;
        (self.last_frame as f64 + self.play_time / period as f64).floor() as i64
    }

    /// `currentFrameI`: the frame to show. 0 while static.
    ///
    /// While stopped, or until the first [`Animation::update`] after a play,
    /// this is `lastFrame`. Otherwise it is the timed position, wrapped when
    /// looping and clamped to the last frame when not.
    pub fn current_frame_i(&self) -> i32 {
        if !self.enabled {
            return 0;
        }
        if !self.playing || self.needs_reset || self.frames.is_empty() {
            return self.last_frame;
        }
        let len = self.frames.len() as i64;
        // A negative position needs the clock to run backwards; treat it as 0.
        let raw = self.raw_frame().max(0);
        if self.looping {
            (raw % len) as i32
        } else {
            raw.min(len - 1) as i32
        }
    }

    /// The pixels of the frame to show, or `None` while static.
    pub fn current_frame(&self) -> Option<&[u8]> {
        if !self.enabled {
            return None;
        }
        self.frames
            .get(self.current_frame_i() as usize)
            .map(Vec::as_slice)
    }

    /// `isPlaying`: playing, and (looping, or the timed position is still
    /// inside the frames).
    pub fn is_playing(&self) -> bool {
        if !self.playing {
            return false;
        }
        if self.looping {
            return true;
        }
        let raw = self.raw_frame();
        raw >= 0 && (raw as u64) < self.frames.len() as u64
    }

    fn start(&mut self) {
        self.playing = true;
        self.needs_reset = true;
    }

    /// Stop with the frame position kept (the engine's `animation.stop()`).
    fn stop_now(&mut self) {
        self.last_frame = self.current_frame_i();
        self.playing = false;
    }

    /// `play`: start from the current frame. A no-op while playing, so the
    /// timer is not restarted.
    pub fn play(&mut self) -> Result<(), AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        if !self.playing {
            self.start();
        }
        Ok(())
    }

    /// `stop`: freeze on the current frame. A no-op while stopped.
    pub fn stop(&mut self) -> Result<(), AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        if self.playing {
            self.stop_now();
        }
        Ok(())
    }

    /// `seek`: set the frame position, clamped to `0..len`. Does not change
    /// the playing state.
    pub fn seek(&mut self, frame: i32) -> Result<(), AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        self.last_frame = frame.clamp(0, self.frames.len() as i32 - 1);
        Ok(())
    }

    /// `gotoAndStop`: stop, then seek.
    pub fn goto_and_stop(&mut self, frame: i32) -> Result<(), AnimError> {
        self.stop()?;
        self.seek(frame)
    }

    /// `gotoAndPlay`: stop, seek, then play.
    pub fn goto_and_play(&mut self, frame: i32) -> Result<(), AnimError> {
        self.stop()?;
        self.seek(frame)?;
        self.play()
    }

    /// `nextFrame`: stop, then step forward. At the end it wraps to 0 when
    /// looping, and stays put otherwise.
    pub fn next_frame(&mut self) -> Result<(), AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        self.stop_now();
        let last = self.frames.len() as i64 - 1;
        if self.last_frame as i64 >= last {
            if self.looping {
                self.last_frame = 0;
            }
            return Ok(());
        }
        self.last_frame += 1;
        Ok(())
    }

    /// `previousFrame`: stop, then step back. At the start it wraps to the
    /// last frame when looping, and stays at 0 otherwise.
    pub fn previous_frame(&mut self) -> Result<(), AnimError> {
        if !self.enabled {
            return Err(AnimError::NotAnimated);
        }
        self.stop_now();
        if self.last_frame <= 0 {
            self.last_frame = if self.looping {
                self.frames.len() as i32 - 1
            } else {
                0
            };
            return Ok(());
        }
        self.last_frame -= 1;
        Ok(())
    }

    /// `setAnimationFPS`: a negative rate becomes 0. Playback restarts from
    /// the same frame if it was running. Works on static bitmaps too.
    pub fn set_fps(&mut self, fps: f32) {
        let restart = self.playing;
        self.stop_now();
        self.fps = if fps < 0.0 { 0.0 } else { fps };
        if restart {
            self.start();
        }
    }

    /// The per-frame timer (the engine's `prepare` → `updateTimer`). Call it
    /// with the clock once per frame; it does nothing unless playing.
    ///
    /// The first call after [`Animation::play`] starts the timer at `now`.
    pub fn update(&mut self, now: f64) {
        if !self.enabled || !self.playing {
            return;
        }
        if self.needs_reset {
            self.last_frame = self.current_frame_i();
            self.play_time = 0.0;
            self.start_time = now;
            self.needs_reset = false;
            return;
        }
        self.play_time = now - self.start_time;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- normalise / shrink_rects -------------------------------------

    #[test]
    fn normalise_moves_to_the_corner() {
        assert_eq!(normalise([10, 20, 5, 6]), [10, 20, 5, 6]);
        assert_eq!(normalise([10, 20, -5, 6]), [5, 20, 5, 6]);
        assert_eq!(normalise([10, 20, 5, -6]), [10, 14, 5, 6]);
        assert_eq!(normalise([10, 20, -5, -6]), [5, 14, 5, 6]);
        assert_eq!(normalise([0, 0, 0, 0]), [0, 0, 0, 0]);
    }

    #[test]
    fn normalise_saturates_at_the_extreme() {
        // Negating i32::MIN would overflow; the engine has undefined behaviour
        // there. Here it saturates instead of panicking.
        let n = normalise([0, 0, i32::MIN, 0]);
        assert_eq!(n[2], i32::MAX);
    }

    #[test]
    fn shrink_inside_is_unchanged() {
        let mut s = [0, 0, 10, 10];
        let mut d = [5, 5, 10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
        assert_eq!(s, [0, 0, 10, 10]);
        assert_eq!(d, [5, 5, 10, 10]);
    }

    #[test]
    fn shrink_outside_skips() {
        let mut s = [25, 0, 5, 5];
        let mut d = [0, 0, 5, 5];
        assert!(shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));

        let mut s = [-30, 0, 10, 5];
        let mut d = [0, 0, 10, 5];
        assert!(shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
    }

    #[test]
    fn shrink_zero_length_skips() {
        let mut s = [5, 0, 0, 10];
        let mut d = [0, 0, 10, 10];
        assert!(shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
    }

    #[test]
    fn shrink_clips_the_right_edge_and_scales_dest() {
        // Source runs 15..25 on a 20-wide bitmap: keep 15..20 (half of it).
        // The dest keeps its first half: 0..5.
        let mut s = [15, 0, 10, 10];
        let mut d = [0, 0, 10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
        assert_eq!(s, [15, 0, 5, 10]);
        assert_eq!(d, [0, 0, 5, 10]);
    }

    #[test]
    fn shrink_clips_the_left_edge() {
        // Source runs -5..5, so 0..5 is kept: half of it. The dest keeps the
        // matching half, its last 5 pixels (5..10).
        let mut s = [-5, 0, 10, 10];
        let mut d = [0, 0, 10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
        assert_eq!(s, [0, 0, 5, 10]);
        assert_eq!(d, [5, 0, 5, 10]);
    }

    #[test]
    fn shrink_mirrored_source_inside_is_untouched() {
        // w = -10 at x = 10 covers 0..10 mirrored; nothing to clip.
        let mut s = [10, 0, -10, 10];
        let mut d = [0, 0, 10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
        assert_eq!(s, [10, 0, -10, 10]);
        assert_eq!(d, [0, 0, 10, 10]);
    }

    #[test]
    fn shrink_mirrored_dest_keeps_the_mirror() {
        let mut s = [0, 0, 10, 10];
        let mut d = [10, 0, -10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [20, 20]));
        assert_eq!(d, [10, 0, -10, 10]);
    }

    #[test]
    fn shrink_scales_between_bitmap_sizes() {
        // Source is 40 wide, dest 20; the source clip at 30 cuts a quarter off
        // the dest too.
        let mut s = [0, 0, 40, 10];
        let mut d = [0, 0, 20, 10];
        assert!(!shrink_rects(&mut s, &mut d, [30, 10], [20, 10]));
        assert_eq!(s, [0, 0, 30, 10]);
        assert_eq!(d, [0, 0, 15, 10]);
    }

    #[test]
    fn shrink_clips_the_dest_by_its_own_bitmap() {
        // Dest hangs off a 10-wide dst bitmap; its share is clipped and the
        // source follows.
        let mut s = [0, 0, 10, 10];
        let mut d = [5, 0, 10, 10];
        assert!(!shrink_rects(&mut s, &mut d, [20, 20], [10, 10]));
        assert_eq!(d, [5, 0, 5, 10]);
        assert_eq!(s, [0, 0, 5, 10]);
    }

    // --- blit_plan / opacity -------------------------------------------

    #[test]
    fn normal_zero_opacity_draws_nothing() {
        assert_eq!(
            blit_plan(
                [0, 0, 4, 4],
                [0, 0, 4, 4],
                [8, 8],
                [8, 8],
                0,
                false,
                BltMode::Normal
            ),
            None
        );
    }

    #[test]
    fn subtract_zero_opacity_still_runs() {
        let p = blit_plan(
            [0, 0, 4, 4],
            [0, 0, 4, 4],
            [8, 8],
            [8, 8],
            0,
            false,
            BltMode::KglSubtract,
        )
        .unwrap();
        assert_eq!(p.opacity, 0.0);
        assert!(p.subtract);
    }

    #[test]
    fn opacity_is_clamped_and_normalised() {
        assert_eq!(norm_opacity(BltMode::Normal, 300), 1.0);
        assert_eq!(norm_opacity(BltMode::Normal, -5), 0.0);
        assert_eq!(norm_opacity(BltMode::Normal, 255), 1.0);
        assert_eq!(norm_opacity(BltMode::KglSubtract, 128), 0.5);
        assert_eq!(norm_opacity(BltMode::KglSubtract, 255), 1.0);
        assert_eq!(norm_opacity(BltMode::KglSubtract, 300), 1.0);
        assert_eq!(norm_opacity(BltMode::KglSubtract, 254), 254.0 / 256.0);
    }

    #[test]
    fn plan_carries_flags_and_clipped_rects() {
        let p = blit_plan(
            [15, 0, 10, 10],
            [0, 0, 10, 10],
            [20, 20],
            [20, 20],
            300,
            true,
            BltMode::Normal,
        )
        .unwrap();
        assert_eq!(p.src, [15, 0, 5, 10]);
        assert_eq!(p.dst, [0, 0, 5, 10]);
        assert_eq!(p.opacity, 1.0);
        assert!(p.smooth);
        assert!(!p.subtract);
    }

    #[test]
    fn plan_skips_outside_source() {
        assert_eq!(
            blit_plan(
                [30, 0, 5, 5],
                [0, 0, 5, 5],
                [20, 20],
                [20, 20],
                255,
                false,
                BltMode::Normal
            ),
            None
        );
    }

    #[test]
    fn copy_needs_full_opacity_and_no_taint() {
        let full = blit_plan(
            [0, 0, 4, 4],
            [0, 0, 4, 4],
            [8, 8],
            [8, 8],
            255,
            false,
            BltMode::Normal,
        )
        .unwrap();
        assert!(full.is_copy(false));
        assert!(!full.is_copy(true));

        let almost = blit_plan(
            [0, 0, 4, 4],
            [0, 0, 4, 4],
            [8, 8],
            [8, 8],
            254,
            false,
            BltMode::Normal,
        )
        .unwrap();
        assert!(!almost.is_copy(false));

        let sub = blit_plan(
            [0, 0, 4, 4],
            [0, 0, 4, 4],
            [8, 8],
            [8, 8],
            255,
            false,
            BltMode::KglSubtract,
        )
        .unwrap();
        assert!(!sub.is_copy(false));
    }

    // --- fill / gradient / blur / hires arguments ----------------------

    #[test]
    fn fill_color_clamps_each_channel() {
        assert_eq!(fill_color([-1.0, 0.5, 2.0, 1.0]), [0.0, 0.5, 1.0, 1.0]);
        assert!(fill_clears_taint([1.0, 1.0, 1.0, 0.0]));
        assert!(!fill_clears_taint([0.0, 0.0, 0.0, 0.5]));
    }

    #[test]
    fn gradient_empty_cases() {
        let size = [10, 10];
        assert!(gradient_is_empty([0, 0, 0, 5], size));
        assert!(gradient_is_empty([0, 0, 5, 0], size));
        assert!(gradient_is_empty([10, 0, 5, 5], size));
        assert!(gradient_is_empty([0, 10, 5, 5], size));
        // The engine's `w < -x` clause: a rect starting 5 to the left but only
        // 3 wide is dropped.
        assert!(gradient_is_empty([-5, 0, 3, 5], size));
        assert!(!gradient_is_empty([-2, 0, 3, 5], size));
        assert!(!gradient_is_empty([0, 0, 10, 10], size));
    }

    #[test]
    fn radial_blur_is_clamped() {
        assert_eq!(radial_blur_args(-1, 1), (0, 2));
        assert_eq!(radial_blur_args(400, 500), (359, 100));
        assert_eq!(radial_blur_args(90, 10), (90, 10));
    }

    #[test]
    fn hires_rect_uses_integer_division() {
        // 3 * 4 / 2 = 6, 5 * 4 / 2 = 10.
        assert_eq!(
            scale_rect_to_hires([3, 5, 2, 1], [2, 2], [4, 4]),
            Some([6, 10, 4, 2])
        );
        assert_eq!(scale_rect_to_hires([0, 0, 1, 1], [0, 2], [4, 4]), None);
    }

    // --- kgl passes -----------------------------------------------------

    #[test]
    fn invert_keeps_alpha_and_ignores_a_partial_tail() {
        let mut p = vec![1, 2, 3, 4, 255, 0, 128, 9, 7, 7, 7];
        kgl_invert(&mut p);
        assert_eq!(p, vec![254, 253, 252, 4, 0, 255, 127, 9, 7, 7, 7]);
    }

    #[test]
    fn compress_alpha_premultiplies() {
        // 200 * 128/255 = 100.39 -> 100; 100 * ... = 50.196 -> 50;
        // 50 * ... = 25.098 -> 25. Alpha becomes 0.
        let mut p = vec![200, 100, 50, 128];
        kgl_compress_alpha(&mut p);
        assert_eq!(p, vec![100, 50, 25, 0]);

        let mut p = vec![200, 100, 50, 0, 9, 9, 9, 255];
        kgl_compress_alpha(&mut p);
        assert_eq!(p, vec![0, 0, 0, 0, 9, 9, 9, 0]);
    }

    #[test]
    fn subtract_samples_and_clamps() {
        let mut dst = vec![100, 100, 100, 0, 10, 10, 10, 0];
        let src = vec![30, 30, 30, 255, 255, 255, 255, 255];
        let plan = blit_plan(
            [0, 0, 2, 1],
            [0, 0, 2, 1],
            [2, 1],
            [2, 1],
            255,
            false,
            BltMode::KglSubtract,
        )
        .unwrap();
        kgl_subtract(&mut dst, [2, 1], &src, [2, 1], &plan);
        assert_eq!(dst, vec![70, 70, 70, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn subtract_half_opacity_rounds() {
        let mut dst = vec![100, 100, 100, 0];
        let src = vec![31, 31, 31, 255];
        let plan = blit_plan(
            [0, 0, 1, 1],
            [0, 0, 1, 1],
            [1, 1],
            [1, 1],
            128,
            false,
            BltMode::KglSubtract,
        )
        .unwrap();
        // 100 - 0.5 * 31 = 84.5 -> 85 (half away from zero).
        kgl_subtract(&mut dst, [1, 1], &src, [1, 1], &plan);
        assert_eq!(dst, vec![85, 85, 85, 255]);
    }

    #[test]
    fn subtract_skips_samples_outside_source() {
        let mut dst = vec![100, 100, 100, 0, 100, 100, 100, 0];
        let src = vec![30, 30, 30, 255, 30, 30, 30, 255];
        // Sample the right half of a 2-wide source for a 2-wide dest: the
        // second dest pixel maps to column 2, which is outside.
        let plan = BlitPlan {
            src: [1, 0, 2, 1],
            dst: [0, 0, 2, 1],
            opacity: 1.0,
            smooth: false,
            subtract: true,
        };
        kgl_subtract(&mut dst, [2, 1], &src, [2, 1], &plan);
        assert_eq!(&dst[..4], &[70, 70, 70, 255]);
        assert_eq!(&dst[4..], &[100, 100, 100, 0]);
    }

    #[test]
    fn subtract_mirrored_dest_and_short_buffers_do_nothing() {
        let before = vec![100u8; 8];
        let src = vec![30u8; 8];

        let mut dst = before.clone();
        let mirrored = BlitPlan {
            src: [0, 0, 2, 1],
            dst: [0, 0, -2, 1],
            opacity: 1.0,
            smooth: false,
            subtract: true,
        };
        kgl_subtract(&mut dst, [2, 1], &src, [2, 1], &mirrored);
        assert_eq!(dst, before);

        let mut short = vec![100u8; 4];
        let plan = BlitPlan {
            src: [0, 0, 2, 1],
            dst: [0, 0, 2, 1],
            opacity: 1.0,
            smooth: false,
            subtract: true,
        };
        kgl_subtract(&mut short, [2, 1], &src, [2, 1], &plan);
        assert_eq!(short, vec![100u8; 4]);
    }

    fn filled(w: usize, h: usize, v: u8) -> Vec<u8> {
        vec![v; w * h * 4]
    }

    fn px_at(buf: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let o = (y * w + x) * 4;
        [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
    }

    #[test]
    fn shadow_h_return_codes() {
        let mut p = filled(8, 8, 9);
        let a = |y| ShadowH {
            x1: 4,
            x2: 4,
            y,
            soft: false,
        };
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], a(-1)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], a(8)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], a(4)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_h(&mut p, [8, 0], a(0)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_h(&mut p, [0, 0], a(0)), SHADOW_OUT_OF_RANGE);
        // An empty bitmap with a valid row is not out of range, just empty.
        assert_eq!(kgl_shadow_h(&mut p, [0, 8], a(6)), SHADOW_DONE);
        assert_eq!(kgl_shadow_h(&mut p, [0, 8], a(0)), SHADOW_DONE);
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], a(6)), SHADOW_DONE);
        assert_eq!(kgl_shadow_h(&mut [], [8, 8], a(6)), SHADOW_BAD_BUFFER);
    }

    #[test]
    fn shadow_h_hard_zeroes_the_edge_column() {
        let mut p = filled(8, 8, 9);
        let args = ShadowH {
            x1: 4,
            x2: 4,
            y: 6,
            soft: false,
        };
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], args), SHADOW_DONE);
        assert_eq!(px_at(&p, 8, 4, 6), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 4, 7), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 3, 6), [9, 9, 9, 9]);
        assert_eq!(px_at(&p, 8, 4, 5), [9, 9, 9, 9]);
    }

    #[test]
    fn shadow_h_soft_edges_scale_by_quarters() {
        let mut p = filled(8, 8, 200);
        let args = ShadowH {
            x1: 2,
            x2: 2,
            y: 6,
            soft: true,
        };
        assert_eq!(kgl_shadow_h(&mut p, [8, 8], args), SHADOW_DONE);
        // Row 6: no hard run; the left soft edge takes pixel 0 by 2/4 and
        // pixel 1 by 1/4 (RGB only; alpha stays).
        assert_eq!(px_at(&p, 8, 0, 6), [100, 100, 100, 200]);
        assert_eq!(px_at(&p, 8, 1, 6), [50, 50, 50, 200]);
        assert_eq!(px_at(&p, 8, 2, 6), [200, 200, 200, 200]);
        // Row 7: pixel 1 is the hard run; pixel 0 takes 1/4.
        assert_eq!(px_at(&p, 8, 0, 7), [50, 50, 50, 200]);
        assert_eq!(px_at(&p, 8, 1, 7), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 2, 7), [200, 200, 200, 200]);
    }

    #[test]
    fn shadow_v_hard_zeroes_the_run() {
        let mut p = filled(8, 8, 9);
        let args = ShadowV {
            y1: 4,
            y2: 4,
            x: 6,
            wall: false,
            soft: false,
        };
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], args), SHADOW_DONE);
        assert_eq!(px_at(&p, 8, 6, 4), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 7, 4), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 6, 3), [9, 9, 9, 9]);
        assert_eq!(px_at(&p, 8, 5, 4), [9, 9, 9, 9]);
    }

    #[test]
    fn shadow_v_wall_below_centre_leaves_pixels() {
        let mut p = filled(8, 8, 9);
        let args = ShadowV {
            y1: 6,
            y2: 6,
            x: 6,
            wall: true,
            soft: false,
        };
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], args), SHADOW_DONE);
        assert_eq!(p, filled(8, 8, 9));
    }

    #[test]
    fn shadow_v_return_codes() {
        let mut p = filled(8, 8, 9);
        let a = |x| ShadowV {
            y1: 0,
            y2: 0,
            x,
            wall: false,
            soft: false,
        };
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], a(-1)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], a(8)), SHADOW_OUT_OF_RANGE);
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], a(4)), SHADOW_OUT_OF_RANGE);
        // The engine checks x against the height: 5 is inside h = 8, so it
        // runs, but the columns 5.. are past the width-4 bitmap's centre and
        // the loop is empty.
        let mut narrow = filled(4, 8, 9);
        assert_eq!(kgl_shadow_v(&mut narrow, [4, 8], a(5)), SHADOW_DONE);
        assert_eq!(narrow, filled(4, 8, 9));
        assert_eq!(kgl_shadow_v(&mut [0u8; 4], [8, 8], a(6)), SHADOW_BAD_BUFFER);
    }

    #[test]
    fn shadow_v_soft_scales_outside_the_run() {
        let mut p = filled(8, 8, 200);
        // Column 6, edges at y=2 and y=2: the run is empty, the soft pixels
        // are scaled and the rest is untouched.
        let args = ShadowV {
            y1: 2,
            y2: 2,
            x: 6,
            wall: false,
            soft: true,
        };
        assert_eq!(kgl_shadow_v(&mut p, [8, 8], args), SHADOW_DONE);
        // Slopes are -1 (y1 = y2 = 2, x = 6). Column 6 has no hard run: its
        // soft edge takes row 0 by 2/4 and row 1 by 1/4. Column 7 has the run
        // at row 1 and its soft edge takes row 0 by 1/4.
        assert_eq!(px_at(&p, 8, 6, 0), [100, 100, 100, 200]);
        assert_eq!(px_at(&p, 8, 6, 1), [50, 50, 50, 200]);
        assert_eq!(px_at(&p, 8, 7, 0), [50, 50, 50, 200]);
        assert_eq!(px_at(&p, 8, 7, 1), [0, 0, 0, 0]);
        assert_eq!(px_at(&p, 8, 5, 0), [200, 200, 200, 200]);
    }

    // --- animation ----------------------------------------------------

    fn frame(v: u8) -> Vec<u8> {
        vec![v; 2 * 2 * 4]
    }

    fn animated(n: u8) -> Animation {
        let mut a = Animation::new([2, 2]);
        a.create_animated(frame(0), 10.0).unwrap();
        for v in 1..n {
            a.add_frame(frame(v), [2, 2], -1).unwrap();
        }
        a
    }

    #[test]
    fn static_bitmap_reports_one_frame() {
        let a = Animation::new([2, 2]);
        assert!(!a.is_animated());
        assert_eq!(a.num_frames(), 1);
        assert_eq!(a.current_frame_i(), 0);
        assert!(a.current_frame().is_none());
        assert!(!a.is_playing());
        assert!(a.looping());
        assert_eq!(a.fps(), 0.0);
    }

    #[test]
    fn static_bitmap_rejects_animation_calls() {
        let mut a = Animation::new([2, 2]);
        assert_eq!(
            a.add_frame(frame(1), [2, 2], -1),
            Err(AnimError::NotAnimated)
        );
        assert_eq!(a.remove_frame(0), Err(AnimError::NotAnimated));
        assert_eq!(a.play(), Err(AnimError::NotAnimated));
        assert_eq!(a.stop(), Err(AnimError::NotAnimated));
        assert_eq!(a.seek(0), Err(AnimError::NotAnimated));
        assert_eq!(a.next_frame(), Err(AnimError::NotAnimated));
        assert_eq!(a.previous_frame(), Err(AnimError::NotAnimated));
        assert_eq!(a.goto_and_play(0), Err(AnimError::NotAnimated));
    }

    #[test]
    fn create_animated_then_frame_checks() {
        let mut a = Animation::new([2, 2]);
        assert_eq!(
            a.create_animated(vec![0; 3], 10.0),
            Err(AnimError::BadLength {
                expected: 16,
                got: 3
            })
        );
        assert!(!a.is_animated());
        a.create_animated(frame(1), 30.0).unwrap();
        assert!(a.is_animated());
        assert_eq!(a.fps(), 30.0);
        assert_eq!(
            a.create_animated(frame(1), 30.0),
            Err(AnimError::AlreadyAnimated)
        );
        assert_eq!(
            a.add_frame(frame(2), [3, 2], -1),
            Err(AnimError::SizeMismatch {
                expected: [2, 2],
                got: [3, 2]
            })
        );
        assert_eq!(
            a.add_frame(vec![0; 8], [2, 2], -1),
            Err(AnimError::BadLength {
                expected: 16,
                got: 8
            })
        );
    }

    #[test]
    fn create_animated_keeps_an_fps_already_set() {
        let mut a = Animation::new([2, 2]);
        a.set_fps(12.0);
        a.create_animated(frame(1), 60.0).unwrap();
        assert_eq!(a.fps(), 12.0);
    }

    #[test]
    fn bad_size_is_an_error_not_a_panic() {
        let mut a = Animation::new([-1, 2]);
        assert_eq!(
            a.create_animated(vec![], 10.0),
            Err(AnimError::BadSize([-1, 2]))
        );
    }

    #[test]
    fn add_frame_positions_and_returns() {
        let mut a = animated(2); // frames: 0, 1
        // Append.
        assert_eq!(a.add_frame(frame(2), [2, 2], -1), Ok(3));
        // Insert in the middle: frames 0, 9, 1, 2. Returns the position.
        assert_eq!(a.add_frame(frame(9), [2, 2], 1), Ok(1));
        assert_eq!(a.frames()[1][0], 9);
        assert_eq!(a.frames()[2][0], 1);
        // Past the end: inserted at the end, returns the raw position.
        assert_eq!(a.add_frame(frame(7), [2, 2], 99), Ok(99));
        assert_eq!(a.frames().last().unwrap()[0], 7);
        assert_eq!(a.num_frames(), 5);
    }

    #[test]
    fn remove_frame_reverts_to_static_and_returns_pixels() {
        let mut a = animated(3);
        assert_eq!(a.remove_frame(0), Ok(None));
        assert_eq!(a.num_frames(), 2);
        assert_eq!(a.frames()[0][0], 1);

        let last = a.remove_frame(-1).unwrap();
        assert_eq!(last, Some(frame(1)));
        assert!(!a.is_animated());
        assert_eq!(a.num_frames(), 1);
        assert!(a.frames().is_empty());
    }

    #[test]
    fn remove_frame_clamps_last_frame() {
        let mut a = animated(3);
        a.seek(2).unwrap();
        assert_eq!(a.remove_frame(-1), Ok(None));
        assert_eq!(a.current_frame_i(), 1);
    }

    #[test]
    fn last_frame_cannot_be_removed() {
        let mut a = Animation::from_frames([2, 2], vec![frame(5)], 10.0, true).unwrap();
        assert!(a.is_animated());
        assert_eq!(a.remove_frame(0), Err(AnimError::LastFrame));
    }

    #[test]
    fn from_frames_validates() {
        assert_eq!(
            Animation::from_frames([2, 2], vec![], 10.0, true),
            Err(AnimError::NoFrames)
        );
        assert_eq!(
            Animation::from_frames([2, 2], vec![vec![0; 3]], 10.0, true),
            Err(AnimError::BadLength {
                expected: 16,
                got: 3
            })
        );
        let a = Animation::from_frames([2, 2], vec![frame(1), frame(2)], 5.0, false).unwrap();
        assert_eq!(a.num_frames(), 2);
        assert_eq!(a.fps(), 5.0);
        assert!(!a.looping());
    }

    #[test]
    fn timed_playback_wraps_when_looping() {
        let mut a = animated(3);
        a.play().unwrap();
        a.update(5.0); // starts the timer
        assert_eq!(a.current_frame_i(), 0);
        a.update(5.25); // 2.5 frames -> 2
        assert_eq!(a.current_frame_i(), 2);
        a.update(5.45); // 4.5 frames -> 4, wraps to 1 in 3 frames
        assert_eq!(a.current_frame_i(), 1);
        assert_eq!(a.current_frame().unwrap()[0], 1);
        assert!(a.is_playing());
    }

    #[test]
    fn timed_playback_stops_at_the_end_without_loop() {
        let mut a = animated(3);
        a.set_looping(false);
        a.play().unwrap();
        a.update(5.0);
        a.update(5.45); // 4.5 frames -> raw 4, past the 3 frames
        assert_eq!(a.current_frame_i(), 2);
        assert!(!a.is_playing());
    }

    #[test]
    fn update_is_a_noop_unless_playing() {
        let mut a = animated(3);
        a.update(100.0);
        a.update(200.0);
        assert_eq!(a.current_frame_i(), 0);
        a.play().unwrap();
        a.update(0.0);
        a.update(0.25);
        assert_eq!(a.current_frame_i(), 2);
    }

    #[test]
    fn play_while_playing_does_not_restart_the_timer() {
        let mut a = animated(3);
        a.play().unwrap();
        a.update(0.0);
        a.update(0.25);
        a.play().unwrap(); // no-op
        a.update(0.25);
        assert_eq!(a.current_frame_i(), 2);
    }

    #[test]
    fn stop_freezes_the_frame() {
        let mut a = animated(3);
        a.play().unwrap();
        a.update(0.0);
        a.update(0.25);
        a.stop().unwrap();
        assert!(!a.playing());
        assert_eq!(a.current_frame_i(), 2);
        a.update(10.0); // ignored
        assert_eq!(a.current_frame_i(), 2);
        assert!(!a.is_playing());
    }

    #[test]
    fn seek_clamps_and_keeps_playing_state() {
        let mut a = animated(3);
        a.seek(10).unwrap();
        assert_eq!(a.current_frame_i(), 2);
        a.seek(-3).unwrap();
        assert_eq!(a.current_frame_i(), 0);
        a.seek(1).unwrap();
        assert!(!a.playing());
    }

    #[test]
    fn goto_and_stop_and_play() {
        let mut a = animated(3);
        a.play().unwrap();
        a.update(0.0);
        a.goto_and_stop(1).unwrap();
        assert!(!a.playing());
        assert_eq!(a.current_frame_i(), 1);

        a.goto_and_play(2).unwrap();
        assert!(a.playing());
        // Not yet timed: shows the seek target until the first update.
        assert_eq!(a.current_frame_i(), 2);
    }

    #[test]
    fn next_and_previous_without_loop_stay_at_the_ends() {
        let mut a = animated(3);
        a.set_looping(false);
        a.previous_frame().unwrap();
        assert_eq!(a.current_frame_i(), 0);
        a.next_frame().unwrap();
        a.next_frame().unwrap();
        assert_eq!(a.current_frame_i(), 2);
        a.next_frame().unwrap();
        assert_eq!(a.current_frame_i(), 2);
        a.previous_frame().unwrap();
        assert_eq!(a.current_frame_i(), 1);
    }

    #[test]
    fn next_and_previous_with_loop_wrap() {
        let mut a = animated(3);
        a.previous_frame().unwrap();
        assert_eq!(a.current_frame_i(), 2);
        a.next_frame().unwrap();
        assert_eq!(a.current_frame_i(), 0);
    }

    #[test]
    fn next_stops_playback() {
        let mut a = animated(3);
        a.play().unwrap();
        a.update(0.0);
        a.update(0.15); // raw 1
        a.next_frame().unwrap();
        assert!(!a.playing());
        assert_eq!(a.current_frame_i(), 2);
    }

    #[test]
    fn set_fps_clamps_negative_and_restarts_only_when_playing() {
        let mut a = animated(3);
        a.set_fps(-5.0);
        assert_eq!(a.fps(), 0.0);
        assert!(!a.playing());

        a.set_fps(20.0);
        assert_eq!(a.fps(), 20.0);

        a.play().unwrap();
        a.update(0.0);
        a.set_fps(10.0);
        assert!(a.playing());
        // The restart is a fresh start: the next update re-bases the timer.
        a.update(3.0);
        a.update(3.25);
        assert_eq!(a.current_frame_i(), 2);
    }

    #[test]
    fn zero_fps_holds_the_frame_position() {
        let mut a = animated(3);
        a.set_fps(0.0);
        a.seek(1).unwrap();
        a.play().unwrap();
        a.update(0.0);
        a.update(1000.0);
        assert_eq!(a.current_frame_i(), 1);
    }

    #[test]
    fn looping_flag_is_kept_while_static() {
        let mut a = Animation::new([2, 2]);
        a.set_looping(false);
        assert!(!a.looping());
        a.create_animated(frame(1), 10.0).unwrap();
        assert!(!a.looping());
    }
}
