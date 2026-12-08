//! The scene base through the calls the engine makes: the element records, the
//! scene record, registration and reparenting, the geometry the elements draw
//! in, and the frame's composition plan. The engine's `Scene` and
//! `SceneElement` facades keep no state; these calls are all they forward to.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::ffi::c_void;
use std::ptr;

use super::*;
use susanoo_scene::element::{VISIBLE, Z};

/// An engine-side object (a `Scene` or a `SceneElement` facade): the records
/// hand its address back and never dereference it, so a leaked byte is enough.
fn engine_object(tag: u8) -> *mut c_void {
    Box::into_raw(Box::new(tag)).cast()
}

fn new_scene(tag: u8) -> *mut Scene {
    // SAFETY: the owner is only ever handed back.
    unsafe { scene_create(engine_object(tag)) }
}

fn new_element(tag: u8, z: i32, sprite_y: i32) -> *mut Element {
    // SAFETY: as above.
    unsafe { element_create(engine_object(tag), z, sprite_y) }
}

/// Calls a two-phase `out, capacity` fill once to count and once to fill.
///
/// # Safety
/// `fill` is one of the scene calls whose contract the test keeps.
unsafe fn entries(fill: impl Fn(*mut SceneEntry, i32) -> i32) -> Vec<SceneEntry> {
    let count = fill(ptr::null_mut(), 0);
    assert!(count >= 0);
    let mut out = vec![SceneEntry::default(); count as usize];
    let written = fill(out.as_mut_ptr(), count);
    assert_eq!(written, count);
    out
}

/// The owners of the entries a fill wrote: what the engine used to be handed
/// before the plan learned the two kinds.
///
/// # Safety
/// As [`entries`].
unsafe fn owners(fill: impl Fn(*mut SceneEntry, i32) -> i32) -> Vec<*mut c_void> {
    // SAFETY: the caller's contract.
    unsafe { entries(fill) }
        .into_iter()
        .map(|entry| entry.owner)
        .collect()
}

fn members(scene: *const Scene) -> Vec<*mut c_void> {
    // SAFETY: the scene is live for the call.
    unsafe { owners(|out, capacity| scene_members(scene, out, capacity)) }
}

fn plan(scene: *const Scene, version: i32) -> Vec<*mut c_void> {
    // SAFETY: as above.
    unsafe { owners(|out, capacity| scene_plan(scene, version, out, capacity)) }
}

#[test]
fn the_plan_is_the_draw_order_of_the_live_members() {
    let scene = new_scene(1);
    let owner_a = engine_object(2);
    let owner_b = engine_object(3);
    let owner_hidden = engine_object(4);
    // SAFETY: the owners are only handed back; the records are live.
    let (a, b, hidden) = unsafe {
        (
            element_create(owner_a, 5, 0),
            element_create(owner_b, 1, 0),
            element_create(owner_hidden, 0, 0),
        )
    };
    for element in [a, b, hidden] {
        // SAFETY: as above.
        unsafe { scene_insert(scene, element) };
    }
    // SAFETY: as above.
    unsafe { element_set(hidden, VISIBLE, 0.0) };

    // The geometry-change order is insertion order...
    assert_eq!(members(scene), vec![owner_a, owner_b, owner_hidden]);
    // ...and the frame's plan is z order, without the hidden member.
    assert_eq!(plan(scene, 1), vec![owner_b, owner_a]);
    // The plan does not touch the member list.
    assert_eq!(members(scene).len(), 3);

    // An element that goes leaves the list and the plan before it is freed.
    // SAFETY: as above.
    unsafe { element_destroy(a) };
    assert_eq!(members(scene), vec![owner_b, owner_hidden]);
    assert_eq!(plan(scene, 1), vec![owner_b]);

    // A plan may be asked for with no room: it still reports the full size.
    // SAFETY: as above.
    let counted = unsafe { scene_plan(scene, 1, ptr::null_mut(), 0) };
    assert_eq!(counted, 1);

    // SAFETY: the remaining records are live and freed once.
    unsafe {
        element_destroy(b);
        element_destroy(hidden);
        scene_destroy(scene);
    }
}

#[test]
fn a_reparent_is_one_insert_and_the_links_clear_in_either_order() {
    let owner_screen = engine_object(1);
    let owner_viewport = engine_object(2);
    // SAFETY: the owners are only handed back.
    let (screen, viewport) = unsafe { (scene_create(owner_screen), scene_create(owner_viewport)) };
    let owner = engine_object(3);
    // SAFETY: the owner is only handed back.
    let sprite = unsafe { element_create(owner, 0, 0) };

    // SAFETY: every record is live.
    unsafe { scene_insert(screen, sprite) };
    assert_eq!(members(screen), vec![owner]);
    // SAFETY: as above.
    unsafe { scene_insert(viewport, sprite) };
    // The old scene lost it; the new one has it, and the element names it.
    assert!(members(screen).is_empty());
    assert_eq!(members(viewport), vec![owner]);
    // The link hands back the scene record, not the engine's facade: the
    // geometry an element reads is the record's.
    // SAFETY: as above.
    assert_eq!(unsafe { element_scene(sprite) }, viewport.cast());

    // A scene destroyed before its element: the element forgets it.
    // SAFETY: as above.
    unsafe { scene_destroy(viewport) };
    // SAFETY: as above.
    assert!(unsafe { element_scene(sprite) }.is_null());
    // The record is still usable, so a reparent out of a dead scene is safe.
    // SAFETY: as above.
    unsafe {
        element_set(sprite, Z, 4.0);
        scene_insert(screen, sprite);
    }
    // SAFETY: as above.
    assert_eq!(unsafe { element_get(sprite, Z) }, 4.0);
    assert_eq!(members(screen), vec![owner]);
    // SAFETY: as above.
    assert_eq!(unsafe { element_scene(sprite) }, screen.cast());

    // SAFETY: the element leaves `screen` itself, so the scene may go first.
    unsafe {
        scene_destroy(screen);
        element_destroy(sprite);
    }
}

#[test]
fn the_geometry_and_the_creation_stamp_are_the_records() {
    let scene = new_scene(1);
    let mut values = [0i32; 6];
    // SAFETY: the scene is live and `values` holds six ints.
    unsafe {
        scene_set_rect(scene, 10, 20, 640, 480);
        scene_set_orig(scene, 3, 5);
        scene_geometry(scene, values.as_mut_ptr());
    }
    assert_eq!(values, [10, 20, 640, 480, 3, 5]);

    let first = new_element(2, 0, 0);
    let second = new_element(3, 0, 0);
    // SAFETY: both records are live.
    let (first_stamp, second_stamp) = unsafe { ((*first).stamp(), (*second).stamp()) };
    // Unique and increasing with creation; other tests make elements too, so
    // only the relation is asserted.
    assert!(second_stamp > first_stamp);

    // SAFETY: every record is freed once.
    unsafe {
        element_destroy(first);
        element_destroy(second);
        scene_destroy(scene);
    }
}

#[test]
fn a_null_record_is_ignored_instead_of_unwinding() {
    let mut values = [7i32; 6];
    // SAFETY: every call documents a null record as "nothing to do".
    unsafe {
        element_destroy(ptr::null_mut());
        element_detach(ptr::null_mut());
        element_set(ptr::null_mut(), Z, 1.0);
        scene_destroy(ptr::null_mut());
        scene_insert(ptr::null_mut(), ptr::null_mut());
        scene_set_rect(ptr::null_mut(), 1, 2, 3, 4);
        scene_set_orig(ptr::null_mut(), 1, 2);
        scene_geometry(ptr::null(), values.as_mut_ptr());
        assert_eq!(scene_members(ptr::null(), ptr::null_mut(), 0), 0);
        assert_eq!(scene_plan(ptr::null(), 1, ptr::null_mut(), 0), 0);
        assert!(element_scene(ptr::null()).is_null());
        // Getters on a null record are the facades' business; the base never
        // calls them without one.
    }
    assert_eq!(values, [7i32; 6]);
}

/* ---- the objects an element points at, and its own frame ---------------- */

/// A sprite's, a plane's and a viewport's references and their own frame: the
/// engine's facade keeps the handle, and the state behind it — what it points
/// at, and what it draws — is the host's.
mod own_frame {
    use super::*;
    use susanoo_ruby::values::{Handle, ValueObjects};
    use susanoo_scene::object::SCENE_GEOMETRY_BASE;
    use susanoo_scene::refs;

    /// A sprite, a plane or a viewport in the engine's 640x480 scene.
    fn object(kind: Kind) -> *mut Object {
        // SAFETY: every call documents what it needs.
        unsafe {
            let object = create(kind as i32);
            set(object, SCENE_GEOMETRY_BASE + 2, 640.0);
            set(object, SCENE_GEOMETRY_BASE + 3, 480.0);
            object
        }
    }

