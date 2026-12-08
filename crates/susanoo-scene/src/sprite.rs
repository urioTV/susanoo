//! RGSS `Sprite`, as mkxp-z's `display/sprite.cpp` drew it: the transform,
//! the clamped source rectangle, the bush, the wave and the visibility test.
//! The engine's `Sprite` is a facade: it keeps the Ruby-visible objects
//! (bitmap, src_rect, color, tone, flash) and hands their values over on every
//! frame ([`Frame`]); everything else lives here.

use crate::quad::{RenderQuad, SMOOTH_FLAG, blend, fx};
use crate::refs::{self, Refs};
use crate::scene::Geometry;

/// `MkxpzSpriteProp`: the attributes the facade sets and reads.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    X = 0,
    Y,
    Ox,
    Oy,
    ZoomX,
    ZoomY,
    Angle,
    Mirror,
    BushDepth,
    BushOpacity,
    Opacity,
    BlendType,
    Invert,
    WaveAmp,
    WaveLength,
    WaveSpeed,
    WavePhase,
    PatternBlendType,
    PatternTile,
    PatternOpacity,
    PatternScrollX,
    PatternScrollY,
    PatternZoomX,
    PatternZoomY,
}

impl Prop {
    /// The property for a raw id, if there is one.
    pub fn from_raw(id: i32) -> Option<Self> {
        use Prop::*;
        const ALL: [Prop; 24] = [
            X,
            Y,
            Ox,
            Oy,
            ZoomX,
            ZoomY,
            Angle,
            Mirror,
            BushDepth,
            BushOpacity,
            Opacity,
            BlendType,
            Invert,
            WaveAmp,
            WaveLength,
            WaveSpeed,
            WavePhase,
            PatternBlendType,
            PatternTile,
            PatternOpacity,
            PatternScrollX,
            PatternScrollY,
            PatternZoomX,
            PatternZoomY,
        ];
        usize::try_from(id).ok().and_then(|i| ALL.get(i).copied())
    }
}

/// `MkxpzSpriteFrame`: what the facade knows of the frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame {
    /// The bitmap's host texture (0: nothing to draw) and size.
    pub texture: i32,
    pub bitmap_size: [i32; 2],
    /// `src_rect`.
    pub src_rect: [i32; 4],
    /// `color` and `tone`, 0..255 (tone -255..255).
    pub color: [f64; 4],
    pub tone: [f64; 4],
    /// Flashable's state: flashing at all, its colour (normalised), and
    /// whether the flash hides the sprite (a nil-colour flash).
    pub flashing: i32,
    pub flash: [f32; 4],
    pub flash_hides: i32,
    /// Whether a pattern bitmap is set (not drawn yet: flagged).
    pub has_pattern: i32,
    /// `bitmapSmoothScaling` and `bitmapSmoothScalingDown` (0 nearest,
    /// 1 bilinear, others not drawn yet).
    pub smooth_up: i32,
    pub smooth_down: i32,
}

/// One sprite's own state.
#[derive(Debug, Clone)]
pub struct Sprite {
    x: i32,
    y: i32,
    ox: i32,
    oy: i32,
    zoom_x: f32,
    zoom_y: f32,
    angle: f32,
    mirror: bool,
    bush_depth: i32,
    bush_opacity: i32,
    opacity: i32,
    blend_type: i32,
    invert: bool,
    wave_amp: i32,
    wave_length: i32,
    wave_speed: i32,
    wave_phase: f32,
    pattern_blend_type: i32,
    pattern_tile: bool,
    pattern_opacity: i32,
    pattern_scroll: [f32; 2],
    pattern_zoom: [f32; 2],
    /// The objects it draws with: its bitmap, its pattern and the source
    /// rectangle, colour and tone it owns (see [`crate::refs`]).
    refs: Refs,
    pub(crate) geometry: Geometry,
    out: Vec<RenderQuad>,
}

