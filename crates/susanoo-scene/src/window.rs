//! RGSS `Window` (RGSS1, XP), as mkxp-z's `display/window.cpp` drew it: the
//! base (background, stretched or tiled, and the frame), drawn through an
//! offscreen target when the window is translucent, and the controls (cursor,
//! scroll arrows, pause animation, contents) two layers above. The engine's
//! `Window` is a facade that keeps the two scene elements; what the window
//! points at (its windowskin, its contents and its cursor rectangle) and the
//! frame it draws are the host's.

use crate::item::Item;
use crate::quad::{RenderQuad, SMOOTH_FLAG, blend};
use crate::refs::{self, Refs};
use crate::scene::Geometry;

/// `MkxpzWindowProp`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    X = 0,
    Y,
    Width,
    Height,
    Ox,
    Oy,
    Opacity,
    BackOpacity,
    ContentsOpacity,
    Stretch,
    Active,
    Pause,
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
            Opacity,
            BackOpacity,
            ContentsOpacity,
            Stretch,
            Active,
            Pause,
        ]
        .get(usize::try_from(id).ok()?)
        .copied()
    }
}

/// What a window's own frame is built from: the objects the window points at,
/// as one frame reads them. The C++ `WindowPrivate::draw` gathered the same
/// numbers from its own fields (`MkxpzWindowFrame` before it moved here).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Face {
    /// The windowskin's texture, 0 when there is none or it was disposed.
    pub skin: i32,
    /// The contents' texture, 0 when there is none or it was disposed.
    pub contents: i32,
    /// The contents' size, which the arrows and the clipping work from.
    pub contents_size: [i32; 2],
    /// The rectangle `Window#cursor_rect` holds.
    pub cursor_rect: [i32; 4],
    /// The tone `Window#tone` holds; RGSS2/3's, all zero for RGSS1.
    pub tone: [f64; 4],
}

const BACKGROUND: [i32; 4] = [0, 0, 128, 128];
const CURSOR: [i32; 4] = [128, 64, 32, 32];
const PAUSE: [[i32; 4]; 4] = [
    [160, 64, 16, 16],
    [176, 64, 16, 16],
    [160, 80, 16, 16],
    [176, 80, 16, 16],
];
/// Left, right, top, bottom.
const BORDERS: [[i32; 4]; 4] = [
    [128, 16, 16, 32],
    [176, 16, 16, 32],
    [144, 0, 32, 16],
    [144, 48, 32, 16],
];
/// Top-left, top-right, bottom-left, bottom-right.
const CORNERS: [[i32; 4]; 4] = [
    [128, 0, 16, 16],
    [176, 0, 16, 16],
    [128, 48, 16, 16],
    [176, 48, 16, 16],
];
/// Left, right, top, bottom.
const ARROWS: [[i32; 4]; 4] = [
    [144, 24, 8, 16],
    [168, 24, 8, 16],
    [152, 16, 16, 8],
    [152, 40, 16, 8],
];
const CURSOR_ALPHA: [u8; 32] = [
    0xFF, 0xF7, 0xEF, 0xE7, 0xDF, 0xD7, 0xCF, 0xC7, 0xBF, 0xB7, 0xAF, 0xA7, 0x9F, 0x97, 0x8F, 0x87,
    0x7F, 0x87, 0x8F, 0x97, 0x9F, 0xA7, 0xAF, 0xB7, 0xBF, 0xC7, 0xCF, 0xD7, 0xDF, 0xE7, 0xEF, 0xF7,
];
const PAUSE_QUAD: [u8; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3,
];
const PAUSE_ALPHA: [u8; 9] = [0x00, 0x20, 0x40, 0x60, 0x80, 0xA0, 0xC0, 0xE0, 0xFF];

/// A skin quad: texture rectangle, position rectangle (window space),
/// alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub tex: [f32; 4],
    pub pos: [f32; 4],
    pub alpha: f32,
}

fn rect(r: [i32; 4]) -> [f32; 4] {
    r.map(|v| v as f32)
}

