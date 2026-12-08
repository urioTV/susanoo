//! RGSS `Tilemap` (RGSS1): `display/tilemap.cpp` was the engine's, and this
//! is its logic — the atlas, the tile geometry, the priorities that decide
//! which of 21 z-layers a tile goes to, autotile animation and the flashing
//! tiles.
//!
//! A tilemap is not one scene element: the ground (priority 0) is drawn at
//! z 0 and every other priority at a z that interleaves with sprites, so the
//! facade keeps one scene element per layer and asks here for that layer's
//! quads ([`Frame::layer`], `-1` for the ground).
//!
//! The atlas is a texture the renderer holds. This side decides what goes
//! into it and hands the renderer a plan of uploads and unscaled copies
//! ([`AtlasOp`]) — the only thing it cannot do itself.

use std::ffi::c_void;

use crate::autotiles;
use crate::item::Item;
use crate::quad::{self, RenderQuad};
use crate::refs::{self, Refs};
use crate::scene::Geometry;
use crate::table::{Seen, Table, TableView};
use crate::tileatlas;

/// Width of the map region kept as quads, in tiles.
const VIEWPORT_W: i32 = 21;
/// Height of it, in tiles; also decides the z-layers, so that a tile one row
/// from the bottom of the window with priority 5 still has a layer.
const VIEWPORT_H: i32 = 16;
/// How many z-layers a tilemap can have.
pub const Z_LAYERS_MAX: usize = VIEWPORT_H as usize + 5;

/// How many bitmaps a tilemap draws from: the tileset and the seven
/// autotiles.
pub const BITMAP_SLOTS: usize = 8;

/// One autotile frame lasts this many `Tilemap#update`s.
const FRAME_DURATION: u32 = 15;

/// The opacity the flashing tiles pulse through (fade in, then out).
const FLASH_ALPHA: [u8; 32] = [
    0x3C, 0x3C, 0x3C, 0x3C, 0x4B, 0x4B, 0x4B, 0x4B, 0x5A, 0x5A, 0x5A, 0x5A, 0x69, 0x69, 0x69, 0x69,
    0x78, 0x78, 0x78, 0x78, 0x69, 0x69, 0x69, 0x69, 0x5A, 0x5A, 0x5A, 0x5A, 0x4B, 0x4B, 0x4B, 0x4B,
];

/// What the facade sets and reads (`MKXPZ_TILEMAP_*` in the old host ABI).
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    Visible = 0,
    Ox,
    Oy,
    Opacity,
    BlendType,
    /// Read after `prepare`: whether anything can be drawn.
    Ready,
    /// Read: the map viewport's top left tile, which decides a layer's z.
    ViewportX,
    ViewportY,
    /// Written, no value: the facade's tileset changed or was modified or
    /// disposed; the atlas is rebuilt.
    TouchTileset = 8,
    /// The autotiles changed, were modified or disposed; the atlas is rebuilt.
    TouchAutotiles = 9,
    /// The map was replaced or written to; the tile quads are laid out again.
    TouchMapData = 10,
    /// The priorities were replaced or written to; the tile quads again.
    TouchPriorities = 11,
}

impl Prop {
    pub fn from_raw(id: i32) -> Option<Self> {
        match id {
            0 => Some(Prop::Visible),
            1 => Some(Prop::Ox),
            2 => Some(Prop::Oy),
            3 => Some(Prop::Opacity),
            4 => Some(Prop::BlendType),
            5 => Some(Prop::Ready),
            6 => Some(Prop::ViewportX),
            7 => Some(Prop::ViewportY),
            8 => Some(Prop::TouchTileset),
            9 => Some(Prop::TouchAutotiles),
            10 => Some(Prop::TouchMapData),
            11 => Some(Prop::TouchPriorities),
            _ => None,
        }
    }
}

/// RGBA rows the engine holds in memory: a tileset too tall for one texture
/// (a "mega surface"), rows top first, `pitch` bytes apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pixels {
    pub data: *const u8,
    pub width: i32,
    pub height: i32,
    pub pitch: i32,
}

/// One thing the renderer has to do to a texture for the atlas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtlasOp {
    /// Creates texture `id`, transparent.
    Create { id: i32, width: i32, height: i32 },
    /// Copies `rect` of texture `src` into `dst` at `pos`, unscaled.
    Copy {
        dst: i32,
        pos: [i32; 2],
        src: i32,
        rect: [i32; 4],
    },
    /// Copies `rect` of RGBA rows into `dst` at `pos`, unscaled.
    CopyPixels {
        dst: i32,
        pos: [i32; 2],
        pixels: Pixels,
        rect: [i32; 4],
    },
    /// Writes generated RGBA rows into `dst` at `pos` (the shadow set a VX
    /// tilemap draws from).
    Upload {
        id: i32,
        pos: [i32; 2],
        width: i32,
        height: i32,
        pixels: Vec<u8>,
    },
}

/// What one layer of the tilemap is drawn from: the host gathers it from the
/// objects the tilemap points at (`scene_host.rs`'s `tilemapFrame`), so it is
/// an internal value now, not an ABI struct.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    /// The atlas texture the object owns (0 before it is allocated).
    pub atlas: i32,
    /// The tileset as the host holds it: texture id (0 when only the CPU
    /// copy exists) and its size in pixels.
    pub tileset: i32,
    pub tileset_size: [i32; 2],
    /// The tileset's pixels when it is taller than one texture.
    pub tileset_pixels: *const u8,
    pub tileset_pitch: i32,
    /// Autotiles 0..6: texture id and size in pixels.
    pub autotiles: [i32; 7],
    pub autotile_size: [[i32; 2]; 7],
    /// The map, the priorities and the flash data (`susanoo_scene::Table`),
    /// or null.
    pub map_data: *const c_void,
    pub priorities: *const c_void,
    pub flash_data: *const c_void,
    /// The scene's rectangle in screen pixels, and where it starts on screen
    /// (the rectangle's position minus its origin, `Scene::Geometry::offset`).
    pub scene_rect: [i32; 4],
    pub scene_origin: [i32; 2],
    /// Which layer to describe: -1 the ground, else a z-layer.
    pub layer: i32,
    /// Texel padding of a tile rectangle, as the engine's
    /// `framebufferScalingFactor` gives it.
    pub inset: f64,
    /// The tilemap's colour and tone, 0..255 (tone -255..255).
    pub color: [f64; 4],
    pub tone: [f64; 4],
}