impl Default for Sprite {
    fn default() -> Self {
        Self {
            geometry: Geometry::default(),
            x: 0,
            y: 0,
            ox: 0,
            oy: 0,
            zoom_x: 1.0,
            zoom_y: 1.0,
            angle: 0.0,
            mirror: false,
            bush_depth: 0,
            bush_opacity: 128,
            opacity: 255,
            blend_type: 0,
            invert: false,
            wave_amp: 0,
            wave_length: 180,
            wave_speed: 360,
            wave_phase: 0.0,
            pattern_blend_type: 0,
            pattern_tile: true,
            pattern_opacity: 255,
            pattern_scroll: [0.0; 2],
            pattern_zoom: [1.0; 2],
            refs: Refs::default(),
            out: Vec::new(),
        }
    }
}

/// `fmod` into `[0, range)`.
fn fwrap(value: f32, range: f32) -> f32 {
    let r = value % range;
    if r < 0.0 { r + range } else { r }
}

/// RGSS blend types 0/1/2; anything else is normal.
fn blend_type(value: i32) -> i32 {
    if (0..=2).contains(&value) { value } else { 0 }
}

/// A float rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn h_flipped(self) -> Self {
        Self {
            x: self.x + self.w,
            w: -self.w,
            ..self
        }
    }
}

fn rotate_point(origin: [f32; 2], angle: f32, point: [f32; 2]) -> [f32; 2] {
    // sprite.cpp's rotate_point: around origin by angle radians.
    let (s, c) = angle.sin_cos();
    let (dx, dy) = (point[0] - origin[0], point[1] - origin[1]);
    [origin[0] + dx * c - dy * s, origin[1] + dx * s + dy * c]
}

/// The bush line as the sprite shader reads it.
struct Bush {
    slope: f32,
    intercept: f32,
    along_y: bool,
    under: bool,
}

impl Sprite {
    /// Sets an attribute as the RGSS setter does (clamping, wrapping).
    pub fn set(&mut self, prop: Prop, value: f64) {
        let int = value as i32;
        match prop {
            Prop::X => self.x = int,
            Prop::Y => self.y = int,
            Prop::Ox => self.ox = int,
            Prop::Oy => self.oy = int,
            Prop::ZoomX => self.zoom_x = value as f32,
            Prop::ZoomY => self.zoom_y = value as f32,
            Prop::Angle => self.angle = value as f32,
            Prop::Mirror => self.mirror = value != 0.0,
            Prop::BushDepth => self.bush_depth = int,
            Prop::BushOpacity => self.bush_opacity = int.clamp(0, 255),
            Prop::Opacity => self.opacity = int.clamp(0, 255),
            Prop::BlendType => self.blend_type = blend_type(int),
            Prop::Invert => self.invert = value != 0.0,
            Prop::WaveAmp => self.wave_amp = int,
            Prop::WaveLength => self.wave_length = int,
            Prop::WaveSpeed => self.wave_speed = int,
            Prop::WavePhase => self.wave_phase = fwrap(value as f32, 360.0),
            Prop::PatternBlendType => self.pattern_blend_type = blend_type(int),
            Prop::PatternTile => self.pattern_tile = value != 0.0,
            Prop::PatternOpacity => self.pattern_opacity = int.clamp(0, 255),
            Prop::PatternScrollX => self.pattern_scroll[0] = int as f32,
            Prop::PatternScrollY => self.pattern_scroll[1] = int as f32,
            Prop::PatternZoomX => self.pattern_zoom[0] = value as f32,
            Prop::PatternZoomY => self.pattern_zoom[1] = value as f32,
        }
    }

    /// Reads an attribute back.
    /// The y the scene orders equal z by: the sprite's own y from RGSS2 on,
    /// zero before it (`Sprite::setY`'s rule, which used to be in the facade).
    pub fn sort_y(&self, rgss_version: i32) -> i32 {
        if rgss_version >= 2 { self.y } else { 0 }
    }

