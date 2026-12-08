//! The scene objects behind one handle type, for the engine's facades
//! (`MkxpzHostScene` in susanoo-host.h): each facade knows its kind and the
//! frame struct that kind's `describe` reads.

use crate::item::Item;
use crate::refs::{self, Resolved};
use crate::scene::Geometry;
use crate::tilemap::{self, AtlasOp};
use crate::tilemap_vx;
use crate::viewport;
use crate::{flashable, plane, sprite, window, window_vx};

/// `MKXPZ_SCENE_*`: what a handle is.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sprite = 0,
    Plane = 1,
    Window = 2,
    WindowVx = 3,
    Tilemap = 4,
    TilemapVx = 5,
    Viewport = 6,
}

impl Kind {
    pub fn from_raw(id: i32) -> Option<Self> {
        match id {
            0 => Some(Kind::Sprite),
            1 => Some(Kind::Plane),
            2 => Some(Kind::Window),
            3 => Some(Kind::WindowVx),
            4 => Some(Kind::Tilemap),
            5 => Some(Kind::TilemapVx),
            6 => Some(Kind::Viewport),
            _ => None,
        }
    }
}

/// What the object is.
#[derive(Debug, Clone)]
enum Body {
    Sprite(sprite::Sprite),
    Plane(plane::Plane),
    Window(window::Window),
    WindowVx(window_vx::WindowVx),
    Tilemap(Box<tilemap::Tilemap>),
    TilemapVx(tilemap_vx::TilemapVx),
    Viewport(viewport::Viewport),
}

/// `MKXPZ_SPRITE_SORT_Y`: a read-only property no sprite field owns.
pub const SPRITE_SORT_Y: i32 = 24;

/// `MKXPZ_SCENE_GEOMETRY_BASE`: the six properties of an element's
/// `Scene::Geometry` (rect x, y, w, h, then origin x, y), shared by every kind
/// that draws in a scene.
pub const SCENE_GEOMETRY_BASE: i32 = 100;

/// One scene object and the items it last described.
#[derive(Debug, Clone)]
pub struct Object {
    /// The RGSS version the game runs; it decides whether a sprite's y orders
    /// equal z (see [`Sprite::sort_y`](crate::sprite::Sprite::sort_y)).
    pub rgss_version: i32,
    body: Body,
    items: Vec<Item>,
}

impl Object {
    pub fn new(kind: Kind) -> Self {
        let body = match kind {
            Kind::Sprite => Body::Sprite(sprite::Sprite::default()),
            Kind::Plane => Body::Plane(plane::Plane::default()),
            Kind::Window => Body::Window(window::Window::default()),
            Kind::WindowVx => Body::WindowVx(window_vx::WindowVx::default()),
            Kind::Tilemap => Body::Tilemap(Box::default()),
            Kind::TilemapVx => Body::TilemapVx(tilemap_vx::TilemapVx::default()),
            Kind::Viewport => Body::Viewport(viewport::Viewport::default()),
        };
        Self {
            rgss_version: 1,
            body,
            items: Vec::new(),
        }
    }

    /// What the object is.
    pub fn kind(&self) -> Kind {
        match &self.body {
            Body::Sprite(_) => Kind::Sprite,
            Body::Plane(_) => Kind::Plane,
            Body::Window(_) => Kind::Window,
            Body::WindowVx(_) => Kind::WindowVx,
            Body::Tilemap(_) => Kind::Tilemap,
            Body::TilemapVx(_) => Kind::TilemapVx,
            Body::Viewport(_) => Kind::Viewport,
        }
    }

    /// The geometry of the kinds that draw in a scene; none for the others.
    fn geometry_mut(&mut self) -> Option<&mut Geometry> {
        match &mut self.body {
            Body::Sprite(s) => Some(&mut s.geometry),
            Body::Plane(p) => Some(&mut p.geometry),
            Body::Window(w) => Some(&mut w.geometry),
            Body::WindowVx(w) => Some(&mut w.geometry),
            Body::Viewport(v) => Some(&mut v.geometry),
            Body::Tilemap(t) => Some(&mut t.geometry),
            Body::TilemapVx(t) => Some(&mut t.geometry),
        }
    }