/// Counters bumped by the `Touch*` properties: what changed since the
/// tilemap was last prepared is what the counters say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Generations {
    tileset: i32,
    autotiles: i32,
    map: i32,
    priorities: i32,
}

/// A bitmap slot as the last `prepare` saw it: the address of the bitmap it
/// named and how many times that bitmap's pixels had changed
/// (`Bitmap::changeCount`). A different address (the bitmap was replaced or
/// disposed) or a different count (its pixels were written to) is what the C++
/// facade tracked as `tilesetSeen` and `autotilesSeen`, and it rebuilds the
/// atlas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BitmapSlot {
    pub handle: usize,
    pub changes: u32,
}

/// RGSS `Tilemap`.
#[derive(Debug, Clone)]
pub struct Tilemap {
    visible: bool,
    ox: i32,
    oy: i32,
    opacity: f64,
    blend: i32,

    /// `Tilemap#update` count, for the autotile animation.
    animation: u32,
    /// Which of [`FLASH_ALPHA`] the flashing tiles are at.
    flash_alpha: usize,

    /// Whether the atlas and the tile quads are up to date.
    ready: bool,
    /// Whether the tile quads have been laid out at all.
    built: bool,
    /// The atlas' size, as last allocated.
    atlas_size: [i32; 2],
    /// The tileset's height, clamped to whole tiles.
    tileset_height: i32,
    /// Whether the atlas' contents must be reassembled.
    atlas_dirty: bool,

    /// Per autotile: whether it is a 3x4 image or small frames, and how many
    /// animation frames it has.
    small: [bool; 7],
    frames: [i32; 7],
    animated: bool,

    /// The map's top left tile and where it goes on screen.
    viewport: [i32; 2],
    disp: [i32; 2],
    /// Set when the origin or the viewport geometry changed.
    viewport_dirty: bool,

    /// The quads of the ground layer and of every z-layer, in map space.
    ground: Vec<RenderQuad>,
    z: Vec<Vec<RenderQuad>>,
    /// The z-layers that have quads.
    active: Vec<usize>,

    /// The objects the tilemap points at: its tileset, the seven autotiles and
    /// the three tables (see [`crate::refs`]). The host resolves them into a
    /// frame when it prepares or describes a layer, so nothing of them is kept
    /// in C++.
    refs: Refs,
    /// The geometry of the scene the tilemap sits in, pushed by its ground
    /// element (the z-layers share it).
    pub(crate) geometry: Geometry,
    /// The atlas' texture, owned by the object and freed with it.
    target: i32,
    /// What each bitmap slot named at the last `prepare` ([`BitmapSlot`]).
    bitmap_slots: [BitmapSlot; BITMAP_SLOTS],

    /// Bumped by the facade's `Touch*` properties.
    counters: Generations,
    /// The counters seen at the last `prepare`.
    generations: Generations,
    /// The map and priorities tables as the last `prepare` saw them.
    seen_map: Seen,
    seen_priorities: Seen,
    /// The plan for the renderer, emptied by `prepare`.
    ops: Vec<AtlasOp>,
    /// The items of the last `describe`.
    items: Vec<Item>,
}

impl Default for Tilemap {
    fn default() -> Self {
        Self {
            visible: true,
            ox: 0,
            oy: 0,
            opacity: 255.0,
            blend: quad::blend::NORMAL,
            animation: 0,
            flash_alpha: 0,
            ready: false,
            built: false,
            atlas_size: [0, 0],
            tileset_height: 0,
            atlas_dirty: false,
            small: [false; 7],
            frames: [1; 7],
            animated: false,
            viewport: [0, 0],
            disp: [0, 0],
            viewport_dirty: true,
            ground: Vec::new(),
            z: vec![Vec::new(); Z_LAYERS_MAX],
            active: Vec::new(),
            refs: Refs::default(),
            geometry: Geometry::default(),
            target: 0,
            bitmap_slots: [BitmapSlot::default(); BITMAP_SLOTS],
            counters: Generations::default(),
            generations: Generations::default(),
            seen_map: Seen::default(),
            seen_priorities: Seen::default(),
            ops: Vec::new(),
            items: Vec::new(),
        }
    }
}

impl Tilemap {
    /// Sets property `prop` (unknown or read-only ids are ignored).
    pub fn set(&mut self, prop: Prop, value: f64) {
        match prop {
            Prop::Visible => self.visible = value != 0.0,
            Prop::Ox => {
                let ox = value as i32;
                if ox != self.ox {
                    self.ox = ox;
                    self.viewport_dirty = true;
                }
            }
            Prop::Oy => {
                let oy = value as i32;
                if oy != self.oy {
                    self.oy = oy;
                    self.viewport_dirty = true;
                }
            }
            // `NormValue`: clamped to 0..255, the shader divides by it.
            Prop::Opacity => self.opacity = value.clamp(0.0, 255.0).trunc(),
            Prop::BlendType => self.blend = blend_of(value as i32),
            Prop::TouchTileset => self.counters.tileset = self.counters.tileset.wrapping_add(1),
            Prop::TouchAutotiles => {
                self.counters.autotiles = self.counters.autotiles.wrapping_add(1)
            }
            Prop::TouchMapData => self.counters.map = self.counters.map.wrapping_add(1),
            Prop::TouchPriorities => {
                self.counters.priorities = self.counters.priorities.wrapping_add(1)
            }
            Prop::Ready | Prop::ViewportX | Prop::ViewportY => {}
        }
    }