    pub fn get(&self, prop: Prop) -> f64 {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        match prop {
            Prop::X => self.x.into(),
            Prop::Y => self.y.into(),
            Prop::Ox => self.ox.into(),
            Prop::Oy => self.oy.into(),
            Prop::ZoomX => self.zoom_x.into(),
            Prop::ZoomY => self.zoom_y.into(),
            Prop::Angle => self.angle.into(),
            Prop::Mirror => b(self.mirror),
            Prop::BushDepth => self.bush_depth.into(),
            Prop::BushOpacity => self.bush_opacity.into(),
            Prop::Opacity => self.opacity.into(),
            Prop::BlendType => self.blend_type.into(),
            Prop::Invert => b(self.invert),
            Prop::WaveAmp => self.wave_amp.into(),
            Prop::WaveLength => self.wave_length.into(),
            Prop::WaveSpeed => self.wave_speed.into(),
            Prop::WavePhase => self.wave_phase.into(),
            Prop::PatternBlendType => self.pattern_blend_type.into(),
            Prop::PatternTile => b(self.pattern_tile),
            Prop::PatternOpacity => self.pattern_opacity.into(),
            Prop::PatternScrollX => self.pattern_scroll[0].into(),
            Prop::PatternScrollY => self.pattern_scroll[1].into(),
            Prop::PatternZoomX => self.pattern_zoom[0].into(),
            Prop::PatternZoomY => self.pattern_zoom[1].into(),
        }
    }

    /// `Sprite#update`'s own part: the wave moves on (Flashable stays with
    /// the facade).
    pub fn update(&mut self) {
        if self.wave_speed != 0 {
            // Integer division, as the C++ did.
            self.wave_phase = fwrap(self.wave_phase + (self.wave_speed / 180) as f32, 360.0);
        }
    }