    /// The value objects every frame's rectangle, colour and tone are read
    /// through. The engine installs the table at start-up; a test that needs one
    /// installs it here first (the first install wins and it is the same table).
    fn values() -> &'static dyn ValueObjects {
        susanoo_ruby::values::install(&crate::values_host::HOST_VALUES);
        susanoo_ruby::values::get()
    }

    /// A host `Rect`, `Color` or `Tone` with the channels given, as the engine's
    /// `rectNew`/`colorNew`/`toneNew` make one.
    fn value(kind: ValueKind, channels: [f64; 4]) -> Handle {
        values()
            .make(kind, Some(channels))
            .expect("the host makes a value object")
    }

    /// The handle as the engine's address (the facades pass `Rect *` around).
    ///
    /// # Safety
    /// The handle stays alive while the pointer is used, and is not released.
    unsafe fn raw(handle: Handle) -> *mut c_void {
        // SAFETY: the caller keeps the handle alive.
        unsafe { handle.raw() }
    }

    /// The items `own_items` answers for one object.
    fn items(object: *mut Object, flash: *const c_void, drawable: i32) -> usize {
        let mut count = 0;
        // SAFETY: the object is live and `count` holds one usize.
        unsafe { own_items(object, flash, drawable, &mut count) };
        count
    }

    /// Releases a value object this module made.
    fn release(handle: Handle) {
        // SAFETY: the handle came from `value` and is released once.
        unsafe { values().destroy(handle) };
    }

    /// A `Bitmap *` for an id the store does not know. The handle is one `i32`
    /// (`display/bitmap.h` and `BitmapHandle` pin that layout), which is all the
    /// host reads of one; the bitmap behind it is what is missing.
    fn unknown_bitmap(id: i32) -> *mut c_void {
        Box::into_raw(Box::new(id)).cast()
    }

    /// Releases a handle from [`unknown_bitmap`].
    ///
    /// # Safety
    /// The pointer came from `unknown_bitmap` and is freed once.
    unsafe fn release_bitmap(handle: *mut c_void) {
        // SAFETY: the caller's contract.
        unsafe { drop(Box::from_raw(handle.cast::<i32>())) };
    }

    #[test]
    fn a_sprite_without_a_bitmap_has_no_items() {
        let sprite = object(Kind::Sprite);
        assert_eq!(
            items(sprite, ptr::null(), 1),
            0,
            "no bitmap, nothing to draw"
        );
        assert_eq!(
            items(sprite, ptr::null(), 0),
            0,
            "a hidden element either way"
        );
        // SAFETY: the handle is live and freed once.
        unsafe { destroy(sprite) };
    }

    #[test]
    fn the_references_are_the_host_fields_and_a_bitmap_has_its_own_rule() {
        let sprite = object(Kind::Sprite);
        // A rect, a colour and a tone, as `initDynAttribs` hands them over.
        let rect = value(ValueKind::Rect, [0.0, 0.0, 8.0, 4.0]);
        let colour = value(ValueKind::Color, [0.0, 0.0, 255.0, 255.0]);
        let tone = value(ValueKind::Tone, [0.0, -255.0, 0.0, 0.0]);
        // SAFETY: the object and the value objects are alive for the calls.
        let (rect_raw, colour_raw, tone_raw) = unsafe { (raw(rect), raw(colour), raw(tone)) };
        // SAFETY: as above.
        unsafe {
            set_reference(sprite, refs::SRC_RECT, rect_raw);
            set_reference(sprite, refs::COLOR, colour_raw);
            set_reference(sprite, refs::TONE, tone_raw);
            // The same objects come back (the Ruby side wraps them, and the
            // frame reads them).
            assert_eq!(reference(sprite, refs::SRC_RECT), rect_raw);
            assert_eq!(reference(sprite, refs::COLOR), colour_raw);
            assert_eq!(reference(sprite, refs::TONE), tone_raw);
            assert_eq!(reference(sprite, refs::BITMAP), ptr::null_mut());
            assert_eq!(reference(sprite, refs::PATTERN), ptr::null_mut());
        }
        assert_eq!(items(sprite, ptr::null(), 1), 0, "still no bitmap");

        // A handle the store does not know is a bitmap that cannot be drawn
        // (`nullOrDisposed`): it clears the element and the rectangle stays.
        let nowhere = unknown_bitmap(i32::MAX);
        // SAFETY: the object is live; the handle is not a bitmap the store knows,
        // so nothing dereferences it.
        unsafe {
            set_reference(sprite, refs::BITMAP, nowhere);
            assert_eq!(reference(sprite, refs::BITMAP), ptr::null_mut());
            set_reference(sprite, refs::BITMAP, ptr::null_mut());
            assert_eq!(reference(sprite, refs::BITMAP), ptr::null_mut());
            assert_eq!(reference(sprite, refs::SRC_RECT), rect_raw);
        }
        assert_eq!(items(sprite, ptr::null(), 1), 0);

        // SAFETY: the handles are alive and each is freed once.
        unsafe {
            release_bitmap(nowhere);
            destroy(sprite);
        }
        release(rect);
        release(colour);
        release(tone);
    }

    #[test]
    fn a_plane_has_its_colour_and_tone_and_no_source_rectangle() {
        let plane = object(Kind::Plane);
        let colour = value(ValueKind::Color, [0.0, 0.0, 255.0, 255.0]);
        // SAFETY: the object and the colour are alive for the calls.
        let colour_raw = unsafe { raw(colour) };
        // SAFETY: as above.
        unsafe {
            set_reference(plane, refs::COLOR, colour_raw);
            assert_eq!(reference(plane, refs::COLOR), colour_raw);
            assert_eq!(reference(plane, refs::SRC_RECT), ptr::null_mut());
        }
        assert_eq!(
            items(plane, ptr::null(), 1),
            0,
            "no bitmap, nothing to draw"
        );
        // SAFETY: the handles are alive and freed once, the object after them.
        unsafe { destroy(plane) };
        release(colour);
    }

    #[test]
    fn a_null_frame_is_answered_without_items() {
        let mut count = 7usize;
        // SAFETY: every call documents a null record as "nothing to do".
        let answered = unsafe { own_items(ptr::null_mut(), ptr::null(), 1, &mut count) };
        assert!(answered.is_null());
        assert_eq!(count, 7, "nothing was written");
        assert!(unsafe { reference(ptr::null(), refs::BITMAP) }.is_null());
    }

    /* ---- a viewport: its rectangle, the geometry it feeds, its effects -- */

    /// The clip `hosted_viewport_items` writes, whether a hiding flash replaces
    /// the children, and the item count it answers.
    fn viewport_items_of(record: *mut Hosted) -> ([i32; 4], bool, usize) {
        let mut clip = [-1i32; 4];
        let mut hides = -1i32;
        let mut count = 0usize;
        // SAFETY: the record is live and every out holds what the call writes.
        unsafe {
            hosted_viewport_items(record, clip.as_mut_ptr(), &mut hides, &mut count);
        }
        (clip, hides != 0, count)
    }

    /// The scene object a hosted viewport draws with.
    ///
    /// # Safety
    /// The record is live and not disposed.
    unsafe fn viewport_object(record: *mut Hosted) -> *mut Object {
        // SAFETY: the caller's contract.
        unsafe { (*record).object.as_mut().expect("live").as_mut() as *mut Object }
    }

    /// A hosted viewport with a rectangle, a colour and a tone — what a Ruby
    /// `Viewport`'s `initialize` leaves behind — plus the screen it registered
    /// in and the three value objects it names.
    fn viewport(rect: [i32; 4]) -> (*mut Hosted, *mut Scene, Handle, Handle, Handle) {
        let screen = new_scene(9);
        // The screen's geometry, as the engine's ScreenScene has it: the
        // viewport's parent rectangle is what its effects are drawn inside.
        // SAFETY: the screen record is live.
        unsafe { scene_set_rect(screen, 0, 0, 640, 480) };
        // SAFETY: the caller's contract of `hosted_create_viewport`.
        let record = unsafe { hosted_create_viewport(screen, Some(rect)) };
        let rectangle = value(ValueKind::Rect, rect.map(|value| value as f64));
        let colour = value(ValueKind::Color, [0.0; 4]);
        let tone = value(ValueKind::Tone, [0.0; 4]);
        // SAFETY: the record and the value objects are alive for the calls.
        unsafe {
            hosted_set_reference(record, refs::RECT, raw(rectangle));
            hosted_set_reference(record, refs::COLOR, raw(colour));
            hosted_set_reference(record, refs::TONE, raw(tone));
        }
        (record, screen, rectangle, colour, tone)
    }

    /// Frees a viewport, the screen's record and the objects it named (they
    /// outlive it, as the Ruby objects that own them do).
    fn close_viewport(
        record: *mut Hosted,
        screen: *mut Scene,
        rectangle: Handle,
        colour: Handle,
        tone: Handle,
    ) {
        // SAFETY: each handle is live and freed once, after the record that
        // only named them.
        unsafe {
            hosted_destroy(record);
            scene_destroy(screen);
        }
        release(rectangle);
        release(colour);
        release(tone);
    }

    #[test]
    fn a_viewports_rectangle_is_its_scenes_geometry_and_its_clip() {
        let (record, screen, rectangle, colour, tone) = viewport([10, 20, 100, 80]);
        // The scene the record owns started with the rectangle it was made
        // with, so the first frame has nothing to move.
        // SAFETY: the record is live.
        let first = unsafe { hosted_viewport_sync(record) };
        let mut geometry = [0i32; 6];
        // SAFETY: the inner scene is live and `geometry` holds six ints.
        let inner = unsafe { (*record).inner_scene() };
        unsafe { scene_geometry(inner, geometry.as_mut_ptr()) };
        assert_eq!(first, 0, "the rectangle is already the scene's");
        assert_eq!(&geometry[..4], &[10, 20, 100, 80]);
        // ...and a frame with no change answers no change either.
        // SAFETY: as above.
        assert_eq!(unsafe { hosted_viewport_sync(record) }, 0);

        // A script changes the Rect object in place (`viewport.rect.set`): the
        // geometry follows on the next draw, and the clip is the new box.
        values().set_channel(rectangle, 0, 300.0);
        values().set_channel(rectangle, 2, 50.0);
        // SAFETY: the record is live.
        assert_eq!(unsafe { hosted_viewport_sync(record) }, 1);
        // SAFETY: as above.
        unsafe { scene_geometry(inner, geometry.as_mut_ptr()) };
        assert_eq!(&geometry[..4], &[300, 20, 50, 80]);
        assert_eq!(
            &geometry[4..],
            &[0, 0],
            "the origin is ox/oy's, not the rect's"
        );
        let (clip, hides, _) = viewport_items_of(record);
        assert_eq!(clip, [300, 20, 50, 80]);
        assert!(!hides);

        close_viewport(record, screen, rectangle, colour, tone);
    }

    #[test]
    fn a_viewports_effects_are_read_from_the_objects_it_holds() {
        let (record, screen, rectangle, colour, tone) = viewport([0, 0, 640, 480]);
        let object = unsafe { viewport_object(record) };
        // A plain viewport has no effect to draw...
        assert_eq!(viewport_items_of(record).2, 0);

        // ...a colour with an alpha is one quad over the whole screen.
        values().set_all(colour, [0.0, 0.0, 255.0, 100.0]);
        let (clip, _, count) = viewport_items_of(record);
        assert_eq!(count, 1);
        assert_eq!(clip, [0, 0, 640, 480]);

        // The scene it sits in has to meet its rectangle: the geometry the
        // engine pushes through `onGeometryChange` is what that is read from.
        // SAFETY: the object is live.
        unsafe { set(object, SCENE_GEOMETRY_BASE, 640.0) };
        assert_eq!(viewport_items_of(record).2, 0);
        // SAFETY: as above.
        unsafe { set(object, SCENE_GEOMETRY_BASE, 0.0) };
        assert_eq!(viewport_items_of(record).2, 1);

        // A hiding flash draws nothing at all, whatever else is set.
        let mut clip = [-1i32; 4];
        let mut hides = -1i32;
        let mut count = 7usize;
        let mut flash = Flash::default();
        flash.start(None, 3);
        // SAFETY: the record is live; the outs hold what the call writes.
        unsafe {
            (*record).flash = flash;
            hosted_viewport_items(record, clip.as_mut_ptr(), &mut hides, &mut count);
        }
        assert_eq!(hides, 1);
        assert_eq!(count, 0);

        close_viewport(record, screen, rectangle, colour, tone);
    }

    #[test]
    fn the_objects_a_viewport_names_outlive_it() {
        let (record, screen, rectangle, colour, tone) = viewport([1, 2, 3, 4]);
        // A rectangle, a colour and a tone that point at nothing are no frame
        // at all: the clip is still the rectangle the record holds.
        // SAFETY: the record is live.
        unsafe { hosted_viewport_sync(record) };
        assert_eq!(viewport_items_of(record).0, [1, 2, 3, 4]);
        // The record only names the objects (the Ruby objects own them), so
        // freeing it changes nothing about them: `close_viewport` releases
        // them after it and would abort on a second free.
        close_viewport(record, screen, rectangle, colour, tone);
    }

    #[test]
    fn a_null_viewport_or_scene_is_answered_instead_of_unwinding() {
        let (record, screen, rectangle, colour, tone) = viewport([0, 0, 8, 8]);
        let mut clip = [-1i32; 4];
        let mut hides = -1i32;
        let mut count = 7usize;
        // SAFETY: every call documents a null record as "nothing to do".
        unsafe {
            assert_eq!(hosted_viewport_sync(ptr::null_mut()), 0);
            assert_eq!(hosted_scene(ptr::null_mut()), ptr::null_mut());
            assert_eq!(scene_set_orig_axis(ptr::null_mut(), 0, 5), 0);
            let answered =
                hosted_viewport_items(ptr::null_mut(), clip.as_mut_ptr(), &mut hides, &mut count);
            assert!(answered.is_null());
            assert_eq!(count, 7, "nothing was written");
            assert_eq!(clip, [-1; 4]);
            // A scene record's origin moves one component at a time, and only
            // a value that differs is a geometry change to notify about.
            let inner = (*record).inner_scene();
            assert_eq!(scene_set_orig_axis(inner, 0, 5), 1);
            assert_eq!(scene_set_orig_axis(inner, 0, 5), 0);
            assert_eq!(scene_set_orig_axis(inner, 1, -2), 1);
            assert_eq!(scene_set_orig_axis(inner, 7, 1), 0);
            // An origin the viewport takes through `ox=`/`oy=` is a geometry
            // change the next frame has to notify its members about; a scene
            // record moved behind its back is not (the frame only compares the
            // rectangle and the changes the element's own setters recorded).
            assert_eq!(hosted_viewport_sync(record), 0);
            hosted_set(record, ruby_prop::OY, -4.0);
            assert_eq!(hosted_viewport_sync(record), 1);
            assert_eq!(hosted_viewport_sync(record), 0);
        }
        close_viewport(record, screen, rectangle, colour, tone);
    }
}