    /// Reads property `prop`.
    pub fn get(&self, prop: Prop) -> f64 {
        match prop {
            Prop::Visible => f64::from(self.visible),
            Prop::Ox => f64::from(self.ox),
            Prop::Oy => f64::from(self.oy),
            Prop::Opacity => self.opacity,
            Prop::BlendType => f64::from(self.blend),
            Prop::Ready => f64::from(self.ready && self.atlas_size[0] > 0),
            Prop::ViewportX => f64::from(self.viewport[0]),
            Prop::ViewportY => f64::from(self.viewport[1]),
            Prop::TouchTileset
            | Prop::TouchAutotiles
            | Prop::TouchMapData
            | Prop::TouchPriorities => 0.0,
        }
    }

    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: the seven autotiles, the map, the flash data
    /// and the priorities (`Tilemap#autotiles[]`, `#map_data`, `#flash_data`,
    /// `#priorities`), and the colour and tone objects the engine makes for the
    /// tilemap. The tileset and the autotiles have a rule of their own:
    /// [`Tilemap::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        self.refs.set(which, handle);
    }

    /// `tileset=` and `autotiles[i]=`: a bitmap that is NULL or disposed is no
    /// bitmap at all (the C++'s `nullOrDisposed`), anything else is taken as it
    /// is. The same bitmap is no change, which the C++ setters checked before
    /// they touched the atlas.
    pub fn set_bitmap(&mut self, which: i32, given: usize, alive: bool) {
        if !is_bitmap_ref(which) || self.refs.get(which) == given {
            return;
        }
        self.refs
            .set(which, if given != 0 && alive { given } else { 0 });
    }

    /// Records what the bitmaps the tilemap draws from are now — the address
    /// each slot names and its pixel change counter — and counts the tileset's
    /// and the autotiles' changes, which the next `prepare` turns into a rebuild
    /// of the atlas. This is what the C++ facade's `tilesetSeen`,
    /// `autotilesSeen` and `touch()` calls decided.
    pub fn observe_bitmaps(&mut self, slots: &[BitmapSlot; BITMAP_SLOTS]) {
        if slots[0] != self.bitmap_slots[0] {
            self.counters.tileset = self.counters.tileset.wrapping_add(1);
        }
        if slots[1..] != self.bitmap_slots[1..] {
            self.counters.autotiles = self.counters.autotiles.wrapping_add(1);
        }
        self.bitmap_slots = *slots;
    }

    /// The atlas' texture, owned by the object and freed with it.
    pub fn target(&self) -> i32 {
        self.target
    }

    /// Names the atlas' texture the host handed out when the object was made.
    pub fn set_target(&mut self, id: i32) {
        self.target = id;
    }

    /// `Tilemap#update`: advances the flashing tiles and the autotiles.
    pub fn update(&mut self) {
        if !self.ready {
            return;
        }
        self.flash_alpha = (self.flash_alpha + 1) % FLASH_ALPHA.len();
        if self.animated {
            self.animation = self.animation.wrapping_add(1);
        }
    }

    /// Prepares this frame: brings the atlas up to date, then the tile
    /// quads. Returns what the renderer has to do to the atlas, if anything.
    pub fn prepare(&mut self, frame: &Frame, max_texture: i32) -> Vec<AtlasOp> {
        self.ops.clear();

        let generations = self.counters;
        let tileset_changed = generations.tileset != self.generations.tileset;
        if tileset_changed || generations.autotiles != self.generations.autotiles {
            self.atlas_dirty = true;
        }
        let mut buffers_dirty = generations.map != self.generations.map
            || generations.priorities != self.generations.priorities;
        self.generations = generations;
        // Writes to the tables themselves (Table#[]=), which the C++ facade
        // used to report through Table::modified.
        // SAFETY: the facade keeps the tables alive for this call.
        let written = unsafe {
            self.seen_map.update(frame.map_data.cast())
                | self.seen_priorities.update(frame.priorities.cast())
        };
        buffers_dirty |= written;

        // SAFETY: the facade keeps the tables alive for this call.
        let map = unsafe { Table::view(frame.map_data.cast()) };
        let priorities = unsafe { Table::view(frame.priorities.cast()) };
        let has_tileset = frame.tileset > 0 || !frame.tileset_pixels.is_null();
        let Some(map) = map.filter(|_| has_tileset) else {
            self.ready = false;
            self.built = false;
            self.ground.clear();
            for layer in &mut self.z {
                layer.clear();
            }
            self.active.clear();
            return std::mem::take(&mut self.ops);
        };

        if tileset_changed || self.atlas_size[0] <= 0 {
            self.allocate_atlas(frame, max_texture);
        }
        if self.atlas_dirty {
            self.build_atlas(frame);
            self.atlas_dirty = false;
        }

        if self.viewport_dirty {
            buffers_dirty |= self.update_viewport(frame);
            self.viewport_dirty = false;
        }

        if buffers_dirty || !self.built {
            self.build_quads(frame, &map, priorities);
            self.built = true;
        }
        self.ready = true;

        let mut ops = std::mem::take(&mut self.ops);
        ops.shrink_to_fit();
        ops
    }

    /// The layers that have quads, three ints each - (index, quad count, z) -
    /// written to `out`, and how many there are (which may exceed what `out`
    /// holds). `z` is [`layer_z`], the scene's ordering key for the layer.
    pub fn layers(&self, out: &mut [i32]) -> i32 {
        let oy = self.oy;
        for (slot, &index) in self.active.iter().enumerate() {
            if slot * 3 + 2 < out.len() {
                out[slot * 3] = index as i32;
                out[slot * 3 + 1] = self.z[index].len() as i32;
                out[slot * 3 + 2] = layer_z(index, oy);
            }
        }
        self.active.len() as i32
    }

    /// The items of layer [`Frame::layer`] (`-1` is the ground) this frame.
    pub fn describe(&mut self, frame: &Frame) -> &[Item] {
        self.items.clear();
        if !self.ready || !self.visible || self.atlas_size[0] <= 0 {
            return &self.items;
        }

        let animation = self
            .animated
            .then_some((self.animation / FRAME_DURATION) as i32);
        let disp = self.disp;
        let frames = self.frames;
        let style = self.style(frame);
        let Self {
            ground, z, items, ..
        } = self;

        if frame.layer == -1 {
            // The ground carries the flashing tiles, and both are skipped
            // when the tilemap is fully transparent.
            if self.opacity <= 0.0 || ground.is_empty() {
                return &self.items;
            }
            for quad in ground.iter() {
                let quad = styled(&moved(quad, disp, animation, &frames), &style);
                items.push(Item::quad(quad));
            }
            self.describe_flash(frame);
            return &self.items;
        }

        let index = frame.layer as usize;
        if index >= Z_LAYERS_MAX {
            return &self.items;
        }
        for quad in z[index].iter() {
            let quad = styled(&moved(quad, disp, animation, &frames), &style);
            items.push(Item::quad(quad));
        }
        &self.items
    }

    /// The quad every tile of this tilemap is drawn as: its colour, tone and
    /// opacity, or the shader's plain drawing when it has none.
    fn style(&self, frame: &Frame) -> RenderQuad {
        let mut style = RenderQuad::plain(frame.atlas, self.blend);
        let effect = frame.color[3] != 0.0
            || frame.tone.iter().any(|&v| v as i32 != 0)
            || self.opacity != 255.0
            || self.animated;
        if effect {
            style.tint[3] = (self.opacity / 255.0) as f32;
            style.tone = frame.tone.map(|v| (v / 255.0) as f32);
            style.color = frame.color.map(|v| (v / 255.0) as f32);
        }
        style
    }

    /// The quads of the flashing tiles, added onto the ground: a flat
    /// additive quad per flashing tile, its colour scaled by the pulse.
    fn describe_flash(&mut self, frame: &Frame) {
        // SAFETY: the facade keeps the table alive for this call.
        let Some(flash) = (unsafe { Table::view(frame.flash_data.cast()) }) else {
            return;
        };
        let alpha = FLASH_ALPHA[self.flash_alpha] as f32 / 255.0;
        let disp = self.disp;
        let viewport = self.viewport;
        let items = &mut self.items;
        for x in 0..VIEWPORT_W {
            for y in 0..VIEWPORT_H {
                let packed = flash.get_wrapped(x + viewport[0], y + viewport[1], 0) as u16;
                if packed == 0 {
                    continue;
                }
                const MAX: f32 = 0xF as f32;
                let b = f32::from(packed & 0x000F) / MAX;
                let g = f32::from((packed & 0x00F0) >> 4) / MAX;
                let r = f32::from((packed & 0x0F00) >> 8) / MAX;
                let mut quad = RenderQuad::plain(quad::WHITE, quad::blend::ADDITION);
                quad.dst = [
                    (x * 32 + disp[0]) as f32,
                    (y * 32 + disp[1]) as f32,
                    32.0,
                    32.0,
                ];
                quad.src = [0.0, 0.0, 1.0, 1.0];
                quad.tint = [r * alpha, g * alpha, b * alpha, 1.0];
                items.push(Item::quad(quad));
            }
        }
    }

    /// Picks the atlas' size for the tileset and asks the renderer for a
    /// texture of it.
    fn allocate_atlas(&mut self, frame: &Frame, max_texture: i32) {
        self.atlas_dirty = true;
        let height = frame.tileset_size[1];
        self.tileset_height = height - height % 32;
        let Some((width, height)) = tileatlas::min_size(self.tileset_height, max_texture) else {
            self.atlas_size = [0, 0];
            self.ready = false;
            return;
        };
        if self.atlas_size != [width, height] {
            self.atlas_size = [width, height];
            self.ops.push(AtlasOp::Create {
                id: frame.atlas,
                width,
                height,
            });
        }
    }

    /// Assembles the atlas from the tileset and the autotiles.
    fn build_atlas(&mut self, frame: &Frame) {
        let [atlas_w, atlas_h] = self.atlas_size;
        if atlas_w <= 0 {
            return;
        }
        self.update_autotiles(frame);
        let blits = tileatlas::calc_blits(self.tileset_height, atlas_w, atlas_h);

        for index in 0..tileatlas::AUTOTILE_COUNT {
            let texture = frame.autotiles[index];
            if texture <= 0 {
                continue;
            }
            let (autotile_w, autotile_h) =
                (frame.autotile_size[index][0], frame.autotile_size[index][1]);
            let blit_w = autotile_w.min(tileatlas::AUTOTILE_WIDTH * tileatlas::AUTOTILE_FRAMES);
            let blit_h = autotile_h.min(tileatlas::AUTOTILE_HEIGHT);
            let dst_y = index as i32 * tileatlas::AUTOTILE_HEIGHT;

            if autotile_w <= tileatlas::AUTOTILE_WIDTH && self.animated && !self.small[index] {
                // A static autotile: the same image in every frame.
                for j in 0..tileatlas::AUTOTILE_FRAMES {
                    self.copy(
                        frame.atlas,
                        [tileatlas::AUTOTILE_WIDTH * j, dst_y],
                        texture,
                        [0, 0, blit_w, blit_h],
                    );
                }
            } else if self.small[index] {
                // Frames of 32x32, laid out one after another.
                let frames = autotile_w / 32;
                if frames <= 0 {
                    continue;
                }
                let cells = tileatlas::AUTOTILE_FRAMES * tileatlas::AUTOTILE_HEIGHT / 32;
                for j in 0..cells {
                    let dst = [
                        tileatlas::AUTOTILE_WIDTH * (j % tileatlas::AUTOTILE_FRAMES),
                        dst_y + 32 * (j / tileatlas::AUTOTILE_FRAMES),
                    ];
                    self.copy(frame.atlas, dst, texture, [32 * (j % frames), 0, 32, 32]);
                }
            } else {
                self.copy(frame.atlas, [0, dst_y], texture, [0, 0, blit_w, blit_h]);
            }
        }

        let (tileset_w, tileset_h) = (frame.tileset_size[0], frame.tileset_size[1]);
        if !frame.tileset_pixels.is_null() {
            // A tileset taller than any texture lives in memory: each lane
            // goes into the atlas from its rows.
            let pixels = Pixels {
                data: frame.tileset_pixels,
                width: tileset_w,
                height: tileset_h,
                pitch: frame.tileset_pitch,
            };
            for blit in &blits {
                let w = tileatlas::LANE_WIDTH.min(tileset_w - blit.src_x);
                let h = blit.h.min(tileset_h - blit.src_y);
                if w <= 0 || h <= 0 {
                    continue;
                }
                self.ops.push(AtlasOp::CopyPixels {
                    dst: frame.atlas,
                    pos: [blit.dst_x, blit.dst_y],
                    pixels,
                    rect: [blit.src_x, blit.src_y, w, h],
                });
            }
        } else if frame.tileset > 0 {
            for blit in &blits {
                self.copy(
                    frame.atlas,
                    [blit.dst_x, blit.dst_y],
                    frame.tileset,
                    [blit.src_x, blit.src_y, tileatlas::LANE_WIDTH, blit.h],
                );
            }
        }
    }

    fn copy(&mut self, dst: i32, pos: [i32; 2], src: i32, rect: [i32; 4]) {
        self.ops.push(AtlasOp::Copy {
            dst,
            pos,
            src,
            rect,
        });
    }

    /// Which autotiles are usable and animated, and how each one is laid
    /// out.
    fn update_autotiles(&mut self, frame: &Frame) {
        self.animated = false;
        for index in 0..tileatlas::AUTOTILE_COUNT {
            let (width, height) = (frame.autotile_size[index][0], frame.autotile_size[index][1]);
            if frame.autotiles[index] <= 0 || width <= 0 || height <= 0 {
                self.small[index] = false;
                self.frames[index] = 1;
                continue;
            }
            if height == 32 {
                self.small[index] = true;
                self.frames[index] = (width / 32).max(1);
            } else {
                self.small[index] = false;
                self.frames[index] = (width / tileatlas::AUTOTILE_WIDTH).max(1);
            }
            if self.frames[index] > 1 {
                self.animated = true;
            }
        }
    }

    /// Where the map viewport is and where it goes on screen. Returns
    /// whether the tiles have to be laid out again.
    fn update_viewport(&mut self, frame: &Frame) -> bool {
        let combined = [
            self.ox + frame.scene_origin[0],
            self.oy + frame.scene_origin[1],
        ];
        let viewport = [tile_pos(combined[0]), tile_pos(combined[1])];
        let moved = viewport != self.viewport;
        self.viewport = viewport;
        self.disp = [
            frame.scene_rect[0] - wrap(combined[0], 32),
            frame.scene_rect[1] - wrap(combined[1], 32),
        ];
        moved
    }

    /// Lays out the tiles of the map viewport into the ground and z-layers.
    fn build_quads(
        &mut self,
        frame: &Frame,
        map: &TableView<'_>,
        priorities: Option<TableView<'_>>,
    ) {
        let mut builder = Builder {
            map,
            priorities: priorities.as_ref(),
            small: self.small,
            atlas: self.atlas_size,
            inset: frame.inset as f32,
            viewport: self.viewport,
            ground: std::mem::take(&mut self.ground),
            z: std::mem::take(&mut self.z),
        };
        builder.build();
        self.ground = builder.ground;
        self.z = builder.z;
        self.active.clear();
        for (index, layer) in self.z.iter().enumerate() {
            if !layer.is_empty() {
                self.active.push(index);
            }
        }
    }
}

