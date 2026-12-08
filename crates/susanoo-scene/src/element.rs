//! The base of every scene element: mkxp-z's `SceneElement` state, which the
//! engine's facades (`display/*.h`) used to keep as plain fields.
//!
//! One [`Element`] per `SceneElement` holds its z, its visibility, the y that
//! orders equal z in RGSS2 and later, the creation stamp that breaks every
//! remaining tie, the engine object (`owner`) that owns it, the scene it is
//! registered in, and — a second link — the scene whose RGSS1 child list holds
//! it. It is separate from the drawing object (`object::Object`): a tilemap has
//! one drawing object and several elements, one per z layer, so the base cannot
//! be a field of the object.
//!
//! **An owner is a facade or a host object.** Every list the engine walks hands
//! entries back with an [`Entry`]: a scene's members, a frame's plan, a
//! viewport's children and the live disposables. For an element the C++
//! `SceneElement` facade made, the owner is that facade's subobject and the
//! engine calls its own virtual `draw`/`onGeometryChange`/`dispose` ( [`FACADE`]).
//! For one a Rust class made (a `Plane` whose typed data is Rust's), the owner is
//! the host's record and the engine asks the host to draw, re-geometry or
//! dispose it ([`HOST`]). The two may be mixed in one list, which is what lets
//! the classes move one at a time.

use crate::scene::Item;

/// `MKXPZ_SCENE_ENTRY_FACADE`: the owner is a C++ facade's `SceneElement` (or
/// `Disposable`) subobject, handed back and never dereferenced here.
pub const FACADE: i32 = 0;
/// `MKXPZ_SCENE_ENTRY_HOST`: the owner is a Rust-owned element's record (the
/// host's handle); the engine reaches it through the host's own calls.
pub const HOST: i32 = 1;
/// `MKXPZ_SCENE_ENTRY_DRAWABLE`: in a frame's plan, a [`HOST`] entry whose
/// frame may be drawn — the element is visible (the plan holds only visible
/// ones) and so is the scene's own element (a viewport). The engine submits
/// what the host describes; a facade's own `draw` decides for itself.
pub const DRAWABLE: i32 = 1;

/// `MKXPZ_SCENE_ENTRY_PART_SHIFT`: in a frame's plan, a [`HOST`] entry's flags
/// carry *which piece* of the object's frame that entry draws, from this bit up
/// (bit 0 is [`DRAWABLE`]). A window is drawn in two pieces — its base at z and
/// its controls at z + 2 — and a tilemap in one per layer (its ground and every
/// z-layer), so each is several elements of one host record and the entry says
/// which one the engine is looking at. Every entry of a one-element object
/// carries part 0, i.e. flags [`DRAWABLE`] or 0, exactly as before.
pub const PART_SHIFT: i32 = 1;

/// The base of a window's frame: background, frame and (translucent) target.
pub const PART_BASE: i32 = 0;
/// The controls of a window's frame: cursor, arrows, pause, contents.
pub const PART_CONTROLS: i32 = 1;

/// How many z-layer slots an RGSS1 tilemap has (`Z_LAYERS_MAX`, the engine's
/// `zlayersMax`): one element each, as the C++ `TilemapPrivate` made.
pub const LAYER_SLOTS: i32 = 21;

/// The first z-layer slot of a tilemap's frame: part 0 is the ground (with the
/// flashing tiles), part `PART_LAYERS + slot` is z-layer `slot`. A VX tilemap
/// has one such part — the tiles drawn over the player. A tilemap is one host
/// record with one element per layer, exactly as a window is one record with a
/// base and its controls: the plan entry's part says which layer it draws.
pub const PART_LAYERS: i32 = 1;

/// One entry of a list the engine walks: a scene's members, a frame's plan, a
/// viewport's RGSS1 children or the live disposables. `owner` is the C++
/// facade's subobject for [`FACADE`] and the host's record for [`HOST`];
/// `flags` is [`DRAWABLE`] in a plan and 0 elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Entry {
    pub owner: usize,
    pub kind: i32,
    pub flags: i32,
}

/// `MKXPZ_ELEMENT_*`: the properties [`Element::set`] and [`Element::get`]
/// accept.
pub const Z: i32 = 0;
/// `MKXPZ_ELEMENT_VISIBLE`: nonzero is visible.
pub const VISIBLE: i32 = 1;
/// `MKXPZ_ELEMENT_SPRITE_Y`: the y RGSS2+ orders equal z by.
pub const SPRITE_Y: i32 = 2;