/* ---- a window: its objects, its frame in parts, and its target ---------- */

/// The window calls the facade makes: what it points at (two bitmaps, a cursor
/// rectangle and a tone), the frame the host gathers from them — part 0 the
/// base, part 1 the controls — and the offscreen target the object owns.
mod window_frame {
    use super::*;
    use susanoo_ruby::values::{Handle, ValueObjects};
    use susanoo_scene::object::SCENE_GEOMETRY_BASE;
    use susanoo_scene::refs;
    use susanoo_scene::window::Prop;

    /// The value objects a cursor rectangle and a tone are read through.
    fn values() -> &'static dyn ValueObjects {
        susanoo_ruby::values::install(&crate::values_host::HOST_VALUES);
        susanoo_ruby::values::get()
    }

    fn value(kind: ValueKind, channels: [f64; 4]) -> Handle {
        values()
            .make(kind, Some(channels))
            .expect("the host makes a value object")
    }

    /// # Safety
    /// The handle stays alive while the pointer is used.
    unsafe fn raw(handle: Handle) -> *mut c_void {
        // SAFETY: the caller keeps the handle alive.
        unsafe { handle.raw() }
    }

    fn release(handle: Handle) {
        // SAFETY: the handle came from `value` and is released once.
        unsafe { values().destroy(handle) };
    }

    /// An object in the engine's 640x480 scene, `kind`'s 64x48 size set where
    /// the kind has one (a window's `width`/`height` are properties 2 and 3).
    fn placed(kind: Kind) -> *mut Object {
        // SAFETY: every call documents what it needs.
        unsafe {
            let object = create(kind as i32);
            set(object, SCENE_GEOMETRY_BASE + 2, 640.0);
            set(object, SCENE_GEOMETRY_BASE + 3, 480.0);
            if matches!(kind, Kind::Window | Kind::WindowVx) {
                set(object, Prop::Width as i32, 64.0);
                set(object, Prop::Height as i32, 48.0);
            }
            object
        }
    }

    /// A hosted window record, in no scene: the object a Ruby `Window` holds.
    /// Its two elements are irrelevant here — the frame is described from the
    /// object — so it is made the way `WindowObjects::create` makes one.
    fn hosted_window(kind: Kind) -> *mut Hosted {
        install_values();
        // SAFETY: every call documents what it needs; no scene means no
        // membership, which is what a frame test wants.
        unsafe { hosted_create_at(kind, ptr::null_mut(), false, 0, 0) }
    }

    /// The items the host describes for one part of a hosted window's frame:
    /// what the engine submits for a plan entry whose flags carry `part`.
    fn part_items(record: *mut Hosted, part: i32) -> usize {
        let mut count = 0;
        // SAFETY: the record is live and `count` holds one usize.
        unsafe { describe_hosted(record, part << element::PART_SHIFT, &mut count) };
        count
    }

    /// A `Bitmap *` for an id the store does not know, as in the own_frame
    /// module: only the id is read.
    fn unknown_bitmap(id: i32) -> *mut c_void {
        Box::into_raw(Box::new(id)).cast()
    }

    /// # Safety
    /// The pointer came from [`unknown_bitmap`] and is freed once.
    unsafe fn release_bitmap(handle: *mut c_void) {
        // SAFETY: the caller's contract.
        unsafe { drop(Box::from_raw(handle.cast::<i32>())) };
    }

    #[test]
    fn a_window_owns_its_offscreen_target() {
        for kind in [Kind::Window, Kind::WindowVx] {
            let object = placed(kind);
            // The texture id is the counter's (1, 2, 3, ...; never 0), and the
            // object is the one that holds it.
            // SAFETY: the object is live.
            let texture = unsafe { (*object).texture() };
            assert!(texture > 0, "{kind:?} owns a target");
            // SAFETY: the object is freed once.
            unsafe { destroy(object) };
        }
        // The other kinds own none.
        for kind in [Kind::Sprite, Kind::Plane, Kind::Viewport] {
            let object = placed(kind);
            // SAFETY: the object is live.
            assert_eq!(unsafe { (*object).texture() }, 0);
            // SAFETY: the object is freed once.
            unsafe { destroy(object) };
        }
    }

    #[test]
    fn the_windowskin_and_contents_have_the_bitmap_rule() {
        let object = placed(Kind::Window);
        let skin = unknown_bitmap(i32::MAX);
        let contents = unknown_bitmap(i32::MAX - 1);
        // SAFETY: the object and the handles are live for the calls.
        unsafe {
            // A handle the store does not know is a disposed bitmap: it clears
            // the slot instead of being kept.
            set_reference(object, refs::WINDOWSKIN, skin);
            assert_eq!(reference(object, refs::WINDOWSKIN), ptr::null_mut());
            set_reference(object, refs::CONTENTS, contents);
            assert_eq!(reference(object, refs::CONTENTS), ptr::null_mut());
            // The cursor rectangle is a plain assignment.
            set_reference(object, refs::WINDOWSKIN, ptr::null_mut());
            assert_eq!(reference(object, refs::WINDOWSKIN), ptr::null_mut());
        }
        // SAFETY: each handle is freed once, the object after them.
        unsafe {
            release_bitmap(skin);
            release_bitmap(contents);
            destroy(object);
        }
    }

    #[test]
    fn a_windows_frame_is_described_in_parts() {
        let record = hosted_window(Kind::Window);
        let cursor = value(ValueKind::Rect, [0.0, 0.0, 64.0, 24.0]);
        // SAFETY: the record and the rectangle are alive for the calls.
        let cursor_raw = unsafe { raw(cursor) };
        // SAFETY: as above.
        unsafe {
            hosted_set(record, ruby_prop::WIDTH, 64.0);
            hosted_set(record, ruby_prop::HEIGHT, 48.0);
            hosted_set_reference(record, refs::CURSOR_RECT, cursor_raw);
        }
        // With no windowskin there is no base and no controls, whatever the
        // cursor rectangle says (the C++ returned before it filled a frame).
        assert_eq!(part_items(record, 0), 0);
        assert_eq!(part_items(record, 1), 0);

        // The cursor rectangle moves in place, as `cursor_rect.set` does: the
        // frame the host gathers sees the new size, and still draws nothing
        // without a skin.
        values().set_channel(cursor, 2, 32.0);
        assert_eq!(part_items(record, 1), 0, "still no skin");

        // SAFETY: the handle is alive and freed once; the record after it.
        unsafe { hosted_destroy(record) };
        release(cursor);
    }

    #[test]
    fn rgss3_windows_draw_one_part_and_rgss1_windows_two() {
        let rgss1 = hosted_window(Kind::Window);
        let rgss3 = hosted_window(Kind::WindowVx);
        // No windowskin and no contents: neither kind draws anything, in any
        // part — and part 1 of an RGSS2/3 window is not a part at all.
        for part in [0, 1] {
            assert_eq!(part_items(rgss1, part), 0);
            assert_eq!(part_items(rgss3, part), 0);
        }
        // An RGSS1 window is two scene elements; the RGSS2/3 one is one.
        // SAFETY: both records are live.
        let (two, one) = unsafe {
            (
                (*rgss1).controls.is_some() as u8 + 1,
                (*rgss3).controls.is_some() as u8 + 1,
            )
        };
        assert_eq!(two, 2);
        assert_eq!(one, 1);
        // SAFETY: both records are freed once.
        unsafe {
            hosted_destroy(rgss1);
            hosted_destroy(rgss3);
        }
    }

    #[test]
    fn a_null_window_is_answered_without_items() {
        let mut count = 7usize;
        // SAFETY: every call documents a null record as "nothing to do".
        let answered = unsafe { describe_hosted(ptr::null_mut(), 0, &mut count) };
        assert!(answered.is_null());
        assert_eq!(count, 7, "nothing was written");
    }
}

/* ---- a window's two elements: the plan, the lists and the disposal ------ */

/// An RGSS1 window is *two* scene elements of one record — its base at z and
/// its controls at z + 2 — and the plan says which piece each entry draws.
/// These are the calls behind `Window`: what the frame's plan and the two
/// lifetime lists (a viewport's RGSS1 children, the live disposables) hand the
/// engine, and what a disposal takes out of them. The pixels are the runner's
/// `windows.rb`; the lifetime a script sees is `dispose.rb`.
mod window_elements {
    use super::*;
    use susanoo_ruby::scene::Kind as SceneKind;
    use susanoo_ruby::window::WindowObjects;

    /// A window record, made the way `WindowObjects::create` makes one.
    fn window(kind: SceneKind, scene: *mut Scene, joins_child: bool) -> *mut Hosted {
        install_values();
        HOST_WINDOWS
            .create(kind, scene.cast(), joins_child, None)
            .cast()
    }

    fn cascade(scene: *const Scene) -> Vec<*mut c_void> {
        // SAFETY: the scene is live for the call.
        unsafe { owners(|out, capacity| scene_cascade_plan(scene, out, capacity)) }
    }

    fn planned(scene: *const Scene, version: i32) -> Vec<SceneEntry> {
        entry_plan(scene, version)
    }