    /// The geometry the engine last gave this object (the rectangle of the
    /// scene it sits in, and that scene's origin); all zero for the kinds that
    /// are not laid out in a scene.
    ///
    /// A viewport's own frame needs it: its effects are drawn only where its
    /// rectangle meets the scene it sits in.
    pub fn geometry(&self) -> Geometry {
        match &self.body {
            Body::Sprite(s) => s.geometry,
            Body::Plane(p) => p.geometry,
            Body::Window(w) => w.geometry,
            Body::WindowVx(w) => w.geometry,
            Body::Viewport(v) => v.geometry,
            Body::Tilemap(t) => t.geometry,
            Body::TilemapVx(t) => t.geometry,
        }
    }

    /// Sets property `prop` of this kind (unknown ids are ignored).
    pub fn set(&mut self, prop: i32, value: f64) {
        let geometry_index = prop.checked_sub(SCENE_GEOMETRY_BASE);
        if let Some(index) = geometry_index.filter(|i| (0..6).contains(i)) {
            if let Some(geometry) = self.geometry_mut() {
                geometry.set(index as usize, value);
            }
            return;
        }
        match &mut self.body {
            Body::Sprite(s) => {
                if let Some(p) = sprite::Prop::from_raw(prop) {
                    s.set(p, value)
                }
            }
            Body::Plane(p) => {
                if let Some(prop) = plane::Prop::from_raw(prop) {
                    p.set(prop, value)
                }
            }
            Body::Window(w) => {
                if let Some(p) = window::Prop::from_raw(prop) {
                    w.set(p, value)
                }
            }
            Body::WindowVx(w) => {
                if let Some(p) = window_vx::Prop::from_raw(prop) {
                    w.set(p, value)
                }
            }
            Body::Tilemap(t) => {
                if let Some(p) = tilemap::Prop::from_raw(prop) {
                    t.set(p, value)
                }
            }
            Body::TilemapVx(t) => {
                if let Some(p) = tilemap_vx::Prop::from_raw(prop) {
                    t.set(p, value)
                }
            }
            Body::Viewport(_) => {}
        }
    }

    /// The object `which` names — the bitmap, the pattern, the source
    /// rectangle, the colour, the tone (see [`crate::refs`]) — as the engine's
    /// address, or 0 for none.
    ///
    /// A kind that keeps its references in C++ still answers 0 for all of
    /// them; Sprite, Plane, Window, WindowVx, Viewport and both tilemaps keep
    /// theirs here.
    pub fn reference(&self, which: i32) -> usize {
        match &self.body {
            Body::Sprite(s) => s.reference(which),
            Body::Plane(p) => p.reference(which),
            Body::Window(w) => w.reference(which),
            Body::WindowVx(w) => w.reference(which),
            Body::Viewport(v) => v.reference(which),
            Body::Tilemap(t) => t.reference(which),
            Body::TilemapVx(t) => t.reference(which),
        }
    }

    /// Names the object `which` is (`pattern=`, `src_rect=`, `color=`, `tone=`,
    /// `rect=`, a tilemap's tables, and the objects the engine makes for its
    /// own elements). The bitmaps have a rule of their own:
    /// [`Object::set_bitmap`].
    pub fn set_reference(&mut self, which: i32, handle: usize) {
        match &mut self.body {
            Body::Sprite(s) => s.set_reference(which, handle),
            Body::Plane(p) => p.set_reference(which, handle),
            Body::Window(w) => w.set_reference(which, handle),
            Body::WindowVx(w) => w.set_reference(which, handle),
            Body::Viewport(v) => v.set_reference(which, handle),
            Body::Tilemap(t) => t.set_reference(which, handle),
            Body::TilemapVx(t) => t.set_reference(which, handle),
        }
    }

    /// `bitmap=`, the rule every bitmap-valued property shares: the same
    /// bitmap is no change, a bitmap that is NULL or disposed clears the
    /// element (the C++'s `nullOrDisposed`). `which` is the reference the
    /// property binds — `Sprite#bitmap`, `Window#windowskin`,
    /// `Window#contents` — because a window keeps two of them.
    ///
    /// `size` is the bitmap's size when the caller found it drawable. The answer
    /// is the rectangle a sprite's `src_rect` has to take, which the caller
    /// copies into the object the sprite holds; the other kinds take none.
    pub fn set_bitmap(
        &mut self,
        which: i32,
        given: usize,
        alive: bool,
        size: Option<[i32; 2]>,
    ) -> Option<[i32; 2]> {
        match &mut self.body {
            Body::Sprite(s) if which == refs::BITMAP => s.set_bitmap(given, size.filter(|_| alive)),
            Body::Plane(p) if which == refs::BITMAP => {
                p.set_bitmap(given, alive);
                None
            }
            Body::Window(w) => {
                w.set_bitmap(which, given, alive);
                None
            }
            Body::WindowVx(w) => {
                w.set_bitmap(which, given, alive);
                None
            }
            Body::Tilemap(t) => {
                t.set_bitmap(which, given, alive);
                None
            }
            Body::TilemapVx(t) => {
                t.set_bitmap(which, given, alive);
                None
            }
            _ => None,
        }
    }