/// The state of one scene element.
///
/// Not `Copy` or `Clone`: a record is an identity, and the scene it is
/// registered in holds its address.
#[derive(Debug)]
pub struct Element {
    z: i32,
    visible: bool,
    sprite_y: i32,
    stamp: u32,
    /// The engine object that owns this element (an opaque pointer the scene
    /// hands back to the engine in draw order).
    owner: usize,
    /// How the engine reaches `owner`: [`FACADE`] or [`HOST`].
    kind: i32,
    /// Which piece of the owner's frame this element draws: [`PART_BASE`] for
    /// every facade and every one-element host object, [`PART_CONTROLS`] for a
    /// window's second element.
    part: i32,
    /// The scene this element is a member of: the address of its
    /// [`Scene`](crate::scene::Scene) record, 0 when it is in none. The other
    /// half of the link is the scene's member list; [`crate::scene::register`]
    /// and [`crate::scene::detach`] write and clear both together, so a
    /// destroyed scene is never named again and a destroyed element never left
    /// in a list.
    scene: usize,
    /// The scene whose RGSS1 *child* list holds this element, 0 when it is in
    /// none. A viewport's cascade disposes those children, and joining is not
    /// membership, so this is a second link with its own other half;
    /// [`crate::scene::join_child`] and [`crate::scene::leave_child`] write and
    /// clear both.
    child_of: usize,
}

impl Element {
    /// A visible element at `z` with the given sprite y and creation stamp,
    /// in no scene yet.
    pub fn new(owner: usize, stamp: u32, z: i32, sprite_y: i32) -> Self {
        Self {
            z,
            visible: true,
            sprite_y,
            stamp,
            owner,
            kind: FACADE,
            part: PART_BASE,
            scene: 0,
            child_of: 0,
        }
    }

    /// A visible element of a Rust-owned class: `owner` is the host's record,
    /// which the host's calls know how to draw and dispose (`MKXPZ_SCENE_ENTRY_HOST`).
    pub fn hosted(owner: usize, stamp: u32, z: i32, sprite_y: i32) -> Self {
        Self {
            kind: HOST,
            ..Self::new(owner, stamp, z, sprite_y)
        }
    }

    /// A second element of a Rust-owned object, drawing `part` of its frame: a
    /// window's controls at z + 2 are [`PART_CONTROLS`]. The two elements share
    /// the owner (the host's record) and differ in z, stamp and part.
    pub fn hosted_part(owner: usize, stamp: u32, z: i32, sprite_y: i32, part: i32) -> Self {
        Self {
            part,
            ..Self::hosted(owner, stamp, z, sprite_y)
        }
    }

    /// Which piece of the owner's frame this element draws ([`PART_BASE`] or
    /// [`PART_CONTROLS`]): what a plan entry carries from [`PART_SHIFT`] up.
    pub fn part(&self) -> i32 {
        self.part
    }

    /// How the engine reaches the owner ([`FACADE`] or [`HOST`]).
    pub fn kind(&self) -> i32 {
        self.kind
    }

    /// The scene record this element is registered in, or 0 when it is in
    /// none.
    pub fn scene(&self) -> usize {
        self.scene
    }

    /// Names `scene` as this element's scene. [`crate::scene::register`] is the
    /// only caller, right after it appended the element to the scene's list:
    /// the record and the member list are one link, so neither side is written
    /// alone.
    pub fn link(&mut self, scene: usize) {
        self.scene = scene;
    }

    /// Forgets the scene. [`crate::scene::detach`] is the only caller, right
    /// after it removed the element from the scene's list.
    pub fn unlink(&mut self) {
        self.scene = 0;
    }

    /// The scene record whose child list holds this element, or 0 when it is
    /// in none.
    pub fn child_of(&self) -> usize {
        self.child_of
    }

    /// Names `scene` as the scene whose child list holds this element.
    /// [`crate::scene::join_child`] is the only caller, right after it appended
    /// the element to that list.
    pub fn link_child(&mut self, scene: usize) {
        self.child_of = scene;
    }

    /// Forgets the child list. [`crate::scene::leave_child`] and
    /// [`crate::scene::detach_children`] are the only callers, right after they
    /// removed the element from it.
    pub fn unlink_child(&mut self) {
        self.child_of = 0;
    }

    /// The opaque owner the element was created with.
    pub fn owner(&self) -> usize {
        self.owner
    }

    /// The creation stamp (unique per element, increasing with creation).
    pub fn stamp(&self) -> u32 {
        self.stamp
    }

    /// Names the owner after the record was allocated: a hosted element's
    /// owner is the address of the record that holds it, which only exists
    /// once the box is in place.
    pub fn set_owner(&mut self, owner: usize) {
        self.owner = owner;
    }

    /// Whether the element is visible to a frame (`isVisible`).
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Sets property `prop` (unknown ids are ignored). A visibility is any
    /// nonzero value.
    pub fn set(&mut self, prop: i32, value: f64) {
        match prop {
            Z => self.z = value as i32,
            VISIBLE => self.visible = value != 0.0,
            SPRITE_Y => self.sprite_y = value as i32,
            _ => {}
        }
    }