    #[test]
    fn an_rgss1_window_is_a_base_and_controls_at_z_plus_two() {
        // SAFETY: the owner is only handed back; the version is the process's.
        unsafe { set_version(1) };
        let scene = new_scene(1);
        let record = window(SceneKind::Window, scene, false);
        // SAFETY: the record is live.
        let hosted = unsafe { &*record };

        // The base is the record's first element, at the window's z; the
        // controls are the second, two layers above, and draw part 1.
        assert_eq!(hosted.element.get(element::Z), 0.0);
        assert_eq!(hosted.element.part(), element::PART_BASE);
        let controls = hosted
            .controls
            .as_ref()
            .expect("RGSS1 windows have controls");
        assert_eq!(controls.get(element::Z), 2.0);
        assert_eq!(controls.part(), element::PART_CONTROLS);

        // Both are members of the scene, and both plan entries name the record:
        // the base first (lower z), with the drawable flag, then the controls
        // with the flag and the part.
        assert_eq!(members(scene), vec![record.cast(), record.cast()]);
        let plan = planned(scene, 1);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].owner, record.cast());
        assert_eq!(plan[0].kind, HOST);
        assert_eq!(plan[0].flags, DRAWABLE);
        assert_eq!(plan[1].owner, record.cast());
        assert_eq!(plan[1].kind, HOST);
        assert_eq!(
            plan[1].flags,
            DRAWABLE | (element::PART_CONTROLS << element::PART_SHIFT)
        );

        // One record, one disposable: `Graphics::reset` reaches a window once,
        // not once per element.
        assert_eq!(
            disposables_now()
                .iter()
                .filter(|owner| **owner == record.cast())
                .count(),
            1
        );

        // `z=` moves both elements (`Window::setZ`) in one call.
        // SAFETY: the record is live.
        unsafe { hosted_set(record, ruby_prop::Z, 10.0) };
        assert_eq!(hosted.element.get(element::Z), 10.0);
        assert_eq!(controls.get(element::Z), 12.0);

        // `visible=` hides both: a hidden element leaves the plan and stays a
        // member (`Window::setVisible`).
        // SAFETY: as above.
        unsafe { hosted_set(record, ruby_prop::VISIBLE, 0.0) };
        assert!(planned(scene, 1).is_empty());
        assert_eq!(members(scene).len(), 2, "a hidden window is still a member");
        // SAFETY: as above.
        unsafe { hosted_set(record, ruby_prop::VISIBLE, 1.0) };
        assert_eq!(planned(scene, 1).len(), 2);

        // SAFETY: the record and the scene are live and freed once.
        unsafe {
            hosted_destroy(record);
            scene_destroy(scene);
        }
    }

    #[test]
    fn an_rgss3_window_is_one_element_at_a_hundred() {
        // SAFETY: the version is the process's; it is put back at the end.
        unsafe { set_version(3) };
        let scene = new_scene(1);
        // RGSS3's constructor takes the box; the elements are the object's.
        let record: *mut Hosted = HOST_WINDOWS
            .create(SceneKind::WindowVx, scene.cast(), false, Some([1, 2, 3, 4]))
            .cast();
        // SAFETY: the record is live.
        let hosted = unsafe { &*record };
        assert!(
            hosted.controls.is_none(),
            "RGSS2/3 windows draw in one part"
        );
        // `DEF_Z` and `DEF_SPRITE_Y` for RGSS3.
        assert_eq!(hosted.element.get(element::Z), 100.0);
        assert_eq!(hosted.element.get(element::SPRITE_Y), f64::from(i32::MAX));
        let object = hosted.object.as_ref().expect("just made");
        assert_eq!(object.get(window_vx::Prop::X as i32), 1.0);
        assert_eq!(object.get(window_vx::Prop::Y as i32), 2.0);
        assert_eq!(object.get(window_vx::Prop::Width as i32), 3.0);
        assert_eq!(object.get(window_vx::Prop::Height as i32), 4.0);
        assert_eq!(members(scene), vec![record.cast()]);
        let plan = planned(scene, 3);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].flags, DRAWABLE, "one element, part 0");

        // SAFETY: the record and the scene are live and freed once; the version
        // goes back to the one the other tests assume.
        unsafe {
            hosted_destroy(record);
            scene_destroy(scene);
            set_version(1);
        }
    }

    #[test]
    fn a_window_moves_both_elements_between_viewports_and_leaves_no_orphan() {
        // SAFETY: the version is the process's.
        unsafe { set_version(1) };
        let a = new_scene(1);
        let b = new_scene(2);
        // SAFETY: both scenes are live.
        unsafe {
            scene_set_rect(a, 1, 2, 3, 4);
            scene_set_rect(b, 10, 20, 30, 40);
        }
        let record = window(SceneKind::Window, a, true);

        // A viewport's cascade holds both children, in join order; disposing
        // the window through them disposes the record once (the second entry is
        // a no-op), which is why the plan may name it twice.
        assert_eq!(cascade(a), vec![record.cast(), record.cast()]);

        // `viewport=` is one call: both elements leave the old scene and child
        // list, join the new ones and take its geometry.
        // SAFETY: both scenes are live.
        unsafe { hosted_set_viewport(record, b, true) };
        assert!(members(a).is_empty());
        assert!(cascade(a).is_empty());
        assert_eq!(members(b), vec![record.cast(), record.cast()]);
        assert_eq!(cascade(b), vec![record.cast(), record.cast()]);
        // SAFETY: the record is live.
        assert_eq!(
            unsafe { (*record).object.as_ref().expect("live").geometry() },
            susanoo_scene::scene::Geometry {
                rect: [10, 20, 30, 40],
                orig: [0, 0]
            }
        );

        // A disposal takes *both* elements out of both lists, and a second one
        // is a no-op; no element is left naming the scene or its child list.
        // SAFETY: the record is live.
        unsafe {
            dispose_hosted(record.cast());
            dispose_hosted(record.cast());
        }
        assert!(members(b).is_empty());
        assert!(cascade(b).is_empty());
        // SAFETY: the record is live until `hosted_destroy`.
        let hosted = unsafe { &*record };
        assert_eq!(hosted.element.scene(), 0);
        assert_eq!(hosted.element.child_of(), 0);
        let controls = hosted.controls.as_ref().expect("still recorded");
        assert_eq!(controls.scene(), 0);
        assert_eq!(controls.child_of(), 0);

        // The scene may go before the record: nothing is left to point at it.
        // SAFETY: every record is live and each is freed once.
        unsafe {
            scene_destroy(b);
            scene_destroy(a);
            hosted_destroy(record);
        }
    }

    #[test]
    fn a_hidden_viewport_leaves_a_window_in_the_plan_without_the_flag() {
        // A C++ `Window::draw()` read no viewport visibility, so hiding a
        // viewport never hid a window; the plan entry loses the drawable bit
        // and the host still describes the frame.
        // SAFETY: the version is the process's.
        unsafe { set_version(1) };
        let screen = new_scene(1);
        // SAFETY: the caller's contract of `hosted_create_viewport`.
        let viewport = unsafe { hosted_create_viewport(screen, Some([0, 0, 64, 64])) };
        // SAFETY: the record is live, and so is the scene it owns.
        let inner = unsafe { (*viewport).inner_scene() };
        let record = window(SceneKind::Window, inner, true);
        // SAFETY: every record is live.
        unsafe {
            let element = (*viewport).element.as_ref() as *const Element as *mut Element;
            element_set(element, VISIBLE, 0.0);
        }
        let plan = planned(inner, 1);
        assert_eq!(plan.len(), 2, "a hidden viewport hides no window");
        assert!(plan.iter().all(|entry| entry.flags & DRAWABLE == 0));
        assert_eq!(plan[1].flags, element::PART_CONTROLS << element::PART_SHIFT);

        // SAFETY: every record is live and each is freed once.
        unsafe {
            hosted_destroy(record);
            hosted_destroy(viewport);
            scene_destroy(screen);
        }
    }
}

/* ---- a Tilemap: the objects it points at, and its layers ---------------- */

/// RGSS1's Tilemap after the wave that moved its references and its frame into
/// the host: the tileset, the seven autotiles, the tables, the colour and tone
/// are the host's references, and the frame of every layer is gathered from
/// them. The pixels themselves are the runner's `tilemap` case
/// (`tests/runner/cases/tilemap.rb`); these are the calls behind it.
mod tilemap_frame {
    use super::*;
    use susanoo_ruby::values::{Handle, ValueObjects};
    use susanoo_scene::object::SCENE_GEOMETRY_BASE;
    use susanoo_scene::refs;

    /// A Tilemap in the engine's 640x480 scene.
    fn object() -> *mut Object {
        // SAFETY: every call documents what it needs.
        unsafe {
            let object = create(Kind::Tilemap as i32);
            set(object, SCENE_GEOMETRY_BASE + 2, 640.0);
            set(object, SCENE_GEOMETRY_BASE + 3, 480.0);
            object
        }
    }

    /// The value objects a tilemap's colour and tone are read through.
    fn values() -> &'static dyn ValueObjects {
        susanoo_ruby::values::install(&crate::values_host::HOST_VALUES);
        susanoo_ruby::values::get()
    }

    fn value(kind: ValueKind, channels: [f64; 4]) -> Handle {
        values()
            .make(kind, Some(channels))
            .expect("the host makes a value object")
    }

    /// # Safety
    /// The handle stays alive while the pointer is used, and is not released.
    unsafe fn raw(handle: Handle) -> *mut c_void {
        // SAFETY: the caller keeps the handle alive.
        unsafe { handle.raw() }
    }

    fn release(handle: Handle) {
        // SAFETY: the handle came from `value` and is released once.
        unsafe { values().destroy(handle) };
    }

    /// A `Bitmap *` for an id the store does not know: the handle is one `i32`.
    fn unknown_bitmap(id: i32) -> *mut c_void {
        Box::into_raw(Box::new(id)).cast()
    }

    /// # Safety
    /// The pointer came from [`unknown_bitmap`] and is freed once.
    unsafe fn release_bitmap(handle: *mut c_void) {
        // SAFETY: the caller's contract.
        unsafe { drop(Box::from_raw(handle.cast::<i32>())) };
    }

    /// The items `tilemap_items` answers for one layer.
    fn items(object: *mut Object, layer: i32) -> usize {
        let mut count = 0;
        // SAFETY: the object is live and `count` holds one usize.
        unsafe { tilemap_items(object, layer, &mut count) };
        count
    }

    fn layer_count(object: *mut Object) -> i32 {
        let mut out = [0i32; 6];
        // SAFETY: the object is live and `out` has room for two triples.
        unsafe { layers(object, out.as_mut_ptr(), 2) }
    }

    #[test]
    fn the_tilemaps_objects_are_the_hosts_and_a_bitmap_has_its_rule() {
        let object = object();
        let colour = value(ValueKind::Color, [0.0, 0.0, 255.0, 255.0]);
        let tone = value(ValueKind::Tone, [0.0, -255.0, 0.0, 0.0]);
        // SAFETY: the object and the values are alive for the calls.
        let (colour_raw, tone_raw) = unsafe { (raw(colour), raw(tone)) };
        // The value objects and the tables are plain references.
        // SAFETY: as above; the tables are opaque handles nothing dereferences.
        unsafe {
            set_reference(object, refs::COLOR, colour_raw);
            set_reference(object, refs::TONE, tone_raw);
            set_reference(object, refs::MAP_DATA, 0x4000 as *mut c_void);
            set_reference(object, refs::PRIORITIES, 0x4001 as *mut c_void);
            set_reference(object, refs::FLASH_DATA, 0x4002 as *mut c_void);
            assert_eq!(reference(object, refs::COLOR), colour_raw);
            assert_eq!(reference(object, refs::TONE), tone_raw);
            assert_eq!(reference(object, refs::MAP_DATA), 0x4000 as *mut c_void);
            // Legacy slot names still name nothing of a tilemap.
            assert_eq!(reference(object, refs::BITMAP), ptr::null_mut());
        }

        // A bitmap the store does not know is no bitmap (`nullOrDisposed`): the
        // slot stays empty instead of naming it.
        let nowhere = unknown_bitmap(i32::MAX);
        // SAFETY: as above; the handle is never dereferenced by the host.
        unsafe {
            set_reference(object, refs::TILESET, nowhere);
            assert_eq!(reference(object, refs::TILESET), ptr::null_mut());
            for index in 0..7 {
                let which = refs::AUTOTILE_0 + index;
                set_reference(object, which, nowhere);
                assert_eq!(reference(object, which), ptr::null_mut());
            }
            // Each slot is separate: a live-looking address would be kept, so
            // the rule is the bitmap's, not "anything clears".
            assert_eq!(reference(object, refs::AUTOTILE_0 + 6), ptr::null_mut());
        }

        // SAFETY: each handle is freed once, the object after them.
        unsafe {
            release_bitmap(nowhere);
            destroy(object);
        }
        release(colour);
        release(tone);
    }

    #[test]
    fn a_tilemap_without_a_tileset_draws_nothing_on_any_layer() {
        let object = object();
        for layer in [-1, 0, 5, 20] {
            assert_eq!(items(object, layer), 0, "no tileset, no tiles");
        }
        assert_eq!(layer_count(object), 0, "and no layer to draw");
        // SAFETY: the object is live and freed once.
        unsafe { destroy(object) };
    }

    #[test]
    fn the_geometry_the_frame_takes_is_the_scenes() {
        let object = object();
        // SAFETY: the object is live and the geometry properties are the scene's
        // (the engine pushes them from `GroundLayer::onGeometryChange`).
        let object_ref = unsafe { &*object };
        assert_eq!(object_ref.geometry().rect, [0, 0, 640, 480]);
        // SAFETY: as above; a geometry change goes through `set`.
        unsafe { set(object, SCENE_GEOMETRY_BASE, 7.0) };
        assert_eq!(object_ref.geometry().rect[0], 7);
        // SAFETY: the object is live and freed once.
        unsafe { destroy(object) };
    }

    #[test]
    fn a_null_tilemap_or_count_is_answered_instead_of_unwinding() {
        let mut count = 3usize;
        // SAFETY: a null handle is "nothing to do", as documented.
        let answered = unsafe { tilemap_items(ptr::null_mut(), -1, &mut count) };
        assert!(answered.is_null());
        assert_eq!(count, 3, "nothing was written");
        // SAFETY: a null count is the same.
        let answered = unsafe { tilemap_items(ptr::null_mut(), 0, ptr::null_mut()) };
        assert!(answered.is_null());
    }
}

