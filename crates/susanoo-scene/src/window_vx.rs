//! RGSS2/3 `Window` (VX, VX Ace), as mkxp-z's `display/windowvx.cpp` drew
//! it: the base (stretched and tiled background with tone and back_opacity,
//! then the frame) always goes through an offscreen target, which openness
//! squeezes; then the scroll arrows and pause, the cursor and the contents,
//! clipped to the padded rectangle. The engine's `Window` is one facade; what
//! the window points at (its windowskin, its contents, its cursor rectangle
//! and its tone) and the frame it draws are the host's.

use crate::item::Item;
use crate::quad::{RenderQuad, SMOOTH_FLAG, blend};
use crate::refs::{self, Refs};
use crate::scene::Geometry;
use crate::window::{Face, Tile, intersect, tiles, tiles_h, tiles_v};

/// `MkxpzWindowVXProp`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    X = 0,
    Y,
    Width,
    Height,
    Ox,
    Oy,
    Padding,
    PaddingBottom,
    Opacity,
    BackOpacity,
    ContentsOpacity,
    Openness,
    Active,
    ArrowsVisible,
    Pause,
    /// Write-only: the RGSS version (sets the defaults), before anything else.
    Rgss,
}

impl Prop {
    pub fn from_raw(id: i32) -> Option<Self> {
        use Prop::*;
        [
            X,
            Y,
            Width,
            Height,
            Ox,
            Oy,
            Padding,
            PaddingBottom,
            Opacity,
            BackOpacity,
            ContentsOpacity,
            Openness,
            Active,
            ArrowsVisible,
            Pause,
            Rgss,
        ]
        .get(usize::try_from(id).ok()?)
        .copied()
    }
}

const STRETCH: [i32; 4] = [1, 1, 62, 62];
const TILE: [i32; 4] = [0, 64, 64, 64];
const CORNERS: [[i32; 4]; 4] = [
    [64, 0, 16, 16],
    [112, 0, 16, 16],
    [64, 48, 16, 16],
    [112, 48, 16, 16],
];
/// Left, right, top, bottom.
const BORDERS: [[i32; 4]; 4] = [
    [64, 16, 16, 32],
    [112, 16, 16, 32],
    [80, 0, 32, 16],
    [80, 48, 32, 16],
];
const ARROWS: [[i32; 4]; 4] = [
    [80, 24, 8, 16],
    [104, 24, 8, 16],
    [88, 16, 16, 8],
    [88, 40, 16, 8],
];
const PAUSE: [[i32; 4]; 4] = [
    [96, 64, 16, 16],
    [112, 64, 16, 16],
    [96, 80, 16, 16],
    [112, 80, 16, 16],
];
/// Corners tl tr bl br, sides l r t b, centre.
const CURSOR_CORNERS: [[i32; 4]; 4] = [
    [64, 64, 4, 4],
    [92, 64, 4, 4],
    [64, 92, 4, 4],
    [92, 92, 4, 4],
];
const CURSOR_SIDES: [[i32; 4]; 4] = [
    [64, 68, 4, 24],
    [92, 68, 4, 24],
    [68, 64, 24, 4],
    [68, 92, 24, 4],
];
const CURSOR_CENTRE: [i32; 4] = [68, 68, 24, 24];
const CURSOR_ALPHA: [u8; 40] = [
    0xFF, 0xF7, 0xEF, 0xE7, 0xDF, 0xD7, 0xCF, 0xC7, 0xBF, 0xB7, 0xAF, 0xA7, 0x9F, 0x97, 0x8F, 0x87,
    0x7F, 0x77, 0x6F, 0x67, 0x5F, 0x67, 0x6F, 0x77, 0x7F, 0x87, 0x8F, 0x97, 0x9F, 0xA7, 0xAF, 0xB7,
    0xBF, 0xC7, 0xCF, 0xD7, 0xDF, 0xE7, 0xEF, 0xF7,
];
const CURSOR_ALPHA_RESET: usize = 0x10;
const PAUSE_ALPHA: [u8; 9] = [0x00, 0x20, 0x40, 0x60, 0x80, 0xA0, 0xC0, 0xE0, 0xFF];
const PAUSE_QUAD_STEPS: usize = 64;

fn rect(r: [i32; 4]) -> [f32; 4] {
    r.map(|v| v as f32)
}

fn tile(tex: [i32; 4], pos: [f32; 4], alpha: f32) -> Tile {
    Tile {
        tex: rect(tex),
        pos,
        alpha,
    }
}