/// The tiles of one map viewport into quads.
struct Builder<'a> {
    map: &'a TableView<'a>,
    priorities: Option<&'a TableView<'a>>,
    small: [bool; 7],
    atlas: [i32; 2],
    inset: f32,
    viewport: [i32; 2],
    ground: Vec<RenderQuad>,
    z: Vec<Vec<RenderQuad>>,
}

/// What a tile is drawn into.
#[derive(Clone, Copy)]
enum Target {
    Ground,
    Layer(usize),
}

impl Builder<'_> {
    fn build(&mut self) {
        self.ground.clear();
        for layer in &mut self.z {
            layer.clear();
        }

        let [ox, oy] = self.viewport;
        let [map_w, map_h, map_z] = self.map.size();
        let min_x = if ox < 0 { -ox } else { 0 };
        let min_y = if oy < 0 { -oy } else { 0 };
        let max_x = if ox + VIEWPORT_W >= map_w {
            map_w - ox - 1
        } else {
            VIEWPORT_W
        };
        let max_y = if oy + VIEWPORT_H >= map_h {
            map_h - oy - 1
        } else {
            VIEWPORT_H
        };
        if min_x > max_x || min_y > max_y {
            return;
        }
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                for z in 0..map_z {
                    self.tile(x, y, z);
                }
            }
        }
    }

    fn tile(&mut self, x: i32, y: i32, z: i32) {
        let tile = self
            .map
            .get_wrapped(x + self.viewport[0], y + self.viewport[1], z) as i32;

        // Empty space.
        if tile < 48 {
            return;
        }
        let priority = self.priority(tile);
        // Faulty data.
        if priority < 0 {
            return;
        }
        if priority == 0 {
            // Every priority 0 tile is part of the one ground layer.
            self.push_tile(x, y, tile, Target::Ground);
            return;
        }
        let layer = y + priority;
        if layer < 0 || layer as usize >= self.z.len() {
            return;
        }
        self.push_tile(x, y, tile, Target::Layer(layer as usize));
    }

    fn priority(&self, tile: i32) -> i32 {
        let Some(priorities) = self.priorities else {
            return 0;
        };
        if tile > priorities.size()[0] - 1 {
            return 0;
        }
        let value = priorities.at(tile) as i32;
        if value > 5 { -1 } else { value }
    }

    /// One map cell: an autotile (four pieces) or a tileset tile.
    fn push_tile(&mut self, x: i32, y: i32, tile: i32, target: Target) {
        let mut quads = [RenderQuad::default(); 4];
        let count = if tile < 48 * 8 {
            self.autotile_quads(x, y, tile, &mut quads)
        } else {
            quads[0] = self.tileset_quad(x, y, tile);
            1
        };
        for quad in &quads[..count] {
            match target {
                Target::Ground => self.ground.push(*quad),
                Target::Layer(layer) => self.z[layer].push(*quad),
            }
        }
    }

    fn autotile_quads(&self, x: i32, y: i32, tile: i32, out: &mut [RenderQuad; 4]) -> usize {
        let index = tile / 48 - 1;
        if !(0..7).contains(&index) {
            return 0;
        }
        let atlas_y = index as f32 * 128.0;
        if self.small[index as usize] {
            // 32x32 frames, one per animation step.
            out[0] = self.quad(x * 32, y * 32, 32.0, [0.0, atlas_y, 32.0, 32.0]);
            return 1;
        }
        // One of 48 patterns, four quarter tiles each.
        let pattern = (tile % 48) as usize;
        for (piece, output) in out.iter_mut().enumerate().take(4) {
            let (px, py) = autotiles::sub_pos(piece);
            let rect = autotiles::RECTS[pattern * 4 + piece];
            *output = self.quad(
                x * 32 + px as i32,
                y * 32 + py as i32,
                16.0,
                [rect[0], rect[1] + atlas_y, rect[2], rect[3]],
            );
        }
        4
    }

    fn tileset_quad(&self, x: i32, y: i32, tile: i32) -> RenderQuad {
        let tile = tile - 48 * 8;
        let (atlas_x, atlas_y) = tileatlas::tile_to_atlas_coor(tile % 8, tile / 8, self.atlas[1]);
        self.quad(
            x * 32,
            y * 32,
            32.0,
            [atlas_x as f32, atlas_y as f32, 32.0, 32.0],
        )
    }

    /// A tile quad: `size` square at `x`, `y` of the map, sampling `tex`
    /// (x, y, width, height in atlas texels), with half a texel of padding
    /// so a neighbouring tile cannot bleed in.
    fn quad(&self, x: i32, y: i32, size: f32, tex: [f32; 4]) -> RenderQuad {
        let scale = if self.inset > 0.0 { self.inset } else { 1.0 };
        let pad = 0.5 / scale;
        let trim = 1.0 / scale;
        let [tx, ty, tw, th] = tex;
        let mut quad = RenderQuad::plain(quad::WHITE, quad::blend::NORMAL);
        quad.dst = [x as f32, y as f32, size, size];
        quad.src = [
            tx + pad,
            ty + pad,
            tx + pad + tw - trim,
            ty + pad + th - trim,
        ];
        quad
    }
}