/// A VX tilemap's nine images and three tables, and the frame gathered from
/// them: what the engine's `TilemapVXPrivate` used to hold itself is the host's
/// now.
mod tilemap_vx_frame {
    use super::*;
    use susanoo_scene::object::SCENE_GEOMETRY_BASE;
    use susanoo_scene::refs;
    use susanoo_scene::table::Table;

    /// A VX Tilemap in the engine's 640x480 scene.
    fn object() -> *mut Object {
        // SAFETY: every call documents what it needs.
        unsafe {
            let object = create(Kind::TilemapVx as i32);
            set(object, SCENE_GEOMETRY_BASE + 2, 640.0);
            set(object, SCENE_GEOMETRY_BASE + 3, 480.0);
            object
        }
    }

    /// A `Bitmap *` for an id the store does not know: the handle is one `i32`.
    fn unknown_bitmap(id: i32) -> *mut c_void {
        Box::into_raw(Box::new(id)).cast()
    }

    /// # Safety
    /// The pointer came from [`unknown_bitmap`] and is freed once.
    unsafe fn release_bitmap(handle: *mut c_void) {
        // SAFETY: the caller's contract.
        unsafe { drop(Box::from_raw(handle.cast::<i32>())) };
    }

    /// The items `tilemap_vx_items` answers for one layer.
    fn items(object: *mut Object, layer: i32) -> usize {
        let mut count = 0;
        // SAFETY: the object is live and `count` holds one usize.
        unsafe { tilemap_vx_items(object, layer, &mut count) };
        count
    }

    #[test]
    fn an_image_is_the_hosts_and_has_the_bitmap_rule() {
        let object = object();
        let nowhere = unknown_bitmap(i32::MAX);
        // SAFETY: the object and the handle are live for the calls; nothing
        // here is dereferenced.
        unsafe {
            // The nine images and the three tables are plain references.
            set_reference(object, refs::FLAGS, 0x4000 as *mut c_void);
            set_reference(object, refs::MAP_DATA, 0x4001 as *mut c_void);
            set_reference(object, refs::FLASH_DATA, 0x4002 as *mut c_void);
            assert_eq!(reference(object, refs::FLAGS), 0x4000 as *mut c_void);
            assert_eq!(reference(object, refs::MAP_DATA), 0x4001 as *mut c_void);
            assert_eq!(reference(object, refs::FLASH_DATA), 0x4002 as *mut c_void);
            // A tilemap's legacy slots still name nothing of a VX tilemap.
            assert_eq!(reference(object, refs::TILESET), ptr::null_mut());

            // A bitmap the store does not know is no bitmap (`nullOrDisposed`):
            // the slot stays empty instead of naming it.
            for index in 0..9 {
                let which = refs::VX_BITMAP_0 + index;
                set_reference(object, which, nowhere);
                assert_eq!(reference(object, which), ptr::null_mut(), "image {index}");
            }
            assert_eq!(reference(object, refs::VX_BITMAP_8), ptr::null_mut());
        }
        // SAFETY: each handle is freed once, the object after them.
        unsafe {
            release_bitmap(nowhere);
            destroy(object);
        }
    }

    #[test]
    fn the_atlas_is_the_objects_own_texture() {
        let object = object();
        // SAFETY: the object is live and freed once.
        unsafe {
            let atlas = (*object).texture();
            assert!(atlas > 0, "the host hands the atlas out when it is made");
            destroy(object);
        }
    }

    #[test]
    fn a_tilemap_without_a_map_draws_nothing_on_either_layer() {
        let object = object();
        assert_eq!(items(object, 0), 0, "the ground: no map, no tiles");
        assert_eq!(items(object, 1), 0, "the layer over the player: none");
        // SAFETY: the object is live and freed once.
        unsafe { destroy(object) };
    }

    #[test]
    fn the_frame_is_gathered_from_the_map_the_host_holds() {
        // Tile 1 is the first B tile, one cell down and right of the origin.
        let mut map = Table::new(21, 18, 3);
        map.set(1, 3, 4, 0);
        let object = object();
        // SAFETY: the object and the table are alive for the calls.
        unsafe {
            set_reference(
                object,
                refs::MAP_DATA,
                (&mut map as *mut Table).cast::<c_void>(),
            );
            prepare(object, ptr::null());
            assert_eq!(items(object, 0), 1, "one tile on the ground");
            assert_eq!(items(object, 1), 0, "nothing over the player");
        }
        // SAFETY: the object is freed once; the map stays the test's.
        unsafe { destroy(object) };
    }

    #[test]
    fn the_geometry_the_frame_takes_is_the_scenes() {
        let object = object();
        // SAFETY: the object is live and the geometry properties are the scene's
        // (the engine pushes them from the ground element's
        // `onGeometryChange`).
        let object_ref = unsafe { &*object };
        assert_eq!(object_ref.geometry().rect, [0, 0, 640, 480]);
        // SAFETY: as above; a geometry change goes through `set`.
        unsafe { set(object, SCENE_GEOMETRY_BASE, 7.0) };
        assert_eq!(object_ref.geometry().rect[0], 7);
        // SAFETY: the object is live and freed once.
        unsafe { destroy(object) };
    }

    #[test]
    fn a_null_tilemap_or_count_is_answered_instead_of_unwinding() {
        let mut count = 3usize;
        // SAFETY: a null handle is "nothing to do", as documented.
        let answered = unsafe { tilemap_vx_items(ptr::null_mut(), 0, &mut count) };
        assert!(answered.is_null());
        assert_eq!(count, 3, "nothing was written");
        // SAFETY: a null count is the same.
        let answered = unsafe { tilemap_vx_items(ptr::null_mut(), 1, ptr::null_mut()) };
        assert!(answered.is_null());
    }
}

/// The table's layout is the header's: one function pointer per field, in
/// `MkxpzHostScene`'s order (the old host ABI), so a field added on one side
/// only is visible here instead of shifting every call after it.
#[test]
fn the_table_has_the_headers_layout() {
    use std::mem::{offset_of, size_of};
    let word = size_of::<usize>();
    // `windowItems` is gone with the C++ window facades: a hosted window's
    // parts come from `describeHosted`, whose flags name the part. The two
    // viewport entries that took the host's `Object` (and `sceneSetElement`,
    // whose only caller was the C++ viewport) are gone with the C++ viewport
    // facade; the hosted viewport's three calls are appended at the end.
    assert_eq!(size_of::<HostScene>(), 54 * word);
    assert_eq!(offset_of!(HostScene, create), 0);
    assert_eq!(offset_of!(HostScene, describe), 5 * word);
    assert_eq!(offset_of!(HostScene, flash_state), 14 * word);
    assert_eq!(offset_of!(HostScene, scene_plan), 28 * word);
    assert_eq!(offset_of!(HostScene, own_items), 31 * word);
    assert_eq!(offset_of!(HostScene, scene_set_orig_axis), 32 * word);
    assert_eq!(offset_of!(HostScene, tilemap_items), 33 * word);
    assert_eq!(offset_of!(HostScene, tilemap_vx_items), 34 * word);
    assert_eq!(offset_of!(HostScene, disposable_create), 35 * word);
    assert_eq!(offset_of!(HostScene, disposables), 39 * word);
    assert_eq!(offset_of!(HostScene, element_join_child), 40 * word);
    assert_eq!(offset_of!(HostScene, scene_cascade_plan), 42 * word);
    assert_eq!(offset_of!(HostScene, describe_hosted), 43 * word);
    assert_eq!(offset_of!(HostScene, set_hosted_geometry), 44 * word);
    assert_eq!(offset_of!(HostScene, dispose_hosted), 45 * word);
    assert_eq!(offset_of!(HostScene, engine_sprite), 46 * word);
    assert_eq!(offset_of!(HostScene, free_engine_sprite), 47 * word);
    assert_eq!(offset_of!(HostScene, hosted_scene), 48 * word);
    assert_eq!(offset_of!(HostScene, hosted_viewport_sync), 49 * word);
    assert_eq!(offset_of!(HostScene, hosted_viewport_items), 50 * word);
    // The tilemap prepare is appended after them: the record list `Graphics`
    // walks and the call that prepares one.
    assert_eq!(offset_of!(HostScene, prepared), 51 * word);
    assert_eq!(offset_of!(HostScene, prepare_hosted), 52 * word);
    // The geometry change the frame host and the screen's `Scene` ask for is
    // appended after them: one loop, in Rust, instead of the engine's copy.
    assert_eq!(offset_of!(HostScene, scene_notify_geometry), 53 * word);
}

/* ---- the disposable registry and a viewport's children ---------------- */

/// A disposable record and the engine object it stands for, freed after the
/// test.
struct Record {
    handle: *mut Disposable,
    owner: *mut c_void,
}

impl Record {
    fn new(owner: *mut c_void) -> Self {
        // SAFETY: the owner is only ever handed back.
        let handle = unsafe { disposable_create(owner) };
        Self { handle, owner }
    }

    /// The engine object the registry hands out (`MkxpzHostScene::disposables`
    /// writes owners, not records).
    fn owner(&self) -> *mut c_void {
        self.owner
    }

    fn disposed(&self) -> bool {
        // SAFETY: the record is live.
        unsafe { disposable_disposed(self.handle) != 0 }
    }

    fn mark(&self) {
        // SAFETY: the record is live.
        unsafe { disposable_mark_disposed(self.handle) }
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        // SAFETY: the record came from `disposable_create` and is freed once.
        unsafe { disposable_destroy(self.handle) }
    }
}

/// Every live owner, in creation order, as `Graphics::reset` sees them.
fn disposables_now() -> Vec<*mut c_void> {
    // SAFETY: the fill's contract (out holds `capacity` pointers).
    unsafe { owners(|out, capacity| disposables(out, capacity)) }
}

#[test]
fn the_registry_hands_out_the_live_disposables_in_creation_order() {
    // The registry is process-wide (the engine's `Graphics::reset` list was),
    // and the other tests may register records while this one runs, so every
    // fact here is about *this* test's three records and never about the whole
    // list: they are appended in creation order and removed one by one.
    let first = Record::new(engine_object(1));
    let second = Record::new(engine_object(2));
    let third = Record::new(engine_object(3));
    let (raw_first, raw_second, raw_third) = (first.owner(), second.owner(), third.owner());

    let live = disposables_now();
    let at = |raw: *mut c_void| {
        live.iter()
            .position(|owner| *owner == raw)
            .expect("a live record is in the registry")
    };
    assert!(at(raw_first) < at(raw_second));
    assert!(at(raw_second) < at(raw_third));

    // The flag is `disposed?`: false until it is set. Setting it does not
    // unregister (a disposed object is destroyed later, by the GC), but the
    // plan leaves it out: `Graphics::reset` asks again after every disposal
    // and takes the first live entry, so a disposed one is no work.
    assert!(!first.disposed() && !second.disposed() && !third.disposed());
    second.mark();
    assert!(!first.disposed());
    assert!(second.disposed());
    assert!(!third.disposed());
    let live = disposables_now();
    assert!(
        !live.contains(&raw_second),
        "a disposed record is no work for Graphics::reset"
    );

    // A destroyed record leaves the list and leaves the others alone.
    drop(second);
    let live = disposables_now();
    assert!(!live.contains(&raw_second));
    assert!(live.contains(&raw_first));
    assert!(live.contains(&raw_third));
    // The two that are left keep their order.
    assert!(
        live.iter().position(|owner| *owner == raw_first)
            < live.iter().position(|owner| *owner == raw_third)
    );
    drop(first);
    drop(third);
    let live = disposables_now();
    assert!(!live.contains(&raw_first));
    assert!(!live.contains(&raw_third));
}

