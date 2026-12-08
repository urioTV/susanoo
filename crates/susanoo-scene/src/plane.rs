//! RGSS `Plane`, as mkxp-z's `display/plane.cpp` drew it: one quad over the
//! viewport whose texture repeats, offset by ox/oy and scaled by zoom. The
//! engine's `Plane` is a facade that keeps bitmap, color and tone and hands
//! their values over each frame.

use crate::cut::cut;
use crate::quad::{RenderQuad, blend};
use crate::refs::{self, Refs};
use crate::scene::Geometry;

/// `MkxpzPlaneProp`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    Ox = 0,
    Oy,
    ZoomX,
    ZoomY,
    Opacity,
    BlendType,
}

impl Prop {
    /// The property for a raw id.
    pub fn from_raw(id: i32) -> Option<Self> {
        [
            Prop::Ox,
            Prop::Oy,
            Prop::ZoomX,
            Prop::ZoomY,
            Prop::Opacity,
            Prop::BlendType,
        ]
        .get(usize::try_from(id).ok()?)
        .copied()
    }
}

/// `MkxpzPlaneFrame`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame {
    pub texture: i32,
    pub bitmap_size: [i32; 2],
    pub color: [f64; 4],
    pub tone: [f64; 4],
}

/// One plane's own state.
#[derive(Debug, Clone)]
pub struct Plane {
    ox: i32,
    oy: i32,
    zoom_x: f32,
    zoom_y: f32,
    opacity: i32,
    blend_type: i32,
    /// The objects it draws with: its bitmap, and the colour and tone it owns
    /// (see [`crate::refs`]).
    refs: Refs,
    pub(crate) geometry: Geometry,
    out: Vec<RenderQuad>,
}

impl Default for Plane {
    fn default() -> Self {
        Self {
            ox: 0,
            oy: 0,
            zoom_x: 1.0,
            zoom_y: 1.0,
            opacity: 255,
            blend_type: 0,
            refs: Refs::default(),
            geometry: Geometry::default(),
            out: Vec::new(),
        }
    }
}

impl Plane {
    /// Sets an attribute as RGSS does (zoom never below 0: RGSS hangs).
    pub fn set(&mut self, prop: Prop, value: f64) {
        match prop {
            Prop::Ox => self.ox = value as i32,
            Prop::Oy => self.oy = value as i32,
            Prop::ZoomX => self.zoom_x = (value as f32).max(0.0),
            Prop::ZoomY => self.zoom_y = (value as f32).max(0.0),
            Prop::Opacity => self.opacity = (value as i32).clamp(0, 255),
            Prop::BlendType => {
                let v = value as i32;
                self.blend_type = if (0..=2).contains(&v) { v } else { 0 };
            }
        }
    }

    /// Reads an attribute back.
    pub fn get(&self, prop: Prop) -> f64 {
        match prop {
            Prop::Ox => self.ox.into(),
            Prop::Oy => self.oy.into(),
            Prop::ZoomX => self.zoom_x.into(),
            Prop::ZoomY => self.zoom_y.into(),
            Prop::Opacity => self.opacity.into(),
            Prop::BlendType => self.blend_type.into(),
        }
    }