    /// The source rectangle a sprite holds, for `Sprite#width` and `#height`;
    /// 0 for the kinds that have none.
    pub fn src_rect(&self) -> usize {
        match &self.body {
            Body::Sprite(s) => s.src_rect(),
            _ => 0,
        }
    }

    /// The y the scene orders this object's equal z by, when it is a sprite.
    pub fn sort_y(&self) -> f64 {
        match &self.body {
            Body::Sprite(s) => f64::from(s.sort_y(self.rgss_version)),
            _ => 0.0,
        }
    }

    /// Reads property `prop` (0 for unknown ids).
    pub fn get(&self, prop: i32) -> f64 {
        if prop == SPRITE_SORT_Y {
            return self.sort_y();
        }
        match &self.body {
            Body::Sprite(s) => sprite::Prop::from_raw(prop).map_or(0.0, |p| s.get(p)),
            Body::Plane(p) => plane::Prop::from_raw(prop).map_or(0.0, |prop| p.get(prop)),
            Body::Window(w) => window::Prop::from_raw(prop).map_or(0.0, |p| w.get(p)),
            Body::WindowVx(w) => window_vx::Prop::from_raw(prop).map_or(0.0, |p| w.get(p)),
            Body::Tilemap(t) => tilemap::Prop::from_raw(prop).map_or(0.0, |p| t.get(p)),
            Body::TilemapVx(t) => tilemap_vx::Prop::from_raw(prop).map_or(0.0, |p| t.get(p)),
            Body::Viewport(_) => 0.0,
        }
    }

    /// The per-frame update (`Sprite#update`, `Window#update`).
    pub fn update(&mut self) {
        match &mut self.body {
            Body::Sprite(s) => s.update(),
            Body::Window(w) => w.update(),
            Body::WindowVx(w) => w.update(),
            Body::Tilemap(t) => t.update(),
            Body::TilemapVx(t) => t.update(),
            Body::Viewport(_) | Body::Plane(_) => {}
        }
    }

    /// Prepares a tilemap from the frame the host gathered from the objects it
    /// points at, and returns what the renderer has to do to its textures.
    /// Other kinds have no atlas and answer none.
    pub fn tilemap_prepare(&mut self, frame: &tilemap::Frame, max_texture: i32) -> Vec<AtlasOp> {
        match &mut self.body {
            Body::Tilemap(t) => t.prepare(frame, max_texture),
            _ => Vec::new(),
        }
    }

    /// Prepares a VX Tilemap from the frame the host gathered from the objects
    /// it points at, and returns what the renderer has to do to the atlas.
    /// Other kinds have no atlas and answer none.
    pub fn tilemap_vx_prepare(
        &mut self,
        frame: &tilemap_vx::Frame,
        max_texture: i32,
    ) -> Vec<AtlasOp> {
        match &mut self.body {
            Body::TilemapVx(t) => t.prepare(frame, max_texture),
            _ => Vec::new(),
        }
    }

    /// Records the bitmaps a Tilemap draws from (`slots`: their addresses and
    /// pixel change counters) so its next `prepare` rebuilds the atlas when one
    /// changed. Other kinds have no bitmap slots.
    pub fn tilemap_observe(&mut self, slots: &[tilemap::BitmapSlot; tilemap::BITMAP_SLOTS]) {
        if let Body::Tilemap(t) = &mut self.body {
            t.observe_bitmaps(slots);
        }
    }

    /// The same for a VX Tilemap and its nine images.
    pub fn tilemap_vx_observe(&mut self, slots: &[tilemap::BitmapSlot; tilemap_vx::BITMAPS]) {
        if let Body::TilemapVx(t) = &mut self.body {
            t.observe_bitmaps(slots);
        }
    }