    /// `Sprite#bitmap=` (`Sprite::setBitmap`), with the rule the facade had:
    /// the same bitmap again is not a change (even a disposed one stays named),
    /// a bitmap the engine cannot draw clears the sprite, and one it can takes
    /// its whole rectangle as the source.
    ///
    /// `size` is what the caller found the bitmap to be, `None` for a bitmap
    /// that is absent or disposed. The answer is the rectangle the caller has
    /// to copy into the `src_rect` object the sprite holds — the `rectAssign`
    /// of `bitmap->rect()` — and `None` when the source rectangle stays as it
    /// is.
    pub fn set_bitmap(&mut self, given: usize, size: Option<[i32; 2]>) -> Option<[i32; 2]> {
        if self.refs.get(refs::BITMAP) == given {
            return None;
        }
        let size = size.filter(|_| given != 0);
        self.refs
            .set(refs::BITMAP, if size.is_some() { given } else { 0 });
        size
    }

    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: `pattern=`, and the `src_rect`, `color`
    /// and `tone` objects the sprite owns (the engine makes them and hands
    /// them over). A bitmap has a rule of its own: [`Sprite::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        self.refs.set(which, handle);
    }

    /// The source rectangle the sprite draws from, as the objects it holds say
    /// it (`Sprite#width` and `#height`).
    pub fn src_rect(&self) -> usize {
        self.refs.get(refs::SRC_RECT)
    }

    fn scale(&self) -> [f32; 2] {
        [self.zoom_x.max(0.0), self.zoom_y.max(0.0)]
    }

    /// The source rectangle clamped to the bitmap, and how far a negative
    /// corner pushed the picture (`Transform::setSrcRectOrigin`).
    fn adjusted(frame: &Frame) -> (Rect, [f32; 2]) {
        let [x, y, w, h] = frame.src_rect.map(|v| v as f32);
        let mut rect = Rect { x, y, w, h };
        let mut origin = [0.0; 2];
        if rect.x < 0.0 {
            rect.w += rect.x;
            origin[0] = rect.x;
        }
        if rect.y < 0.0 {
            rect.h += rect.y;
            origin[1] = rect.y;
        }
        let [bw, bh] = frame.bitmap_size.map(|v| v as f32);
        rect.x = rect.x.clamp(0.0, bw.max(0.0));
        rect.y = rect.y.clamp(0.0, bh.max(0.0));
        rect.w = rect.w.clamp(0.0, (bw - rect.x).max(0.0));
        rect.h = rect.h.clamp(0.0, (bh - rect.y).max(0.0));
        (rect, origin)
    }

    /// `recomputeBushDepth`.
    fn bush(&self, frame: &Frame) -> Bush {
        let flat = Bush {
            slope: 0.0,
            intercept: 1.0,
            along_y: true,
            under: true,
        };
        if self.bush_depth <= 0 {
            return flat;
        }
        let [bw, bh] = frame.bitmap_size.map(|v| v as f32);
        let [sx, sy] = self.scale();
        let [rx, ry, rw, rh] = frame.src_rect.map(|v| v as f32);
        let depth = self.bush_depth as f32;
        let mirror = if self.mirror { -1.0 } else { 1.0 };
        let angle = fwrap(mirror * self.angle, 360.0);
        if angle == 0.0 {
            return Bush {
                intercept: (ry + rh - depth / sy) / bh,
                ..flat
            };
        }
        let mut slope = (fwrap(angle - 45.0, 90.0) - 45.0).abs().to_radians().tan();
        if fwrap(angle, 180.0) > 90.0 {
            slope = -slope;
        }
        let (scaled_w, scaled_h) = (bw * sx, bh * sy);
        let along_y = fwrap(angle + 45.0, 180.0) < 90.0;
        slope = if along_y {
            slope * scaled_w / scaled_h
        } else {
            slope * scaled_h / scaled_w
        };
        let under = !(45.0..225.0).contains(&angle);

        let mut src = Rect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        };
        if self.mirror {
            let overflow = (src.x + src.w - bw).max(0.0);
            if src.x < 0.0 {
                src.x = 0.0;
            }
            src.x -= overflow;
        }
        src.x *= sx;
        src.y *= sy;
        src.w *= sx;
        src.h *= sy;
        let rotation = -angle.to_radians();
        let p1 = [src.x, src.y];
        let p2 = rotate_point(p1, rotation, [src.x + src.w, src.y]);
        let p3 = rotate_point(p1, rotation, [src.x, src.y + src.h]);
        let p4 = rotate_point(p1, rotation, [src.x + src.w, src.y + src.h]);
        let top = p1[1].max(p2[1]).max(p3[1].max(p4[1])) - depth;
        let mut point = rotate_point(p1, -rotation, [0.0, top]);
        point[1] = point[1] / sy / bh;
        point[0] = point[0] / sx / bw;
        let intercept = if along_y {
            point[1] - slope * point[0]
        } else {
            point[0] - slope * point[1]
        };
        Bush {
            slope,
            intercept,
            along_y,
            under,
        }
    }

    /// `updateWave`: the strips (local position, texture rectangle).
    fn wave(&self, frame: &Frame, adjusted: Rect, src_origin: [f32; 2]) -> Vec<(Rect, Rect)> {
        let [sx, sy] = self.scale();
        let (width, height) = (adjusted.w, adjusted.h);
        let visible = (height * sy) as i32;
        if visible == 0 || width == 0.0 {
            return Vec::new();
        }
        let tex = if self.mirror {
            adjusted.h_flipped()
        } else {
            adjusted
        };
        if self.wave_amp < 0 {
            let scaled_amp = self.wave_amp as f32 / sx;
            let mult = (scaled_amp * 2.0) / frame.src_rect[2] as f32;
            let pos = Rect {
                x: -scaled_amp - src_origin[0] * mult,
                y: 0.0,
                w: tex.w * (1.0 + mult),
                h: adjusted.h,
            };
            if pos.w * sx < 0.5 {
                return Vec::new();
            }
            return vec![(pos, tex)];
        }
        let offset_length = (src_origin[1] * sy).abs() as i32;
        let pos_y = self.y - (self.oy as f32 * sy) as i32 + self.geometry.offset()[1];
        let mut first = 8 - (pos_y + offset_length) % 8;
        first = (first % 8).min(visible);
        let first_offset = if offset_length != 0 && first != 0 {
            let mut o = 8 - pos_y % 8;
            o = (o % 8).min(offset_length);
            o + ((offset_length - o) & !7)
        } else {
            0
        };
        let chunks = (visible - first) / 8;
        let last = (visible - first) % 8;
        let phase = self.wave_phase.to_radians();
        let chunk = |chunk_y: i32, length: i32, offset: i32| {
            let wave_pos = phase
                + ((offset + chunk_y) as f32 / self.wave_length as f32) * std::f32::consts::TAU;
            let pos = Rect {
                x: wave_pos.sin() * self.wave_amp as f32 / sx,
                y: chunk_y as f32 / sy,
                w: adjusted.w,
                h: length as f32 / sy,
            };
            let mut t = tex;
            t.y += pos.y;
            t.h = pos.h;
            (pos, t)
        };
        let mut strips = Vec::new();
        if first > 0 {
            strips.push(chunk(0, first, first_offset));
        }
        for i in 0..chunks {
            strips.push(chunk(first + i * 8, 8, offset_length));
        }
        if last > 0 {
            strips.push(chunk(first + chunks * 8, last, offset_length));
        }
        strips
    }

    /// The quads this sprite draws this frame (empty when it shows nothing).
    pub fn describe(&mut self, frame: &Frame) -> &[RenderQuad] {
        self.out.clear();
        if frame.texture == 0 || self.opacity == 0 || frame.flash_hides != 0 {
            return &self.out;
        }
        let [sx, sy] = self.scale();
        let (adjusted, src_origin) = Self::adjusted(frame);
        let waving = self.wave_amp != 0;
        let strips = if waving {
            self.wave(frame, adjusted, src_origin)
        } else {
            Vec::new()
        };

        // updateVisibility.
        if sx == 0.0 || sy == 0.0 {
            return &self.out;
        }
        if sx == 1.0 && sy == 1.0 && self.angle == 0.0 {
            if waving {
                if strips.is_empty() {
                    return &self.out;
                }
            } else {
                let [offset_x, offset_y] = self.geometry.offset();
                let left = self.x + offset_x - (self.ox as f32 + src_origin[0]) as i32;
                let top = self.y + offset_y - (self.oy as f32 + src_origin[1]) as i32;
                let (w, h) = (adjusted.w as i32, adjusted.h as i32);
                let [rx, ry, rw, rh] = self.geometry.rect;
                let overlaps = w > 0
                    && h > 0
                    && rw > 0
                    && rh > 0
                    && left < rx + rw
                    && rx < left + w
                    && top < ry + rh
                    && ry < top + h;
                if !overlaps {
                    return &self.out;
                }
            }
        }

        let color_norm = frame.color.map(|v| (v / 255.0) as f32);
        let tone_norm = frame.tone.map(|v| (v / 255.0) as f32);
        let tone_effect = frame.tone.iter().any(|&v| v as i32 != 0);
        let flashing = frame.flashing != 0;
        let effect = frame.color[3] != 0.0
            || tone_effect
            || flashing
            || self.bush_depth != 0
            || self.invert
            || frame.has_pattern != 0;

        // Sprite::draw's choice of scaling.
        let [bw, bh] = frame.bitmap_size;
        let target = [
            (bw as f32 * sx).round() as i32,
            (bh as f32 * sy).round() as i32,
        ];
        let mut scaling = if target == [bw, bh] {
            0
        } else if target[0] < bw && target[1] < bh {
            frame.smooth_down
        } else {
            frame.smooth_up
        };
        if self.angle != 0.0 {
            scaling = frame.smooth_up;
        }
        if effect || self.opacity != 255 {
            // The effect and alpha shaders only sample nearest.
            scaling = 0;
        }

        let bush = self.bush(frame);
        let origin = [
            self.ox as f32 + src_origin[0],
            self.oy as f32 + src_origin[1],
        ];
        let mut quad = RenderQuad::plain(frame.texture, blend_of(self.blend_type));
        quad.origin = [origin[0] * sx, origin[1] * sy];
        let [offset_x, offset_y] = self.geometry.offset();
        let position = [(self.x + offset_x) as f32, (self.y + offset_y) as f32];
        quad.dst = [
            position[0] - quad.origin[0],
            position[1] - quad.origin[1],
            adjusted.w * sx,
            adjusted.h * sy,
        ];
        let r = adjusted;
        quad.src = if self.mirror {
            [r.x + r.w, r.y, r.x, r.y + r.h]
        } else {
            [r.x, r.y, r.x + r.w, r.y + r.h]
        };
        quad.tint[3] = self.opacity as f32 / 255.0;
        quad.rotation = -self.angle * std::f32::consts::PI / 180.0;
        if effect {
            quad.tone = tone_norm;
            quad.color = if flashing && frame.flash[3] > color_norm[3] {
                frame.flash
            } else {
                color_norm
            };
            quad.bush = [
                bush.slope,
                bush.intercept,
                self.bush_opacity as f32 / 255.0,
                (u32::from(!bush.along_y)
                    | (u32::from(bush.under) << 1)
                    | (u32::from(self.invert) << 2)) as f32,
            ];
        } else {
            quad.bush = [0.0, 0.0, 1.0, 0.0];
        }
        let mut effects = 0;
        if effect && frame.has_pattern != 0 {
            effects |= fx::PATTERN;
        }
        if scaling == 1 {
            quad.bush[3] = (quad.bush[3] as u32 | SMOOTH_FLAG) as f32;
        } else if scaling != 0 {
            effects |= fx::SMOOTH;
        }
        quad.effects = effects;

        if !waving {
            self.out.push(quad);
            return &self.out;
        }
        for (pos, tex) in strips {
            let mut strip = quad;
            strip.dst = [
                position[0] + (pos.x - origin[0]) * sx,
                position[1] + (pos.y - origin[1]) * sy,
                pos.w * sx,
                pos.h * sy,
            ];
            strip.origin = [(origin[0] - pos.x) * sx, (origin[1] - pos.y) * sy];
            strip.src = [tex.x, tex.y, tex.x + tex.w, tex.y + tex.h];
            self.out.push(strip);
        }
        &self.out
    }
}

