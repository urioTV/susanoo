//! The scene graph: a scene's member list, its geometry, the z/y/stamp order
//! the frame is drawn in, and the lifetime of the element records.
//!
//! Elements are drawn lowest priority first: by `z`, and for RGSS2 and later
//! two sprites of equal `z` are ordered by their `y` (higher `y` is closer to
//! the player, so it is drawn later). Equal `z` and `y` fall back to the
//! creation stamp, which is unique, so the order is total.
//!
//! This is the whole scene base: which elements a scene has, in which order
//! they are notified of a geometry change, which of them a frame draws and in
//! which order, and what happens to the links when a scene or an element goes.
//! It also owns a scene's *second* list: the elements that joined it as its
//! RGSS1 children ([`join_child`]), which is what a viewport's disposal
//! cascades through and is neither the member order nor the draw order.
//! The engine's `Scene` and `SceneElement` facades (`display/scene.h`) keep no
//! state of their own; they forward to the records here and to their own
//! `draw`/`onGeometryChange` bodies. Nothing here calls C++ or Ruby, so a
//! `throw` and a Ruby `longjmp` stay in the engine's frames.

use crate::element::Element;

/// One element, as `SceneElement` describes itself to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub z: i32,
    /// `SceneElement::spriteY`; only consulted for RGSS2 and later.
    pub sprite_y: i32,
    /// `creationStamp`, unique per element and increasing with creation.
    pub stamp: u32,
    pub visible: bool,
}

/// The indexes of the visible items in drawing order.
///
/// `rgss_ver` decides whether `sprite_y` takes part: RGSS1 orders by `z` and
/// the creation stamp only. The sort is stable, and the key is total for unique
/// stamps, so the result does not depend on the input order.
pub fn order(items: &[Item], rgss_ver: i32) -> Vec<usize> {
    let mut indexes: Vec<usize> = (0..items.len()).filter(|i| items[*i].visible).collect();
    if rgss_ver >= 2 {
        indexes.sort_by_key(|i| {
            let item = items[*i];
            (item.z, item.sprite_y, item.stamp)
        });
    } else {
        indexes.sort_by_key(|i| {
            let item = items[*i];
            (item.z, 0, item.stamp)
        });
    }
    indexes
}

/// The member list of a scene: the keys of its elements (the engine's element
/// records), in the order they were inserted. The keys are opaque to this
/// module; the scene only compares and orders them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Members {
    keys: Vec<usize>,
}

impl Members {
    /// Appends `key`. Elements are inserted once, when they join the scene.
    pub fn insert(&mut self, key: usize) {
        self.keys.push(key);
    }

    /// Removes `key`; false when it was not a member.
    pub fn remove(&mut self, key: usize) -> bool {
        match self.keys.iter().position(|k| *k == key) {
            Some(index) => {
                self.keys.remove(index);
                true
            }
            None => false,
        }
    }

    /// The members in insertion order. This is also the order the engine
    /// notifies them of a geometry change in.
    pub fn keys(&self) -> &[usize] {
        &self.keys
    }

    /// The visible members in draw order (see [`order`]), given each member's
    /// item. `item_of` is called once per member, in insertion order.
    pub fn drawing_order(&self, rgss_ver: i32, item_of: impl Fn(usize) -> Item) -> Vec<usize> {
        let items: Vec<Item> = self.keys.iter().map(|k| item_of(*k)).collect();
        order(&items, rgss_ver)
            .into_iter()
            .map(|i| self.keys[i])
            .collect()
    }

    /// Empties the list and returns the keys it held, in insertion order.
    pub fn take(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.keys)
    }
}