    /// A Tilemap's own frame for one layer, described from what the host
    /// resolved of its tileset, autotiles and tables (`frame`). Other kinds have
    /// no tilemap frame and answer none.
    pub fn tilemap_items(&mut self, frame: &tilemap::Frame) -> &[Item] {
        self.items.clear();
        if let Body::Tilemap(t) = &mut self.body {
            let items = t.describe(frame);
            self.items.extend_from_slice(items);
        }
        &self.items
    }

    /// The same for a VX Tilemap: `frame` is the layer it draws, resolved by
    /// the host from the nine images and the three tables.
    pub fn tilemap_vx_items(&mut self, frame: &tilemap_vx::Frame) -> &[Item] {
        self.items.clear();
        if let Body::TilemapVx(t) = &mut self.body {
            let items = t.describe(frame);
            self.items.extend_from_slice(items);
        }
        &self.items
    }

    /// A tilemap's layers that have quads, three ints each - (index, quad
    /// count, z) - written to `out`, and how many there are in total. Other
    /// kinds have none.
    pub fn layers(&self, out: &mut [i32]) -> i32 {
        match &self.body {
            Body::Tilemap(t) => t.layers(out),
            _ => 0,
        }
    }

    /// The items for this frame: the kinds whose frame the engine marshals
    /// itself (Sprite and Plane, whose `ownItems` the engine asks for instead).
    /// A tilemap gathers its own frame, so it has none here.
    ///
    /// # Safety
    /// `frame` points to this kind's frame struct (`MkxpzSpriteFrame`,
    /// `MkxpzPlaneFrame`).
    pub unsafe fn describe(&mut self, frame: *const std::ffi::c_void) -> &[Item] {
        self.items.clear();
        match &mut self.body {
            Body::Sprite(s) => {
                // SAFETY: as documented.
                let quads = s.describe(unsafe { &*frame.cast::<sprite::Frame>() });
                self.items.extend(quads.iter().map(|q| Item::quad(*q)));
            }
            Body::Plane(p) => {
                // SAFETY: as documented.
                let quads = p.describe(unsafe { &*frame.cast::<plane::Frame>() });
                self.items.extend(quads.iter().map(|q| Item::quad(*q)));
            }
            // A viewport's frame is not a `describe`: it is
            // [`Object::viewport_items`], which the engine asks for around its
            // children, and nothing else describes one. A window's is
            // [`Object::window_items`], which takes the face the host resolved
            // and the part being drawn. A tilemap's is
            // [`Object::tilemap_items`]/[`Object::tilemap_vx_items`].
            Body::Tilemap(_)
            | Body::TilemapVx(_)
            | Body::Viewport(_)
            | Body::Window(_)
            | Body::WindowVx(_) => {}
        }
        &self.items
    }

    /// The items of the object's own frame: Sprite's and Plane's, whose frames
    /// the engine used to gather in C++ from the fields of its own classes.
    ///
    /// `resolved` is what the host made of the objects the element points at
    /// (its bitmap, its source rectangle, its colour and tone), and `flash` what
    /// its flash currently adds. A frame with nothing to draw — no bitmap, a
    /// disposed or mega one, an element the host did not resolve anything for
    /// because it or its viewport is hidden — describes no items, which is where
    /// the C++ returned before it filled the frame. Other kinds have no frame of
    /// their own and answer none.
    pub fn own_items(&mut self, resolved: &Resolved, flash: flashable::Face) -> &[Item] {
        self.items.clear();
        let Some(bitmap) = resolved.bitmap else {
            return &self.items;
        };
        match &mut self.body {
            Body::Sprite(s) => {
                let frame = sprite::Frame {
                    texture: bitmap.texture,
                    bitmap_size: bitmap.size,
                    src_rect: resolved.src_rect,
                    color: resolved.color,
                    tone: resolved.tone,
                    flashing: i32::from(flash.flashing),
                    flash: flash.color,
                    flash_hides: i32::from(flash.hides),
                    has_pattern: i32::from(resolved.pattern),
                    smooth_up: resolved.smooth[0],
                    smooth_down: resolved.smooth[1],
                };
                let quads = s.describe(&frame);
                self.items
                    .extend(quads.iter().map(|quad| Item::quad(*quad)));
            }
            Body::Plane(p) => {
                let frame = plane::Frame {
                    texture: bitmap.texture,
                    bitmap_size: bitmap.size,
                    color: resolved.color,
                    tone: resolved.tone,
                };
                let quads = p.describe(&frame);
                self.items
                    .extend(quads.iter().map(|quad| Item::quad(*quad)));
            }
            _ => {}
        }
        &self.items
    }