/// One VX window's own state.
#[derive(Debug, Clone)]
pub struct WindowVx {
    rgss: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    ox: i32,
    oy: i32,
    padding: i32,
    padding_bottom: i32,
    opacity: i32,
    back_opacity: i32,
    contents_opacity: i32,
    openness: i32,
    active: bool,
    arrows_visible: bool,
    pause: bool,
    cursor_step: usize,
    pause_alpha_step: usize,
    pause_quad_step: usize,
    /// The objects it points at: its windowskin, its contents, the cursor
    /// rectangle it owns and its tone (see [`crate::refs`]).
    refs: Refs,
    /// The offscreen target the base always goes through: a texture id the host
    /// hands out when the object is made and frees with it.
    base_target: i32,
    pub(crate) geometry: Geometry,
    out: Vec<Item>,
}

impl Default for WindowVx {
    fn default() -> Self {
        Self::for_rgss(3)
    }
}

impl WindowVx {
    fn for_rgss(rgss: i32) -> Self {
        let padding = if rgss >= 3 { 12 } else { 16 };
        Self {
            rgss,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            ox: 0,
            oy: 0,
            padding,
            padding_bottom: padding,
            opacity: 255,
            back_opacity: if rgss >= 3 { 192 } else { 255 },
            contents_opacity: 255,
            openness: 255,
            active: true,
            arrows_visible: true,
            pause: false,
            cursor_step: 0,
            pause_alpha_step: 0,
            pause_quad_step: 0,
            refs: Refs::default(),
            base_target: 0,
            geometry: Geometry::default(),
            out: Vec::new(),
        }
    }

    pub fn set(&mut self, prop: Prop, value: f64) {
        let v = value as i32;
        let on = value != 0.0;
        match prop {
            Prop::Rgss => {
                // The defaults follow the version; what the window points at,
                // the target it owns and its place do not.
                let (x, y, w, h) = (self.x, self.y, self.width, self.height);
                let (refs, target) = (self.refs, self.base_target);
                *self = Self::for_rgss(v);
                (self.x, self.y, self.width, self.height) = (x, y, w, h);
                self.refs = refs;
                self.base_target = target;
            }
            Prop::X => self.x = v,
            Prop::Y => self.y = v,
            Prop::Width => self.width = v,
            Prop::Height => self.height = v,
            Prop::Ox => self.ox = v,
            Prop::Oy => self.oy = v,
            Prop::Padding => {
                self.padding = v;
                self.padding_bottom = v;
            }
            Prop::PaddingBottom => self.padding_bottom = v,
            Prop::Opacity => self.opacity = v.clamp(0, 255),
            Prop::BackOpacity => self.back_opacity = v.clamp(0, 255),
            Prop::ContentsOpacity => self.contents_opacity = v.clamp(0, 255),
            Prop::Openness => self.openness = v.clamp(0, 255),
            Prop::Active => {
                if on != self.active {
                    self.active = on;
                    self.cursor_step = CURSOR_ALPHA_RESET;
                }
            }
            Prop::ArrowsVisible => self.arrows_visible = on,
            Prop::Pause => {
                if on != self.pause {
                    self.pause = on;
                    self.pause_alpha_step = 0;
                    self.pause_quad_step = 0;
                }
            }
        }
    }

    pub fn get(&self, prop: Prop) -> f64 {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        match prop {
            Prop::Rgss => self.rgss.into(),
            Prop::X => self.x.into(),
            Prop::Y => self.y.into(),
            Prop::Width => self.width.into(),
            Prop::Height => self.height.into(),
            Prop::Ox => self.ox.into(),
            Prop::Oy => self.oy.into(),
            Prop::Padding => self.padding.into(),
            Prop::PaddingBottom => self.padding_bottom.into(),
            Prop::Opacity => self.opacity.into(),
            Prop::BackOpacity => self.back_opacity.into(),
            Prop::ContentsOpacity => self.contents_opacity.into(),
            Prop::Openness => self.openness.into(),
            Prop::Active => b(self.active),
            Prop::ArrowsVisible => b(self.arrows_visible),
            Prop::Pause => b(self.pause),
        }
    }

    /// `WindowVX#update`: the cursor blinks while active, the pause animates.
    pub fn update(&mut self) {
        if self.active {
            self.cursor_step = (self.cursor_step + 1) % CURSOR_ALPHA.len();
        }
        if self.pause {
            if self.pause_alpha_step < PAUSE_ALPHA.len() - 1 {
                self.pause_alpha_step += 1;
            }
            self.pause_quad_step = (self.pause_quad_step + 1) % PAUSE_QUAD_STEPS;
        }
    }