    /// Reads property `prop` (0 for unknown ids).
    pub fn get(&self, prop: i32) -> f64 {
        match prop {
            Z => f64::from(self.z),
            VISIBLE => f64::from(u8::from(self.visible)),
            SPRITE_Y => f64::from(self.sprite_y),
            _ => 0.0,
        }
    }

    /// The element as the scene orders it.
    pub fn item(&self) -> Item {
        Item {
            z: self.z,
            sprite_y: self.sprite_y,
            stamp: self.stamp,
            visible: self.visible,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_element_is_visible_at_its_z_and_sprite_y() {
        let e = Element::new(0xabc, 7, 3, -4);
        assert_eq!(e.get(Z), 3.0);
        assert_eq!(e.get(VISIBLE), 1.0);
        assert_eq!(e.get(SPRITE_Y), -4.0);
        assert_eq!(e.owner(), 0xabc);
        assert_eq!(e.stamp(), 7);
        assert_eq!(
            e.item(),
            Item {
                z: 3,
                sprite_y: -4,
                stamp: 7,
                visible: true
            }
        );
    }

    #[test]
    fn z_and_sprite_y_are_stored_as_ints() {
        let mut e = Element::new(0, 0, 0, 0);
        e.set(Z, 2.9);
        e.set(SPRITE_Y, -7.5);
        assert_eq!(e.get(Z), 2.0);
        assert_eq!(e.get(SPRITE_Y), -7.0);
    }

    #[test]
    fn visibility_is_any_nonzero_value() {
        let mut e = Element::new(0, 0, 0, 0);
        e.set(VISIBLE, 0.0);
        assert_eq!(e.get(VISIBLE), 0.0);
        assert!(!e.item().visible);
        e.set(VISIBLE, 5.0);
        assert_eq!(e.get(VISIBLE), 1.0);
        assert!(e.item().visible);
    }

    #[test]
    fn unknown_properties_are_ignored_and_read_as_zero() {
        let mut e = Element::new(0, 0, 4, 0);
        e.set(99, 1.0);
        assert_eq!(e.get(99), 0.0);
        assert_eq!(e.get(Z), 4.0);
    }

    #[test]
    fn a_hidden_element_leaves_the_draw_order_and_comes_back_on_show() {
        use crate::scene::Members;
        let mut members = Members::default();
        let mut a = Element::new(1, 0, 5, 0);
        let b = Element::new(2, 1, 3, 0);
        let items = |key: usize| if key == 1 { a.item() } else { b.item() };
        members.insert(1);
        members.insert(2);
        assert_eq!(members.drawing_order(1, items), vec![2, 1]);
        a.set(VISIBLE, 0.0);
        let items = |key: usize| if key == 1 { a.item() } else { b.item() };
        assert_eq!(members.drawing_order(1, items), vec![2]);
        a.set(VISIBLE, 1.0);
        let items = |key: usize| if key == 1 { a.item() } else { b.item() };
        assert_eq!(members.drawing_order(1, items), vec![2, 1]);
    }

    #[test]
    fn a_facades_owner_is_a_facade_and_a_hosted_elements_is_the_hosts() {
        assert_eq!(Element::new(1, 0, 0, 0).kind(), FACADE);
        let mut e = Element::hosted(2, 0, 0, 0);
        assert_eq!(e.kind(), HOST);
        assert_eq!(e.owner(), 2);
        e.set_owner(3);
        assert_eq!(e.owner(), 3);
        assert!(e.is_visible());
        e.set(VISIBLE, 0.0);
        assert!(!e.is_visible());
    }

    /// A window's base and controls are two elements of one owner: they differ
    /// in z, stamp and part, and the plan says which piece each draws.
    #[test]
    fn a_second_element_names_the_piece_of_the_frame_it_draws() {
        let base = Element::hosted(9, 1, 5, 0);
        let controls = Element::hosted_part(9, 2, 7, 0, PART_CONTROLS);
        assert_eq!(base.part(), PART_BASE);
        assert_eq!(controls.part(), PART_CONTROLS);
        assert_eq!(controls.owner(), base.owner());
        assert_eq!(controls.kind(), HOST);
        assert_eq!(controls.get(Z), 7.0);
        assert_eq!(controls.stamp(), 2);
        // A facade is part 0 too: the flag changed nothing for them.
        assert_eq!(Element::new(1, 0, 0, 0).part(), PART_BASE);
    }

    #[test]
    fn a_new_z_is_read_back_and_orders_the_element() {
        let mut e = Element::new(0, 0, 0, 0);
        e.set(Z, 4999.0);
        assert_eq!(e.get(Z), 4999.0);
        assert_eq!(e.item().z, 4999);
    }
}