    /// The items of a window's own frame: `part` 0 is the base (at z) and 1 the
    /// controls (at z + 2), the two elements RGSS1's windows draw as; RGSS2/3's
    /// windows draw everything in part 0. `face` is what the host made of the
    /// objects the window points at (its skin, its contents, its cursor
    /// rectangle and its tone). Other kinds have no window frame and answer
    /// none.
    pub fn window_items(&mut self, part: i32, face: &window::Face) -> &[Item] {
        self.items.clear();
        match &mut self.body {
            Body::Window(w) => {
                let items = w.describe(face, part);
                self.items.extend_from_slice(items);
            }
            Body::WindowVx(w) => {
                let items = w.describe(face);
                self.items.extend_from_slice(items);
            }
            _ => {}
        }
        &self.items
    }

    /// The offscreen texture the object owns and the host hands out when the
    /// object is made — a window's base target or a tilemap's atlas; 0 for the
    /// kinds that own none. The host frees it with the object
    /// ([`Object::set_texture`]).
    pub fn texture(&self) -> i32 {
        match &self.body {
            Body::Window(w) => w.base_target(),
            Body::WindowVx(w) => w.base_target(),
            Body::Tilemap(t) => t.target(),
            Body::TilemapVx(t) => t.target(),
            _ => 0,
        }
    }

    /// Names the offscreen texture the object owns, for the kinds that draw
    /// through one.
    pub fn set_texture(&mut self, id: i32) {
        match &mut self.body {
            Body::Window(w) => w.set_base_target(id),
            Body::WindowVx(w) => w.set_base_target(id),
            Body::Tilemap(t) => t.set_target(id),
            Body::TilemapVx(t) => t.set_target(id),
            _ => {}
        }
    }

    /// A viewport's rectangle moves into the geometry of the scene record
    /// `scene` when it differs from it, answering true when it did: the engine
    /// then tells the members of the new geometry (`Viewport::composite`).
    ///
    /// `rect` is the rectangle the object holds (its `MKXPZ_SCENE_REF_RECT`
    /// reference), which a script may have changed in place. Other kinds have
    /// no scene of their own and answer false.
    pub fn sync_viewport_rect(&mut self, rect: [i32; 4], scene: &mut crate::scene::Scene) -> bool {
        match &mut self.body {
            Body::Viewport(v) => v.sync_rect(rect, scene),
            _ => false,
        }
    }

    /// The items of a viewport's own frame — its effects — described from what
    /// the host resolved of the objects it points at and of the scene it sits
    /// in (`frame`). Other kinds have no viewport frame and answer none.
    pub fn viewport_items(&mut self, frame: &viewport::Frame) -> &[Item] {
        self.items.clear();
        if let Body::Viewport(v) = &mut self.body {
            let items = v.describe(frame);
            self.items.extend_from_slice(items);
        }
        &self.items
    }