/// Whether `which` names one of the tilemap's bitmaps — its tileset or one of
/// its autotiles — rather than a value object or a table.
pub fn is_bitmap_ref(which: i32) -> bool {
    matches!(which, refs::TILESET | refs::AUTOTILE_0..=refs::AUTOTILE_6)
}

/// The RGSS blend type as the renderer's (`BlendNormal` and friends).
fn blend_of(blend: i32) -> i32 {
    match blend {
        1 => quad::blend::ADDITION,
        2 => quad::blend::SUBSTRACTION,
        _ => quad::blend::NORMAL,
    }
}

/// `value` rounded down to a multiple of 32, in tiles (`getTilePos`).
fn tile_pos(value: i32) -> i32 {
    (value & !(32 - 1)) / 32
}

/// `value` wrapped into 0..range (`wrap`).
fn wrap(value: i32, range: i32) -> i32 {
    if range <= 0 {
        return 0;
    }
    let wrapped = value % range;
    if wrapped < 0 {
        wrapped + range
    } else {
        wrapped
    }
}

/// A tile quad with the tilemap's drawing on it: the atlas, the blend mode,
/// the opacity, the colour and the tone.
fn styled(quad: &RenderQuad, style: &RenderQuad) -> RenderQuad {
    RenderQuad {
        texture: style.texture,
        blend: style.blend,
        tint: style.tint,
        tone: style.tone,
        color: style.color,
        ..*quad
    }
}

