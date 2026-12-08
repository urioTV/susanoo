//! RGSS3 `Tilemap` (VX / VX Ace): `display/tilemapvx.cpp` and the tile
//! reading in `display/tileatlasvx.cpp` were the engine's, and this is
//! their logic — the atlas (with the shadow set), the tile shapes of the
//! nine autotile images, the two layers (ground, and the tiles drawn over the
//! player), the animation of A and C autotiles and the flashing tiles.
//!
//! The map is drawn as two scene elements, the ground at z 0 and the "above"
//! layer at z 200, so `describe` takes the layer in [`Frame::layer`]. The
//! flashing tiles are drawn with both, at half opacity each.

use std::ffi::c_void;

use crate::autotiles::sub_pos;
use crate::autotiles_vx as at;
use crate::item::Item;
use crate::quad::{self, RenderQuad};
use crate::refs::{self, Refs};
use crate::scene::Geometry;
use crate::table::{Seen, Table, TableView};
use crate::tilemap::{AtlasOp, BitmapSlot};

/// The atlas' size in pixels (fixed: a VX map's tilesets all fit).
pub const ATLAS_W: i32 = 1024;
pub const ATLAS_H: i32 = 2048;

/// How many autotile bitmaps a VX tilemap has (A1..A5, B..E).
pub const BITMAPS: usize = 9;

/// The flash pulse: fade in, then out, 32 steps.
const FLASH_ALPHA: [u8; 32] = [
    0x78, 0x78, 0x78, 0x78, 0x96, 0x96, 0x96, 0x96, 0xB4, 0xB4, 0xB4, 0xB4, 0xD2, 0xD2, 0xD2, 0xD2,
    0xF0, 0xF0, 0xF0, 0xF0, 0xD2, 0xD2, 0xD2, 0xD2, 0xB4, 0xB4, 0xB4, 0xB4, 0x96, 0x96, 0x96, 0x96,
];

/// How the A autotiles step right and the C ones down, per animation step.
const ANIMATION_A: [i32; 12] = [0, 1, 2, 1, 0, 1, 2, 1, 0, 1, 2, 1];
const ANIMATION_C: [i32; 12] = [0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2];
/// One animation step lasts this many `Tilemap#update`s.
const ANIMATION_STEP: u32 = 30;

/// Where the autotile images sit in the atlas, in tiles.
const AT_AREA: (i32, i32) = (16, 13);
const FREE_AREA: (i32, i32) = (8, 48);
const CDE_AREA: (i32, i32) = (16, 0);

/// The size of each autotile image in tiles, A1..E.
const SIZES: [(i32, i32); BITMAPS] = [
    (16, 12), // A1
    (16, 12), // A2
    (16, 8),  // A3
    (16, 15), // A4
    (8, 16),  // A5
    (16, 16), // B
    (16, 16), // C
    (16, 16), // D
    (16, 16), // E
];

/// Where the waterfall autotiles' pieces are copied to, in tiles.
const AEPARTS_DST: [(i32, i32); 6] = [(12, 0), (12, 3), (14, 0), (14, 3), (12, 6), (12, 9)];

/// The shadow set's place in the atlas, in tiles.
const SHADOW_AREA: (i32, i32) = (FREE_AREA.0 + 2, FREE_AREA.1);

/// The map flag that puts a tile over the player.
const OVER_PLAYER_FLAG: i16 = 1 << 4;
/// The map flag that marks an A2 tile as a table.
const TABLE_FLAG: i16 = 1 << 7;

/// One copy into the atlas: source x, y, width, height and destination x, y,
/// all in tiles.
type Blit = (i32, i32, i32, i32, i32, i32);

/// A1 is cut up: the animated autotiles, the static ones, and the waterfall
/// pieces it also carries.
const BLITS_A1: [Blit; 6] = [
    (0, 0, 6, 12, 0, 0),
    (8, 0, 6, 12, 6, 0),
    (6, 0, 2, 6, FREE_AREA.0, FREE_AREA.1),
    (14, 0, 2, 6, 12, 0),
    (6, 6, 2, 6, 14, 0),
    (14, 6, 2, 6, 12, 6),
];

/// Where the other eight images go, stacked after the autotiles.
fn single_blit(index: usize) -> Blit {
    let a2_y = AT_AREA.1;
    let (x, y) = match index {
        1 => (0, a2_y),
        2 => (0, a2_y + SIZES[1].1),
        3 => (0, a2_y + SIZES[1].1 + SIZES[2].1),
        4 => (0, a2_y + SIZES[1].1 + SIZES[2].1 + SIZES[3].1),
        5 => (AT_AREA.0, 0),
        6 => (AT_AREA.0, SIZES[5].1),
        7 => (AT_AREA.0, SIZES[5].1 + SIZES[6].1),
        _ => (AT_AREA.0, SIZES[5].1 + SIZES[6].1 + SIZES[7].1),
    };
    let (w, h) = SIZES[index];
    (0, 0, w, h, x, y)
}

/// What the facade sets and reads (`MKXPZ_TILEMAPVX_*` in the old host ABI).
/// Everything else the object notices itself: what the nine images and the
/// three tables are is compared at every `prepare` ([`TilemapVx::observe_bitmaps`],
/// [`Seen`]), so no `Touch*` property is left.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    Ox = 0,
    Oy,
    Visible,
}

impl Prop {
    pub fn from_raw(id: i32) -> Option<Self> {
        match id {
            0 => Some(Prop::Ox),
            1 => Some(Prop::Oy),
            2 => Some(Prop::Visible),
            _ => None,
        }
    }
}