    /// What a viewport's frame does around its children: the clip the engine
    /// pushes and whether a hiding flash replaces them (`Viewport::composite`'s
    /// two decisions before it drew). Other kinds answer `None`.
    pub fn viewport_composition(&self, frame: &viewport::Frame) -> Option<viewport::Composition> {
        match &self.body {
            Body::Viewport(v) => Some(v.composition(frame)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refs::Bitmap;

    /// A bitmap a frame can draw: a texture and a size.
    fn face(size: [i32; 2]) -> Option<Bitmap> {
        Some(Bitmap { texture: 7, size })
    }

    /// A sprite or a plane with a bitmap, a whole-bitmap source rectangle and
    /// no effects, as a script that only sets `bitmap` has it.
    fn resolved(size: [i32; 2]) -> Resolved {
        Resolved {
            bitmap: face(size),
            src_rect: [0, 0, size[0], size[1]],
            ..Resolved::default()
        }
    }

    /// A sprite or a plane placed at x, y in a 640x480 scene (the geometry the
    /// engine's `Scene` gives an element).
    fn placed(object: &mut Object, x: f64, y: f64) {
        object.set(sprite::Prop::X as i32, x);
        object.set(sprite::Prop::Y as i32, y);
        let rect = SCENE_GEOMETRY_BASE;
        object.set(rect + 2, 640.0);
        object.set(rect + 3, 480.0);
    }

    #[test]
    fn a_sprite_with_a_bitmap_draws_it_where_it_stands() {
        let mut object = Object::new(Kind::Sprite);
        placed(&mut object, 20.0, 100.0);
        let items = object.own_items(&resolved([64, 48]), flashable::Face::default());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].quad.dst, [20.0, 100.0, 64.0, 48.0]);
        assert_eq!(items[0].quad.texture, 7);
    }

    #[test]
    fn no_bitmap_a_hidden_flash_and_a_gone_bitmap_draw_nothing() {
        let mut object = Object::new(Kind::Sprite);
        // No bitmap at all: the frame the C++ returned before it filled one.
        assert!(
            object
                .own_items(&Resolved::default(), flashable::Face::default())
                .is_empty()
        );
        // A bitmap the host could not resolve (disposed, or a mega one).
        let mut gone = resolved([8, 8]);
        gone.bitmap = None;
        assert!(
            object
                .own_items(&gone, flashable::Face::default())
                .is_empty()
        );
        // The empty flash hides the sprite while it lasts.
        let hiding = flashable::Face {
            flashing: true,
            hides: true,
            ..flashable::Face::default()
        };
        assert!(object.own_items(&resolved([8, 8]), hiding).is_empty());
    }

    #[test]
    fn a_plane_tiles_the_viewport_with_its_bitmap() {
        let mut object = Object::new(Kind::Plane);
        placed(&mut object, 0.0, 0.0);
        object.set(plane::Prop::ZoomX as i32, 2.0);
        let items = object.own_items(&resolved([64, 48]), flashable::Face::default());
        assert!(!items.is_empty());
        for item in items {
            assert_eq!(item.quad.texture, 7);
        }
    }

    #[test]
    fn the_refused_kinds_have_no_frame_of_their_own() {
        for kind in [Kind::Window, Kind::Tilemap, Kind::Viewport] {
            let mut object = Object::new(kind);
            assert!(
                object
                    .own_items(&resolved([8, 8]), flashable::Face::default())
                    .is_empty()
            );
        }
    }

    #[test]
    fn the_objects_a_sprite_points_at_are_its_own() {
        let mut object = Object::new(Kind::Sprite);
        assert_eq!(object.reference(crate::refs::BITMAP), 0);
        object.set_reference(crate::refs::SRC_RECT, 0x1234);
        object.set_reference(crate::refs::COLOR, 0x1235);
        object.set_reference(crate::refs::TONE, 0x1236);
        assert_eq!(object.src_rect(), 0x1234);
        assert_eq!(object.reference(crate::refs::COLOR), 0x1235);
        assert_eq!(object.reference(crate::refs::TONE), 0x1236);
        // The same bitmap is not a change; a drawable one takes its rectangle.
        assert_eq!(
            object.set_bitmap(crate::refs::BITMAP, 0x99, true, Some([4, 6])),
            Some([4, 6])
        );
        assert_eq!(object.reference(crate::refs::BITMAP), 0x99);
        assert_eq!(
            object.set_bitmap(crate::refs::BITMAP, 0x99, true, Some([4, 6])),
            None
        );
        // Setting the same bitmap again is not a change, even once it is
        // disposed: the sprite keeps naming it (the C++ compared the pointer).
        assert_eq!(
            object.set_bitmap(crate::refs::BITMAP, 0x99, false, None),
            None
        );
        assert_eq!(object.reference(crate::refs::BITMAP), 0x99);
        // A different bitmap the host cannot draw clears the sprite and leaves
        // the source rectangle alone.
        assert_eq!(
            object.set_bitmap(crate::refs::BITMAP, 0x9a, false, None),
            None
        );
        assert_eq!(object.reference(crate::refs::BITMAP), 0);
        // Only the bitmap reference of a sprite takes a bitmap; its source
        // rectangle, colour and tone cannot be set this way.
        assert_eq!(
            object.set_bitmap(crate::refs::SRC_RECT, 0x9b, true, Some([4, 6])),
            None
        );
        assert_eq!(object.reference(crate::refs::SRC_RECT), 0x1234);
        // A plane has no source rectangle to take from a bitmap.
        let mut plane = Object::new(Kind::Plane);
        assert_eq!(
            plane.set_bitmap(crate::refs::BITMAP, 0x99, true, Some([4, 6])),
            None
        );
        assert_eq!(plane.reference(crate::refs::BITMAP), 0x99);
        plane.set_bitmap(crate::refs::BITMAP, 0x99, false, None);
        assert_eq!(plane.reference(crate::refs::BITMAP), 0);
    }

    /* ---- a window: its two bitmaps, its cursor rectangle and its target --- */

    /// A window whose windowskin, contents, cursor rectangle and tone the host
    /// points at, as the facade's `initDynAttribs` leaves it.
    fn window(kind: Kind) -> Object {
        let mut object = Object::new(kind);
        object.set_texture(0x7001);
        object.set_reference(crate::refs::WINDOWSKIN, 0x7002);
        object.set_reference(crate::refs::CONTENTS, 0x7003);
        object.set_reference(crate::refs::CURSOR_RECT, 0x7004);
        object.set_reference(crate::refs::TONE, 0x7005);
        object
    }

    #[test]
    fn a_window_keeps_both_its_bitmaps_its_cursor_rectangle_and_its_tone() {
        for kind in [Kind::Window, Kind::WindowVx] {
            let mut object = window(kind);
            assert_eq!(object.reference(crate::refs::WINDOWSKIN), 0x7002);
            assert_eq!(object.reference(crate::refs::CONTENTS), 0x7003);
            assert_eq!(object.reference(crate::refs::CURSOR_RECT), 0x7004);
            assert_eq!(object.reference(crate::refs::TONE), 0x7005);
            // The offscreen target is the object's, and the host frees it.
            assert_eq!(object.texture(), 0x7001);

            // `windowskin=` and `contents=` have the bitmap rule: a disposed or
            // absent one clears that slot only.
            let face = crate::window::Face::default();
            assert_eq!(
                object.set_bitmap(crate::refs::WINDOWSKIN, 0x7006, false, None),
                None
            );
            assert_eq!(object.reference(crate::refs::WINDOWSKIN), 0);
            assert_eq!(object.reference(crate::refs::CONTENTS), 0x7003);
            object.set_bitmap(crate::refs::CONTENTS, 0, true, None);
            assert_eq!(object.reference(crate::refs::CONTENTS), 0);
            // A live bitmap is taken as it is, and the other references cannot
            // be set as one.
            object.set_bitmap(crate::refs::WINDOWSKIN, 0x7007, true, Some([4, 6]));
            assert_eq!(object.reference(crate::refs::WINDOWSKIN), 0x7007);
            object.set_bitmap(crate::refs::CURSOR_RECT, 0x7008, true, None);
            assert_eq!(object.reference(crate::refs::CURSOR_RECT), 0x7004);

            // A window with nothing to draw describes nothing; an empty face
            // (no skin, no contents) is what the host resolves without them.
            assert!(object.window_items(0, &face).is_empty());
            assert!(object.window_items(1, &face).is_empty());
        }
    }

    #[test]
    fn a_window_draws_its_frame_in_parts() {
        let mut object = window(Kind::Window);
        // Its geometry and size, as the engine sets them.
        object.set(crate::window::Prop::Width as i32, 64.0);
        object.set(crate::window::Prop::Height as i32, 48.0);
        let face = crate::window::Face {
            skin: 9,
            ..crate::window::Face::default()
        };
        // The base is part 0: the background and the frame.
        let base = object.window_items(0, &face).len();
        assert!(base > 0, "a skin draws a base");
        // The controls are part 1: with only a skin there are no arrows and no
        // pause, and no contents, so nothing is drawn.
        assert_eq!(object.window_items(1, &face).len(), 0);
        // With a cursor rectangle the controls draw the nine-piece cursor.
        object.set_reference(crate::refs::CURSOR_RECT, 0x7004);
        let face = crate::window::Face {
            skin: 9,
            cursor_rect: [0, 0, 64, 24],
            ..crate::window::Face::default()
        };
        assert_eq!(object.window_items(1, &face).len(), 9);
    }

    #[test]
    fn rgss3_windows_draw_everything_in_part_zero() {
        let mut object = window(Kind::WindowVx);
        object.set(crate::window::Prop::Width as i32, 64.0);
        object.set(crate::window::Prop::Height as i32, 48.0);
        let face = crate::window::Face {
            skin: 9,
            ..crate::window::Face::default()
        };
        let items = object.window_items(0, &face).len();
        assert!(items > 0, "the base and the controls are one part");
        // There is no second part here: the whole frame is one describe, so the
        // part the engine asks for (it always asks for 0) changes nothing.
        assert_eq!(object.window_items(1, &face).len(), items);
    }

    /* ---- a viewport: its own objects, its geometry, its effects -------- */

    /// A viewport whose rectangle, colour and tone the host points at, as the
    /// facade's `initDynAttribs` leaves it.
    fn viewport() -> Object {
        let mut object = Object::new(Kind::Viewport);
        object.set_reference(crate::refs::RECT, 0x4001);
        object.set_reference(crate::refs::COLOR, 0x4002);
        object.set_reference(crate::refs::TONE, 0x4003);
        object
    }

    /// The frame a viewport's effects are described from: a rectangle, the
    /// scene it sits in, and one visible effect.
    fn viewport_frame() -> viewport::Frame {
        viewport::Frame {
            rect: [10, 20, 100, 80],
            parent: [0, 0, 640, 480],
            screen: [640, 480],
            color: [255.0, 0.0, 0.0, 128.0],
            ..viewport::Frame::default()
        }
    }

    #[test]
    fn a_viewports_rectangle_colour_and_tone_are_its_own() {
        let mut object = viewport();
        assert_eq!(object.reference(crate::refs::RECT), 0x4001);
        assert_eq!(object.reference(crate::refs::COLOR), 0x4002);
        assert_eq!(object.reference(crate::refs::TONE), 0x4003);
        // A viewport has no bitmap, no pattern and no source rectangle.
        for which in [
            crate::refs::BITMAP,
            crate::refs::PATTERN,
            crate::refs::SRC_RECT,
        ] {
            assert_eq!(object.reference(which), 0);
            object.set_reference(which, 0x4004);
            assert_eq!(object.reference(which), 0);
        }
        // `viewport.rect = Rect.new(...)` copies into the rectangle it holds:
        // the reference is the same object afterwards.
        object.set_reference(crate::refs::RECT, 0x4005);
        assert_eq!(object.reference(crate::refs::RECT), 0x4005);
    }

    #[test]
    fn a_viewports_geometry_is_its_parent_scene() {
        let mut object = viewport();
        // The engine pushes the geometry of the scene it sits in
        // (`onGeometryChange`) through the properties every kind shares.
        let rect = SCENE_GEOMETRY_BASE;
        object.set(rect, 0.0);
        object.set(rect + 1, 0.0);
        object.set(rect + 2, 640.0);
        object.set(rect + 3, 480.0);
        assert_eq!(object.geometry().rect, [0, 0, 640, 480]);

        // The host reads that rectangle as the frame's `parent`: the effects
        // are drawn where it meets the viewport's own rectangle.
        let mut frame = viewport_frame();
        frame.parent = object.geometry().rect;
        assert_eq!(object.viewport_items(&frame).len(), 1);

        // A scene that moved away from the viewport draws nothing.
        object.set(rect, 400.0);
        object.set(rect + 2, 100.0);
        object.set(rect + 3, 100.0);
        assert_eq!(object.geometry().rect, [400, 0, 100, 100]);
        frame.parent = object.geometry().rect;
        assert!(object.viewport_items(&frame).is_empty());
    }

    #[test]
    fn a_viewports_rect_moves_the_scene_it_is_and_nothing_else_does() {
        use crate::scene::Scene;
        let mut object = viewport();
        let mut scene = Scene::new(0);
        scene.set_rect([10, 20, 100, 80]);
        assert!(!object.sync_viewport_rect([10, 20, 100, 80], &mut scene));
        assert!(object.sync_viewport_rect([30, 40, 50, 60], &mut scene));
        assert_eq!(scene.geometry().rect, [30, 40, 50, 60]);
        // Only a viewport has a scene of its own to move; the others ignore it.
        for kind in [Kind::Sprite, Kind::Plane, Kind::Window] {
            let mut other = Object::new(kind);
            assert!(!other.sync_viewport_rect([0, 0, 1, 1], &mut scene));
            assert_eq!(scene.geometry().rect, [30, 40, 50, 60]);
        }
    }

    #[test]
    fn only_a_viewport_has_a_frame_of_effects() {
        let mut frame = viewport_frame();
        frame.tone = [30.0, 0.0, 0.0, 255.0];
        let mut alone = viewport::Viewport::default();
        let expected = alone.describe(&frame).len();
        assert!(expected > 0, "a tone with a grey to draw");
        for kind in [Kind::Sprite, Kind::Plane, Kind::Window, Kind::WindowVx] {
            let mut object = Object::new(kind);
            assert!(object.viewport_items(&frame).is_empty());
        }
        assert_eq!(viewport().viewport_items(&frame).len(), expected);
    }
}