    fn size(&self) -> (i32, i32) {
        (self.width.max(0), self.height.max(0))
    }

    /// `rebuildBaseVert`: stretched layer, tiled layer, corners, sides.
    /// Returns the tiles and how many belong to the tiled layer.
    fn base_tiles(&self) -> (Vec<Tile>, usize) {
        let (w, h) = self.size();
        let back = [2, 2, w - 4, h - 4];
        let mut out = vec![tile(STRETCH, rect(back), 1.0)];
        tiles(TILE, back, &mut out);
        let tiled = out.len() - 1;
        let (cx, cy) = ((w - 16) as f32, (h - 16) as f32);
        let corners = [
            [0.0, 0.0, 16.0, 16.0],
            [cx, 0.0, 16.0, 16.0],
            [0.0, cy, 16.0, 16.0],
            [cx, cy, 16.0, 16.0],
        ];
        for (src, pos) in CORNERS.iter().zip(corners) {
            out.push(tile(*src, pos, 1.0));
        }
        let (sw, sh) = (w - 32, h - 32);
        if sw > 0 {
            tiles_v(BORDERS[0], sh, 0, 16, &mut out);
            tiles_v(BORDERS[1], sh, w - 16, 16, &mut out);
        }
        if sh > 0 {
            tiles_h(BORDERS[2], sw, 16, 0, &mut out);
            tiles_h(BORDERS[3], sw, 16, h - 16, &mut out);
        }
        (out, tiled)
    }

    /// `rebuildCursorVert`: nine pieces 4 px wide, local to the cursor.
    fn cursor_tiles(r: [i32; 4], alpha: f32) -> Vec<Tile> {
        let [_, _, w, h] = r;
        if w <= 0 || h <= 0 {
            return Vec::new();
        }
        let (cx, cy) = ((w - 4) as f32, (h - 4) as f32);
        let (sx, sy) = ((w - 8) as f32, (h - 8) as f32);
        let mut out = Vec::new();
        let corners = [
            [0.0, 0.0, 4.0, 4.0],
            [cx, 0.0, 4.0, 4.0],
            [0.0, cy, 4.0, 4.0],
            [cx, cy, 4.0, 4.0],
        ];
        for (src, pos) in CURSOR_CORNERS.iter().zip(corners) {
            out.push(tile(*src, pos, alpha));
        }
        let (lr, tb) = (h > 8, w > 8);
        if lr {
            out.push(tile(CURSOR_SIDES[0], [0.0, 4.0, 4.0, sy], alpha));
            out.push(tile(CURSOR_SIDES[1], [cx, 4.0, 4.0, sy], alpha));
        }
        if tb {
            out.push(tile(CURSOR_SIDES[2], [4.0, 0.0, sx, 4.0], alpha));
            out.push(tile(CURSOR_SIDES[3], [4.0, cy, sx, 4.0], alpha));
        }
        if lr && tb {
            out.push(tile(CURSOR_CENTRE, [4.0, 4.0, sx, sy], alpha));
        }
        out
    }

    #[allow(clippy::too_many_arguments)] // One tile submission's draw state.
    fn push(
        &mut self,
        tiles: &[Tile],
        texture: i32,
        blend: i32,
        at: [f32; 2],
        style: &RenderQuad,
        smooth: bool,
        clip: [i32; 4],
    ) {
        if clip[2] == 0 || clip[3] == 0 {
            return;
        }
        for t in tiles {
            let mut q = *style;
            q.texture = texture;
            q.blend = blend;
            q.dst = [t.pos[0] + at[0], t.pos[1] + at[1], t.pos[2], t.pos[3]];
            q.src = [t.tex[0], t.tex[1], t.tex[0] + t.tex[2], t.tex[1] + t.tex[3]];
            q.tint[3] *= t.alpha;
            if smooth {
                q.bush[3] = SMOOTH_FLAG as f32;
            }
            q.clip = clip;
            self.out.push(Item::quad(q));
        }
    }