#[test]
fn a_null_disposable_handle_is_disposed_and_ignored() {
    // SAFETY: a null handle is "nothing left to use", as documented.
    assert_eq!(unsafe { disposable_disposed(ptr::null()) }, 1);
    // SAFETY: as above; the setters ignore it.
    unsafe {
        disposable_mark_disposed(ptr::null_mut());
        disposable_destroy(ptr::null_mut());
    }
}

#[test]
fn the_cascade_plan_is_the_join_order_and_survives_the_viewport() {
    let owner_viewport = engine_object(1);
    // SAFETY: the owner is only handed back.
    let viewport = unsafe { scene_create(owner_viewport) };
    let owner_a = engine_object(2);
    let owner_b = engine_object(3);
    // SAFETY: the owners are only handed back.
    let (a, b) = unsafe { (element_create(owner_a, 0, 0), element_create(owner_b, 0, 0)) };
    // A child is a member and a child: the engine's element constructor
    // registers, then joins.
    // SAFETY: every record is live.
    unsafe {
        scene_insert(viewport, b);
        scene_insert(viewport, a);
        element_join_child(b, viewport);
        element_join_child(a, viewport);
    }
    // The plan is join order, which is not the member order here.
    // SAFETY: as above.
    let plan = unsafe { owners(|out, capacity| scene_cascade_plan(viewport, out, capacity)) };
    assert_eq!(plan, vec![owner_b, owner_a]);
    assert_eq!(members(viewport), vec![owner_b, owner_a]);

    // A child that leaves is no longer in the plan; leaving again is nothing.
    // SAFETY: as above.
    unsafe {
        element_leave_child(b);
        element_leave_child(b);
    }
    // SAFETY: as above.
    let plan = unsafe { owners(|out, capacity| scene_cascade_plan(viewport, out, capacity)) };
    assert_eq!(plan, vec![owner_a]);

    // A reparent is one join: the child moves to the end of the new list and is
    // gone from the old one.
    let owner_other = engine_object(4);
    // SAFETY: the owner is only handed back.
    let other = unsafe { scene_create(owner_other) };
    // SAFETY: every record is live.
    unsafe {
        element_join_child(a, other);
        element_join_child(b, other);
    }
    // SAFETY: as above.
    let plan = unsafe { owners(|out, capacity| scene_cascade_plan(viewport, out, capacity)) };
    assert!(plan.is_empty());
    // SAFETY: as above.
    let plan = unsafe { owners(|out, capacity| scene_cascade_plan(other, out, capacity)) };
    assert_eq!(plan, vec![owner_a, owner_b]);

    // The viewport goes first: both children forget it, so a child's own
    // destructor leaves nothing to do (no dangling record is reached).
    // SAFETY: every record is live.
    unsafe {
        scene_destroy(other);
        element_leave_child(a);
        element_leave_child(b);
        // A destroyed element leaves the list it was in, too.
        scene_insert(viewport, a);
        element_join_child(a, viewport);
        element_destroy(a);
        scene_destroy(viewport);
        element_destroy(b);
    }
}

/* ---- a Rust-owned element in the lists the engine walks ---------------- */

/// The plan entries of a scene, with their kinds and flags: what decides
/// whether the engine calls a facade's virtual or the host's own description.
fn entry_plan(scene: *const Scene, version: i32) -> Vec<SceneEntry> {
    // SAFETY: the scene is live for the call.
    unsafe { entries(|out, capacity| scene_plan(scene, version, out, capacity)) }
}

#[test]
fn a_hosted_member_is_planned_through_the_host_and_a_hidden_viewport_hides_it() {
    let screen = new_scene(1);
    // A real viewport record owns the scene its members register in; the plane
    // is one of its members.
    // SAFETY: the caller's contract of `hosted_create_viewport`.
    let viewport = unsafe { hosted_create_viewport(screen, Some([0, 0, 64, 64])) };
    // SAFETY: the record is live, and so is the scene it owns.
    let scene = unsafe { (*viewport).inner_scene() };
    // SAFETY: the owner is only handed back.
    // SAFETY: the caller's contract of `hosted_create`.
    let hosted = unsafe { hosted_create(Kind::Plane, scene, false) };
    // SAFETY: the record is live.
    let presented = unsafe { &*hosted };
    let record = hosted as *mut c_void;

    // The member list names the host's record, not a facade, and the plan
    // carries the flag the engine submits it with. With a visible viewport the
    // frame is drawable.
    assert_eq!(members(scene), vec![record]);
    let planned = entry_plan(scene, 1);
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].owner, record);
    assert_eq!(planned[0].kind, HOST);
    assert_eq!(planned[0].flags & DRAWABLE, DRAWABLE);

    // A viewport's own element is what its members' drawable depends on: hide
    // it and the same plan entry loses the flag (the `viewport->getVisible()`
    // a C++ plane read). The element stays in the plan: it is the element
    // itself that is still visible.
    // SAFETY: the record is live.
    let viewport_element =
        unsafe { (*viewport).element.as_ref() as *const Element as *mut Element };
    // SAFETY: the element record is live.
    unsafe { element_set(viewport_element, VISIBLE, 0.0) };
    let planned = entry_plan(scene, 1);
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].flags & DRAWABLE, 0);
    // SAFETY: the element record is live.
    unsafe { element_set(viewport_element, VISIBLE, 1.0) };
    let planned = entry_plan(scene, 1);
    assert_eq!(planned[0].flags & DRAWABLE, DRAWABLE);

    // The geometry the scene sends reaches the host object.
    // SAFETY: every record is live.
    unsafe {
        scene_set_rect(scene, 3, 5, 32, 16);
        let mut values = [0i32; 6];
        scene_geometry(scene, values.as_mut_ptr());
        set_hosted_geometry(record.cast(), values.as_ptr());
    }
    assert_eq!(
        presented.object.as_ref().expect("live").geometry(),
        susanoo_scene::scene::Geometry {
            rect: [3, 5, 32, 16],
            orig: [0, 0]
        }
    );

    // A disposed member leaves the plan and the member list; the second
    // disposal is a no-op and the record is released once, afterwards.
    // SAFETY: as above.
    unsafe {
        dispose_hosted(record.cast());
        dispose_hosted(record.cast());
    }
    assert!(members(scene).is_empty());
    assert!(entry_plan(scene, 1).is_empty());
    assert!(presented.object.is_none());
    assert!(presented.disposable.is_disposed());
    // SAFETY: the record was disposed and is freed once; the viewport record
    // owns the scene the plane was in, and the screen is the engine's.
    unsafe {
        hosted_destroy(record.cast());
        hosted_destroy(viewport);
        scene_destroy(screen);
    }
}

#[test]
fn a_hosted_element_and_a_facade_share_one_plan_in_draw_order() {
    let scene = new_scene(1);
    // A facade (the C++ elements that have not moved yet) and a hosted one in
    // the same scene: z decides, and each entry says how the engine reaches
    // it. This is the mixed list the plan exists for.
    let facade_owner = engine_object(2);
    // SAFETY: the owner is only handed back.
    let facade = unsafe { element_create(facade_owner, 5, 0) };
    // SAFETY: both records are live.
    let hosted = unsafe { hosted_create(Kind::Plane, scene, false) };
    let hosted_record = hosted as *mut c_void;
    // SAFETY: as above.
    unsafe {
        scene_insert(scene, facade);
        hosted_set(hosted, ruby_prop::Z, 9.0);
    }
    let planned = entry_plan(scene, 1);
    assert_eq!(planned.len(), 2);
    // The facade is first (z 5), the hosted plane second (z 9).
    assert_eq!(planned[0].kind, FACADE);
    assert_eq!(planned[0].owner, facade_owner);
    assert_eq!(planned[0].flags, 0, "a facade decides for itself");
    assert_eq!(planned[1].kind, HOST);
    assert_eq!(planned[1].owner, hosted_record);
    assert_eq!(planned[1].flags & DRAWABLE, DRAWABLE);

    // The hosted plane's z moves it in front of the facade.
    // SAFETY: the record is live.
    unsafe { hosted_set(hosted, ruby_prop::Z, 1.0) };
    let planned = entry_plan(scene, 1);
    assert_eq!(planned[0].kind, HOST);
    assert_eq!(planned[1].kind, FACADE);

    // SAFETY: every record is live and freed once.
    unsafe {
        hosted_destroy(hosted);
        element_destroy(facade);
        scene_destroy(scene);
    }
}

#[test]
fn a_hosted_plane_moves_between_viewports_with_its_child_link() {
    let owner_a = engine_object(1);
    let owner_b = engine_object(2);
    // SAFETY: the owners are only handed back.
    let (a, b) = unsafe { (scene_create(owner_a), scene_create(owner_b)) };
    // SAFETY: every record is live.
    unsafe { scene_set_rect(a, 1, 2, 3, 4) };
    // SAFETY: as above.
    // SAFETY: as above.
    let hosted = unsafe { hosted_create(Kind::Plane, a, true) };
    let record = hosted as *mut c_void;
    // SAFETY: as above.
    let plan_a = unsafe { owners(|out, capacity| scene_cascade_plan(a, out, capacity)) };
    assert_eq!(plan_a, vec![record]);
    assert!(
        members(a).contains(&record),
        "a plane is a member of its viewport's scene"
    );

    // SAFETY: the scene is live; the plane joins b's child list instead.
    unsafe {
        scene_set_rect(b, 10, 20, 30, 40);
        hosted_set_viewport(hosted, b, true);
    }
    // SAFETY: as above.
    let plan_a = unsafe { owners(|out, capacity| scene_cascade_plan(a, out, capacity)) };
    // SAFETY: as above.
    let plan_b = unsafe { owners(|out, capacity| scene_cascade_plan(b, out, capacity)) };
    assert!(plan_a.is_empty());
    assert_eq!(plan_b, vec![record]);
    assert!(members(a).is_empty());
    assert_eq!(members(b), vec![record]);
    // The geometry is the new scene's.
    // SAFETY: the record is live.
    let presented = unsafe { &*hosted };
    assert_eq!(
        presented.object.as_ref().expect("live").geometry(),
        susanoo_scene::scene::Geometry {
            rect: [10, 20, 30, 40],
            orig: [0, 0]
        }
    );

    // A plane with no viewport leaves both lists and draws in no scene.
    // SAFETY: every record is live.
    unsafe {
        hosted_set_viewport(hosted, ptr::null_mut(), false);
        assert!(members(b).is_empty());
        hosted_destroy(hosted);
        scene_destroy(a);
        scene_destroy(b);
    }
}

#[test]
fn a_hosted_disposable_is_listed_until_it_is_disposed() {
    let scene = new_scene(1);
    // SAFETY: the owner is only handed back.
    // SAFETY: the caller's contract of `hosted_create`.
    let hosted = unsafe { hosted_create(Kind::Plane, scene, false) };
    let record = hosted as *mut c_void;
    let listed = unsafe {
        entries(|out, capacity| disposables(out, capacity))
            .into_iter()
            .find(|entry| entry.owner == record)
    };
    let listed = listed.expect("a hosted element is in the registry");
    assert_eq!(listed.kind, HOST);

    // SAFETY: the record is live.
    unsafe { dispose_hosted(record.cast()) };
    let listed = unsafe {
        entries(|out, capacity| disposables(out, capacity))
            .into_iter()
            .any(|entry| entry.owner == record)
    };
    assert!(!listed, "a disposed record is no work for Graphics::reset");

    // SAFETY: the record is freed once.
    unsafe {
        hosted_destroy(record.cast());
        scene_destroy(scene);
    }
}