/// `TileQuads::buildH`: `source` repeated along x over `width`.
pub fn tiles_h(source: [i32; 4], width: i32, x: i32, y: i32, out: &mut Vec<Tile>) {
    if width <= 0 || source[2] <= 0 {
        return;
    }
    let (full, part) = (width / source[2], width % source[2]);
    let mut dx = x;
    for _ in 0..full {
        out.push(Tile {
            tex: rect(source),
            pos: rect([dx, y, source[2], source[3]]),
            alpha: 1.0,
        });
        dx += source[2];
    }
    if part != 0 {
        out.push(Tile {
            tex: rect([source[0], source[1], part, source[3]]),
            pos: rect([dx, y, part, source[3]]),
            alpha: 1.0,
        });
    }
}

/// `TileQuads::buildV`: `source` repeated along y over `height`.
pub fn tiles_v(source: [i32; 4], height: i32, x: i32, y: i32, out: &mut Vec<Tile>) {
    if height <= 0 || source[3] <= 0 {
        return;
    }
    let (full, part) = (height / source[3], height % source[3]);
    let mut dy = y;
    for _ in 0..full {
        out.push(Tile {
            tex: rect(source),
            pos: rect([x, dy, source[2], source[3]]),
            alpha: 1.0,
        });
        dy += source[3];
    }
    if part != 0 {
        out.push(Tile {
            tex: rect([source[0], source[1], source[2], part]),
            pos: rect([x, dy, source[2], part]),
            alpha: 1.0,
        });
    }
}

/// `TileQuads::build`: `source` tiled over `dest`, row by row.
pub fn tiles(source: [i32; 4], dest: [i32; 4], out: &mut Vec<Tile>) {
    let [x, mut y, w, h] = dest;
    if w <= 0 || h <= 0 || source[3] <= 0 {
        return;
    }
    for _ in 0..h / source[3] {
        tiles_h(source, w, x, y, out);
        y += source[3];
    }
    let part = h % source[3];
    if part != 0 {
        tiles_h([source[0], source[1], source[2], part], w, x, y, out);
    }
}

/// `TileQuads::buildFrameInt`: a 2-pixel frame and centre, nine rectangles
/// (corners tl tr br bl, sides l r t b, centre).
pub fn frame9(r: [i32; 4]) -> [[i32; 4]; 9] {
    let [x1, y1, w, h] = r;
    let (x2, y2) = (x1 + w, y1 + h);
    [
        [x1, y1, 2, 2],
        [x2 - 2, y1, 2, 2],
        [x2 - 2, y2 - 2, 2, 2],
        [x1, y2 - 2, 2, 2],
        [x1, y1 + 2, 2, h - 4],
        [x2 - 2, y1 + 2, 2, h - 4],
        [x1 + 2, y1, w - 4, 2],
        [x1 + 2, y2 - 2, w - 4, 2],
        [x1 + 2, y1 + 2, w - 4, h - 4],
    ]
}

/// What the controls were built from; a change rebuilds them, which applies
/// the current animation step (`buildControlsVert` + `updateControls`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ControlsKey {
    cursor_rect: [i32; 4],
    ox: i32,
    oy: i32,
    pause: bool,
    contents: i32,
    contents_size: [i32; 2],
    size: [i32; 2],
}

/// One window's own state.
#[derive(Debug, Clone)]
pub struct Window {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    ox: i32,
    oy: i32,
    opacity: i32,
    back_opacity: i32,
    contents_opacity: i32,
    stretch: bool,
    active: bool,
    pause: bool,
    cursor_step: usize,
    pause_alpha_step: usize,
    pause_quad_step: usize,
    cursor_alpha: f32,
    pause_alpha: f32,
    pause_frame: usize,
    built: Option<ControlsKey>,
    /// The objects it points at: its windowskin, its contents and the cursor
    /// rectangle it owns (see [`crate::refs`]).
    refs: Refs,
    /// The offscreen target the translucent base is drawn through; a texture id
    /// the host hands out when the object is made and frees with it.
    base_target: i32,
    pub(crate) geometry: Geometry,
    out: Vec<Item>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            ox: 0,
            oy: 0,
            opacity: 255,
            back_opacity: 255,
            contents_opacity: 255,
            stretch: true,
            active: true,
            pause: false,
            cursor_step: 0,
            pause_alpha_step: 0,
            pause_quad_step: 0,
            cursor_alpha: 1.0,
            pause_alpha: 1.0,
            pause_frame: 0,
            built: None,
            refs: Refs::default(),
            base_target: 0,
            geometry: Geometry::default(),
            out: Vec::new(),
        }
    }
}