    /// The items for this frame, built from `face` (the objects the window
    /// points at) and the offscreen target it owns.
    pub fn describe(&mut self, face: &Face) -> &[Item] {
        self.out.clear();
        let (w, h) = self.size();
        if w == 0 || h == 0 {
            return &self.out;
        }
        let at = [
            (self.x + self.geometry.offset()[0]) as f32,
            (self.y + self.geometry.offset()[1]) as f32,
        ];
        let none = [0, 0, -1, -1];
        let plain = RenderQuad::plain(0, blend::NORMAL);
        if face.skin != 0 && self.base_target != 0 {
            // redrawBaseTex.
            let (base, tiled) = self.base_tiles();
            let mut layer = plain;
            layer.tone = face.tone.map(|v| (v / 255.0) as f32);
            layer.tint[3] = self.back_opacity as f32 / 255.0;
            self.out.push(Item::begin_target(self.base_target, w, h));
            self.push(
                &base[..1],
                face.skin,
                blend::REPLACE,
                [0.0; 2],
                &layer,
                true,
                none,
            );
            self.push(
                &base[1..=tiled],
                face.skin,
                blend::KEEP_DEST_ALPHA,
                [0.0; 2],
                &layer,
                true,
                none,
            );
            self.push(
                &base[tiled + 1..],
                face.skin,
                blend::NORMAL,
                [0.0; 2],
                &plain,
                true,
                none,
            );
            self.out.push(Item::end_target());
            // updateBaseQuad: openness squeezes the base towards the middle.
            let open = self.openness as f32 / 255.0;
            let squeezed = Tile {
                tex: [0.0, 0.0, w as f32, h as f32],
                pos: [
                    0.0,
                    (h as f32 / 2.0) * (1.0 - open),
                    w as f32,
                    h as f32 * open,
                ],
                alpha: self.opacity as f32 / 255.0,
            };
            self.push(
                &[squeezed],
                self.base_target,
                blend::NORMAL,
                at,
                &plain,
                true,
                none,
            );
            if self.openness < 255 {
                return &self.out;
            }
            // rebuildCtrlVert: arrows and the pause, under no clip.
            let mut ctrl = Vec::new();
            let arrow = [(w - 16) / 2, (h - 16) / 2];
            let pad = [
                self.padding,
                self.padding,
                (w - self.padding * 2).max(0),
                (h - (self.padding + self.padding_bottom)).max(0),
            ];
            if face.contents != 0 && self.arrows_visible {
                let [cw, ch] = face.contents_size;
                let pos = [
                    [4, arrow[1], 8, 16],
                    [w - 12, arrow[1], 8, 16],
                    [arrow[0], 4, 16, 8],
                    [arrow[0], h - 12, 16, 8],
                ];
                if self.ox > 0 {
                    ctrl.push(tile(ARROWS[0], rect(pos[0]), 1.0));
                }
                if self.oy > 0 {
                    ctrl.push(tile(ARROWS[2], rect(pos[2]), 1.0));
                }
                if pad[2] < cw - self.ox {
                    ctrl.push(tile(ARROWS[1], rect(pos[1]), 1.0));
                }
                if pad[3] < ch - self.oy {
                    ctrl.push(tile(ARROWS[3], rect(pos[3]), 1.0));
                }
            }
            if self.pause {
                let frame_index = self.pause_quad_step / 16;
                ctrl.push(tile(
                    PAUSE[frame_index],
                    rect([arrow[0], h - 16, 16, 16]),
                    f32::from(PAUSE_ALPHA[self.pause_alpha_step]) / 255.0,
                ));
            }
            self.push(&ctrl, face.skin, blend::NORMAL, at, &plain, true, none);
        } else if self.openness < 255 {
            return &self.out;
        }

        // The cursor and contents, clipped.
        let window = [at[0] as i32, at[1] as i32, w, h];
        let pad_rect = [
            self.padding,
            self.padding,
            (w - self.padding * 2).max(0),
            (h - (self.padding + self.padding_bottom)).max(0),
        ];
        let clip_local = intersect([0, 0, w, h], pad_rect);
        let clip_screen = [
            clip_local[0] + window[0],
            clip_local[1] + window[1],
            clip_local[2],
            clip_local[3],
        ];
        let outer = if self.rgss >= 3 { clip_screen } else { window };
        let pad_pos = [window[0] + pad_rect[0], window[1] + pad_rect[1]];
        let [cx, cy, cw, ch] = face.cursor_rect;
        if face.skin != 0 && cw > 0 && ch > 0 {
            let mut pos = [pad_pos[0] + cx, pad_pos[1] + cy];
            if self.rgss >= 3 {
                pos[0] -= self.ox;
                pos[1] -= self.oy;
            }
            let alpha = f32::from(CURSOR_ALPHA[self.cursor_step]) / 255.0;
            let cursor = Self::cursor_tiles(face.cursor_rect, alpha);
            self.push(
                &cursor,
                face.skin,
                blend::NORMAL,
                [pos[0] as f32, pos[1] as f32],
                &plain,
                true,
                outer,
            );
        }
        if face.contents != 0 && self.contents_opacity > 0 {
            let clip = if self.rgss <= 2 {
                intersect(outer, clip_screen)
            } else {
                outer
            };
            let [w, h] = face.contents_size;
            let contents = Tile {
                tex: [0.0, 0.0, w as f32, h as f32],
                pos: [0.0, 0.0, w as f32, h as f32],
                alpha: self.contents_opacity as f32 / 255.0,
            };
            let pos = [(pad_pos[0] - self.ox) as f32, (pad_pos[1] - self.oy) as f32];
            self.push(
                &[contents],
                face.contents,
                blend::NORMAL,
                pos,
                &plain,
                false,
                clip,
            );
        }
        &self.out
    }
}