/* ---- a hosted sprite: the second class whose object is the host's ----- */

/// The host's value objects, which an engine-made sprite's `src_rect`, colour
/// and tone come from: the engine installs this table at start-up, and the
/// first install wins (it is the same table).
fn install_values() {
    susanoo_ruby::values::install(&crate::values_host::HOST_VALUES);
}

/// Whether any of the three objects an engine-made sprite draws with is
/// missing: a movie's sprites never run `initDynAttribs`, so they keep these.
fn presented_temps_missing(record: &Hosted) -> bool {
    record.temps.len() != 3
        || [refs::SRC_RECT, refs::COLOR, refs::TONE]
            .iter()
            .any(|&which| {
                record
                    .object
                    .as_ref()
                    .is_none_or(|object| object.reference(which) == 0)
            })
}

#[test]
fn a_hosted_sprite_keeps_the_y_the_scene_orders_by() {
    install_values();
    // RGSS2 and later order sprites of equal z by y; the element record keeps
    // the y the host worked out (`MKXPZ_SPRITE_SORT_Y`).
    // SAFETY: the owner is only handed back.
    unsafe { set_version(2) };
    let scene = new_scene(1);
    // SAFETY: the caller's contract of `hosted_create`.
    let hosted = unsafe { hosted_create(Kind::Sprite, scene, false) };
    // SAFETY: the record is live.
    unsafe {
        hosted_set(hosted, ruby_prop::Y, 42.0);
        assert_eq!((*hosted).element.get(element::SPRITE_Y), 42.0);
        assert_eq!(hosted_get(hosted, ruby_prop::Y), 42.0);
        assert_eq!(hosted_get(hosted, ruby_prop::X), 0.0);
    }

    // RGSS1 has no such tie-break: y orders nothing, and the element keeps 0.
    // SAFETY: as above.
    unsafe { set_version(1) };
    let second = new_scene(2);
    // SAFETY: as above.
    let early = unsafe { hosted_create(Kind::Sprite, second, false) };
    // SAFETY: the record is live.
    unsafe {
        hosted_set(early, ruby_prop::Y, 42.0);
        assert_eq!((*early).element.get(element::SPRITE_Y), 0.0);
        assert_eq!(hosted_get(early, ruby_prop::Y), 42.0);
    }

    // SAFETY: every record is live and each is freed once.
    unsafe {
        free_engine_sprite(hosted);
        free_engine_sprite(early);
        scene_destroy(scene);
        scene_destroy(second);
    }
}

#[test]
fn the_two_sprites_a_movie_shows_are_hosted_ones() {
    install_values();
    // SAFETY: the owner is only handed back.
    unsafe { set_version(1) };
    let scene = new_scene(1);
    // SAFETY: a null bitmap is no bitmap, and the scene is live.
    // SAFETY: a null bitmap is no bitmap, and the scene is live.
    let frame = unsafe { engine_sprite(scene, ptr::null_mut(), 1.5, 10, 20, 5001) };
    let letterbox = unsafe { engine_sprite(scene, ptr::null_mut(), 1.0, 0, 0, 4999) };
    assert!(!frame.is_null() && !letterbox.is_null());

    // The frame is the host's record: a HOST entry of the plan, at the z the
    // C++ gave it, with the zoom and the position `showEngineSprite` set and
    // the three objects an engine-made sprite draws with.
    let planned = entry_plan(scene, 1);
    assert_eq!(planned.len(), 2);
    assert!(planned.iter().all(|entry| entry.kind == HOST));
    assert!(planned.iter().any(|entry| entry.owner == frame.cast()));
    // SAFETY: both records are live.
    let frame_record = unsafe { &*frame };
    let object = frame_record.object.as_ref().expect("just made");
    assert_eq!(frame_record.element.get(element::Z), 5001.0);
    assert!(
        !presented_temps_missing(frame_record),
        "a src_rect, a colour and a tone"
    );
    assert_eq!(
        object.get(sprite::Prop::ZoomX as i32),
        1.5,
        "the movie's ratio is both zooms"
    );
    assert_eq!(object.get(sprite::Prop::X as i32), 10.0);
    assert_eq!(object.get(sprite::Prop::Y as i32), 20.0);

    // No bitmap, nothing to draw; the movie's frame is described by the host
    // rather than by a C++ `draw()`.
    let mut count = 0;
    // SAFETY: the record is live and `count` holds one usize.
    unsafe { describe_hosted(frame, 1, &mut count) };
    assert_eq!(count, 0);

    // A disposal frees what it drew with and leaves the member list; the record
    // is released once, afterwards.
    // SAFETY: as above.
    unsafe {
        free_engine_sprite(frame);
        free_engine_sprite(letterbox);
    }
    assert!(members(scene).is_empty());
    assert!(entry_plan(scene, 1).is_empty());
    // SAFETY: the scene is live and freed once.
    unsafe { scene_destroy(scene) };
}

#[test]
fn a_hosted_sprite_flashes_and_updates() {
    install_values();
    // SAFETY: the owner is only handed back.
    unsafe { set_version(1) };
    let scene = new_scene(1);
    // SAFETY: the caller's contract of `hosted_create`.
    let hosted = unsafe { hosted_create(Kind::Sprite, scene, false) };
    // SAFETY: the record is live.
    let presented = unsafe { &*hosted };
    assert_eq!(presented.flash.face(), flashable::Face::default());

    // `flash(color, duration)`: the colour is the tint as the renderer takes
    // it (channels / 255), and the alpha fades over the updates.
    let colour = susanoo_ruby::values::get()
        .make(ValueKind::Color, Some([0.0, 0.0, 255.0, 128.0]))
        .expect("the host makes a colour");
    // SAFETY: the handle is live for the call.
    let colour_raw = unsafe { colour.raw() };
    // SAFETY: the record is live; the colour too.
    unsafe {
        hosted_flash(hosted, colour_raw, 2);
    }
    let face = presented.flash.face();
    assert!(face.flashing);
    assert!(!face.hides);
    assert!((face.color[2] - 1.0).abs() < 1e-6, "255 / 255");
    // SAFETY: the record is live.
    unsafe { hosted_update(hosted) };
    assert!((presented.flash.color()[3] - 64.0 / 255.0).abs() < 1e-6);

    // The empty flash hides the sprite; an update beyond the duration ends it.
    // SAFETY: as above.
    unsafe {
        hosted_flash(hosted, ptr::null_mut(), 2);
        assert!(presented.flash.face().hides);
        hosted_update(hosted);
        hosted_update(hosted);
        hosted_update(hosted);
    }
    assert!(!presented.flash.face().flashing);

    // SAFETY: the value object and the record are released once.
    unsafe {
        values::get().destroy(colour);
        free_engine_sprite(hosted);
        scene_destroy(scene);
    }
}

#[test]
fn a_hosted_sprite_answers_its_source_rectangle_size() {
    install_values();
    // SAFETY: the owner is only handed back.
    unsafe { set_version(1) };
    let scene = new_scene(1);
    // SAFETY: the caller's contract of `hosted_create`.
    let hosted = unsafe { hosted_create(Kind::Sprite, scene, false) };
    // SAFETY: the record is live, and an empty rectangle before either.
    unsafe {
        assert_eq!(hosted_size(hosted), [0, 0]);
    }
    // The rectangle `Sprite#src_rect` wraps: `width` and `height` read it.
    let rect = susanoo_ruby::values::get()
        .make(ValueKind::Rect, Some([0.0, 0.0, 8.0, 4.0]))
        .expect("the host makes a rectangle");
    // SAFETY: the handle is live for the call.
    let rect_raw = unsafe { rect.raw() };
    // SAFETY: as above.
    unsafe {
        hosted_set_reference(hosted, refs::SRC_RECT, rect_raw);
        assert_eq!(hosted_size(hosted), [8, 4]);
    }

    // SAFETY: the value object and the record are released once (the rectangle
    // is still named by the record, which is released first).
    unsafe {
        free_engine_sprite(hosted);
        values::get().destroy(rect);
        scene_destroy(scene);
    }
}

#[test]
fn a_null_scene_answers_an_empty_cascade_plan() {
    // SAFETY: a null scene is "nothing to do", as documented.
    let counted = unsafe { scene_cascade_plan(ptr::null(), ptr::null_mut(), 0) };
    assert_eq!(counted, 0);
    // SAFETY: as above.
    unsafe {
        element_join_child(ptr::null_mut(), ptr::null_mut());
        element_leave_child(ptr::null_mut());
    }
}

/* ---- a tilemap: its layers, its views, its prepare and its cascade ------- */

/// Both `Tilemap`s after the wave that moved their classes, typed data, views
/// and constructors into Rust: one host record with one element per layer (the
/// ground and 21 z-layers, or the ground and the tiles over the player), the
/// prepare that settles them once a frame after the animated bitmaps were
/// updated, the `autotiles`/`bitmaps` views that name the slots, `viewport=`
/// moving every layer, and the disposal a viewport's cascade gives a tilemap
/// (none: the C++ cast to `Disposable` decided a layer was not one, so the
/// tilemap survives and only leaves the list). The pixels are the runner's
/// `tilemap.rb`; these are the calls behind it.
mod tilemap_layers {
    use super::*;
    use susanoo_ruby::scene::Kind as SceneKind;
    use susanoo_ruby::sprite::SpriteObjects;
    use susanoo_ruby::tilemap::{TilemapObjects, VX_BITMAPS, reference as tilemap_ref};

    /// The record list the prepare walks is the process's, so the tests that
    /// read it take this lock: one at a time, as the engine runs them.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A tilemap record, made the way `TilemapObjects::create` makes one.
    fn tilemap(kind: SceneKind, scene: *mut Scene, joins_child: bool) -> *mut Hosted {
        install_values();
        HOST_TILEMAPS.create(kind, scene.cast(), joins_child).cast()
    }

    /// The live records the engine prepares, in creation order.
    fn prepared_records() -> Vec<*mut c_void> {
        // SAFETY: the register is the host's own.
        unsafe { owners(|out, capacity| prepared(out, capacity)) }
    }

    fn cascade(scene: *const Scene) -> Vec<*mut c_void> {
        // SAFETY: the scene is live for the call.
        unsafe { owners(|out, capacity| scene_cascade_plan(scene, out, capacity)) }
    }

    /// One prepare, as the engine's `prepareTilemaps` runs it: a stack buffer
    /// for the refusal and the status back.
    fn prepare(record: *mut Hosted) -> (i32, String) {
        let mut message = vec![0i8; 256];
        // SAFETY: the record is live and the buffer has room for 256 bytes.
        let status = unsafe { prepare_hosted(record, message.as_mut_ptr(), message.len() as i32) };
        let text = {
            let bytes: Vec<u8> = message
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| *byte as u8)
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        (status, text)
    }

    #[test]
    fn an_rgss1_tilemap_is_a_ground_and_one_element_per_z_layer() {
        let _serial = serial();
        // SAFETY: the owner is only handed back; the version is the process's.
        unsafe { set_version(1) };
        let record = tilemap(SceneKind::Tilemap, ptr::null_mut(), false);
        // SAFETY: the record is live.
        let hosted = unsafe { &*record };
        // The ground is the record's own element (part 0); every other layer is
        // one of `layers`, drawing the part a plan entry names.
        assert_eq!(hosted.element.part(), element::PART_BASE);
        assert_eq!(hosted.layers.len(), element::LAYER_SLOTS as usize);
        for (slot, layer) in hosted.layers.iter().enumerate() {
            assert_eq!(layer.part(), element::PART_LAYERS + slot as i32);
            assert_eq!(layer.get(element::Z), 0.0);
        }
        // A layer only draws once the prepare has given it a z.
        assert_eq!(hosted.layer_index.len(), element::LAYER_SLOTS as usize);
        assert_eq!(hosted.active_layers, 0);
        // It is registered for the frame's prepare, in creation order.
        assert_eq!(prepared_records(), vec![record.cast()]);
        // SAFETY: the record is freed once.
        unsafe { hosted_destroy(record) };
        assert!(prepared_records().is_empty(), "a released tilemap is gone");
    }