/// A scene's record: its member list, the geometry its elements draw in, and
/// the engine facade that owns it.
///
/// This is what the engine's `Scene` class forwards every call to
/// (`MkxpzHostScene`'s scene calls, `crates/susanoo-app/src/scene_host.rs`).
/// The engine keeps no state of its own: what is a member, in which order the
/// members are notified of a geometry change, and what a frame draws and in
/// which order are decided here.
///
/// Membership is one link with two sides: this record's [`Members`] list holds
/// the element records, and each [`Element`] holds the address of the scene it
/// is in. [`register`], [`detach`] and [`Scene::take`] write both, so a scene
/// can be destroyed before its elements and an element before its scene, and
/// neither is ever left naming a record that no longer exists.
///
/// Not `Copy` or `Clone`: like an element's, its address is its identity.
#[derive(Debug)]
pub struct Scene {
    /// The engine's `Scene` facade (opaque, never dereferenced here): what
    /// [`Element::scene`] hands back to the engine.
    owner: usize,
    members: Members,
    /// The elements that joined this scene as its *children* in RGSS1
    /// (`ViewportElement::joinViewport`): a second list, in join order, which
    /// is not the member list (a window's controls element is re-inserted into
    /// its scene without leaving the child list) and not draw order (a
    /// viewport disposes its children in the order they joined, whatever their
    /// z). Disposing a viewport disposes these and only these.
    children: Vec<usize>,
    /// The element record that *is* this scene's own element, 0 when the scene
    /// is not an element (the screen). A viewport is both, and its visibility
    /// is what a [`crate::element::HOST`] member's frame depends on besides its
    /// own: the C++ `Plane::draw` read `viewport->getVisible()`. The record is
    /// the viewport's element record ([`Scene::set_element`], called once the
    /// engine has both).
    ///
    /// It is only read while the viewport is alive (a frame's plan, a geometry
    /// change). A viewport's destructor frees the element record before the
    /// scene record, and nothing in between reads this field.
    element: usize,
    geometry: Geometry,
}

impl Scene {
    /// An empty scene with zeroed geometry, owned by the engine object at
    /// `owner`.
    pub fn new(owner: usize) -> Self {
        Self {
            owner,
            members: Members::default(),
            children: Vec::new(),
            element: 0,
            geometry: Geometry::default(),
        }
    }

    /// The element record that is this scene's own element (a viewport's), or 0
    /// when the scene is not an element (the screen).
    pub fn element(&self) -> usize {
        self.element
    }

    /// Names the element record that is this scene's own element. The engine's
    /// `Viewport` calls it once it has its record and its element record; the
    /// screen never does.
    pub fn set_element(&mut self, element: usize) {
        self.element = element;
    }

    /// The opaque engine object this record belongs to.
    pub fn owner(&self) -> usize {
        self.owner
    }

    /// The geometry an element of this scene draws in.
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Sets the rectangle (`x`, `y`, `w`, `h`): where the scene sits on screen.
    pub fn set_rect(&mut self, rect: [i32; 4]) {
        self.geometry.rect = rect;
    }

    /// Sets the origin (`x`, `y`) of the scene's contents.
    pub fn set_orig(&mut self, orig: [i32; 2]) {
        self.geometry.orig = orig;
    }

    /// Sets one component of the origin — `axis` 0 is x, 1 is y — and answers
    /// whether the geometry changed. `Viewport#ox=` and `#oy=` are the callers:
    /// they notify the members only when this says the geometry moved, which is
    /// the early return the C++ had.
    pub fn set_orig_axis(&mut self, axis: i32, value: i32) -> bool {
        let slot = match axis {
            0 => &mut self.geometry.orig[0],
            1 => &mut self.geometry.orig[1],
            _ => return false,
        };
        if *slot == value {
            return false;
        }
        *slot = value;
        true
    }

    /// The members in insertion order: the order a geometry change reaches
    /// them in.
    pub fn keys(&self) -> &[usize] {
        self.members.keys()
    }

    /// The visible members in draw order (see [`order`]) — the frame's
    /// composition plan.
    pub fn drawing_order(&self, rgss_ver: i32, item_of: impl Fn(usize) -> Item) -> Vec<usize> {
        self.members.drawing_order(rgss_ver, item_of)
    }