/// A quad with the map's displacement and the autotile animation applied.
fn moved(
    quad: &RenderQuad,
    disp: [i32; 2],
    animation: Option<i32>,
    frames: &[i32; 7],
) -> RenderQuad {
    let mut out = *quad;
    out.dst[0] += disp[0] as f32;
    out.dst[1] += disp[1] as f32;
    if let Some(index) = animation {
        // The atlas holds eight frames of each autotile to a row; the
        // shader tells them from tileset texels by their place.
        let (tx, ty) = (out.src[0], out.src[1]);
        let autotile = (ty / 128.0) as i32;
        if tx <= 96.0 && ty <= 128.0 * 7.0 && (0..7).contains(&autotile) {
            let count = frames[autotile as usize].max(1);
            let frame = index % count;
            let dx = 96.0 * (frame % 8) as f32;
            let dy = 32.0 * (frame / 8) as f32;
            out.src[0] += dx;
            out.src[2] += dx;
            out.src[1] += dy;
            out.src[3] += dy;
        }
    }
    out
}

/// The scene z a z-layer is drawn at, as `TilemapPrivate::layerZ` computed it:
/// one step of 32 per layer, minus the tilemap's own oy. It is what interleaves
/// tiles with sprites.
///
/// Upstream also added `get(MKXPZ_TILEMAP_VIEWPORT_Y)` there, but nothing ever
/// set that property, so it was always zero. The quirk is kept as a zero, not
/// resurrected as the viewport's oy.
pub fn layer_z(index: usize, oy: i32) -> i32 {
    32 * (index as i32 + 1) - oy
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    /// A frame whose tileset is one lane of one row, with no autotiles,
    /// pointing at `map` and `priorities`.
    fn frame<'a>(map: &'a Table, priorities: &'a Table, flash: Option<&'a Table>) -> Frame {
        let mut frame = Frame {
            atlas: 99,
            tileset: 1,
            tileset_size: [256, 32],
            tileset_pixels: std::ptr::null(),
            tileset_pitch: 0,
            autotiles: [0; 7],
            autotile_size: [[0; 2]; 7],
            map_data: map as *const Table as *const c_void,
            priorities: priorities as *const Table as *const c_void,
            flash_data: match flash {
                Some(table) => table as *const Table as *const c_void,
                None => std::ptr::null(),
            },
            scene_rect: [0, 0, 640, 480],
            scene_origin: [0, 0],
            layer: -1,
            inset: 1.0,
            color: [0.0; 4],
            tone: [0.0; 4],
        };
        frame.tileset_pixels = std::ptr::null();
        frame
    }

    /// A map of `w` x `h` x 1 tiles of the tileset's first tile.
    fn filled_map(w: i32, h: i32, tile: i16) -> Table {
        let mut map = Table::new(w, h, 1);
        for x in 0..w {
            for y in 0..h {
                map.set(tile, x, y, 0);
            }
        }
        map
    }

    #[test]
    fn a_write_to_the_map_between_frames_lays_the_tiles_out_again() {
        // What Table::modified used to report: the same table object, written
        // to after the tilemap already drew from it.
        let mut map = filled_map(21, 16, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        tilemap.prepare(&frame(&map, &priorities, None), 4096);
        assert_eq!(
            tilemap.describe(&frame(&map, &priorities, None)).len(),
            21 * 16
        );

        map.set(0, 0, 0, 0); // tile 0 draws nothing
        tilemap.prepare(&frame(&map, &priorities, None), 4096);
        assert_eq!(
            tilemap.describe(&frame(&map, &priorities, None)).len(),
            21 * 16 - 1,
            "the written tile is gone"
        );

        // And a write to the priorities moves a tile out of the ground.
        let mut priorities = priorities;
        priorities.set(1, 384, 0, 0);
        tilemap.prepare(&frame(&map, &priorities, None), 4096);
        let mut out = [0i32; Z_LAYERS_MAX * 2];
        assert!(tilemap.layers(&mut out) > 0, "priority 1 makes z-layers");
    }

    #[test]
    fn tiles_of_priority_zero_are_the_ground() {
        let map = filled_map(21, 16, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.get(Prop::Ready), 1.0);

        let mut out = [0i32; Z_LAYERS_MAX * 2];
        assert_eq!(tilemap.layers(&mut out), 0, "no z-layers");
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 21 * 16);
        // The first tile samples the atlas at the tileset's first tile, with
        // half a texel of padding.
        let quad = items[0].quad;
        assert_eq!(quad.texture, 99);
        assert_eq!(quad.dst, [0.0, 0.0, 32.0, 32.0]);
        assert_eq!(quad.blend, quad::blend::NORMAL);
        let (atlas_x, atlas_y) = tileatlas::tile_to_atlas_coor(0, 0, tilemap.atlas_size[1]);
        assert_eq!(quad.src[0], atlas_x as f32 + 0.5);
        assert_eq!(quad.src[1], atlas_y as f32 + 0.5);
        assert_eq!(quad.src[2] - quad.src[0], 31.0);
    }

    #[test]
    fn a_priority_moves_a_tile_to_its_own_layer() {
        let mut map = Table::new(21, 16, 1);
        map.set(384, 3, 5, 0);
        let mut priorities = Table::new(400, 1, 1);
        priorities.set(1, 384, 0, 0);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        tilemap.prepare(&frame, 4096);

        let mut out = [0i32; Z_LAYERS_MAX * 2];
        assert_eq!(tilemap.layers(&mut out), 1);
        assert_eq!(&out[..2], &[6, 1], "row 5 plus priority 1");
        let ground = tilemap.describe(&frame);
        assert!(ground.is_empty());

        let mut layer = frame;
        layer.layer = 6;
        let items = tilemap.describe(&layer);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].quad.dst, [96.0, 160.0, 32.0, 32.0]);
    }

    #[test]
    fn priorities_above_five_and_out_of_range_are_dropped() {
        let mut map = Table::new(21, 16, 1);
        map.set(384, 0, 0, 0);
        map.set(390, 1, 0, 0);
        let mut priorities = Table::new(400, 1, 1);
        priorities.set(-1, 384, 0, 0);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        tilemap.prepare(&frame, 4096);
        // 384 says "faulty", 390 is past the table and takes priority 0.
        assert_eq!(tilemap.describe(&frame).len(), 1);
    }

    #[test]
    fn an_autotile_is_four_quarter_tiles() {
        let mut map = Table::new(21, 16, 1);
        map.set(48, 2, 3, 0);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let mut frame = frame(&map, &priorities, None);
        frame.autotiles[0] = 7;
        frame.autotile_size[0] = [96, 128];
        tilemap.prepare(&frame, 4096);

        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].quad.dst, [64.0, 96.0, 16.0, 16.0]);
        assert_eq!(items[3].quad.dst, [80.0, 112.0, 16.0, 16.0]);
        // The top-left piece of pattern 0 is at 32,64 of the first autotile.
        assert_eq!(items[0].quad.src[0], 32.5);
        assert_eq!(items[0].quad.src[1], 64.5);
    }

    #[test]
    fn a_small_animated_autotile_steps_through_its_frames() {
        let mut map = Table::new(21, 16, 1);
        map.set(96, 0, 0, 0);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let mut frame = frame(&map, &priorities, None);
        frame.autotiles[1] = 8;
        frame.autotile_size[1] = [128, 32];
        tilemap.prepare(&frame, 4096);
        assert!(tilemap.animated);
        assert_eq!(tilemap.frames[1], 4);

        let first = tilemap.describe(&frame)[0].quad.src[0];
        for _ in 0..FRAME_DURATION {
            tilemap.update();
        }
        let second = tilemap.describe(&frame)[0].quad.src[0];
        assert_eq!(second - first, 96.0, "one frame to the right");
    }

    #[test]
    fn flashing_tiles_are_added_after_the_ground() {
        let map = filled_map(21, 16, 384);
        let priorities = Table::new(400, 1, 1);
        let mut flash = Table::new(21, 16, 1);
        flash.set(0x0F00, 1, 1, 0);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, Some(&flash));
        tilemap.prepare(&frame, 4096);

        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 21 * 16 + 1);
        let quad = items[21 * 16].quad;
        assert_eq!(quad.blend, quad::blend::ADDITION);
        assert_eq!(quad.texture, quad::WHITE);
        assert_eq!(quad.dst, [32.0, 32.0, 32.0, 32.0]);
        // 0x0F00 is red at full strength, the first pulse step is 0x3C/255.
        assert!((quad.tint[0] - 0x3C as f32 / 255.0).abs() < 1e-6);
        assert_eq!(quad.tint[2], 0.0);
    }

    #[test]
    fn the_origin_moves_the_map_and_picks_the_viewport() {
        let map = filled_map(64, 64, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.get(Prop::ViewportX), 0.0);

        tilemap.set(Prop::Ox, 40.0);
        tilemap.set(Prop::Oy, -8.0);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.get(Prop::ViewportX), 1.0);
        assert_eq!(tilemap.get(Prop::ViewportY), -1.0);
        // The map viewport starts one tile in and one row up, and the map
        // moves left by 40 % 32 pixels and up by 8.
        let items = tilemap.describe(&frame);
        assert_eq!(items[0].quad.dst, [-8.0, 8.0, 32.0, 32.0]);
    }

    #[test]
    fn a_transparent_tilemap_draws_nothing_at_all() {
        let map = filled_map(4, 4, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        tilemap.prepare(&frame, 4096);
        tilemap.set(Prop::Opacity, 0.0);
        assert!(tilemap.describe(&frame).is_empty());
    }

    #[test]
    fn without_a_tileset_or_a_map_nothing_is_ready() {
        let map = filled_map(4, 4, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let mut frame = frame(&map, &priorities, None);
        frame.tileset = 0;
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.get(Prop::Ready), 0.0);
        assert!(tilemap.describe(&frame).is_empty());

        frame.tileset = 1;
        frame.map_data = std::ptr::null();
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.get(Prop::Ready), 0.0);
    }

    #[test]
    fn the_atlas_is_asked_for_once_and_rebuilt_when_a_bitmap_changes() {
        let map = filled_map(4, 4, 384);
        let priorities = Table::new(400, 1, 1);
        let mut tilemap = Tilemap::default();
        let frame = frame(&map, &priorities, None);
        let ops = tilemap.prepare(&frame, 4096);
        assert!(matches!(ops[0], AtlasOp::Create { id: 99, .. }));
        assert!(
            ops.iter()
                .any(|op| matches!(op, AtlasOp::Copy { dst: 99, .. }))
        );

        // Nothing changed: nothing to do.
        assert!(tilemap.prepare(&frame, 4096).is_empty());

        // A written map lays the tiles out again but leaves the atlas.
        tilemap.set(Prop::TouchMapData, 0.0);
        let ops = tilemap.prepare(&frame, 4096);
        assert!(ops.is_empty());

        // A changed tileset rebuilds it.
        tilemap.set(Prop::TouchTileset, 0.0);
        let ops = tilemap.prepare(&frame, 4096);
        assert!(ops.iter().any(|op| matches!(op, AtlasOp::Copy { .. })));
    }

    #[test]
    fn a_changed_bitmap_schedules_the_atlas_the_way_the_facade_counted_it() {
        let mut tilemap = Tilemap::default();
        let mut slots = [BitmapSlot::default(); BITMAP_SLOTS];
        // Nothing is named yet: the C++'s two `seen` counters started at 0 and
        // a bitmap with no writes is 0 as well.
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.tileset, 0);
        assert_eq!(tilemap.counters.autotiles, 0);

        slots[0] = BitmapSlot {
            handle: 0x1000,
            changes: 0,
        };
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.tileset, 1, "a new tileset rebuilds it");
        assert_eq!(tilemap.counters.autotiles, 0);

        // The same bitmap, the same pixels: no rebuild.
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.tileset, 1);

        // A write to its pixels: a rebuild.
        slots[0].changes = 1;
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.tileset, 2);

        // Replacing it with another bitmap: a rebuild, even at the same count.
        slots[0] = BitmapSlot {
            handle: 0x2000,
            changes: 0,
        };
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.tileset, 3);

        // An autotile counts on the autotiles' counter only.
        slots[3] = BitmapSlot {
            handle: 0x3000,
            changes: 0,
        };
        tilemap.observe_bitmaps(&slots);
        assert_eq!(tilemap.counters.autotiles, 1);
        assert_eq!(tilemap.counters.tileset, 3);
    }

    #[test]
    fn the_bitmap_slots_have_the_rules_the_facade_had() {
        let mut tilemap = Tilemap::default();
        // A bitmap the host cannot draw clears the slot instead of naming it.
        tilemap.set_bitmap(refs::TILESET, 0x1000, false);
        assert_eq!(tilemap.reference(refs::TILESET), 0);
        // A live one is named, and the same one is no change.
        tilemap.set_bitmap(refs::TILESET, 0x1000, true);
        assert_eq!(tilemap.reference(refs::TILESET), 0x1000);
        // The seven autotiles are separate slots.
        for index in 0..7 {
            assert_eq!(tilemap.reference(refs::AUTOTILE_0 + index as i32), 0);
            tilemap.set_bitmap(refs::AUTOTILE_0 + index as i32, 0x2000 + index, true);
        }
        assert_eq!(tilemap.reference(refs::AUTOTILE_0), 0x2000);
        assert_eq!(tilemap.reference(refs::AUTOTILE_6), 0x2006);
        // A table is a plain reference, not a bitmap.
        tilemap.set_reference(refs::MAP_DATA, 0x4000);
        assert_eq!(tilemap.reference(refs::MAP_DATA), 0x4000);
        assert!(!is_bitmap_ref(refs::MAP_DATA));
        assert!(is_bitmap_ref(refs::TILESET));
        assert!(is_bitmap_ref(refs::AUTOTILE_4));
    }

    #[test]
    fn layer_z_steps_by_32_and_follows_oy() {
        assert_eq!(layer_z(0, 0), 32);
        assert_eq!(layer_z(1, 0), 64);
        assert_eq!(layer_z(0, 32), 0);
        assert_eq!(layer_z(3, 10), 118);
    }
}