/// What one layer of the tilemap is drawn from: the objects the tilemap
/// points at, resolved by the host (`scene_host.rs`'s `tilemap_vx_frame`), so
/// it is an internal value now, not an ABI struct.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    /// The atlas texture the object owns (0 before it is allocated).
    pub atlas: i32,
    /// The nine images (A1..A5, B..E): texture id and size in pixels.
    pub bitmaps: [i32; BITMAPS],
    pub bitmap_size: [[i32; 2]; BITMAPS],
    /// The map, its flags and the flash data (`susanoo_scene::Table`).
    pub map_data: *const c_void,
    pub flags: *const c_void,
    pub flash_data: *const c_void,
    /// The viewport's rectangle in screen pixels and its origin.
    pub scene_rect: [i32; 4],
    pub scene_origin: [i32; 2],
    /// 0: the ground, 1: the tiles drawn over the player.
    pub layer: i32,
    /// 2 or 3: the flags and the shadow layer differ.
    pub rgss_version: i32,
    /// Texel padding of a tile, as framebufferScalingFactor gives it.
    pub inset: f64,
}

/// RGSS3 `Tilemap`.
#[derive(Debug, Clone)]
pub struct TilemapVx {
    ox: i32,
    oy: i32,
    visible: bool,

    /// `Tilemap#update` count, for the animation.
    frame_index: u32,
    flash_alpha: usize,

    ready: bool,
    /// Whether the atlas has been built at all.
    atlas_built: bool,
    /// The map viewport in tiles (x, y, width, height) and where it goes.
    viewport: [i32; 4],
    disp: [i32; 2],
    viewport_dirty: bool,
    /// Whether the tiles have been laid out at all.
    built: bool,

    ground: Vec<RenderQuad>,
    above: Vec<RenderQuad>,

    /// Bumped by [`TilemapVx::observe_bitmaps`] when one of the nine images
    /// changed (was replaced, modified or disposed), and read at the next
    /// `prepare` to rebuild the atlas.
    bitmap_generation: i32,
    /// The generation the last `prepare` saw.
    seen_bitmaps: i32,
    /// The map and flags tables as the last `prepare` saw them.
    seen_map: Seen,
    seen_flags: Seen,
    atlas_dirty: bool,
    buffers_dirty: bool,
    ops: Vec<AtlasOp>,
    items: Vec<Item>,

    /// The objects the tilemap points at: the nine images, the map, the flags
    /// and the flash data (see [`crate::refs`]). The host resolves them into a
    /// frame when it prepares or describes a layer, so nothing of them is kept
    /// in C++.
    refs: Refs,
    /// The geometry of the scene the tilemap sits in, pushed by its ground
    /// element (the layer over the player shares it).
    pub(crate) geometry: Geometry,
    /// The atlas' texture, owned by the object and freed with it.
    atlas: i32,
    /// What each of the nine images was at the last `prepare` ([`BitmapSlot`]).
    bitmap_slots: [BitmapSlot; BITMAPS],
}

impl Default for TilemapVx {
    fn default() -> Self {
        Self {
            ox: 0,
            oy: 0,
            visible: true,
            frame_index: 0,
            flash_alpha: 0,
            ready: false,
            atlas_built: false,
            viewport: [0, 0, 0, 0],
            disp: [0, 0],
            viewport_dirty: true,
            built: false,
            ground: Vec::new(),
            above: Vec::new(),
            bitmap_generation: 0,
            seen_bitmaps: 0,
            seen_map: Seen::default(),
            seen_flags: Seen::default(),
            atlas_dirty: true,
            buffers_dirty: true,
            ops: Vec::new(),
            items: Vec::new(),
            refs: Refs::default(),
            geometry: Geometry::default(),
            atlas: 0,
            bitmap_slots: [BitmapSlot::default(); BITMAPS],
        }
    }
}

impl TilemapVx {
    /// Sets property `prop` (unknown ids are ignored).
    pub fn set(&mut self, prop: Prop, value: f64) {
        match prop {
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
            Prop::Visible => self.visible = value != 0.0,
        }
    }

    /// Reads property `prop`.
    pub fn get(&self, prop: Prop) -> f64 {
        match prop {
            Prop::Ox => f64::from(self.ox),
            Prop::Oy => f64::from(self.oy),
            Prop::Visible => f64::from(self.visible),
        }
    }

    /// The object `which` names (see [`crate::refs`]), 0 for none.
    pub fn reference(&self, which: i32) -> usize {
        self.refs.get(which)
    }