    /// Empties the member list and returns its keys, in insertion order, for
    /// the caller to unlink (see [`detach_members`]).
    pub fn take(&mut self) -> Vec<usize> {
        self.members.take()
    }

    /// The RGSS1 children in the order they joined: the order
    /// `Viewport::afterDispose` disposes them in (see [`join_child`]).
    pub fn children(&self) -> &[usize] {
        &self.children
    }

    /// Empties the child list and returns its keys, in join order, for the
    /// caller to unlink (see [`detach_children`]).
    fn take_children(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.children)
    }
}

/// Registers `element` in `scene`: it leaves the scene it was in (which is
/// what a reparent does) and becomes the last member here.
///
/// # Safety
/// `scene` and `element` are live records, and every member of a scene is a
/// live record (an element leaves its scene before it is destroyed).
pub unsafe fn register(scene: *mut Scene, element: *mut Element) {
    if scene.is_null() || element.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { detach(element) };
    let scene = scene as usize;
    // SAFETY: as documented; `detach` has just left the element in no scene.
    let element = unsafe { &mut *element };
    // SAFETY: as documented.
    unsafe { &mut *(scene as *mut Scene) }
        .members
        .insert(element as *mut Element as usize);
    element.link(scene);
}

/// Takes `element` out of the scene it is in: the list loses it and its link
/// is cleared. Never a member twice, so this is safe to call on an element
/// that is in no scene.
///
/// # Safety
/// `element` is a live record, and the scene it names (if any) is live.
pub unsafe fn detach(element: *mut Element) {
    if element.is_null() {
        return;
    }
    let key = element as usize;
    // SAFETY: as documented.
    let element = unsafe { &mut *element };
    let scene = element.scene();
    if scene == 0 {
        return;
    }
    // SAFETY: a linked element's scene is live (as documented).
    unsafe { &mut *(scene as *mut Scene) }.members.remove(key);
    element.unlink();
}

/// Empties `scene` for its destruction: every member forgets it, so elements
/// that outlive it never name a record that no longer exists.
///
/// # Safety
/// `scene` is a live record and every member is a live record.
pub unsafe fn detach_members(scene: &mut Scene) {
    for key in scene.take() {
        // SAFETY: as documented.
        unsafe { (*(key as *mut Element)).unlink() };
    }
}

/// Registers `element` as one of `scene`'s RGSS1 children: a viewport's list of
/// `ViewportElement`s, in join order. It leaves the list it was in first (a
/// reparent — `viewport=` — is leave + join), and joining twice is not a
/// duplicate.
///
/// This is *not* scene membership: the member list decides what a frame draws
/// and what a geometry change reaches, and this list decides what a viewport
/// disposes. They are written separately because they diverge: a `Window`
/// re-inserts its controls element (`setScene`) without re-joining it.
///
/// # Safety
/// `scene` and `element` are live records, and every child of a scene is a live
/// record (an element leaves the list before it is destroyed, and a scene
/// clears it before it goes).
pub unsafe fn join_child(scene: *mut Scene, element: *mut Element) {
    if scene.is_null() || element.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { leave_child(element) };
    let scene = scene as usize;
    // SAFETY: as documented; `leave_child` has just emptied the element's link.
    let element = unsafe { &mut *element };
    // SAFETY: as documented.
    unsafe { &mut *(scene as *mut Scene) }
        .children
        .push(element as *mut Element as usize);
    element.link_child(scene);
}

/// Takes `element` out of the child list it is in: the list loses it and its
/// link is cleared. Safe on an element that is in none, and safe once its
/// scene is gone (the record clears every child's link before it dies).
///
/// # Safety
/// `element` is a live record, and the scene it names (if any) is live.
pub unsafe fn leave_child(element: *mut Element) {
    if element.is_null() {
        return;
    }
    let key = element as usize;
    // SAFETY: as documented.
    let element = unsafe { &mut *element };
    let scene = element.child_of();
    if scene == 0 {
        return;
    }
    // SAFETY: a linked child's scene is live (as documented).
    unsafe { &mut *(scene as *mut Scene) }
        .children
        .retain(|child| *child != key);
    element.unlink_child();
}