impl WindowVx {
    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: the cursor rectangle, the tone and the
    /// objects the engine hands over with `initDynAttribs`. A bitmap has a rule
    /// of its own: [`WindowVx::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        self.refs.set(which, handle);
    }

    /// `windowskin=` and `contents=`: a bitmap that is NULL or disposed is no
    /// bitmap at all (the C++'s `nullOrDisposed`), anything else is taken as it
    /// is.
    pub fn set_bitmap(&mut self, which: i32, given: usize, alive: bool) {
        if !matches!(which, refs::WINDOWSKIN | refs::CONTENTS) {
            return;
        }
        self.refs
            .set(which, if given != 0 && alive { given } else { 0 });
    }

    /// The offscreen target the base is drawn through.
    pub fn set_base_target(&mut self, id: i32) {
        self.base_target = id;
    }

    /// The offscreen target the object owns, for the host to free.
    pub fn base_target(&self) -> i32 {
        self.base_target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(w: i32, h: i32) -> WindowVx {
        let mut win = WindowVx::default();
        win.set(Prop::Width, w.into());
        win.set(Prop::Height, h.into());
        win
    }

    #[test]
    fn rgss3_defaults() {
        let w = WindowVx::default();
        assert_eq!(w.get(Prop::Padding), 12.0);
        assert_eq!(w.get(Prop::BackOpacity), 192.0);
        let mut vx = WindowVx::default();
        vx.set(Prop::Rgss, 2.0);
        assert_eq!(vx.get(Prop::Padding), 16.0);
        assert_eq!(vx.get(Prop::BackOpacity), 255.0);
    }

    #[test]
    fn the_version_keeps_the_objects_and_the_target() {
        let mut w = WindowVx::default();
        w.set_base_target(8);
        w.set_reference(crate::refs::CURSOR_RECT, 0x9001);
        w.set_reference(crate::refs::TONE, 0x9002);
        w.set(Prop::Width, 100.into());
        w.set(Prop::Height, 80.into());
        w.set(Prop::Rgss, 2.0);
        // The defaults are RGSS2's now, and its size is not touched...
        assert_eq!(w.get(Prop::Padding), 16.0);
        assert_eq!(w.get(Prop::Width), 100.0);
        assert_eq!(w.get(Prop::Height), 80.0);
        // ...nor is anything the window points at or the target it owns.
        assert_eq!(w.reference(crate::refs::CURSOR_RECT), 0x9001);
        assert_eq!(w.reference(crate::refs::TONE), 0x9002);
        assert_eq!(w.base_target(), 8);
    }

    #[test]
    fn the_base_goes_through_the_target_squeezed_by_openness() {
        let mut w = window(100, 80);
        w.set(Prop::Openness, 128.0);
        w.set_base_target(8);
        let face = Face {
            skin: 4,
            ..Face::default()
        };
        let items = w.describe(&face);
        assert_eq!(items[0].op, crate::item::BEGIN_TARGET);
        let base = items.last().unwrap().quad;
        assert_eq!(base.texture, 8);
        let open = 128.0 / 255.0;
        assert_eq!(base.dst[3], 80.0 * open);
    }

    #[test]
    fn a_cursor_is_nine_pieces_inside_the_padding() {
        let mut w = window(200, 120);
        w.set_base_target(8);
        let face = Face {
            skin: 4,
            cursor_rect: [0, 0, 100, 24],
            ..Face::default()
        };
        let items: Vec<_> = w
            .describe(&face)
            .iter()
            .filter(|i| i.op == crate::item::QUAD && i.quad.texture == 4 && i.quad.clip[2] > 0)
            .copied()
            .collect();
        assert_eq!(items.len(), 9);
        assert_eq!(items[0].quad.dst[0], 12.0);
    }
}