impl Window {
    pub fn set(&mut self, prop: Prop, value: f64) {
        let v = value as i32;
        match prop {
            Prop::X => self.x = v,
            Prop::Y => self.y = v,
            Prop::Width => self.width = v,
            Prop::Height => self.height = v,
            Prop::Ox => self.ox = v,
            Prop::Oy => self.oy = v,
            Prop::Opacity => self.opacity = v.clamp(0, 255),
            Prop::BackOpacity => self.back_opacity = v.clamp(0, 255),
            Prop::ContentsOpacity => self.contents_opacity = v.clamp(0, 255),
            Prop::Stretch => self.stretch = value != 0.0,
            Prop::Active => {
                let active = value != 0.0;
                if active != self.active {
                    self.active = active;
                    self.cursor_step = 0;
                }
            }
            Prop::Pause => {
                let pause = value != 0.0;
                if pause != self.pause {
                    self.pause = pause;
                    self.pause_alpha_step = 0;
                    self.pause_quad_step = 0;
                }
            }
        }
    }

    pub fn get(&self, prop: Prop) -> f64 {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        match prop {
            Prop::X => self.x.into(),
            Prop::Y => self.y.into(),
            Prop::Width => self.width.into(),
            Prop::Height => self.height.into(),
            Prop::Ox => self.ox.into(),
            Prop::Oy => self.oy.into(),
            Prop::Opacity => self.opacity.into(),
            Prop::BackOpacity => self.back_opacity.into(),
            Prop::ContentsOpacity => self.contents_opacity.into(),
            Prop::Stretch => b(self.stretch),
            Prop::Active => b(self.active),
            Prop::Pause => b(self.pause),
        }
    }

    /// Applies the current animation step to the controls
    /// (`updateControls`).
    fn apply_steps(&mut self) {
        if self.active {
            self.cursor_alpha = f32::from(CURSOR_ALPHA[self.cursor_step]) / 255.0;
        }
        if self.pause {
            self.pause_alpha = f32::from(PAUSE_ALPHA[self.pause_alpha_step]) / 255.0;
            self.pause_frame = usize::from(PAUSE_QUAD[self.pause_quad_step]);
        }
    }

    /// `Window#update`: apply, then step the animations.
    pub fn update(&mut self) {
        self.apply_steps();
        self.cursor_step = (self.cursor_step + 1) % CURSOR_ALPHA.len();
        if self.pause_alpha_step < PAUSE_ALPHA.len() - 1 {
            self.pause_alpha_step += 1;
        }
        self.pause_quad_step = (self.pause_quad_step + 1) % PAUSE_QUAD.len();
    }

    /// `buildBaseVert`: background then frame, in window space. The first
    /// `background` tiles are the background.
    fn base_tiles(&self) -> (Vec<Tile>, usize) {
        let (w, h) = (self.width, self.height);
        let mut out = Vec::new();
        let back = [2, 2, w - 4, h - 4];
        if self.stretch {
            out.push(Tile {
                tex: rect(BACKGROUND),
                pos: rect(back),
                alpha: 1.0,
            });
        } else {
            tiles(BACKGROUND, back, &mut out);
        }
        let background = out.len();
        for tile in &mut out {
            tile.alpha = self.back_opacity as f32 / 255.0;
        }
        tiles_h(BORDERS[2], w - 16, 8, 0, &mut out);
        tiles_h(BORDERS[3], w - 16, 8, h - 16, &mut out);
        tiles_v(BORDERS[0], h - 16, 0, 8, &mut out);
        tiles_v(BORDERS[1], h - 16, w - 16, 8, &mut out);
        let corners = [
            [0, 0, 16, 16],
            [w - 16, 0, 16, 16],
            [0, h - 16, 16, 16],
            [w - 16, h - 16, 16, 16],
        ];
        for (tex, pos) in CORNERS.iter().zip(corners) {
            out.push(Tile {
                tex: rect(*tex),
                pos: rect(pos),
                alpha: 1.0,
            });
        }
        (out, background)
    }