/// RGSS blend type → `MKXPZ_RENDER_*`.
fn blend_of(blend_type: i32) -> i32 {
    match blend_type {
        1 => blend::ADDITION,
        2 => blend::SUBSTRACTION,
        _ => blend::NORMAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            texture: 7,
            bitmap_size: [64, 48],
            src_rect: [0, 0, 64, 48],
            ..Frame::default()
        }
    }

    /// A sprite in a 640x480 scene at the origin, as the engine places it.
    fn sprite() -> Sprite {
        Sprite {
            geometry: Geometry {
                rect: [0, 0, 640, 480],
                orig: [0, 0],
            },
            ..Sprite::default()
        }
    }

    #[test]
    fn a_plain_sprite_is_one_quad_where_it_stands() {
        let mut s = sprite();
        s.set(Prop::X, 20.0);
        s.set(Prop::Y, 100.0);
        let q = s.describe(&frame())[0];
        assert_eq!(q.dst, [20.0, 100.0, 64.0, 48.0]);
        assert_eq!(q.src, [0.0, 0.0, 64.0, 48.0]);
        assert_eq!(q.blend, blend::NORMAL);
        assert_eq!(q.tint, [1.0; 4]);
    }

    #[test]
    fn origin_zoom_and_mirror() {
        let mut s = sprite();
        s.set(Prop::X, 320.0);
        s.set(Prop::Y, 140.0);
        s.set(Prop::Ox, 32.0);
        s.set(Prop::Oy, 24.0);
        s.set(Prop::ZoomX, 2.0);
        s.set(Prop::Mirror, 1.0);
        let q = s.describe(&frame())[0];
        assert_eq!(q.origin, [64.0, 24.0]);
        assert_eq!(q.dst, [256.0, 116.0, 128.0, 48.0]);
        assert_eq!(q.src, [64.0, 0.0, 0.0, 48.0]);
    }

    #[test]
    fn a_negative_src_rect_corner_moves_the_picture() {
        let mut s = sprite();
        let mut f = frame();
        f.src_rect = [-8, 0, 32, 48];
        let q = s.describe(&f)[0];
        assert_eq!(q.dst[0], 8.0);
        assert_eq!(q.dst[2], 24.0);
        assert_eq!(q.src, [0.0, 0.0, 24.0, 48.0]);
    }

    #[test]
    fn offscreen_or_transparent_draws_nothing() {
        let mut s = sprite();
        s.set(Prop::X, 700.0);
        assert!(s.describe(&frame()).is_empty());
        s.set(Prop::X, 0.0);
        s.set(Prop::Opacity, -5.0);
        assert_eq!(s.get(Prop::Opacity), 0.0);
        assert!(s.describe(&frame()).is_empty());
    }

    #[test]
    fn effects_carry_tone_color_and_a_flat_bush() {
        let mut s = sprite();
        s.set(Prop::BushDepth, 12.0);
        let mut f = frame();
        f.tone = [51.0, 0.0, 0.0, 0.0];
        let q = s.describe(&f)[0];
        assert_eq!(q.tone[0], 0.2);
        // (0 + 48 - 12) / 48
        assert_eq!(q.bush[1], 0.75);
        assert_eq!(q.bush[2], 128.0 / 255.0);
        assert_eq!(q.bush[3], 2.0);
    }

    #[test]
    fn a_wave_is_strips_of_eight_rows() {
        let mut s = sprite();
        s.set(Prop::WaveAmp, 4.0);
        let quads = s.describe(&frame());
        assert_eq!(quads.len(), 6);
        assert!(quads.iter().all(|q| q.dst[3] == 8.0));
    }

    #[test]
    fn update_moves_the_phase_by_whole_steps() {
        let mut s = sprite();
        s.set(Prop::WaveSpeed, 359.0);
        s.update();
        assert_eq!(s.get(Prop::WavePhase), 1.0);
        s.set(Prop::WavePhase, -30.0);
        assert_eq!(s.get(Prop::WavePhase), 330.0);
    }

    #[test]
    fn unknown_blend_types_are_normal() {
        let mut s = sprite();
        s.set(Prop::BlendType, 5.0);
        assert_eq!(s.get(Prop::BlendType), 0.0);
        s.set(Prop::BlendType, 2.0);
        assert_eq!(s.describe(&frame())[0].blend, blend::SUBSTRACTION);
    }

    #[test]
    fn sort_y_follows_the_rgss_version() {
        let mut sprite = sprite();
        sprite.set(Prop::Y, 120.0);
        // RGSS1 orders equal z by the creation stamp only.
        assert_eq!(sprite.sort_y(1), 0);
        assert_eq!(sprite.sort_y(2), 120);
        assert_eq!(sprite.sort_y(3), 120);
        sprite.set(Prop::Y, -7.0);
        assert_eq!(sprite.sort_y(3), -7);
    }

    #[test]
    fn a_new_sprite_has_the_rgss_defaults() {
        let s = sprite();
        assert_eq!(s.get(Prop::ZoomX), 1.0);
        assert_eq!(s.get(Prop::ZoomY), 1.0);
        assert_eq!(s.get(Prop::Opacity), 255.0);
        assert_eq!(s.get(Prop::BushOpacity), 128.0);
        assert_eq!(s.get(Prop::WaveLength), 180.0);
        assert_eq!(s.get(Prop::WaveSpeed), 360.0);
        assert_eq!(s.get(Prop::PatternTile), 1.0);
        assert_eq!(s.get(Prop::Mirror), 0.0);
    }

    #[test]
    fn opacity_values_are_clamped_to_a_byte() {
        let mut s = sprite();
        for prop in [Prop::Opacity, Prop::BushOpacity, Prop::PatternOpacity] {
            s.set(prop, 300.0);
            assert_eq!(s.get(prop), 255.0, "{prop:?} above 255");
            s.set(prop, -40.0);
            assert_eq!(s.get(prop), 0.0, "{prop:?} below 0");
        }
    }

    #[test]
    fn zoom_keeps_its_fraction_and_is_stored_as_a_float() {
        let mut s = sprite();
        s.set(Prop::ZoomX, 0.5);
        s.set(Prop::ZoomY, 2.25);
        assert_eq!(s.get(Prop::ZoomX), 0.5);
        assert_eq!(s.get(Prop::ZoomY), 2.25);
    }

    #[test]
    fn an_unknown_property_id_is_not_a_property() {
        assert_eq!(Prop::from_raw(-1), None);
        assert_eq!(Prop::from_raw(10_000), None);
    }
}