    /// `Plane#bitmap=` (`Plane::setBitmap`): a bitmap the engine cannot draw
    /// (absent, or disposed) is no bitmap, and the pattern is not touched — a
    /// plane has no source rectangle to take from it.
    pub fn set_bitmap(&mut self, given: usize, alive: bool) {
        self.refs
            .set(refs::BITMAP, if given != 0 && alive { given } else { 0 });
    }

    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: the `color` and `tone` objects the plane
    /// owns. A bitmap has a rule of its own: [`Plane::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        self.refs.set(which, handle);
    }

    /// The quads for this frame: the viewport covered by copies of the
    /// bitmap.
    pub fn describe(&mut self, frame: &Frame) -> &[RenderQuad] {
        self.out.clear();
        if frame.texture == 0 || self.opacity == 0 || self.zoom_x == 0.0 || self.zoom_y == 0.0 {
            return &self.out;
        }
        let [rx, ry, rw, rh] = self.geometry.rect.map(|v| v as f32);
        let [bw, bh] = frame.bitmap_size.map(|v| v as f32);
        // updateQuadSource (npot_repeat): one quad over the viewport.
        let [origin_x, origin_y] = self.geometry.orig;
        let sx = (origin_x as f32 + self.ox as f32) / self.zoom_x;
        let sy = (origin_y as f32 + self.oy as f32) / self.zoom_y;
        let (sw, sh) = (rw / self.zoom_x, rh / self.zoom_y);
        let blend = match self.blend_type {
            1 => blend::ADDITION,
            2 => blend::SUBSTRACTION,
            _ => blend::NORMAL,
        };
        let mut style = RenderQuad::plain(frame.texture, blend);
        let tone_effect = frame.tone.iter().any(|&v| v as i32 != 0);
        if frame.color[3] != 0.0 || tone_effect || self.opacity != 255 {
            style.tone = frame.tone.map(|v| (v / 255.0) as f32);
            style.color = frame.color.map(|v| (v / 255.0) as f32);
            style.tint[3] = self.opacity as f32 / 255.0;
        }
        // The quad's vertices are in scene coordinates (the viewport
        // translates them), so x and y start at the scene rectangle.
        let xs = cut(rx, rx + rw, sx, sx + sw, bw, true);
        let ys = cut(ry, ry + rh, sy, sy + sh, bh, true);
        for y in &ys {
            for x in &xs {
                let mut quad = style;
                quad.dst = [x.p0, y.p0, x.p1 - x.p0, y.p1 - y.p0];
                quad.src = [x.t0, y.t0, x.t1, y.t1];
                self.out.push(quad);
            }
        }
        &self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_the_viewport_with_copies() {
        let mut p = Plane::default();
        p.geometry.rect = [0, 0, 128, 48];
        p.set(Prop::Ox, 16.0);
        let frame = Frame {
            texture: 3,
            bitmap_size: [64, 48],
            ..Frame::default()
        };
        let quads = p.describe(&frame);
        assert_eq!(quads.len(), 3);
        assert_eq!(quads[0].dst, [0.0, 0.0, 48.0, 48.0]);
        assert_eq!(quads[0].src, [16.0, 0.0, 64.0, 48.0]);
        let total: f32 = quads.iter().map(|q| q.dst[2]).sum();
        assert_eq!(total, 128.0);
    }

    #[test]
    fn a_viewport_sized_rectangle_tiles_a_handful_of_quads() {
        // The span count follows from the rectangle: the bitmap repeated
        // across it, ceil(width / bitmap width) + 1 by the same in y. A rect
        // read from the wrong memory (a viewport's, before its own was ever
        // assigned) turned this into millions of quads and killed the process
        // on a device, so the count is asserted, not just the coverage.
        let mut p = Plane::default();
        p.geometry.rect = [320, 240, 300, 200];
        p.set(Prop::ZoomX, 2.0);
        let frame = Frame {
            texture: 3,
            bitmap_size: [64, 48],
            ..Frame::default()
        };
        let quads = p.describe(&frame);
        // 300 / 2 = 150 across, 200 down, over a 64x48 bitmap.
        let across = (150.0f32 / 64.0).ceil() as usize;
        let down = (200.0f32 / 48.0).ceil() as usize;
        assert_eq!(quads.len(), across * down);
        assert!(
            quads.len() < 100,
            "{} quads for a 300x200 viewport",
            quads.len()
        );
        for quad in quads.iter() {
            let [x, y, w, h] = quad.dst;
            assert!(x >= 320.0 && x + w <= 320.0 + 300.0, "{quad:?}");
            assert!(y >= 240.0 && y + h <= 240.0 + 200.0, "{quad:?}");
        }
    }

    #[test]
    fn zoom_is_never_negative_and_zero_hides() {
        let mut p = Plane::default();
        p.geometry.rect = [0, 0, 8, 8];
        p.set(Prop::ZoomX, -2.0);
        assert_eq!(p.get(Prop::ZoomX), 0.0);
        let frame = Frame {
            texture: 3,
            bitmap_size: [8, 8],
            ..Frame::default()
        };
        assert!(p.describe(&frame).is_empty());
    }
}