    /// `buildControlsVert`: cursor, arrows, pause, in window space.
    fn control_tiles(&self, face: &Face) -> Vec<Tile> {
        let mut out = Vec::new();
        let [cx, cy, cw, ch] = face.cursor_rect;
        if cw > 0 && ch > 0 {
            let src = frame9(CURSOR);
            let dst = frame9([cx + 16, cy + 16, cw, ch]);
            for (tex, pos) in src.iter().zip(dst) {
                out.push(Tile {
                    tex: rect(*tex),
                    pos: rect(pos),
                    alpha: self.cursor_alpha,
                });
            }
        }
        let (w, h) = (self.width, self.height);
        let scroll = [(w - 16) / 2, (h - 16) / 2];
        if face.contents != 0 {
            let [cw, ch] = face.contents_size;
            let mut arrow = |i: usize, pos: [i32; 4]| {
                out.push(Tile {
                    tex: rect(ARROWS[i]),
                    pos: rect(pos),
                    alpha: 1.0,
                })
            };
            if self.ox > 0 {
                arrow(0, [4, scroll[1], 8, 16]);
            }
            if self.oy > 0 {
                arrow(2, [scroll[0], 4, 16, 8]);
            }
            if w - 32 < cw - self.ox {
                arrow(1, [w - 12, scroll[1], 8, 16]);
            }
            if h - 32 < ch - self.oy {
                arrow(3, [scroll[0], h - 12, 16, 8]);
            }
        }
        if self.pause {
            out.push(Tile {
                tex: rect(PAUSE[self.pause_frame]),
                pos: [((w - 16) / 2) as f32, (h - 16) as f32, 16.0, 16.0],
                alpha: self.pause_alpha,
            });
        }
        out
    }

    fn push_tiles(
        &mut self,
        tiles: &[Tile],
        texture: i32,
        blend: i32,
        at: [f32; 2],
        clip: [i32; 4],
    ) {
        // An empty own clip shows nothing (the engine reads an empty clip as
        // none, so such quads are not handed over at all).
        if clip[2] == 0 || clip[3] == 0 {
            return;
        }
        for t in tiles {
            let mut q = RenderQuad::plain(texture, blend);
            q.dst = [t.pos[0] + at[0], t.pos[1] + at[1], t.pos[2], t.pos[3]];
            q.src = [t.tex[0], t.tex[1], t.tex[0] + t.tex[2], t.tex[1] + t.tex[3]];
            q.tint[3] = t.alpha;
            q.bush[3] = SMOOTH_FLAG as f32;
            q.clip = clip;
            self.out.push(Item::quad(q));
        }
    }

    /// The items for one part of the window this frame: 0 is the base (at z),
    /// 1 the controls (at z + 2), which the engine draws as two elements.
    pub fn describe(&mut self, face: &Face, part: i32) -> &[Item] {
        self.out.clear();
        if self.width <= 0 || self.height <= 0 {
            return &self.out;
        }
        let at = [
            (self.x + self.geometry.offset()[0]) as f32,
            (self.y + self.geometry.offset()[1]) as f32,
        ];
        let none = [0, 0, -1, -1];
        if part == 0 {
            if face.skin == 0 {
                return &self.out;
            }
            let (tiles, background) = self.base_tiles();
            if self.opacity < 255 && self.base_target != 0 {
                // redrawBaseTex: the background replaces, the frame blends.
                self.out.push(Item::begin_target(
                    self.base_target,
                    self.width,
                    self.height,
                ));
                self.push_tiles(
                    &tiles[..background],
                    face.skin,
                    blend::REPLACE,
                    [0.0; 2],
                    none,
                );
                self.push_tiles(
                    &tiles[background..],
                    face.skin,
                    blend::NORMAL,
                    [0.0; 2],
                    none,
                );
                self.out.push(Item::end_target());
                let mut q = RenderQuad::plain(self.base_target, blend::NORMAL);
                q.dst = [at[0], at[1], self.width as f32, self.height as f32];
                q.src = [0.0, 0.0, self.width as f32, self.height as f32];
                q.tint[3] = self.opacity as f32 / 255.0;
                self.out.push(Item::quad(q));
            } else {
                self.push_tiles(&tiles, face.skin, blend::NORMAL, at, none);
            }
            return &self.out;
        }

        // The controls.
        if face.skin == 0 && face.contents == 0 {
            return &self.out;
        }
        let key = ControlsKey {
            cursor_rect: face.cursor_rect,
            ox: self.ox,
            oy: self.oy,
            pause: self.pause,
            contents: face.contents,
            contents_size: face.contents_size,
            size: [self.width, self.height],
        };
        if self.built != Some(key) {
            self.built = Some(key);
            self.apply_steps();
        }
        let window = [at[0] as i32, at[1] as i32, self.width, self.height];
        if face.skin != 0 {
            let tiles = self.control_tiles(face);
            self.push_tiles(&tiles, face.skin, blend::NORMAL, at, window);
        }
        if face.contents != 0 && self.contents_opacity > 0 {
            let inner = [
                window[0] + 16,
                window[1] + 16,
                self.width - 32,
                self.height - 32,
            ];
            let [cw, ch] = face.contents_size;
            let mut q = RenderQuad::plain(face.contents, blend::NORMAL);
            q.dst = [
                at[0] + (16 - self.ox) as f32,
                at[1] + (16 - self.oy) as f32,
                cw as f32,
                ch as f32,
            ];
            q.src = [0.0, 0.0, cw as f32, ch as f32];
            q.tint[3] = self.contents_opacity as f32 / 255.0;
            q.clip = intersect(window, inner);
            if q.clip[2] > 0 && q.clip[3] > 0 {
                self.out.push(Item::quad(q));
            }
        }
        &self.out
    }
}