    #[test]
    fn a_vx_tilemap_is_the_ground_and_the_tiles_over_the_player() {
        // SAFETY: as above; RGSS2/3 is what the VX tilemap is for.
        unsafe { set_version(3) };
        let record = tilemap(SceneKind::TilemapVx, ptr::null_mut(), false);
        // SAFETY: the record is live.
        let hosted = unsafe { &*record };
        assert_eq!(hosted.element.get(element::Z), 0.0);
        assert_eq!(hosted.layers.len(), 1);
        let above = &hosted.layers[0];
        assert_eq!(above.part(), element::PART_LAYERS);
        assert_eq!(above.get(element::Z), 200.0, "drawn over the player");
        // SAFETY: the record is freed once.
        unsafe { hosted_destroy(record) };
    }

    #[test]
    fn the_prepare_settles_the_layers_and_hides_the_ones_without_quads() {
        let _serial = serial();
        let screen = new_scene(4);
        // SAFETY: the screen record is live.
        unsafe { scene_set_rect(screen, 0, 0, 640, 480) };
        let record = tilemap(SceneKind::Tilemap, screen, false);
        // SAFETY: the record is live.
        unsafe {
            assert_eq!((*record).element.get(element::Z), 0.0);
        }
        // A tilemap that points at nothing has nothing to draw: the prepare
        // succeeds and hides every layer (the C++ `updateActiveLayers(false)`).
        assert_eq!(prepare(record), (0, String::new()));
        // SAFETY: the record is live.
        let hosted = unsafe { &*record };
        assert_eq!(hosted.active_layers, 0);
        assert_eq!(hosted.element.get(element::VISIBLE), 0.0);
        assert!(
            hosted
                .layers
                .iter()
                .all(|layer| layer.get(element::VISIBLE) == 0.0)
        );
        // The frame describes one part per layer, and none of them draws.
        for part in 0..=element::LAYER_SLOTS {
            let mut count = 9usize;
            // SAFETY: the record is live and `count` holds one usize.
            let items = unsafe { describe_hosted(record, part << element::PART_SHIFT, &mut count) };
            assert!(!items.is_null() || count == 0);
            assert_eq!(count, 0, "part {part} draws nothing");
        }
        // The geometry the frame takes is the scene's (pushed by the engine).
        // SAFETY: the record is live; the object keeps what it was told.
        unsafe {
            let hosted = &*record;
            let mut values = [0i32; 6];
            values[2] = 320;
            values[3] = 240;
            set_hosted_geometry(record, values.as_ptr());
            let object = hosted.object.as_ref().expect("live");
            assert_eq!(object.geometry().rect, [0, 0, 320, 240]);
        }
        // SAFETY: the record and the screen are live and freed once.
        unsafe {
            hosted_destroy(record);
            scene_destroy(screen);
        }
    }

    #[test]
    fn a_refusal_carries_its_message_and_nothing_else_does() {
        let _serial = serial();
        // The engine's buffer: no message on a prepare that worked...
        let record = tilemap(SceneKind::Tilemap, ptr::null_mut(), false);
        assert_eq!(prepare(record), (0, String::new()));
        // ...and a refusal's reason cut to fit, NUL-terminated, as the engine
        // raises it (`MKXPError: <the message>`).
        let message = "Operation not supported for animated bitmaps";
        let mut buffer = [1i8; 12];
        write_message(buffer.as_mut_ptr(), buffer.len() as i32, message);
        let written: Vec<u8> = buffer
            .iter()
            .map(|byte| *byte as u8)
            .take_while(|byte| *byte != 0)
            .collect();
        assert_eq!(written.len(), 11, "capacity - 1 bytes and the NUL");
        assert_eq!(String::from_utf8_lossy(&written), &message[..11]);
        assert_eq!(buffer[11], 0);
        // A buffer with no room, or none at all, is left alone.
        let mut none = [7i8; 4];
        write_message(none.as_mut_ptr(), 0, message);
        write_message(ptr::null_mut(), 16, message);
        assert_eq!(none, [7i8; 4]);
        // SAFETY: the record is freed once.
        unsafe { hosted_destroy(record) };
    }

    #[test]
    fn a_view_names_the_slot_of_the_element_that_owns_it() {
        // The seven autotiles of RGSS1's tilemap, in the order the C++ stored
        // them: index 0 is the first slot, 6 the last, 7 is out of range.
        assert_eq!(
            bitmap_slot(Kind::Tilemap, SceneKind::Autotiles, 0),
            Some(tilemap_ref::AUTOTILE_0)
        );
        assert_eq!(
            bitmap_slot(Kind::Tilemap, SceneKind::Autotiles, 6),
            Some(tilemap_ref::AUTOTILE_0 + 6)
        );
        for index in [-1, 7, 99] {
            assert_eq!(
                bitmap_slot(Kind::Tilemap, SceneKind::Autotiles, index),
                None
            );
        }
        // The nine images of a VX tilemap, A1..A5 then B..E.
        for index in 0..VX_BITMAPS {
            assert_eq!(
                bitmap_slot(Kind::TilemapVx, SceneKind::BitmapArray, index),
                Some(tilemap_ref::VX_BITMAP_0 + index)
            );
        }
        assert_eq!(
            bitmap_slot(Kind::TilemapVx, SceneKind::BitmapArray, VX_BITMAPS),
            None
        );
        // A view the kind does not have names nothing, whatever the index.
        assert_eq!(bitmap_slot(Kind::Tilemap, SceneKind::BitmapArray, 0), None);
        assert_eq!(bitmap_slot(Kind::TilemapVx, SceneKind::Autotiles, 0), None);
        assert_eq!(bitmap_slot(Kind::Sprite, SceneKind::Autotiles, 0), None);

        // The same through the call the class makes: a bitmap the store does
        // not know is no bitmap, so the slot it names stays empty (the shared
        // rule), and an out of range index touches no slot at all.
        let record = tilemap(SceneKind::Tilemap, ptr::null_mut(), false);
        let disposed = Box::into_raw(Box::new(i32::MAX)).cast::<c_void>();
        // SAFETY: the record is live; the handle is never dereferenced.
        unsafe {
            (*record)
                .object
                .as_mut()
                .expect("live")
                .set_reference(refs::AUTOTILE_0 + 2, disposed as usize);
            let object = (*record).object.as_ref().expect("live");
            assert_eq!(object.reference(refs::AUTOTILE_0 + 2), disposed as usize);
        }
        {
            let tilemap_ptr = record.cast::<c_void>();
            HOST_TILEMAPS.set_bitmap_at(tilemap_ptr, SceneKind::Autotiles, 2, ptr::null_mut());
            assert_eq!(
                HOST_TILEMAPS.reference(tilemap_ptr, tilemap_ref::AUTOTILE_0 + 2),
                ptr::null_mut(),
                "nil clears the slot"
            );
            HOST_TILEMAPS.set_bitmap_at(tilemap_ptr, SceneKind::Autotiles, 99, disposed);
            assert_eq!(
                HOST_TILEMAPS.reference(tilemap_ptr, tilemap_ref::AUTOTILE_0),
                ptr::null_mut(),
                "an index out of range names nothing"
            );
        }
        // SAFETY: the handle and the record are freed once.
        unsafe {
            drop(Box::from_raw(disposed.cast::<i32>()));
            hosted_destroy(record);
        }
    }

    #[test]
    fn a_tilemap_moves_every_layer_to_the_viewport_it_is_given() {
        let _serial = serial();
        // SAFETY: the owner is only handed back.
        let screen = new_scene(5);
        // SAFETY: the caller's contract of `hosted_create_viewport`.
        let first = unsafe { hosted_create_viewport(screen, Some([0, 0, 64, 64])) };
        // SAFETY: as above.
        let second = unsafe { hosted_create_viewport(screen, Some([0, 0, 32, 32])) };
        // SAFETY: the first viewport's own scene is live.
        let first_scene = unsafe { (*first).inner_scene() };
        // SAFETY: as above.
        let second_scene = unsafe { (*second).inner_scene() };
        let record = tilemap(SceneKind::Tilemap, first_scene, true);
        // Every layer registers in the viewport's scene and joins its RGSS1
        // child list, in creation order (the C++ `ViewportElement` ctor).
        assert_eq!(
            members(first_scene).len(),
            22,
            "the ground and the 21 layers"
        );
        assert_eq!(cascade(first_scene).len(), 22, "every layer joined");
        assert_eq!(members(second_scene).len(), 0);

        // `viewport=`: the layers leave the old scene and list and join the new
        // ones — one call, as `ViewportElement::setViewport` was.
        // SAFETY: every record is live.
        unsafe { hosted_set_viewport(record, second_scene, true) };
        assert_eq!(cascade(first_scene).len(), 0, "the old list is empty");
        assert_eq!(cascade(second_scene).len(), 22);
        assert_eq!(members(first_scene).len(), 0, "nothing is left in it");
        assert_eq!(members(second_scene).len(), 22);
        // The new scene's geometry is what the tilemap draws in.
        // SAFETY: the record and the scenes are live.
        unsafe {
            let object = (*record).object.as_ref().expect("live");
            assert_eq!(object.geometry().rect, [0, 0, 32, 32]);
        }

        // SAFETY: every record is live and freed once.
        unsafe {
            hosted_destroy(record);
            hosted_destroy(first);
            hosted_destroy(second);
            scene_destroy(screen);
        }
    }

    #[test]
    fn a_viewport_cascade_disposes_the_sprite_and_only_unlinks_the_tilemap() {
        let _serial = serial();
        // SAFETY: the owner is only handed back.
        let screen = new_scene(6);
        // SAFETY: the caller's contract of `hosted_create_viewport`.
        let viewport = unsafe { hosted_create_viewport(screen, Some([0, 0, 64, 64])) };
        // SAFETY: the viewport's own scene is live.
        let inner = unsafe { (*viewport).inner_scene() };
        let record = tilemap(SceneKind::Tilemap, inner, true);
        // SAFETY: the sprite is made the way `SpriteObjects::create` makes one.
        let sprite: *mut Hosted = HOST_SPRITES.create(inner.cast(), true).cast();
        assert_eq!(cascade(inner).len(), 23, "the 22 layers and the sprite");

        // Disposing the viewport disposes the sprite it holds and leaves the
        // tilemap alone (its layers are not disposable), while both leave the
        // child list (the C++ `dynamic_cast<Disposable *>` decided exactly
        // this).
        // SAFETY: every record is live.
        unsafe { hosted_dispose(viewport) };
        // SAFETY: as above.
        unsafe {
            assert!((*viewport).disposable.is_disposed());
            assert!((*sprite).disposable.is_disposed(), "a sprite goes with it");
            assert!(!(*record).disposable.is_disposed(), "a tilemap does not");
        }
        assert_eq!(cascade(inner).len(), 0, "nothing is left in the list");
        // The tilemap still draws its own frame (it is not disposed) and is
        // still prepared: a viewport's disposal is not its own.
        assert_eq!(prepared_records(), vec![record.cast()]);

        // A second disposal is a no-op, and a GC'd record's disposal goes
        // through the same call.
        // SAFETY: as above.
        unsafe {
            hosted_dispose(viewport);
            assert_eq!(cascade(inner).len(), 0);
            hosted_destroy(record);
            hosted_destroy(sprite);
            hosted_destroy(viewport);
            scene_destroy(screen);
        }
    }
}