    /// Names the object `which` is: the nine images, the map, the flags and the
    /// flash data (`Tilemap#bitmap_array[i]`, `#map_data`, `#flags`,
    /// `#flash_data`). The images have a rule of their own:
    /// [`TilemapVx::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        self.refs.set(which, handle);
    }

    /// `bitmap_array[i]=`: a bitmap that is NULL or disposed is no bitmap at all
    /// (the C++'s `nullOrDisposed`), anything else is taken as it is. The same
    /// bitmap is no change, which the C++ setter checked before it touched the
    /// atlas.
    pub fn set_bitmap(&mut self, which: i32, given: usize, alive: bool) {
        if !is_bitmap_ref(which) || self.refs.get(which) == given {
            return;
        }
        self.refs
            .set(which, if given != 0 && alive { given } else { 0 });
    }

    /// Records what the nine images are now — the address each slot names and
    /// its pixel change counter — and counts a change, which the next `prepare`
    /// turns into a rebuilt atlas. This is what the C++ facade's `bitmapsSeen`,
    /// `touch(MKXPZ_TILEMAPVX_TOUCH_BITMAPS)` and `dropDisposedBitmaps` decided.
    pub fn observe_bitmaps(&mut self, slots: &[BitmapSlot; BITMAPS]) {
        if slots != &self.bitmap_slots {
            self.bitmap_generation = self.bitmap_generation.wrapping_add(1);
        }
        self.bitmap_slots = *slots;
    }

    /// The atlas' texture, owned by the object and freed with it.
    pub fn target(&self) -> i32 {
        self.atlas
    }

    /// Names the atlas' texture the host handed out when the object was made.
    pub fn set_target(&mut self, id: i32) {
        self.atlas = id;
    }

    /// `Tilemap#update`: steps the autotiles and the flash pulse.
    pub fn update(&mut self) {
        self.frame_index = (self.frame_index + 1) % (ANIMATION_STEP * 12);
        self.flash_alpha = (self.flash_alpha + 1) % FLASH_ALPHA.len();
    }

    /// Prepares this frame: the atlas, then the tiles. Returns what the
    /// renderer has to do to the atlas texture.
    pub fn prepare(&mut self, frame: &Frame, _max_texture: i32) -> Vec<AtlasOp> {
        self.ops.clear();

        if self.bitmap_generation != self.seen_bitmaps {
            self.seen_bitmaps = self.bitmap_generation;
            self.atlas_dirty = true;
        }
        // Writes to the tables themselves (Table#[]=), which the C++ facade
        // used to report through Table::modified.
        // SAFETY: the facade keeps the tables alive for this call.
        let written = unsafe {
            self.seen_map.update(frame.map_data.cast()) | self.seen_flags.update(frame.flags.cast())
        };
        if written {
            self.buffers_dirty = true;
        }

        // SAFETY: the facade keeps the tables alive for this call.
        let map = unsafe { Table::view(frame.map_data.cast()) };
        let flags = unsafe { Table::view(frame.flags.cast()) };
        let Some(map) = map else {
            self.ready = false;
            self.built = false;
            return std::mem::take(&mut self.ops);
        };

        if self.atlas_dirty || !self.atlas_built {
            self.build_atlas(frame);
            self.atlas_dirty = false;
            self.atlas_built = true;
        }

        if self.viewport_dirty {
            self.buffers_dirty |= self.update_viewport(frame);
            self.viewport_dirty = false;
        }

        if self.buffers_dirty || !self.built {
            self.read_tiles(frame, &map, flags.as_ref());
            self.built = true;
            self.buffers_dirty = false;
        }
        self.ready = true;

        let mut ops = std::mem::take(&mut self.ops);
        ops.shrink_to_fit();
        ops
    }

    /// Asks the renderer for the atlas: transparent, with the shadow set,
    /// then every autotile image copied in.
    fn build_atlas(&mut self, frame: &Frame) {
        self.ops.push(AtlasOp::Create {
            id: frame.atlas,
            width: ATLAS_W,
            height: ATLAS_H,
        });
        if frame.rgss_version >= 3 {
            // The shadow set: sixteen bitmasks of half-opacity black, one per
            // row, which a map's shadow layer points into.
            self.ops.push(AtlasOp::Upload {
                id: frame.atlas,
                pos: [SHADOW_AREA.0 * 32, SHADOW_AREA.1 * 32],
                width: 32,
                height: 16 * 32,
                pixels: shadow_set(),
            });
        }
        for index in 0..BITMAPS {
            let texture = frame.bitmaps[index];
            if texture <= 0 {
                continue;
            }
            let size = frame.bitmap_size[index];
            let single = single_blit(index);
            let blits: &[Blit] = if index == 0 {
                &BLITS_A1
            } else {
                std::slice::from_ref(&single)
            };
            for &(sx, sy, sw, sh, dx, dy) in blits {
                // doBlit: whole tiles, clipped to the image.
                let (x, y) = (sx * 32, sy * 32);
                let (w, h) = ((sw * 32).min(size[0] - x), (sh * 32).min(size[1] - y));
                if w <= 0 || h <= 0 {
                    continue;
                }
                self.ops.push(AtlasOp::Copy {
                    dst: frame.atlas,
                    pos: [dx * 32, dy * 32],
                    src: texture,
                    rect: [x, y, w, h],
                });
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
        // One extra row above keeps the legs of tables off screen drawn.
        let x = tile_pos(combined[0]);
        let y = tile_pos(combined[1]) - 1;
        // Big enough for the whole viewport, plus a tile row and column for
        // scrolling.
        let (width, height) = (frame.scene_rect[2], frame.scene_rect[3]);
        let w = ceil_div(width, 32) + 1;
        let h = ceil_div(height, 32) + 2;
        let viewport = [x, y, w, h];
        let moved = viewport != self.viewport;
        self.viewport = viewport;
        self.disp = [
            frame.scene_rect[0] - wrap(combined[0], 32),
            frame.scene_rect[1] - wrap(combined[1], 32) - 32,
        ];
        moved
    }

    /// Reads the map viewport into the ground and above layers.
    fn read_tiles(&mut self, frame: &Frame, map: &TableView<'_>, flags: Option<&TableView<'_>>) {
        let mut reader = Reader {
            inset: frame.inset as f32,
            rgss_version: frame.rgss_version,
            viewport: self.viewport,
            ground: std::mem::take(&mut self.ground),
            above: std::mem::take(&mut self.above),
            flags,
        };
        reader.run(map);
        self.ground = reader.ground;
        self.above = reader.above;
    }

    /// The items of layer [`Frame::layer`] this frame.
    pub fn describe(&mut self, frame: &Frame) -> &[Item] {
        self.items.clear();
        if !self.ready || !self.visible {
            return &self.items;
        }
        let animation = self.animated(frame);
        let disp = self.disp;
        let Self {
            ground,
            above,
            items,
            ..
        } = self;
        let quads = if frame.layer == 1 { above } else { ground };
        for quad in quads.iter() {
            let mut quad = *quad;
            if let Some(offset) = animation {
                quad = animated(quad, offset);
            }
            quad.dst[0] += disp[0] as f32;
            quad.dst[1] += disp[1] as f32;
            quad.texture = frame.atlas;
            quad.blend = quad::blend::NORMAL;
            items.push(Item::quad(quad));
        }
        self.describe_flash(frame);
        &self.items
    }

    /// The A autotile step this frame, when the map has animated autotiles.
    fn animated(&self, frame: &Frame) -> Option<[f32; 2]> {
        if frame.bitmaps[0] <= 0 {
            return None;
        }
        let step = (self.frame_index / ANIMATION_STEP) as usize % 12;
        Some([
            ANIMATION_A[step] as f32 * 2.0 * 32.0,
            ANIMATION_C[step] as f32 * 32.0,
        ])
    }

    /// The flashing tiles, added with both layers at half opacity each.
    fn describe_flash(&mut self, frame: &Frame) {
        // SAFETY: the facade keeps the table alive for this call.
        let Some(flash) = (unsafe { Table::view(frame.flash_data.cast()) }) else {
            return;
        };
        let alpha = FLASH_ALPHA[self.flash_alpha] as f32 / 255.0 / 2.0;
        let disp = self.disp;
        let [vx, vy, vw, vh] = self.viewport;
        let items = &mut self.items;
        for x in 0..vw {
            for y in 0..vh {
                let packed = flash.get_wrapped(x + vx, y + vy, 0) as u16;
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
}

/// The shadow set: sixteen rows of half-opacity black, each with its bits'
/// quadrants filled (`createShadowSet`).
fn shadow_set() -> Vec<u8> {
    let (w, h) = (32usize, 16 * 32);
    let mut pixels = vec![0u8; w * h * 4];
    // `(0x80808080 & am)` with ABGR8888: the alpha survives and the colour
    // does not, so the set is half-opacity black.
    let mut fill = |x: usize, y: usize| {
        let at = (y * w + x) * 4;
        pixels[at..at + 4].copy_from_slice(&[0, 0, 0, 0x80]);
    };
    for value in 0..16 {
        let top = value * 32;
        for bit in 0..4 {
            if value & (1 << bit) == 0 {
                continue;
            }
            let (dx, dy) = ((bit % 2) * 16, (bit / 2) * 16);
            for y in 0..16 {
                for x in 0..16 {
                    fill(dx + x, top + dy + y);
                }
            }
        }
    }
    pixels
}

/// Reads the tiles of one map viewport (`TileAtlasVX::readTiles`).
struct Reader<'a> {
    inset: f32,
    rgss_version: i32,
    viewport: [i32; 4],
    ground: Vec<RenderQuad>,
    above: Vec<RenderQuad>,
    flags: Option<&'a TableView<'a>>,
}

impl Reader<'_> {
    fn run(&mut self, map: &TableView<'_>) {
        self.ground.clear();
        self.above.clear();
        let [vx, vy, vw, vh] = self.viewport;
        // Two layers, then the shadow layer, then the third: the shadow sits
        // between them so it darkens what is below and not what is above.
        for z in 0..2 {
            self.layer(map, z, vx, vy, vw, vh);
        }
        // A map with fewer than four layers has no shadows (and reading the
        // fourth would run off the table).
        if self.rgss_version >= 3 && map.size()[2] > 3 {
            self.shadow_layer(map, vx, vy, vw, vh);
        }
        self.layer(map, 2, vx, vy, vw, vh);
    }

    fn layer(&mut self, map: &TableView<'_>, z: i32, vx: i32, vy: i32, w: i32, h: i32) {
        // Bottom to top: a table autotile reaches into the tile below, so the
        // tile below has to be added first.
        for y in (0..h).rev() {
            for x in 0..w {
                let tile = map.get_wrapped(x + vx, y + vy, z);
                if tile <= 0 {
                    continue;
                }
                self.tile(tile, x, y);
            }
        }
    }

    fn shadow_layer(&mut self, map: &TableView<'_>, vx: i32, vy: i32, w: i32, h: i32) {
        for y in 0..h {
            for x in 0..w {
                let value = map.get_wrapped(x + vx, y + vy, 3);
                if value & 0xF == 0 {
                    continue;
                }
                let tex = [
                    (SHADOW_AREA.0 * 32) as f32 + self.pad(),
                    ((SHADOW_AREA.1 + (value & 0xF) as i32) * 32) as f32 + self.pad(),
                ];
                let quad = self.tile_quad(
                    [
                        tex[0],
                        tex[1],
                        tex[0] + 32.0 - self.trim(),
                        tex[1] + 32.0 - self.trim(),
                    ],
                    [x * 32, y * 32],
                    [32, 32],
                );
                self.ground.push(quad);
            }
        }
    }

    /// One map cell (`onTile`).
    fn tile(&mut self, tile: i16, x: i32, y: i32) {
        let flag = self
            .flags
            .map(|flags| {
                let index = tile as i32;
                if index < 0 || index >= flags.size()[0] {
                    0
                } else {
                    flags.at(index)
                }
            })
            .unwrap_or(0);
        let over_player = flag & OVER_PLAYER_FLAG != 0;
        let is_table = if self.rgss_version >= 3 {
            flag & TABLE_FLAG != 0
        } else {
            (tile as i32 - 0x0B00) % (8 * 0x30) >= 7 * 0x30
        };

        // B .. E
        if tile < 0x0400 {
            self.tile_bcde(tile, x, y, over_player);
            return;
        }
        // A5
        if (0x0600..0x0680).contains(&tile) {
            self.tile_a5(tile, x, y, over_player);
            return;
        }
        if (0x0800..0x0B00).contains(&tile) {
            self.tile_a1(tile, x, y);
            return;
        }
        // A2
        if (0x0B00..0x1100).contains(&tile) {
            self.tile_a2(tile, x, y, is_table);
            return;
        }
        // A3
        if (0x1100..0x1700).contains(&tile) {
            self.tile_a3(tile, x, y);
            return;
        }
        // A4. Anything outside these ranges (0x0400..0x0600 is a hole in the
        // tile ids) draws nothing, where the engine read past its tables.
        if (0x1700..0x2000).contains(&tile) {
            self.tile_a4(tile, x, y);
        }
    }

    fn tile_a1(&mut self, tile: i16, x: i32, y: i32) {
        let tile = tile as i32 - 0x0800;
        let pattern = tile % 0x30;
        let autotile = tile / 0x30;
        const AUTOTILE_C: (i32, i32) = (-1, -1);
        const ORIGINS: [(i32, i32); 16] = [
            (0, 0),
            (0, 3),
            FREE_AREA,
            (FREE_AREA.0, FREE_AREA.1 + 3),
            (6, 0),
            AUTOTILE_C,
            (6, 3),
            AUTOTILE_C,
            (0, 6),
            AUTOTILE_C,
            (0, 9),
            AUTOTILE_C,
            (6, 6),
            AUTOTILE_C,
            (6, 9),
            AUTOTILE_C,
        ];
        let Some(&(ox, oy)) = ORIGINS.get(autotile as usize) else {
            return;
        };
        if ox == -1 {
            // A waterfall autotile.
            let index = (autotile - 5) / 2;
            let Some(&(dx, dy)) = AEPARTS_DST.get(index as usize) else {
                return;
            };
            self.autotile_c(pattern, (dx, dy), x, y);
            return;
        }
        self.autotile(pattern, (ox, oy), x, y, &at::RECTS_A);
    }

    fn tile_a2(&mut self, tile: i16, x: i32, y: i32, is_table: bool) {
        let tile = tile as i32 - 0x0B00;
        let pattern = tile % 0x30;
        let autotile = tile / 0x30;
        let start = single_blit(1);
        let orig = (start.4 + (autotile % 8) * 2, start.5 + (autotile / 8) * 3);
        if is_table {
            self.autotile_a2(pattern, orig, x, y);
        } else {
            self.autotile(pattern, orig, x, y, &at::RECTS_A);
        }
    }

    fn tile_a3(&mut self, tile: i16, x: i32, y: i32) {
        let tile = tile as i32 - 0x1100;
        let pattern = tile % 0x30;
        let autotile = tile / 0x30;
        let start = single_blit(2);
        let orig = (start.4 + (autotile % 8) * 2, start.5 + (autotile / 8) * 2);
        self.autotile(pattern, orig, x, y, &at::RECTS_B);
    }

    fn tile_a4(&mut self, tile: i16, x: i32, y: i32) {
        let tile = tile as i32 - 0x1700;
        const OFFSETS: [i32; 6] = [0, 3, 5, 8, 10, 13];
        let pattern = tile % 0x30;
        let autotile = tile / 0x30;
        let row = autotile / 8;
        let start = single_blit(3);
        let orig = (
            start.4 + (autotile % 8) * 2,
            start.5 + OFFSETS.get(row as usize).copied().unwrap_or(0),
        );
        if row % 2 == 0 {
            self.autotile(pattern, orig, x, y, &at::RECTS_A);
        } else {
            self.autotile(pattern, orig, x, y, &at::RECTS_B);
        }
    }

    fn tile_a5(&mut self, tile: i16, x: i32, y: i32, over_player: bool) {
        let tile = tile as i32 - 0x0600;
        let start = single_blit(4);
        let (ox, oy) = (tile % 0x8, tile / 0x8);
        let tex = [
            ((start.4 + ox) * 32) as f32 + self.pad(),
            ((start.5 + oy) * 32) as f32 + self.pad(),
        ];
        let quad = self.tile_quad(
            [
                tex[0],
                tex[1],
                tex[0] + 32.0 - self.trim(),
                tex[1] + 32.0 - self.trim(),
            ],
            [x * 32, y * 32],
            [32, 32],
        );
        self.push(quad, over_player);
    }

    fn tile_bcde(&mut self, tile: i16, x: i32, y: i32, over_player: bool) {
        let tile = tile as i32;
        let mut ox = tile % 0x8;
        let mut oy = (tile / 0x8) % 0x10;
        let block = tile / (0x8 * 0x10);
        ox += (block % 2) * 0x8;
        oy += (block / 2) * 0x10;
        let tex = [
            ((CDE_AREA.0 + ox) * 32) as f32 + self.pad(),
            ((CDE_AREA.1 + oy) * 32) as f32 + self.pad(),
        ];
        let quad = self.tile_quad(
            [
                tex[0],
                tex[1],
                tex[0] + 32.0 - self.trim(),
                tex[1] + 32.0 - self.trim(),
            ],
            [x * 32, y * 32],
            [32, 32],
        );
        self.push(quad, over_player);
    }

    /// A regular autotile: four quarter tiles of the pattern.
    fn autotile(&mut self, pattern: i32, orig: (i32, i32), x: i32, y: i32, rects: &[[f32; 4]]) {
        if pattern < 0 {
            return;
        }
        for piece in 0..4usize {
            let Some(rect) = rects.get(pattern as usize * 4 + piece) else {
                return;
            };
            let (px, py) = sub_pos(piece);
            let tex = [
                rect[0] + orig.0 as f32 * 32.0,
                rect[1] + orig.1 as f32 * 32.0,
            ];
            let quad = self.tile_quad(
                [
                    tex[0] + self.pad(),
                    tex[1] + self.pad(),
                    tex[0] + rect[2] - self.trim() + self.pad(),
                    tex[1] + rect[3] - self.trim() + self.pad(),
                ],
                [x * 32 + px as i32, y * 32 + py as i32],
                [16, 16],
            );
            self.push(quad, false);
        }
    }

    /// A table autotile: six pieces with sizes of their own.
    fn autotile_a2(&mut self, pattern: i32, orig: (i32, i32), x: i32, y: i32) {
        if pattern < 0 {
            return;
        }
        for piece in 0..6usize {
            let index = pattern as usize * 6 + piece;
            let (Some(rect), Some(size)) = (at::RECTS_A2.get(index), at::SIZES_A2.get(index))
            else {
                return;
            };
            let (px, py) = sub_pos(piece);
            let tex_x = (rect[0] + orig.0 as f32 * 32.0) + self.pad();
            let tex_y = (rect[1] + orig.1 as f32 * 32.0) + self.pad();
            let mut w = rect[2] - self.trim();
            let mut h = rect[3] - self.trim();
            if w < 0.0 {
                w = 0.0;
            }
            if h < 0.0 {
                h = 0.0;
            }
            let quad = self.tile_quad(
                [tex_x, tex_y, tex_x + w, tex_y + h],
                [x * 32 + px as i32, y * 32 + py as i32],
                [*size as i32, *size as i32],
            );
            self.push(quad, false);
        }
    }

    /// A waterfall autotile: two half-width pieces, a full tile tall.
    fn autotile_c(&mut self, pattern: i32, orig: (i32, i32), x: i32, y: i32) {
        if pattern < 0 {
            return;
        }
        for piece in 0..2usize {
            let Some(rect) = at::RECTS_C.get(pattern as usize * 2 + piece) else {
                return;
            };
            let tex = [
                rect[0] + orig.0 as f32 * 32.0,
                rect[1] + orig.1 as f32 * 32.0,
            ];
            let quad = self.tile_quad(
                [
                    tex[0] + self.pad(),
                    tex[1] + self.pad(),
                    tex[0] + rect[2] - self.trim() + self.pad(),
                    tex[1] + rect[3] - self.trim() + self.pad(),
                ],
                [x * 32 + piece as i32 * 16, y * 32],
                [16, 32],
            );
            self.push(quad, false);
        }
    }

    fn tile_quad(&self, tex: [f32; 4], pos: [i32; 2], size: [i32; 2]) -> RenderQuad {
        let mut quad = RenderQuad::plain(quad::WHITE, quad::blend::NORMAL);
        quad.dst = [pos[0] as f32, pos[1] as f32, size[0] as f32, size[1] as f32];
        quad.src = tex;
        quad
    }

    fn push(&mut self, quad: RenderQuad, over_player: bool) {
        if over_player {
            self.above.push(quad);
        } else {
            self.ground.push(quad);
        }
    }

    /// Half a texel of padding, so a neighbouring tile cannot bleed in.
    fn pad(&self) -> f32 {
        0.5 / self.inset
    }

    fn trim(&self) -> f32 {
        1.0 / self.inset
    }
}

/// A quad with the autotile animation applied, corner by corner as
/// `tilemapvx.vert` does: A autotiles step right, C ones down.
fn animated(quad: RenderQuad, offset: [f32; 2]) -> RenderQuad {
    let mut out = quad;
    // The two corners that matter: top left and bottom right.
    for (x, y) in [(0usize, 1usize), (2, 3)] {
        let (tx, ty) = (out.src[x], out.src[y]);
        // A autotiles: the left twelve tile columns of the top rows.
        if tx <= 9.0 * 32.0 && ty <= 12.0 * 32.0 {
            out.src[x] += offset[0];
        }
        // C autotiles: the four columns right of them.
        if (12.0 * 32.0..=16.0 * 32.0).contains(&tx) && ty <= 12.0 * 32.0 {
            out.src[y] += offset[1];
        }
    }
    out
}

/// `value` rounded down to a multiple of 32, in tiles (`getTilePos`).
fn tile_pos(value: i32) -> i32 {
    (value & !(32 - 1)) / 32
}

/// `value / divisor`, rounded up.
fn ceil_div(value: i32, divisor: i32) -> i32 {
    (value + divisor - 1) / divisor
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

/// Whether `which` names one of the tilemap's nine images (A1..A5, B..E)
/// rather than a table.
pub fn is_bitmap_ref(which: i32) -> bool {
    matches!(which, refs::VX_BITMAP_0..=refs::VX_BITMAP_8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    fn frame<'a>(map: &'a Table, flags: Option<&'a Table>, flash: Option<&'a Table>) -> Frame {
        let mut frame = Frame {
            atlas: 77,
            bitmaps: [0; BITMAPS],
            bitmap_size: [[0; 2]; BITMAPS],
            map_data: map as *const Table as *const c_void,
            flags: match flags {
                Some(table) => table as *const Table as *const c_void,
                None => std::ptr::null(),
            },
            flash_data: match flash {
                Some(table) => table as *const Table as *const c_void,
                None => std::ptr::null(),
            },
            scene_rect: [0, 0, 640, 480],
            scene_origin: [0, 0],
            layer: 0,
            rgss_version: 3,
            inset: 1.0,
        };
        frame.bitmaps[BM_A1] = 11;
        frame.bitmap_size[BM_A1] = [512, 384];
        frame
    }

    const BM_A1: usize = 0;
    const BM_B: usize = 5;

    fn map_with(z: i32, tile: i16) -> Table {
        let mut map = Table::new(21, 18, z);
        map.set(tile, 3, 4, 0);
        map
    }

    #[test]
    fn the_atlas_is_created_with_the_shadow_set_and_the_autotiles() {
        let map = map_with(3, 1);
        let mut tilemap = TilemapVx::default();
        let mut frame = frame(&map, None, None);
        frame.bitmaps[BM_B] = 12;
        frame.bitmap_size[BM_B] = [512, 512];
        let ops = tilemap.prepare(&frame, 4096);

        assert!(matches!(
            ops[0],
            AtlasOp::Create {
                id: 77,
                width: ATLAS_W,
                height: ATLAS_H
            }
        ));
        let AtlasOp::Upload {
            pos,
            width,
            height,
            ref pixels,
            ..
        } = ops[1]
        else {
            panic!("the shadow set comes second: {:?}", ops[1]);
        };
        assert_eq!(
            (pos, width, height),
            ([SHADOW_AREA.0 * 32, SHADOW_AREA.1 * 32], 32, 512)
        );
        assert_eq!(pixels.len(), 32 * 512 * 4);
        // Each value owns the row block at `value * 32`; value 0 (its own
        // block empty) and the pixels it does not cover stay clear. Value 1
        // fills only its top left quadrant, value 15 all four.
        let pixel = |x: usize, y: usize| &pixels[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(pixel(4, 4), &[0, 0, 0, 0], "value 0 fills nothing");
        assert_eq!(pixel(4, 32 + 4), &[0, 0, 0, 0x80]);
        assert_eq!(pixel(20, 32 + 4), &[0, 0, 0, 0]);
        assert_eq!(pixel(4, 32 + 20), &[0, 0, 0, 0]);
        assert_eq!(pixel(20, 32 + 20), &[0, 0, 0, 0]);
        for (x, y) in [
            (4, 15 * 32 + 4),
            (20, 15 * 32 + 4),
            (4, 15 * 32 + 20),
            (20, 15 * 32 + 20),
        ] {
            assert_eq!(pixel(x, y), &[0, 0, 0, 0x80]);
        }

        // B is copied whole, sixteen by sixteen tiles.
        assert!(ops.iter().any(|op| matches!(
            op,
            AtlasOp::Copy { dst: 77, pos, src: 12, rect }
                if *pos == [AT_AREA.0 * 32, 0] && *rect == [0, 0, 512, 512]
        )));
    }

    #[test]
    fn a_plain_tile_lands_on_the_ground_layer() {
        // Tile 0 is empty in RGSS; tile 1 is the first B tile.
        let map = map_with(3, 1);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 1);
        // Tile 1 is the first B tile: atlas (16, 0) plus a tile.
        assert_eq!(items[0].quad.texture, 77, "the atlas, not the white texel");
        assert_eq!(items[0].quad.dst, [96.0, 128.0, 32.0, 32.0]);
        assert_eq!(items[0].quad.src[0], (CDE_AREA.0 * 32) as f32 + 32.0 + 0.5);
        assert_eq!(items[0].quad.src[2] - items[0].quad.src[0], 31.0);
    }

    #[test]
    fn the_above_player_flag_moves_a_tile_to_the_upper_layer() {
        let map = map_with(3, 1);
        let mut flags = Table::new(0x2000, 1, 1);
        flags.set(OVER_PLAYER_FLAG, 1, 0, 0);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, Some(&flags), None);
        tilemap.prepare(&frame, 4096);
        assert!(tilemap.describe(&frame).is_empty(), "the ground is empty");

        let mut upper = frame;
        upper.layer = 1;
        assert_eq!(tilemap.describe(&upper).len(), 1);
    }

    #[test]
    fn a_waterfall_autotile_is_two_half_tiles() {
        // A1 0x0800: autotile 5 is the first waterfall one, pattern 0.
        let map = map_with(3, 0x0800 + 5 * 0x30);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].quad.dst, [96.0, 128.0, 16.0, 32.0]);
        assert_eq!(items[1].quad.dst, [112.0, 128.0, 16.0, 32.0]);
    }

    #[test]
    fn a_regular_autotile_is_four_quarter_tiles() {
        // A1 autotile 0, pattern 0.
        let map = map_with(3, 0x0800);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].quad.dst, [96.0, 128.0, 16.0, 16.0]);
        assert_eq!(items[3].quad.dst, [112.0, 144.0, 16.0, 16.0]);
    }

    #[test]
    fn the_shadow_layer_is_drawn_under_the_third_layer() {
        let mut map = Table::new(21, 18, 4);
        map.set(1, 0, 0, 0);
        map.set(0xF, 0, 0, 3);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 2, "one tile and one shadow");
        let shadow = items[1].quad;
        assert_eq!(shadow.dst, [0.0, 0.0, 32.0, 32.0]);
        assert_eq!(shadow.src[0], (SHADOW_AREA.0 * 32) as f32 + 0.5);
        assert_eq!(shadow.src[1], ((SHADOW_AREA.1 + 15) * 32) as f32 + 0.5);
    }

    #[test]
    fn a_map_without_a_fourth_layer_has_no_shadows() {
        let map = map_with(3, 1);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.describe(&frame).len(), 1);
    }

    #[test]
    fn the_autotiles_step_with_the_frames() {
        let mut map = Table::new(21, 18, 3);
        map.set(0x0800, 0, 0, 0);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        let before = tilemap.describe(&frame)[0].quad.src[0];
        for _ in 0..ANIMATION_STEP {
            tilemap.update();
        }
        let after = tilemap.describe(&frame)[0].quad.src[0];
        assert_eq!(after - before, 2.0 * 32.0, "one step right");
    }

    #[test]
    fn flashing_tiles_are_added_at_half_opacity() {
        let map = map_with(3, 1);
        let mut flash = Table::new(21, 18, 1);
        flash.set(0x0F00, 3, 4, 0);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, Some(&flash));
        tilemap.prepare(&frame, 4096);
        let items = tilemap.describe(&frame);
        assert_eq!(items.len(), 2);
        let flash = items[1].quad;
        assert_eq!(flash.blend, quad::blend::ADDITION);
        assert_eq!(flash.dst, [96.0, 128.0, 32.0, 32.0]);
        assert!((flash.tint[0] - 0x78 as f32 / 255.0 / 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_nine_images_are_references_with_the_bitmap_rule() {
        let mut tilemap = TilemapVx::default();
        assert!(is_bitmap_ref(refs::VX_BITMAP_0));
        assert!(is_bitmap_ref(refs::VX_BITMAP_8));
        assert!(!is_bitmap_ref(refs::MAP_DATA));
        assert!(!is_bitmap_ref(refs::TILESET));

        tilemap.set_bitmap(refs::VX_BITMAP_0, 0x1000, true);
        assert_eq!(tilemap.reference(refs::VX_BITMAP_0), 0x1000);
        // A bitmap the host cannot draw is no bitmap at all.
        tilemap.set_bitmap(refs::VX_BITMAP_1, 0x2000, false);
        assert_eq!(tilemap.reference(refs::VX_BITMAP_1), 0);
        // Each of the nine has its own slot, and the tables are not images.
        tilemap.set_bitmap(refs::VX_BITMAP_8, 0x3000, true);
        assert_eq!(tilemap.reference(refs::VX_BITMAP_8), 0x3000);
        assert_eq!(tilemap.reference(refs::VX_BITMAP_7), 0);
        tilemap.set_bitmap(refs::MAP_DATA, 0x4000, true);
        assert_eq!(tilemap.reference(refs::MAP_DATA), 0);
    }

    #[test]
    fn a_replaced_image_rebuilds_the_atlas_and_nothing_else_does() {
        let map = map_with(3, 1);
        let mut tilemap = TilemapVx::default();
        let frame = frame(&map, None, None);
        // The first prepare builds the atlas ...
        assert!(
            tilemap
                .prepare(&frame, 4096)
                .iter()
                .any(|op| matches!(op, AtlasOp::Create { .. })),
            "the atlas is created"
        );
        // ... and an unchanged frame asks for nothing.
        assert!(tilemap.prepare(&frame, 4096).is_empty());

        let mut slots = [BitmapSlot::default(); BITMAPS];
        slots[BM_B] = BitmapSlot {
            handle: 0x4000,
            changes: 0,
        };
        tilemap.observe_bitmaps(&slots);
        assert!(
            tilemap
                .prepare(&frame, 4096)
                .iter()
                .any(|op| matches!(op, AtlasOp::Create { .. })),
            "a bitmap was replaced, so the atlas is built again"
        );
    }

    #[test]
    fn a_written_map_is_noticed_through_the_tables_revision() {
        let mut map = map_with(3, 1);
        let mut tilemap = TilemapVx::default();
        let mut frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.describe(&frame).len(), 1);

        map.set(1, 5, 4, 0);
        frame.map_data = &map as *const Table as *const c_void;
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.describe(&frame).len(), 2, "the new tile is drawn");
    }

    #[test]
    fn the_atlas_is_the_objects_own_texture() {
        let mut tilemap = TilemapVx::default();
        assert_eq!(tilemap.target(), 0, "nothing handed out yet");
        tilemap.set_target(9);
        assert_eq!(tilemap.target(), 9);
    }

    #[test]
    fn the_viewport_is_the_screen_plus_a_row_and_a_column() {
        let map = Table::new(64, 64, 3);
        let mut tilemap = TilemapVx::default();
        let mut frame = frame(&map, None, None);
        tilemap.prepare(&frame, 4096);
        // 640x480 for a map 64 tiles wide: 20 columns + 1, 15 rows + 2, one
        // row up.
        assert_eq!(tilemap.viewport, [0, -1, 21, 17]);
        assert_eq!(tilemap.disp, [0, -32]);

        frame.scene_origin = [8, 40];
        tilemap.set(Prop::Ox, 40.0);
        tilemap.prepare(&frame, 4096);
        assert_eq!(tilemap.viewport[0], 1, "one tile in");
        assert_eq!(tilemap.disp[0], -16, "48 % 32");
    }
}