/// Empties `scene`'s child list for its destruction: every child forgets it, so
/// a child that outlives the viewport (a disposed viewport's element, collected
/// later) never names a record that no longer exists.
///
/// # Safety
/// `scene` is a live record and every child is a live record.
pub unsafe fn detach_children(scene: &mut Scene) {
    for key in scene.take_children() {
        // SAFETY: as documented.
        unsafe { (*(key as *mut Element)).unlink_child() };
    }
}

/// `Scene::Geometry` as a scene element holds it: the rectangle it sits in on
/// screen and the origin of its contents. The engine pushes both on every
/// change (`MKXPZ_SCENE_GEOMETRY_*`, see `object.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Geometry {
    pub rect: [i32; 4],
    pub orig: [i32; 2],
}

impl Geometry {
    /// `Scene::Geometry::offset`: the rectangle's position minus the origin.
    pub fn offset(&self) -> [i32; 2] {
        [
            self.rect[0].wrapping_sub(self.orig[0]),
            self.rect[1].wrapping_sub(self.orig[1]),
        ]
    }

    /// Sets component `index`: 0..4 the rectangle (x, y, w, h), 4..6 the
    /// origin (x, y). Other indexes are ignored.
    pub fn set(&mut self, index: usize, value: f64) {
        let value = value as i32;
        match index {
            0..=3 => self.rect[index] = value,
            4 | 5 => self.orig[index - 4] = value,
            _ => {}
        }
    }
}