impl Window {
    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: the cursor rectangle, the tone and the
    /// objects the engine hands over with `initDynAttribs`. A bitmap has a rule
    /// of its own: [`Window::set_bitmap`].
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

    /// The offscreen target of the translucent base (`redrawBaseTex`).
    pub fn set_base_target(&mut self, id: i32) {
        self.base_target = id;
    }

    /// The offscreen target the object owns, for the host to free.
    pub fn base_target(&self) -> i32 {
        self.base_target
    }
}

/// The overlap of two rectangles (empty: zero size).
pub fn intersect(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let r = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [x, y, (r - x).max(0), (bottom - y).max(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_with_a_partial_last() {
        let mut out = Vec::new();
        tiles_h([144, 0, 32, 16], 80, 8, 0, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].pos, [72.0, 0.0, 16.0, 16.0]);
        assert_eq!(out[2].tex, [144.0, 0.0, 16.0, 16.0]);
    }

    #[test]
    fn a_stretched_base_is_background_sides_and_corners() {
        let mut w = Window::default();
        w.set(Prop::Width, 200.0);
        w.set(Prop::Height, 120.0);
        let (tiles, background) = w.base_tiles();
        assert_eq!(background, 1);
        // 200-16=184 -> 6 per horizontal side, 120-16=104 -> 4 per vertical.
        assert_eq!(tiles.len(), 1 + 6 + 6 + 4 + 4 + 4);
    }

    #[test]
    fn translucent_base_goes_through_the_target() {
        let mut w = Window::default();
        w.set(Prop::Width, 64.0);
        w.set(Prop::Height, 64.0);
        w.set(Prop::Opacity, 128.0);
        w.set_base_target(9);
        let face = Face {
            skin: 5,
            ..Face::default()
        };
        let items = w.describe(&face, 0);
        assert_eq!(items[0].op, crate::item::BEGIN_TARGET);
        let last = items.last().unwrap();
        assert_eq!(last.quad.texture, 9);
        assert_eq!(last.quad.tint[3], 128.0 / 255.0);
    }

    #[test]
    fn the_pause_fades_in_over_updates() {
        let mut w = Window::default();
        w.set(Prop::Width, 64.0);
        w.set(Prop::Height, 64.0);
        w.set(Prop::Pause, 1.0);
        let face = Face {
            skin: 5,
            ..Face::default()
        };
        let first = *w.describe(&face, 1).last().unwrap();
        assert_eq!(first.quad.tint[3], 0.0);
        for _ in 0..9 {
            w.update();
        }
        let later = *w.describe(&face, 1).last().unwrap();
        assert_eq!(later.quad.tint[3], 1.0);
    }
}