/// Whether two rectangles overlap: false when either is empty or they only
/// touch edges.
pub fn rects_intersect(first: [i32; 4], second: [i32; 4]) -> bool {
    let [ax, ay, aw, ah] = first;
    let [bx, by, bw, bh] = second;
    if aw <= 0 || ah <= 0 || bw <= 0 || bh <= 0 {
        return false;
    }
    ax < bx.saturating_add(bw)
        && bx < ax.saturating_add(aw)
        && ay < by.saturating_add(bh)
        && by < ay.saturating_add(ah)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_is_set_by_index_and_offset_is_position_minus_origin() {
        let mut g = Geometry::default();
        for (index, value) in [10.0, 20.0, 30.0, 40.0, 3.0, 5.0, 99.0]
            .into_iter()
            .enumerate()
        {
            g.set(index, value);
        }
        assert_eq!(g.rect, [10, 20, 30, 40]);
        assert_eq!(g.orig, [3, 5]);
        assert_eq!(g.offset(), [7, 15]);
    }

    fn item(z: i32, sprite_y: i32, stamp: u32) -> Item {
        Item {
            z,
            sprite_y,
            stamp,
            visible: true,
        }
    }

    #[test]
    fn z_decides_first() {
        let items = [item(5, 0, 0), item(1, 0, 1), item(3, 0, 2)];
        assert_eq!(order(&items, 1), vec![1, 2, 0]);
        assert_eq!(order(&items, 3), vec![1, 2, 0]);
    }

    #[test]
    fn the_creation_stamp_breaks_ties_in_every_version() {
        let items = [item(2, 0, 7), item(2, 0, 3)];
        assert_eq!(order(&items, 1), vec![1, 0]);
        assert_eq!(order(&items, 2), vec![1, 0]);
    }

    #[test]
    fn rgss2_orders_equal_z_by_y_before_creation() {
        let items = [item(2, 100, 0), item(2, 20, 1)];
        // RGSS2+: the lower y is drawn first, whatever the stamp says.
        assert_eq!(order(&items, 2), vec![1, 0]);
        // RGSS1 ignores y, so the older stamp wins.
        assert_eq!(order(&items, 1), vec![0, 1]);
    }

    #[test]
    fn invisible_items_are_left_out() {
        let mut items = [item(1, 0, 0), item(2, 0, 1), item(3, 0, 2)];
        items[1].visible = false;
        assert_eq!(order(&items, 3), vec![0, 2]);
        assert!(order(&[], 3).is_empty());
    }

    #[test]
    fn equal_y_falls_back_to_the_stamp() {
        let items = [item(4, 50, 9), item(4, 50, 8)];
        assert_eq!(order(&items, 2), vec![1, 0]);
    }

    #[test]
    fn rectangles_overlap_only_when_they_share_area() {
        // A viewport at (100, 100, 50, 50) against the screen's geometry.
        assert!(rects_intersect([0, 0, 640, 480], [100, 100, 50, 50]));
        assert!(rects_intersect([100, 100, 50, 50], [0, 0, 640, 480]));
        // Touching edges do not count.
        assert!(!rects_intersect([0, 0, 100, 100], [100, 0, 100, 100]));
        assert!(!rects_intersect([100, 0, 100, 100], [0, 0, 100, 100]));
        // Disjoint, empty, and empty-by-negative size.
        assert!(!rects_intersect([0, 0, 10, 10], [50, 50, 10, 10]));
        assert!(!rects_intersect([0, 0, 0, 10], [0, 0, 10, 10]));
        assert!(!rects_intersect([0, 0, -5, 10], [0, 0, 10, 10]));
        // Fully inside, and overlap at one corner.
        assert!(rects_intersect([0, 0, 100, 100], [10, 10, 5, 5]));
        assert!(rects_intersect([0, 0, 100, 100], [95, 95, 100, 100]));
        // A far-away rectangle must not overflow the sum.
        assert!(!rects_intersect([i32::MAX - 1, 0, 2, 2], [0, 0, 10, 10]));
    }

    #[test]
    fn members_keep_insertion_order_and_removal_keeps_the_rest() {
        let mut m = Members::default();
        m.insert(30);
        m.insert(10);
        m.insert(20);
        // The geometry notification visits them in this order.
        assert_eq!(m.keys(), &[30, 10, 20]);
        assert!(m.remove(10));
        assert!(!m.remove(10));
        assert_eq!(m.keys(), &[30, 20]);
    }

    #[test]
    fn the_drawing_order_leaves_out_hidden_members_and_follows_z() {
        let mut m = Members::default();
        for key in [100, 200, 300, 400] {
            m.insert(key);
        }
        // Each key carries its own item: 200 is hidden, 400 is drawn first.
        let item_of = |key: usize| match key {
            100 => item(5, 0, 1),
            200 => Item {
                visible: false,
                ..item(1, 0, 2)
            },
            300 => item(3, 0, 3),
            _ => item(0, 0, 4),
        };
        assert_eq!(m.drawing_order(1, item_of), vec![400, 300, 100]);
    }

    #[test]
    fn a_changed_z_moves_the_member_without_touching_the_list() {
        let mut m = Members::default();
        m.insert(1);
        m.insert(2);
        let before = m.keys().to_vec();
        let zs = |key: usize| {
            if key == 1 {
                item(9, 0, 0)
            } else {
                item(2, 0, 1)
            }
        };
        assert_eq!(m.drawing_order(1, zs), vec![2, 1]);
        assert_eq!(m.keys(), before.as_slice());
    }

    #[test]
    fn negative_z_and_y_are_ordering_values_like_any_other() {
        let items = [item(0, -5, 0), item(-1, 5, 1), item(0, -50, 2)];
        assert_eq!(order(&items, 2), vec![1, 2, 0]);
        assert_eq!(order(&items, 1), vec![1, 0, 2]);
    }

    /* ---- the scene's ownership: registration, reparenting, lifetime ---- */

    /// A boxed element record, as the engine keeps one per element.
    fn record(owner: usize, z: i32, sprite_y: i32) -> Box<Element> {
        Box::new(Element::new(owner, 0, z, sprite_y))
    }

    /// The owner of a member key, through its record.
    fn owner_of(key: usize) -> usize {
        // SAFETY: the tests keep every member's box alive while it matters.
        unsafe { &*(key as *const Element) }.owner()
    }

    /// The plan's owners, in draw order, as the engine would draw them.
    fn plan(scene: &Scene, rgss_ver: i32) -> Vec<usize> {
        scene
            .drawing_order(rgss_ver, |key| unsafe { &*(key as *const Element) }.item())
            .into_iter()
            .map(owner_of)
            .collect()
    }

    #[test]
    fn registering_links_both_sides_and_detaching_clears_both() {
        let mut scene = Box::new(Scene::new(0x1000));
        let mut a = record(1, 3, 0);
        let mut b = record(2, 1, 0);
        // SAFETY: both records outlive the scene's membership.
        unsafe {
            register(&mut *scene, &mut *a);
            register(&mut *scene, &mut *b);
        }
        assert_eq!(
            scene.keys(),
            &[
                &*a as *const Element as usize,
                &*b as *const Element as usize
            ]
        );
        assert_eq!(a.scene(), &*scene as *const Scene as usize);
        assert_eq!(b.scene(), a.scene());
        assert_eq!(scene.owner(), 0x1000);

        // Out of the scene: the list loses it and its link is cleared.
        // SAFETY: the records are live.
        unsafe { detach(&mut *a) };
        assert_eq!(scene.keys().len(), 1);
        assert_eq!(a.scene(), 0);
        // Never a member twice: a second detach changes nothing.
        // SAFETY: as above.
        unsafe { detach(&mut *a) };
        assert_eq!(scene.keys().len(), 1);
    }

    #[test]
    fn a_reparent_moves_the_element_out_of_its_first_scene() {
        let mut screen = Box::new(Scene::new(1));
        let mut viewport = Box::new(Scene::new(2));
        let mut sprite = record(7, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            register(&mut *screen, &mut *sprite);
            register(&mut *viewport, &mut *sprite);
        }
        assert!(screen.keys().is_empty());
        assert_eq!(viewport.keys().len(), 1);
        assert_eq!(sprite.scene(), &*viewport as *const Scene as usize);
        // And moving back is the same reparent.
        // SAFETY: as above.
        unsafe { register(&mut *screen, &mut *sprite) };
        assert_eq!(screen.keys().len(), 1);
        assert!(viewport.keys().is_empty());
    }

    #[test]
    fn a_scene_destroyed_first_leaves_its_elements_unlinked() {
        let mut scene = Box::new(Scene::new(1));
        let mut a = record(1, 0, 0);
        let mut b = record(2, 0, 0);
        // SAFETY: the records outlive the scene.
        unsafe {
            register(&mut *scene, &mut *a);
            register(&mut *scene, &mut *b);
            detach_members(&mut scene);
        }
        assert_eq!(a.scene(), 0);
        assert_eq!(b.scene(), 0);
        assert!(scene.keys().is_empty());
        // The elements outlive the scene, so their records must not name it:
        // dropping the scene is the only remaining use.
        drop(scene);
        assert_eq!(a.scene(), 0);
    }

    #[test]
    fn the_plan_is_the_draw_order_of_the_members_alive_at_the_time() {
        let mut scene = Box::new(Scene::new(1));
        let mut behind = record(10, 5, 0);
        let mut front = record(20, 1, 0);
        let mut hidden = record(30, 0, 0);
        hidden.set(crate::element::VISIBLE, 0.0);
        // SAFETY: every record is live.
        unsafe {
            register(&mut *scene, &mut *behind);
            register(&mut *scene, &mut *front);
            register(&mut *scene, &mut *hidden);
        }
        // Insertion order is not draw order.
        assert_eq!(scene.keys().len(), 3);
        assert_eq!(plan(&scene, 1), vec![20, 10]);
        // The list is untouched by asking for the plan.
        assert_eq!(scene.keys().len(), 3);
        // A reparent or a z change is the next plan, not a new list.
        front.set(crate::element::Z, 9.0);
        assert_eq!(plan(&scene, 1), vec![10, 20]);
        hidden.set(crate::element::VISIBLE, 1.0);
        assert_eq!(plan(&scene, 1), vec![30, 10, 20]);
    }

    #[test]
    fn rgss1_ignores_y_and_rgss2_orders_equal_z_by_it() {
        let mut scene = Box::new(Scene::new(1));
        let mut lower = record(1, 0, 20);
        let mut higher = record(2, 0, 100);
        // SAFETY: every record is live.
        unsafe {
            register(&mut *scene, &mut *lower);
            register(&mut *scene, &mut *higher);
        }
        // Equal z and stamp 0 for both (the tests build the records by hand),
        // so RGSS1 falls back to insertion order...
        assert_eq!(plan(&scene, 1), vec![1, 2]);
        // ...and RGSS2+ to y.
        assert_eq!(plan(&scene, 2), vec![1, 2]);
        higher.set(crate::element::SPRITE_Y, 5.0);
        assert_eq!(plan(&scene, 2), vec![2, 1]);
        assert_eq!(plan(&scene, 1), vec![1, 2]);
    }

    #[test]
    fn the_geometry_is_the_scenes_and_the_elements_read_it() {
        let mut scene = Box::new(Scene::new(1));
        scene.set_rect([10, 20, 640, 480]);
        scene.set_orig([3, 5]);
        assert_eq!(scene.geometry().rect, [10, 20, 640, 480]);
        assert_eq!(scene.geometry().orig, [3, 5]);
        assert_eq!(scene.geometry().offset(), [7, 15]);
    }

    #[test]
    fn one_origin_component_changes_only_when_it_moves() {
        let mut scene = Box::new(Scene::new(1));
        scene.set_rect([10, 20, 640, 480]);
        // Viewport#ox= / #oy=: the second assignment of a value is no change,
        // and so is not a geometry notification for the members.
        assert!(scene.set_orig_axis(0, 10));
        assert!(!scene.set_orig_axis(0, 10));
        assert!(scene.set_orig_axis(1, -3));
        assert!(!scene.set_orig_axis(1, -3));
        assert_eq!(scene.geometry().orig, [10, -3]);
        assert_eq!(scene.geometry().offset(), [0, 23]);
        // An axis that is not one of the two is nothing to do.
        assert!(!scene.set_orig_axis(2, 7));
        assert_eq!(scene.geometry().orig, [10, -3]);
    }

    /* ---- the RGSS1 children: the order a viewport disposes them in ---- */

    /// The keys of the scene's child list, as the engine's plan hands them out.
    fn children(scene: &Scene) -> Vec<usize> {
        scene.children().to_vec()
    }

    #[test]
    fn the_children_keep_the_order_they_joined_in_not_the_draw_order() {
        let mut viewport = Box::new(Scene::new(1));
        let mut high = record(10, 9, 0);
        let mut low = record(20, 0, 0);
        // The engine's element constructor registers the element as a member
        // and then joins it; the two lists are written separately.
        // SAFETY: every record is live.
        unsafe {
            register(&mut *viewport, &mut *low);
            register(&mut *viewport, &mut *high);
            join_child(&mut *viewport, &mut *high);
            join_child(&mut *viewport, &mut *low);
        }
        // The cascade follows the join order, so a child with a lower z joined
        // last is still disposed last (the draw order is the other way).
        assert_eq!(
            children(&viewport),
            vec![
                &*high as *const Element as usize,
                &*low as *const Element as usize
            ]
        );
        assert_eq!(plan(&viewport, 1), vec![20, 10]);
        assert_eq!(low.child_of(), &*viewport as *const Scene as usize);
        assert_eq!(high.child_of(), low.child_of());
    }

    #[test]
    fn joining_and_leaving_one_child_leaves_the_others_in_order() {
        let mut viewport = Box::new(Scene::new(1));
        let mut a = record(1, 0, 0);
        let mut b = record(2, 0, 0);
        let mut c = record(3, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            join_child(&mut *viewport, &mut *a);
            join_child(&mut *viewport, &mut *b);
            join_child(&mut *viewport, &mut *c);
            leave_child(&mut *b);
        }
        assert_eq!(
            children(&viewport),
            vec![
                &*a as *const Element as usize,
                &*c as *const Element as usize
            ]
        );
        assert_eq!(b.child_of(), 0);
        // Leaving again, and leaving a child that never joined, is nothing to
        // do: every ViewportElement leaves in its destructor.
        // SAFETY: the records are live.
        unsafe {
            leave_child(&mut *b);
            leave_child(&mut *c);
        }
        assert_eq!(children(&viewport), vec![&*a as *const Element as usize]);
        assert_eq!(c.child_of(), 0);
    }

    #[test]
    fn a_reparent_moves_the_child_out_of_its_first_viewport() {
        let mut first = Box::new(Scene::new(1));
        let mut second = Box::new(Scene::new(2));
        let mut sprite = record(7, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            join_child(&mut *first, &mut *sprite);
            join_child(&mut *second, &mut *sprite);
        }
        assert!(children(&first).is_empty());
        assert_eq!(children(&second), vec![&*sprite as *const Element as usize]);
        assert_eq!(sprite.child_of(), &*second as *const Scene as usize);
        // Joining twice in the same scene is one entry, and it is the last one.
        let mut other = record(8, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            join_child(&mut *second, &mut *other);
            join_child(&mut *second, &mut *sprite);
        }
        assert_eq!(
            children(&second),
            vec![
                &*other as *const Element as usize,
                &*sprite as *const Element as usize
            ]
        );
    }

    #[test]
    fn membership_and_children_are_two_lists() {
        let mut viewport = Box::new(Scene::new(1));
        let mut child = record(1, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            register(&mut *viewport, &mut *child);
            join_child(&mut *viewport, &mut *child);
        }
        // A member that never joined (the RGSS2/3 case, where no child list
        // exists) is not a child; a child that left its scene is not a member.
        let mut other = record(2, 0, 0);
        // SAFETY: as above.
        unsafe { register(&mut *viewport, &mut *other) };
        assert_eq!(viewport.keys().len(), 2);
        assert_eq!(
            children(&viewport),
            vec![&*child as *const Element as usize]
        );
        // SAFETY: as above.
        unsafe { detach(&mut *child) };
        assert_eq!(viewport.keys().len(), 1);
        // Taking the element out of its scene does not take it out of the
        // child list: the cascade is the one that leaves.
        assert_eq!(
            children(&viewport),
            vec![&*child as *const Element as usize]
        );
    }

    #[test]
    fn a_viewport_destroyed_first_leaves_its_children_unlinked() {
        let mut viewport = Box::new(Scene::new(1));
        let mut a = record(1, 0, 0);
        let mut b = record(2, 0, 0);
        // SAFETY: the records outlive the viewport's child list.
        unsafe {
            join_child(&mut *viewport, &mut *a);
            join_child(&mut *viewport, &mut *b);
            detach_children(&mut viewport);
        }
        assert_eq!(a.child_of(), 0);
        assert_eq!(b.child_of(), 0);
        assert!(viewport.children().is_empty());
        // A child that outlives its viewport leaves nothing to do: its
        // destructor's `leave_child` must not reach into the record.
        drop(viewport);
        // SAFETY: the element records are live.
        unsafe { leave_child(&mut *a) };
        assert_eq!(a.child_of(), 0);
    }

    #[test]
    fn a_child_destroyed_first_leaves_the_list_before_it_is_freed() {
        let mut viewport = Box::new(Scene::new(1));
        let mut a = record(1, 0, 0);
        let mut b = record(2, 0, 0);
        // SAFETY: every record is live.
        unsafe {
            join_child(&mut *viewport, &mut *a);
            join_child(&mut *viewport, &mut *b);
            leave_child(&mut *a);
        }
        drop(a);
        assert_eq!(children(&viewport), vec![&*b as *const Element as usize]);
        // SAFETY: the remaining record is live.
        unsafe { leave_child(&mut *b) };
        assert!(viewport.children().is_empty());
    }
}
