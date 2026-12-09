//! `MkxpzHostScene` (the old host ABI): the engine's scene classes (Sprite,
//! Plane, ...) are facades over [`susanoo_scene::object::Object`]s. Handles
//! are boxed objects owned by the facade from `create` until `destroy`.
//!
//! The scene base is here as well: a scene's record and its elements' records
//! are boxes whose lifetime the engine's `Scene` and `SceneElement` facades
//! drive (`scene_create`/`scene_destroy`, `element_create`/`element_destroy`).
//! Registering, reparenting and unlinking are the one link between the two
//! records and live in [`susanoo_scene::scene`], so a scene and its elements
//! may be destroyed in either order.

use std::ffi::c_void;
use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use crate::engine::Kind as ValueKind;
use crate::scene::prop as ruby_prop;
use crate::values::{self, Handle};
use susanoo_scene::disposable::{Disposable, Registry};
use susanoo_scene::element::{self, DRAWABLE, Element, Entry, FACADE, HOST};
use susanoo_scene::flashable::{self, Flash};
use susanoo_scene::item::Item;
use susanoo_scene::object::{Kind, Object, SCENE_GEOMETRY_BASE};
use susanoo_scene::plane;
use susanoo_scene::refs;
use susanoo_scene::sprite;
use susanoo_scene::tilemap;
use susanoo_scene::tilemap_vx;
use susanoo_scene::viewport;
use susanoo_scene::window;
use susanoo_scene::window_vx;

use crate::bitmap::{Reply, Request, op};

/// Device-facing services used by the shared scene records. The native engine
/// supplies these directly; a guest can implement them with host requests.
/// None may re-enter Ruby.
pub trait SceneEnvironment: Sync {
    fn screen_record(&self) -> *mut c_void;
    fn screen_size(&self) -> [i32; 2];
    fn new_texture(&self) -> i32;
    fn free_texture(&self, id: i32);
    fn max_texture(&self) -> i32;
    fn atlas(&self, ops: &[tilemap::AtlasOp]);
    fn bitmap(&self, id: i32, request: &Request) -> Result<Reply, String>;
    fn smooth_scaling(&self) -> [i32; 2];
    fn framebuffer_scaling(&self) -> f64;
    fn log(&self, message: &str);
}

static ENV: OnceLock<&'static dyn SceneEnvironment> = OnceLock::new();

/// Install the device services before starting the game.
pub fn install_environment(environment: &'static dyn SceneEnvironment) {
    let _ = ENV.set(environment);
}

fn environment() -> &'static dyn SceneEnvironment {
    ENV.get().copied().unwrap_or(&NO_DEVICE)
}

// Standalone scene-record users can test geometry without a renderer.
struct NoDevice;
static NO_DEVICE: NoDevice = NoDevice;
static NEXT_TEXTURE: AtomicI32 = AtomicI32::new(1);

impl SceneEnvironment for NoDevice {
    fn screen_record(&self) -> *mut c_void {
        std::ptr::null_mut()
    }
    fn screen_size(&self) -> [i32; 2] {
        [0, 0]
    }
    fn new_texture(&self) -> i32 {
        let mut id = NEXT_TEXTURE.load(Ordering::Relaxed);
        loop {
            let next = if id == i32::MAX { 1 } else { id + 1 };
            match NEXT_TEXTURE.compare_exchange_weak(id, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return id,
                Err(actual) => id = actual,
            }
        }
    }
    fn free_texture(&self, _id: i32) {}
    fn max_texture(&self) -> i32 {
        1024
    }
    fn atlas(&self, _ops: &[tilemap::AtlasOp]) {}
    fn bitmap(&self, _id: i32, _request: &Request) -> Result<Reply, String> {
        Err("bitmap unavailable without scene device services".into())
    }
    fn smooth_scaling(&self) -> [i32; 2] {
        [0, 0]
    }
    fn framebuffer_scaling(&self) -> f64 {
        1.0
    }
    fn log(&self, _message: &str) {}
}

/// `MkxpzSceneEntry` from the old host ABI: one entry of a list the engine
/// walks. `owner` is a C++ facade's subobject for [`FACADE`] and a Rust-owned
/// element's host record for [`HOST`]; `flags` carries [`DRAWABLE`] in a frame's
/// plan (host entries only) and is 0 in the other lists. `disposables` hands out
/// only live records, so an entry there is always work for `Graphics::reset`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SceneEntry {
    pub owner: *mut c_void,
    pub kind: i32,
    pub flags: i32,
}

/// `MkxpzHostScene` from the old host ABI.
#[repr(C)]
pub struct HostScene {
    pub create: unsafe extern "C" fn(i32) -> *mut Object,
    pub destroy: unsafe extern "C" fn(*mut Object),
    pub set: unsafe extern "C" fn(*mut Object, i32, f64),
    pub get: unsafe extern "C" fn(*const Object, i32) -> f64,
    pub update: unsafe extern "C" fn(*mut Object),
    pub describe: unsafe extern "C" fn(*mut Object, *const c_void, *mut usize) -> *const Item,
    pub prepare: unsafe extern "C" fn(*mut Object, *const c_void),
    pub layers: unsafe extern "C" fn(*mut Object, *mut i32, i32) -> i32,
    pub rects_intersect: unsafe extern "C" fn(*const i32, *const i32) -> i32,
    pub set_version: unsafe extern "C" fn(i32),
    pub flash_create: unsafe extern "C" fn() -> *mut Flash,
    pub flash_free: unsafe extern "C" fn(*mut Flash),
    pub flash_start: unsafe extern "C" fn(*mut Flash, i32, *const f64, i32),
    pub flash_update: unsafe extern "C" fn(*mut Flash),
    pub flash_state: unsafe extern "C" fn(*const Flash, *mut f64) -> i32,
    pub element_create: unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut Element,
    pub element_destroy: unsafe extern "C" fn(*mut Element),
    pub element_set: unsafe extern "C" fn(*mut Element, i32, f64),
    pub element_get: unsafe extern "C" fn(*const Element, i32) -> f64,
    pub element_detach: unsafe extern "C" fn(*mut Element),
    pub element_scene: unsafe extern "C" fn(*const Element) -> *mut c_void,
    pub scene_create: unsafe extern "C" fn(*mut c_void) -> *mut Scene,
    pub scene_destroy: unsafe extern "C" fn(*mut Scene),
    pub scene_insert: unsafe extern "C" fn(*mut Scene, *mut Element),
    pub scene_members: unsafe extern "C" fn(*const Scene, *mut SceneEntry, i32) -> i32,
    pub scene_geometry: unsafe extern "C" fn(*const Scene, *mut i32),
    pub scene_set_rect: unsafe extern "C" fn(*mut Scene, i32, i32, i32, i32),
    pub scene_set_orig: unsafe extern "C" fn(*mut Scene, i32, i32),
    pub scene_plan: unsafe extern "C" fn(*const Scene, i32, *mut SceneEntry, i32) -> i32,
    pub reference: unsafe extern "C" fn(*const Object, i32) -> *mut c_void,
    pub set_reference: unsafe extern "C" fn(*mut Object, i32, *mut c_void),
    pub own_items: unsafe extern "C" fn(*mut Object, *const c_void, i32, *mut usize) -> *const Item,
    pub scene_set_orig_axis: unsafe extern "C" fn(*mut Scene, i32, i32) -> i32,
    pub tilemap_items: unsafe extern "C" fn(*mut Object, i32, *mut usize) -> *const Item,
    pub tilemap_vx_items: unsafe extern "C" fn(*mut Object, i32, *mut usize) -> *const Item,
    pub disposable_create: unsafe extern "C" fn(*mut c_void) -> *mut Disposable,
    pub disposable_destroy: unsafe extern "C" fn(*mut Disposable),
    pub disposable_disposed: unsafe extern "C" fn(*const Disposable) -> i32,
    pub disposable_mark_disposed: unsafe extern "C" fn(*mut Disposable),
    pub disposables: unsafe extern "C" fn(*mut SceneEntry, i32) -> i32,
    pub element_join_child: unsafe extern "C" fn(*mut Element, *mut Scene),
    pub element_leave_child: unsafe extern "C" fn(*mut Element),
    pub scene_cascade_plan: unsafe extern "C" fn(*const Scene, *mut SceneEntry, i32) -> i32,
    pub describe_hosted: unsafe extern "C" fn(*mut Hosted, i32, *mut usize) -> *const Item,
    pub set_hosted_geometry: unsafe extern "C" fn(*mut Hosted, *const i32),
    pub dispose_hosted: unsafe extern "C" fn(*mut Hosted),
    pub engine_sprite:
        unsafe extern "C" fn(*mut Scene, *mut c_void, f64, i32, i32, i32) -> *mut Hosted,
    pub free_engine_sprite: unsafe extern "C" fn(*mut Hosted),
    /* A viewport is a scene as well as an element: its record owns the scene
     * its children register in, the clip and the effects of its own frame. */
    pub hosted_scene: unsafe extern "C" fn(*mut Hosted) -> *mut Scene,
    pub hosted_viewport_sync: unsafe extern "C" fn(*mut Hosted) -> i32,
    hosted_viewport_items:
        unsafe extern "C" fn(*mut Hosted, *mut i32, *mut i32, *mut usize) -> *const Item,
    /* A tilemap's per-frame prepare: the live ones, in creation order, and the
     * call that prepares one. */
    pub prepared: unsafe extern "C" fn(*mut SceneEntry, i32) -> i32,
    pub prepare_hosted: unsafe extern "C" fn(*mut Hosted, *mut std::ffi::c_char, i32) -> i32,
    /* A scene record's geometry changed: every member is told, in insertion
     * order. What `Scene::notifyGeometryChange` and a viewport's sync run; the
     * engine's clone of the loop is gone with the frame host's move. */
    pub scene_notify_geometry: unsafe extern "C" fn(*mut Scene),
}

/// The table handed to the engine.
pub const HOST_SCENE: HostScene = HostScene {
    create,
    destroy,
    set,
    get,
    update,
    describe,
    prepare,
    layers,
    rects_intersect,
    set_version,
    flash_create,
    flash_free,
    flash_start,
    flash_update,
    flash_state,
    element_create,
    element_destroy,
    element_set,
    element_get,
    element_detach,
    element_scene,
    scene_create,
    scene_destroy,
    scene_insert,
    scene_members,
    scene_geometry,
    scene_set_rect,
    scene_set_orig,
    scene_plan,
    reference,
    set_reference,
    own_items,
    scene_set_orig_axis,
    tilemap_items,
    tilemap_vx_items,
    disposable_create,
    disposable_destroy,
    disposable_disposed,
    disposable_mark_disposed,
    disposables,
    element_join_child,
    element_leave_child,
    scene_cascade_plan,
    describe_hosted,
    set_hosted_geometry,
    dispose_hosted,
    engine_sprite,
    free_engine_sprite,
    hosted_scene,
    hosted_viewport_sync,
    hosted_viewport_items,
    prepared,
    prepare_hosted,
    scene_notify_geometry,
};

/* ---- the engine's Ruby scene table -------------------------------------- */

/// `susanoo_host_ruby_scene.h`'s three calls, the ones the Ruby classes make on
/// the engine (`crates/susanoo-ruby/src/scene.rs`). They were
/// `display/graphics.cpp`'s and they are this crate's now, with the screen's
/// record and the render lock.
///
/// - `screen_scene` is the record the graphics engine made for the screen
///   (`graphics_engine.rs`, `Graphics`'s `ScreenScene`): where an element with
///   no viewport registers.
/// - `viewport_scene` is a viewport record's own scene, which its children
///   register in. NULL for a NULL viewport.
/// - `dispose_hosted` disposes a hosted element under the graphics lock, with
///   the RGSS1 cascade of the children a viewport holds. Nothing refuses it,
///   so no failure is ever filled in.
unsafe extern "C" fn scene_ruby_screen() -> *mut c_void {
    environment().screen_record()
}

unsafe extern "C" fn scene_ruby_viewport(viewport: *const c_void) -> *mut c_void {
    if viewport.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: a viewport's host record, as the Ruby class holds it.
    unsafe { hosted_scene(viewport.cast_mut().cast()) }.cast()
}

unsafe extern "C" fn scene_ruby_dispose(
    object: *mut c_void,
    _failure: *mut crate::engine_module::RubyFailure,
) -> i32 {
    if !object.is_null() {
        // SAFETY: a live hosted record (the Ruby class's typed data).
        unsafe { dispose_hosted(object.cast()) };
    }
    0
}

/// The table `crate::scene` asks the engine for.
pub static HOST_SCENES: crate::scene::SceneRuby = crate::scene::SceneRuby {
    screen_scene: scene_ruby_screen,
    viewport_scene: scene_ruby_viewport,
    dispose_hosted: scene_ruby_dispose,
};

/* ---- scene elements and their lists ------------------------------------ */

use susanoo_scene::scene::{
    Scene, detach, detach_children, detach_members, join_child, leave_child, register,
};

/// The next element's creation stamp: the last tie-break of the draw order, so
/// it must be unique among the elements alive at once and increase with
/// creation. The engine's `SharedState` counter this replaces was the same,
/// starting at the same 0; records are made one at a time from the engine's
/// thread, so one counter for the process is enough.
static STAMP: AtomicU32 = AtomicU32::new(0);

/// # Safety
/// `owner` is the engine object the element belongs to; the scene hands it
/// back, never dereferences it.
unsafe extern "C" fn element_create(owner: *mut c_void, z: i32, sprite_y: i32) -> *mut Element {
    guarded(|| {
        let stamp = STAMP.fetch_add(1, Ordering::SeqCst);
        Box::into_raw(Box::new(Element::new(owner as usize, stamp, z, sprite_y)))
    })
}

/// # Safety
/// `element` is a live record, not used again. It leaves its scene and its
/// viewport's child list first, so neither ever hands out a record that no
/// longer exists.
unsafe extern "C" fn element_destroy(element: *mut Element) {
    if element.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { detach(element) };
    // SAFETY: as documented.
    unsafe { leave_child(element) };
    // SAFETY: the handle came from Box::into_raw and is not used again.
    drop(unsafe { Box::from_raw(element) });
}

/// # Safety
/// `element` is a live record.
unsafe extern "C" fn element_set(element: *mut Element, prop: i32, value: f64) {
    if element.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { &mut *element }.set(prop, value);
}

/// # Safety
/// `element` is a live record.
unsafe extern "C" fn element_get(element: *const Element, prop: i32) -> f64 {
    if element.is_null() {
        return 0.0;
    }
    // SAFETY: as documented.
    unsafe { &*element }.get(prop)
}

/// Takes the element out of the scene it is in (the engine's `unlink`): the
/// list loses it and both sides of the link are cleared. Safe to call on an
/// element that is in no scene.
///
/// # Safety
/// `element` is a live record; the scene it is in, if any, is live.
unsafe extern "C" fn element_detach(element: *mut Element) {
    // SAFETY: as documented.
    unsafe { detach(element) };
}

/// The engine's `Scene` facade the element is registered in, or null when it
/// is in none.
///
/// # Safety
/// `element` is a live record; the scene it is in, if any, is live.
unsafe extern "C" fn element_scene(element: *const Element) -> *mut c_void {
    if element.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: as documented.
    unsafe { &*element }.scene() as *mut c_void
}

/// # Safety
/// `owner` is the engine's `Scene` facade the record belongs to; it is handed
/// back, never dereferenced.
unsafe extern "C" fn scene_create(owner: *mut c_void) -> *mut Scene {
    Box::into_raw(Box::new(Scene::new(owner as usize)))
}

/// # Safety
/// `scene` is a live record, not used again. Its members' and children's links
/// are cleared before it goes: an element that outlives its scene must not name
/// it.
unsafe extern "C" fn scene_destroy(scene: *mut Scene) {
    if scene.is_null() {
        return;
    }
    // SAFETY: the handle came from Box::into_raw.
    let mut scene = unsafe { Box::from_raw(scene) };
    // SAFETY: every member is a live record (an element leaves its scene
    // before it is destroyed).
    unsafe { detach_members(&mut scene) };
    // SAFETY: every child is a live record, the same way.
    unsafe { detach_children(&mut scene) };
}

/// Registers `element` in `scene`, taking it out of whatever scene it was in:
/// a reparent is this same call.
///
/// # Safety
/// `scene` and `element` are live records, every member of `scene` is a live
/// record, and the scene `element` was in, if any, is live.
unsafe extern "C" fn scene_insert(scene: *mut Scene, element: *mut Element) {
    // SAFETY: as documented.
    unsafe { register(scene, element) };
}

/// Writes `entries` to `out` (at most `capacity`), and returns how many there
/// are. `capacity` 0 or a null `out` only counts.
///
/// # Safety
/// `out` holds `capacity` writable entries.
unsafe fn write_entries(entries: &[Entry], out: *mut SceneEntry, capacity: i32) -> i32 {
    if !out.is_null() && capacity > 0 {
        for (slot, entry) in (0..capacity as usize).zip(entries) {
            // SAFETY: `slot` < capacity.
            unsafe {
                *out.add(slot) = SceneEntry {
                    owner: entry.owner as *mut c_void,
                    kind: entry.kind,
                    flags: entry.flags,
                }
            };
        }
    }
    entries.len() as i32
}

/// The entries of the elements `keys` names: the owner, and how the engine
/// reaches it.
///
/// # Safety
/// Every key is a live element record.
unsafe fn element_entries(keys: &[usize]) -> Vec<Entry> {
    keys.iter()
        .map(|key| {
            // SAFETY: as documented; a member is a live record.
            let element = unsafe { &*(*key as *const Element) };
            Entry {
                owner: element.owner(),
                kind: element.kind(),
                flags: 0,
            }
        })
        .collect()
}

/// Writes one entry per member, in insertion order (the order a geometry
/// change reaches them in), to `out`, at most `capacity`, and returns how many
/// there are. A null `out` or zero `capacity` only counts.
///
/// # Safety
/// `scene` is a live record; `out` holds `capacity` writable entries or is
/// null.
unsafe extern "C" fn scene_members(
    scene: *const Scene,
    out: *mut SceneEntry,
    capacity: i32,
) -> i32 {
    guarded(|| {
        if scene.is_null() {
            return 0;
        }
        // SAFETY: as documented.
        let scene = unsafe { &*scene };
        // SAFETY: as documented.
        let entries = unsafe { element_entries(scene.keys()) };
        // SAFETY: as documented.
        unsafe { write_entries(&entries, out, capacity) }
    })
}

/// Writes the scene's geometry as the six ints [`HostScene::scene_geometry`]
/// documents (rect x, y, w, h, then origin x, y).
///
/// # Safety
/// `scene` is a live record; `out` holds six writable ints, or is null.
unsafe extern "C" fn scene_geometry(scene: *const Scene, out: *mut i32) {
    if scene.is_null() || out.is_null() {
        return;
    }
    // SAFETY: as documented.
    let geometry = unsafe { &*scene }.geometry();
    let values = [
        geometry.rect[0],
        geometry.rect[1],
        geometry.rect[2],
        geometry.rect[3],
        geometry.orig[0],
        geometry.orig[1],
    ];
    // SAFETY: `out` holds six writable ints (see above).
    unsafe { std::slice::from_raw_parts_mut(out, 6) }.copy_from_slice(&values);
}

/// # Safety
/// `scene` is a live record.
unsafe extern "C" fn scene_set_rect(scene: *mut Scene, x: i32, y: i32, width: i32, height: i32) {
    if scene.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { &mut *scene }.set_rect([x, y, width, height]);
}

/// # Safety
/// `scene` is a live record.
unsafe extern "C" fn scene_set_orig(scene: *mut Scene, x: i32, y: i32) {
    if scene.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { &mut *scene }.set_orig([x, y]);
}

/// Sets one component of the record's origin (`axis` 0 is x, 1 is y) and
/// answers 1 when the geometry changed: `Viewport#ox=` and `#oy=` notify the
/// members only then, as the C++ did.
///
/// # Safety
/// `scene` is a live record.
unsafe extern "C" fn scene_set_orig_axis(scene: *mut Scene, axis: i32, value: i32) -> i32 {
    guarded(|| {
        if scene.is_null() {
            return 0;
        }
        // SAFETY: as documented.
        let scene = unsafe { &mut *scene };
        i32::from(scene.set_orig_axis(axis, value))
    })
}

/// Writes the frame's composition plan — one entry per visible member, in draw
/// order — to `out`, at most `capacity`, and returns how many there are. A null
/// `out` or zero `capacity` only counts.
///
/// A `HOST` entry's flags say whether its frame may be drawn — the element is
/// visible (the plan holds only visible ones) and so is the scene's own element
/// when the scene is a viewport — and, from [`element::PART_SHIFT`] up, which
/// piece of the object's frame the entry draws: an RGSS1 window is two members
/// (its base and its controls at z + 2) of one record. A `FACADE` entry carries
/// no flags, because its own `draw` decides for itself.
///
/// # Safety
/// `scene` is a live record; `out` holds `capacity` writable entries or is
/// null.
unsafe extern "C" fn scene_plan(
    scene: *const Scene,
    version: i32,
    out: *mut SceneEntry,
    capacity: i32,
) -> i32 {
    guarded(|| {
        if scene.is_null() {
            return 0;
        }
        // SAFETY: as documented.
        let scene = unsafe { &*scene };
        let plan = scene.drawing_order(
            version,
            // SAFETY: a member is a live record.
            |key| unsafe { &*(key as *const Element) }.item(),
        );
        let drawable = scene.element() == 0
            // SAFETY: a live scene record's own element is a live record.
            || unsafe { &*(scene.element() as *const Element) }.is_visible();
        let entries: Vec<Entry> = plan
            .iter()
            .map(|key| {
                // SAFETY: a member is a live record.
                let element = unsafe { &*(*key as *const Element) };
                let mut flags = element.part() << element::PART_SHIFT;
                if element.kind() == HOST && drawable {
                    flags |= DRAWABLE;
                }
                Entry {
                    owner: element.owner(),
                    kind: element.kind(),
                    flags,
                }
            })
            .collect();
        // SAFETY: as documented.
        unsafe { write_entries(&entries, out, capacity) }
    })
}

/* ---- disposable elements and a viewport's children --------------------- */

/// The live disposables, in creation order: the state the engine's `Disposable`
/// base kept (`disposed`) and `Graphics`'s intrusive list (`dispList`). It is
/// process-wide because the engine's list was: `Graphics::reset` disposes every
/// live element, whichever scene it is in.
static DISPOSABLES: std::sync::LazyLock<std::sync::Mutex<Registry>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Registry::default()));

/// The hosted tilemaps, in the order they were made: each one's `prepare` runs
/// once a frame, after the animated bitmaps have been updated (`graphics.cpp`,
/// `ScreenScene::composite`). It is the intrusive list the C++
/// `addPreparer`/`removePreparer` kept, with the two rules that list had: a
/// record registered at construction and unregistered when it is released, and
/// a disposed one left out (the C++ `~TilemapPrivate` removed it from the list,
/// which a hosted record does only when it is destroyed).
static PREPARED: std::sync::LazyLock<std::sync::Mutex<Vec<usize>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

/// The live hosted records that want a per-frame `prepare`, in creation order —
/// what `Graphics` runs before it draws the scene's plan. A null `out` or zero
/// `capacity` only counts.
///
/// # Safety
/// `out` holds `capacity` writable entries or is null.
unsafe extern "C" fn prepared(out: *mut SceneEntry, capacity: i32) -> i32 {
    guarded(|| {
        let registry = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
        let live: Vec<Entry> = registry
            .iter()
            .filter(|key| {
                // SAFETY: a registered key is a live record the registry holds.
                let hosted = unsafe { &*(**key as *const Hosted) };
                !hosted.disposable.is_disposed()
            })
            .map(|key| Entry {
                owner: *key,
                kind: HOST,
                flags: 0,
            })
            .collect();
        // SAFETY: as documented.
        unsafe { write_entries(&live, out, capacity) }
    })
}

/// A scene element's disposable record: registered in creation order when the
/// engine's `Disposable` base is constructed, and unregistered when it is
/// destroyed. That is `Graphics::addDisposable`/`remDisposable` without the
/// intrusive link.
///
/// # Safety
/// `owner` is the engine object's `Disposable *` subobject; it is handed back,
/// never dereferenced.
unsafe extern "C" fn disposable_create(owner: *mut c_void) -> *mut Disposable {
    guarded(|| {
        let record = Box::into_raw(Box::new(Disposable::new(owner as usize)));
        let mut registry = DISPOSABLES.lock().unwrap_or_else(|e| e.into_inner());
        registry.insert(record as usize, owner as usize, FACADE);
        record
    })
}

/// # Safety
/// `disposable` is a handle from [`disposable_create`], freed once.
unsafe extern "C" fn disposable_destroy(disposable: *mut Disposable) {
    if disposable.is_null() {
        return;
    }
    guarded(|| {
        let mut registry = DISPOSABLES.lock().unwrap_or_else(|e| e.into_inner());
        registry.remove(disposable as usize);
        // SAFETY: the handle came from Box::into_raw and is not used again.
        drop(unsafe { Box::from_raw(disposable) });
    })
}

/// `Disposable::isDisposed`: 1 when it was disposed. A null handle is disposed
/// (there is nothing left to use).
///
/// # Safety
/// `disposable` is a live handle or null.
unsafe extern "C" fn disposable_disposed(disposable: *const Disposable) -> i32 {
    if disposable.is_null() {
        return 1;
    }
    // SAFETY: as documented.
    i32::from(unsafe { &*disposable }.is_disposed())
}

/// Sets the flag, once `releaseResources` has run and before `afterDispose`.
///
/// # Safety
/// `disposable` is a live handle.
unsafe extern "C" fn disposable_mark_disposed(disposable: *mut Disposable) {
    if disposable.is_null() {
        return;
    }
    // SAFETY: as documented.
    unsafe { &*disposable }.mark_disposed();
}

/// Writes the owners of the live disposables, in creation order — what
/// `Graphics::reset` disposes — to `out`, at most `capacity`, and returns how
/// many there are. A null `out` or zero `capacity` only counts.
///
/// # Safety
/// `out` holds `capacity` writable pointers or is null.
unsafe extern "C" fn disposables(out: *mut SceneEntry, capacity: i32) -> i32 {
    guarded(|| {
        let registry = DISPOSABLES.lock().unwrap_or_else(|e| e.into_inner());
        // Only the live ones: a disposed record stays registered until it is
        // destroyed (`Graphics::reset`'s `dispose()` early-returned for it),
        // and the caller asks again after every disposal.
        let live: Vec<Entry> = registry
            .entries()
            .iter()
            .filter(|entry| {
                // SAFETY: a registered record is a live box the registry holds.
                !unsafe { &*(entry.key as *const Disposable) }.is_disposed()
            })
            .map(|entry| Entry {
                owner: entry.owner,
                kind: entry.kind,
                flags: 0,
            })
            .collect();
        // SAFETY: as documented.
        unsafe { write_entries(&live, out, capacity) }
    })
}

/// Registers `element` as one of `scene`'s RGSS1 children
/// (`ViewportElement::joinViewport`): the order they join in is the order a
/// viewport disposes them in. It leaves the list it was in first, so a
/// reparent is this one call.
///
/// # Safety
/// `scene` and `element` are live records, the scene `element` was a child of
/// (if any) is live, and every child of `scene` is a live record.
unsafe extern "C" fn element_join_child(element: *mut Element, scene: *mut Scene) {
    // SAFETY: as documented.
    unsafe { join_child(scene, element) };
}

/// Takes `element` out of the child list it is in
/// (`ViewportElement::leaveViewport`). Safe on an element that is in none, and
/// once the viewport is gone: a destroyed record clears every child's link
/// before it goes.
///
/// # Safety
/// `element` is a live record, and the scene it names (if any) is live.
unsafe extern "C" fn element_leave_child(element: *mut Element) {
    // SAFETY: as documented.
    unsafe { leave_child(element) };
}

/// Writes one entry per RGSS1 child of a scene, in join order — the plan
/// `Viewport::afterDispose` disposes them in — to `out`, at most `capacity`,
/// and returns how many there are. A null `out` or zero `capacity` only counts.
///
/// # Safety
/// `scene` is a live record; `out` holds `capacity` writable entries or is
/// null.
unsafe extern "C" fn scene_cascade_plan(
    scene: *const Scene,
    out: *mut SceneEntry,
    capacity: i32,
) -> i32 {
    guarded(|| {
        if scene.is_null() {
            return 0;
        }
        // SAFETY: as documented.
        let scene = unsafe { &*scene };
        // SAFETY: as documented; a child is a live record.
        let entries = unsafe { element_entries(scene.children()) };
        // SAFETY: as documented.
        unsafe { write_entries(&entries, out, capacity) }
    })
}

/* ---- Rust-owned elements ----------------------------------------------- */

/// A Rust-owned scene element (`MKXPZ_SCENE_ENTRY_HOST`): what a display class
/// owns per object once its Ruby surface is Rust's. `Plane` is the first; the
/// record holds everything the C++ facade held — the scene object, the element
/// record, the disposable record and the viewport membership — and the Ruby
/// object holds nothing but its address.
///
/// The three lists the engine walks (a scene's members and plan, a viewport's
/// RGSS1 children, the live disposables) reach it by that address, with
/// `MKXPZ_SCENE_ENTRY_HOST`; the engine then calls [`describe_hosted`],
/// [`set_hosted_geometry`] or [`dispose_hosted`] instead of a C++ virtual.
pub struct Hosted {
    /// The drawing object; `None` once disposed (the C++ `delete p`).
    object: Option<Box<Object>>,
    /// The element record: membership, z, visibility, the creation stamp. It
    /// outlives a disposal (the C++ `~SceneElement` freed it with the object)
    /// and is destroyed with the record.
    element: Box<Element>,
    /// The second element an RGSS1 window draws with: its controls at z + 2,
    /// the C++ `WindowPrivate::controlsElement`. One object, two elements —
    /// the part a plan entry names is [`element::PART_CONTROLS`]. `None` for
    /// every other kind (and for RGSS2/3's window, which draws in one).
    controls: Option<Box<Element>>,
    /// The disposable record, registered in the process-wide registry so
    /// `Graphics::reset` reaches it in creation order; its flag is `disposed?`.
    disposable: Box<Disposable>,
    /// The flash a sprite can be given (`Sprite#flash`, `Flashable`): the C++
    /// `Sprite` was a `Flashable`, so the state moved here with the record. A
    /// plane never starts one and its face stays empty.
    flash: Flash,
    /// The value objects an element made by the engine draws with until Ruby
    /// gives it its own (the C++ `EtcTemps`): a sprite's `src_rect`, colour and
    /// tone, which a movie's two sprites never replace, and a window's cursor
    /// rectangle (and, in RGSS2/3, its tone). Empty for the kinds that own
    /// none, and released with the record.
    temps: Vec<Handle>,
    /// A tilemap's z-layer elements, in slot order: one record each, drawing
    /// part `PART_LAYERS + slot` of the object's frame. Empty for every other
    /// kind; a tilemap's ground is `element` (part 0), and a VX tilemap's one
    /// layer here is the tiles drawn over the player at z 200 (the C++
    /// `ZLayer`s and `AboveLayer`). Boxed even though the list is the owner: a
    /// record's address is its identity, and the scene lists hold it.
    #[allow(clippy::vec_box)]
    layers: Vec<Box<Element>>,
    /// Which layer each of `layers` draws, as the last `prepare` decided
    /// (`susanoo_scene::tilemap::layers`): RGSS1 numbers a z-layer by the map's
    /// priority, VX by 0 and 1. Zeros until the first prepare.
    layer_index: Vec<i32>,
    /// How many of them are shown (the rest is hidden), from the same answer.
    /// 0 for the kinds that have no layers.
    active_layers: i32,
    /// A viewport's own scene, which its children register in and whose
    /// rectangle is the clip they are drawn inside — the C++ `Scene` a
    /// `Viewport` was. `None` for every other kind.
    scene: Option<Box<Scene>>,
    /// `ox=`/`oy=` moved the origin of a viewport's scene since the last frame;
    /// the engine notifies its members at the next composite, once it has called
    /// [`hosted_viewport_sync`]. Not set for the other kinds.
    geometry_dirty: bool,
}

/// Makes a hosted element of `kind` and registers it in `scene`: the member
/// list, and the RGSS1 child list when `joins_child`. The answer is the
/// record's address, which is the element's and the disposable's owner.
unsafe fn hosted_create(kind: Kind, scene: *mut Scene, joins_child: bool) -> *mut Hosted {
    // SAFETY: the caller's contract is this function's.
    unsafe { hosted_create_at(kind, scene, joins_child, 0, 0) }
}

/// The same, with the element's own z and sprite y: what the classes whose
/// defaults are not zero need (RGSS3's window starts at z 100 and orders equal
/// z with `INT_MAX`).
unsafe fn hosted_create_at(
    kind: Kind,
    scene: *mut Scene,
    joins_child: bool,
    z: i32,
    sprite_y: i32,
) -> *mut Hosted {
    let stamp = STAMP.fetch_add(1, Ordering::SeqCst);
    let mut object = new_object(kind);
    // What the engine's own elements draw with: a sprite the engine makes for
    // itself (a movie's) never runs `initDynAttribs`, so it keeps these for its
    // whole life. A Ruby sprite replaces them in `initialize`, and they are
    // released with the record either way. A window's cursor rectangle is the
    // `Rect` its controls read every frame until Ruby wraps its own.
    let mut temps = Vec::new();
    let wanted: &[(ValueKind, i32)] = match kind {
        Kind::Sprite => &[
            (ValueKind::Rect, refs::SRC_RECT),
            (ValueKind::Color, refs::COLOR),
            (ValueKind::Tone, refs::TONE),
        ],
        Kind::Window => &[(ValueKind::Rect, refs::CURSOR_RECT)],
        Kind::WindowVx => &[
            (ValueKind::Rect, refs::CURSOR_RECT),
            (ValueKind::Tone, refs::TONE),
        ],
        _ => &[],
    };
    for (value_kind, which) in wanted {
        if let Some(handle) = values::try_get().and_then(|values| values.make(*value_kind, None)) {
            // SAFETY: a fresh object nobody else owns; the record names it
            // and releases it.
            object.set_reference(*which, unsafe { handle.raw() } as usize);
            temps.push(handle);
        }
    }
    // An RGSS1 window is two elements of the one object: the base at z and the
    // controls at z + 2 (`Window::setZ`), each with its own creation stamp in
    // the order the C++ constructor made them.
    let controls = (kind == Kind::Window).then(|| {
        let stamp = STAMP.fetch_add(1, Ordering::SeqCst);
        Box::new(Element::hosted_part(
            0,
            stamp,
            z + 2,
            sprite_y,
            element::PART_CONTROLS,
        ))
    });
    // A tilemap is one element per layer (`TilemapPrivate`'s ground and 21
    // z-layers, the VX tilemap's own ground and its `above`): the ground is
    // `element` and the others are these, in creation order, each with its own
    // creation stamp. Their z and visibility are the prepare's to set; only a
    // VX tilemap's layer has a z of its own (200, over the player).
    let (layer_slots, layer_z) = match kind {
        Kind::Tilemap => (element::LAYER_SLOTS, 0),
        Kind::TilemapVx => (1, 200),
        _ => (0, 0),
    };
    let layers: Vec<Box<Element>> = (0..layer_slots)
        .map(|slot| {
            let stamp = STAMP.fetch_add(1, Ordering::SeqCst);
            Box::new(Element::hosted_part(
                0,
                stamp,
                layer_z,
                sprite_y,
                element::PART_LAYERS + slot,
            ))
        })
        .collect();
    let record = Box::into_raw(Box::new(Hosted {
        object: Some(Box::new(object)),
        element: Box::new(Element::hosted(0, stamp, z, sprite_y)),
        controls,
        layers,
        layer_index: vec![0; layer_slots as usize],
        active_layers: 0,
        disposable: Box::new(Disposable::new(0)),
        flash: Flash::default(),
        temps,
        scene: None,
        geometry_dirty: false,
    }));
    // SAFETY: the record was just made and nothing else holds it yet.
    let hosted = unsafe { &mut *record };
    hosted.element.set_owner(record as usize);
    if let Some(controls) = hosted.controls.as_mut() {
        controls.set_owner(record as usize);
    }
    for layer in hosted.layers.iter_mut() {
        layer.set_owner(record as usize);
    }
    if matches!(kind, Kind::Tilemap | Kind::TilemapVx) {
        PREPARED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(record as usize);
    }
    hosted.disposable.set_owner(record as usize);
    {
        let mut registry = DISPOSABLES.lock().unwrap_or_else(|e| e.into_inner());
        registry.insert(
            (&*hosted.disposable) as *const Disposable as usize,
            record as usize,
            HOST,
        );
    }
    if !scene.is_null() {
        // SAFETY: the scene is the engine's live record and the element is
        // ours; the scene's list holds it from here.
        unsafe {
            for element in hosted.elements_mut() {
                register(scene, element as *mut Element);
                if joins_child {
                    join_child(scene, element as *mut Element);
                }
            }
            hosted.set_geometry((*scene).geometry());
        }
    }
    record
}

/// Makes a hosted `Viewport`: its own object, its element in `scene` (the
/// screen's), and its own scene record, whose rectangle is the rectangle it was
/// made with and whose own element is its element (a hosted member's `drawable`
/// reads that visibility). `rect` `None` is the no-argument form: the screen's
/// size, as `Viewport()` read it.
unsafe fn hosted_create_viewport(scene: *mut Scene, rect: Option<[i32; 4]>) -> *mut Hosted {
    let rect = rect.unwrap_or_else(|| {
        let size = environment().screen_size();
        [0, 0, size[0], size[1]]
    });
    // SAFETY: the caller's contract is this function's.
    let record = unsafe { hosted_create_at(Kind::Viewport, scene, false, 0, 0) };
    if record.is_null() {
        return record;
    }
    // SAFETY: the record was just made and nothing else holds it yet.
    let hosted = unsafe { &mut *record };
    let mut inner = Box::new(Scene::new(record as usize));
    inner.set_rect(rect);
    inner.set_element(&*hosted.element as *const Element as usize);
    hosted.scene = Some(inner);
    record
}

/// The element records of a hosted object, in creation order: a window's base
/// and controls, a tilemap's ground and layers, a sprite's or a plane's only
/// one. Every list a record's elements are in is walked by this list, so a
/// disposal takes them all.
impl Hosted {
    fn elements_mut(&mut self) -> Vec<&mut Element> {
        let mut elements: Vec<&mut Element> = Vec::with_capacity(2 + self.layers.len());
        elements.push(self.element.as_mut());
        if let Some(controls) = self.controls.as_mut() {
            elements.push(controls.as_mut());
        }
        for layer in self.layers.iter_mut() {
            elements.push(layer.as_mut());
        }
        elements
    }
}

/// Takes an element record out of every list it is in: the scene it is a
/// member of, and the RGSS1 child list that disposes it.
unsafe fn unlink_element(element: &mut Element) {
    // SAFETY: the element record is ours and live for the call.
    unsafe {
        detach(element as *mut Element);
        leave_child(element as *mut Element);
    }
}

/// Releases a hosted element's record for good, after a disposal: the elements
/// leave their lists, the disposable leaves the registry, and the record with
/// what is left of the object goes.
unsafe fn hosted_destroy(record: *mut Hosted) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller's contract: the record came from `hosted_create` and
    // this is its one release.
    let mut hosted = unsafe { Box::from_raw(record) };
    // SAFETY: the element records are ours and live until the box goes.
    unsafe {
        for element in hosted.elements_mut() {
            unlink_element(element);
        }
    }
    {
        let mut registry = DISPOSABLES.lock().unwrap_or_else(|e| e.into_inner());
        registry.remove((&*hosted.disposable) as *const Disposable as usize);
    }
    if !hosted.layers.is_empty() {
        PREPARED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key| *key != record as usize);
    }
    // A disposed record has no object; one released without a disposal still
    // frees its texture here.
    if let Some(object) = hosted.object.take() {
        environment().free_texture(object.texture());
    }
    release_temps(&mut hosted);
    // A viewport's own scene goes with it: every child that outlives it (a
    // disposed viewport's element, collected later) forgets both lists, so none
    // is left naming a record that no longer exists.
    if let Some(mut scene) = hosted.scene.take() {
        // SAFETY: the scene record is ours and its members/children are live
        // records (an element leaves before it is destroyed).
        unsafe {
            detach_children(&mut scene);
            detach_members(&mut scene);
        }
    }
}

/// Releases the value objects an engine-made element draws with (the C++
/// `EtcTemps`): they belong to the record, so the disposal and the record's own
/// release both drop them. Nothing looks at them afterwards — the object that
/// named them is gone.
fn release_temps(hosted: &mut Hosted) {
    let Some(values) = values::try_get() else {
        hosted.temps.clear();
        return;
    };
    for handle in hosted.temps.drain(..) {
        // SAFETY: the record owns them, they were never handed to a Ruby
        // object, and the object that named them is gone.
        unsafe { values.destroy(handle) };
    }
}

/// `Disposable::dispose` for a hosted element: leave every list, free the
/// object it drew with, set the flag. A second call is a no-op.
unsafe fn hosted_dispose(record: *mut Hosted) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    if hosted.disposable.is_disposed() {
        return;
    }
    // An RGSS1 viewport disposes the children it holds first, in the order they
    // joined — `Viewport::afterDispose`'s cascade, which the C++
    // `disposeHostedElement` ran in its own frames. A child is a hosted record,
    // so the cascade is this same call, one level down. A tilemap's layers are
    // children of a viewport too, but a tilemap is not disposed with it (the
    // C++ cast to `Disposable` decided exactly that: a layer was not one), so
    // those elements only leave the list.
    let children: Vec<usize> = hosted
        .scene
        .as_ref()
        .map(|scene| scene.children().to_vec())
        .unwrap_or_default();
    for key in children {
        // SAFETY: a child of a live record is a live element record, and a
        // hosted element's owner is the record that holds it.
        let element = unsafe { &*(key as *const Element) };
        let owner = element.owner() as *mut Hosted;
        if owner.is_null() {
            continue;
        }
        // SAFETY: as above.
        let is_tilemap = unsafe { !(*owner).layers.is_empty() };
        if is_tilemap {
            // SAFETY: the element is live and in a list that is live.
            unsafe { leave_child(key as *mut Element) };
        } else {
            // SAFETY: the record is live; a second disposal is a no-op.
            unsafe { hosted_dispose(owner) };
        }
    }
    // SAFETY: the element records are ours and live.
    unsafe {
        for element in hosted.elements_mut() {
            unlink_element(element);
        }
    }
    if let Some(object) = hosted.object.take() {
        environment().free_texture(object.texture());
    }
    release_temps(hosted);
    hosted.disposable.mark_disposed();
}

impl Hosted {
    /// The viewport's own scene record, or NULL for every other kind. What the
    /// engine's cascade and its nested composite ask for, and what
    /// `scene::viewport_scene` answers for a Rust element's `viewport=`.
    fn inner_scene(&self) -> *mut Scene {
        self.scene.as_ref().map_or(std::ptr::null_mut(), |scene| {
            scene.as_ref() as *const Scene as *mut Scene
        })
    }
}

impl Hosted {
    fn set_geometry(&mut self, geometry: susanoo_scene::scene::Geometry) {
        let Some(object) = self.object.as_mut() else {
            return;
        };
        let values = [
            geometry.rect[0],
            geometry.rect[1],
            geometry.rect[2],
            geometry.rect[3],
            geometry.orig[0],
            geometry.orig[1],
        ];
        for (index, value) in values.into_iter().enumerate() {
            object.set(SCENE_GEOMETRY_BASE + index as i32, f64::from(value));
        }
    }
}

/// `MKXPZ_SCENE_GEOMETRY_*`: the six ints of a scene's geometry, from the
/// engine's geometry-change notification.
///
/// # Safety
/// `record` is a live hosted element; `values` points to six readable ints (or
/// is null).
unsafe extern "C" fn set_hosted_geometry(record: *mut Hosted, values: *const i32) {
    guarded(|| {
        if record.is_null() || values.is_null() {
            return;
        }
        // SAFETY: the caller passes six ints, as `hostSetGeometry` wrote them.
        let values: [i32; 6] = unsafe { *(values as *const [i32; 6]) };
        // SAFETY: as documented.
        let hosted = unsafe { &mut *record };
        let Some(object) = hosted.object.as_mut() else {
            return;
        };
        for (index, value) in values.into_iter().enumerate() {
            object.set(SCENE_GEOMETRY_BASE + index as i32, f64::from(value));
        }
    });
}

/// The items of a hosted element's own frame, from the objects its record
/// holds: what `ownItems` describes for a sprite or a plane, and — for a
/// window — what `windowItems` did for a facade, in the part the entry names
/// (0 the base, 1 the controls). `flags` is the plan entry's: [`DRAWABLE`] and,
/// from [`element::PART_SHIFT`] up, the part.
///
/// A sprite or plane the engine does not show has no frame at all: the C++
/// returned before it gathered one (and so does not report a mega bitmap it
/// never looked at). A window's frame is described whatever the flag says: the
/// C++ `Window::draw` read no viewport visibility, so hiding a viewport never
/// hid a window, and this keeps that.
///
/// # Safety
/// `record` is a live hosted element; `count` holds one writable `size_t`.
unsafe extern "C" fn describe_hosted(
    record: *mut Hosted,
    flags: i32,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        if record.is_null() || count.is_null() {
            return std::ptr::null();
        }
        // SAFETY: as documented.
        let hosted = unsafe { &mut *record };
        let drawable = flags & DRAWABLE != 0;
        let part = flags >> element::PART_SHIFT;
        // The flash is the record's, as a facade's `Flashable` face was: a
        // sprite fades its colour while a plane never starts one.
        let flash = hosted.flash.face();
        let Some(object) = hosted.object.as_mut() else {
            // SAFETY: as documented.
            unsafe { count.write(0) };
            return std::ptr::null();
        };
        let items = match object.kind() {
            // A window draws in one or two pieces of the same object; the host
            // resolves the objects it points at, as the C++ facade marshalled
            // them before.
            Kind::Window | Kind::WindowVx => {
                let face = window_face(object);
                object.window_items(part, &face)
            }
            // A tilemap draws one layer per element: part 0 is the ground (with
            // the flashing tiles), part `PART_LAYERS + slot` the z-layer that
            // slot drew at the last prepare. What the C++ `GroundLayer::draw`
            // and `ZLayer::draw` asked `drawTilemapItems` for.
            Kind::Tilemap => {
                let layer = if part <= element::PART_BASE {
                    -1
                } else {
                    hosted
                        .layer_index
                        .get((part - element::PART_LAYERS) as usize)
                        .copied()
                        .unwrap_or(0)
                };
                let frame = tilemap_frame(object, layer);
                object.tilemap_items(&frame)
            }
            // A VX tilemap's part 0 is its ground, part 1 the tiles drawn over
            // the player (the C++ `drawLayer`).
            Kind::TilemapVx => {
                let frame = tilemap_vx_frame(object, i32::from(part > element::PART_BASE));
                object.tilemap_vx_items(&frame)
            }
            _ => {
                let (resolved, face) = if drawable {
                    (resolve(object), flash)
                } else {
                    (refs::Resolved::default(), flashable::Face::default())
                };
                object.own_items(&resolved, face)
            }
        };
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/// Disposes a hosted element (`Graphics::reset`, a viewport's cascade).
///
/// # Safety
/// `record` is a live hosted element, or null.
unsafe extern "C" fn dispose_hosted(record: *mut Hosted) {
    // SAFETY: as documented.
    guarded(|| unsafe { hosted_dispose(record) });
}

/// `MKXPZ_PLANE_*` (the host object's plane properties) from the Ruby binding's
/// `MKXPZ_RUBY_SCENE_PROP_*` numbers: two namespaces, one object.
fn plane_prop(property: i32) -> Option<plane::Prop> {
    match property {
        ruby_prop::OX => Some(plane::Prop::Ox),
        ruby_prop::OY => Some(plane::Prop::Oy),
        ruby_prop::ZOOM_X => Some(plane::Prop::ZoomX),
        ruby_prop::ZOOM_Y => Some(plane::Prop::ZoomY),
        ruby_prop::OPACITY => Some(plane::Prop::Opacity),
        ruby_prop::BLEND_TYPE => Some(plane::Prop::BlendType),
        _ => None,
    }
}

/// `MKXPZ_SPRITE_*` (the host object's sprite properties) from the same Ruby
/// numbers. The two diverge after `oy`: the element record owns `z` and
/// `visible`, which a sprite's own object does not number.
fn sprite_prop(property: i32) -> Option<sprite::Prop> {
    match property {
        ruby_prop::X => Some(sprite::Prop::X),
        ruby_prop::Y => Some(sprite::Prop::Y),
        ruby_prop::OX => Some(sprite::Prop::Ox),
        ruby_prop::OY => Some(sprite::Prop::Oy),
        ruby_prop::ZOOM_X => Some(sprite::Prop::ZoomX),
        ruby_prop::ZOOM_Y => Some(sprite::Prop::ZoomY),
        ruby_prop::ANGLE => Some(sprite::Prop::Angle),
        ruby_prop::MIRROR => Some(sprite::Prop::Mirror),
        ruby_prop::BUSH_DEPTH => Some(sprite::Prop::BushDepth),
        ruby_prop::BUSH_OPACITY => Some(sprite::Prop::BushOpacity),
        ruby_prop::OPACITY => Some(sprite::Prop::Opacity),
        ruby_prop::BLEND_TYPE => Some(sprite::Prop::BlendType),
        ruby_prop::INVERT => Some(sprite::Prop::Invert),
        ruby_prop::WAVE_AMP => Some(sprite::Prop::WaveAmp),
        ruby_prop::WAVE_LENGTH => Some(sprite::Prop::WaveLength),
        ruby_prop::WAVE_SPEED => Some(sprite::Prop::WaveSpeed),
        ruby_prop::WAVE_PHASE => Some(sprite::Prop::WavePhase),
        ruby_prop::PATTERN_BLEND_TYPE => Some(sprite::Prop::PatternBlendType),
        ruby_prop::PATTERN_TILE => Some(sprite::Prop::PatternTile),
        ruby_prop::PATTERN_OPACITY => Some(sprite::Prop::PatternOpacity),
        ruby_prop::PATTERN_SCROLL_X => Some(sprite::Prop::PatternScrollX),
        ruby_prop::PATTERN_SCROLL_Y => Some(sprite::Prop::PatternScrollY),
        ruby_prop::PATTERN_ZOOM_X => Some(sprite::Prop::PatternZoomX),
        ruby_prop::PATTERN_ZOOM_Y => Some(sprite::Prop::PatternZoomY),
        _ => None,
    }
}

/// `MKXPZ_WINDOW_*` (RGSS1) and `MKXPZ_WINDOWVX_*` (RGSS2/3) — the host
/// objects' own property numbers — from the Ruby binding's
/// `MKXPZ_RUBY_SCENE_PROP_*` numbers: one namespace per kind, because the two
/// enums diverge where the classes do (`stretch` is RGSS1's,
/// `padding`/`openness`/`arrows_visible` are RGSS2/3's).
fn window_prop(kind: Kind, property: i32) -> Option<i32> {
    match kind {
        Kind::Window => Some(match property {
            ruby_prop::X => window::Prop::X,
            ruby_prop::Y => window::Prop::Y,
            ruby_prop::WIDTH => window::Prop::Width,
            ruby_prop::HEIGHT => window::Prop::Height,
            ruby_prop::OX => window::Prop::Ox,
            ruby_prop::OY => window::Prop::Oy,
            ruby_prop::OPACITY => window::Prop::Opacity,
            ruby_prop::BACK_OPACITY => window::Prop::BackOpacity,
            ruby_prop::CONTENTS_OPACITY => window::Prop::ContentsOpacity,
            ruby_prop::STRETCH => window::Prop::Stretch,
            ruby_prop::ACTIVE => window::Prop::Active,
            ruby_prop::PAUSE => window::Prop::Pause,
            _ => return None,
        } as i32),
        Kind::WindowVx => Some(match property {
            ruby_prop::X => window_vx::Prop::X,
            ruby_prop::Y => window_vx::Prop::Y,
            ruby_prop::WIDTH => window_vx::Prop::Width,
            ruby_prop::HEIGHT => window_vx::Prop::Height,
            ruby_prop::OX => window_vx::Prop::Ox,
            ruby_prop::OY => window_vx::Prop::Oy,
            ruby_prop::PADDING => window_vx::Prop::Padding,
            ruby_prop::PADDING_BOTTOM => window_vx::Prop::PaddingBottom,
            ruby_prop::OPACITY => window_vx::Prop::Opacity,
            ruby_prop::BACK_OPACITY => window_vx::Prop::BackOpacity,
            ruby_prop::CONTENTS_OPACITY => window_vx::Prop::ContentsOpacity,
            ruby_prop::OPENNESS => window_vx::Prop::Openness,
            ruby_prop::ACTIVE => window_vx::Prop::Active,
            ruby_prop::ARROWS_VISIBLE => window_vx::Prop::ArrowsVisible,
            ruby_prop::PAUSE => window_vx::Prop::Pause,
            _ => return None,
        } as i32),
        _ => None,
    }
}

/// The host object's property number for a Ruby one, in that kind's own
/// namespace (a sprite's, a plane's and a window's are not the same).
fn object_prop(kind: Kind, property: i32) -> Option<i32> {
    match kind {
        Kind::Sprite => sprite_prop(property).map(|prop| prop as i32),
        Kind::Plane => plane_prop(property).map(|prop| prop as i32),
        Kind::Window | Kind::WindowVx => window_prop(kind, property),
        // A tilemap's own attributes (`MKXPZ_TILEMAP_*` / `MKXPZ_TILEMAPVX_*`):
        // the numbers of its host object, not the element record's. `visible`
        // is here for both, `z` never (RGSS's tilemaps have none).
        Kind::Tilemap => Some(match property {
            ruby_prop::OX => tilemap::Prop::Ox as i32,
            ruby_prop::OY => tilemap::Prop::Oy as i32,
            ruby_prop::VISIBLE => tilemap::Prop::Visible as i32,
            ruby_prop::OPACITY => tilemap::Prop::Opacity as i32,
            ruby_prop::BLEND_TYPE => tilemap::Prop::BlendType as i32,
            _ => return None,
        }),
        Kind::TilemapVx => Some(match property {
            ruby_prop::OX => tilemap_vx::Prop::Ox as i32,
            ruby_prop::OY => tilemap_vx::Prop::Oy as i32,
            ruby_prop::VISIBLE => tilemap_vx::Prop::Visible as i32,
            _ => return None,
        }),
        _ => None,
    }
}

/// `z` and `visible` are the element record's; the rest the object's.
unsafe fn hosted_set(record: *mut Hosted, property: i32, value: f64) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    match property {
        ruby_prop::Z => {
            // A window's controls are the element at z + 2 (`Window::setZ`).
            hosted.element.set(element::Z, value);
            if let Some(controls) = hosted.controls.as_mut() {
                controls.set(element::Z, value + 2.0);
            }
            return;
        }
        ruby_prop::VISIBLE => {
            // A tilemap is one element per layer, and its own flag is the
            // object's: `Tilemap::setVisible` set it, returned early while the
            // map had nothing to draw (`MKXPZ_TILEMAP_READY`), and otherwise
            // moved the ground and the layers with quads; `TilemapVX::
            // setVisible` moved its two elements every time.
            if !hosted.layers.is_empty() {
                let xp = hosted.object.as_ref().map(|object| object.kind()) == Some(Kind::Tilemap);
                if let Some(object) = hosted.object.as_mut() {
                    let which = if xp {
                        tilemap::Prop::Visible as i32
                    } else {
                        tilemap_vx::Prop::Visible as i32
                    };
                    object.set(which, value);
                }
                let ready = !xp
                    || hosted
                        .object
                        .as_ref()
                        .is_some_and(|object| object.get(tilemap::Prop::Ready as i32) != 0.0);
                if ready {
                    hosted.element.set(element::VISIBLE, value);
                    let active = hosted.active_layers.max(0) as usize;
                    for (slot, layer) in hosted.layers.iter_mut().enumerate() {
                        if !xp || slot < active {
                            layer.set(element::VISIBLE, value);
                        }
                    }
                }
                return;
            }
            hosted.element.set(element::VISIBLE, value);
            if let Some(controls) = hosted.controls.as_mut() {
                controls.set(element::VISIBLE, value);
            }
            return;
        }
        // `Sprite#y=`: the element record keeps the y RGSS2 and later order
        // sprites of equal z by (`setSpriteY`, from `MKXPZ_SPRITE_SORT_Y`).
        // Only a sprite has that tie-break; a window's y is its object's own
        // attribute and falls through to the property map below.
        ruby_prop::Y => {
            if let Some(object) = hosted.object.as_mut()
                && object.kind() == Kind::Sprite
            {
                object.set(sprite::Prop::Y as i32, value);
                let sort_y = object.sort_y();
                hosted.element.set(element::SPRITE_Y, sort_y);
                return;
            }
        }
        // A viewport's `ox=`/`oy=` move the origin of the scene its members are
        // laid out by (`Viewport::setOX`/`setOY`). The members are notified at
        // the next composite (`hosted_viewport_sync`), where the engine's own
        // frames call their `onGeometryChange`; a script cannot observe the
        // difference before that frame.
        ruby_prop::OX | ruby_prop::OY => {
            if let Some(scene) = hosted.scene.as_mut() {
                let axis = if property == ruby_prop::OX { 0 } else { 1 };
                if scene.set_orig_axis(axis, value as i32) {
                    hosted.geometry_dirty = true;
                }
                return;
            }
        }
        _ => {}
    }
    if let Some(object) = hosted.object.as_mut()
        && let Some(prop) = object_prop(object.kind(), property)
    {
        object.set(prop, value);
    }
}

unsafe fn hosted_get(record: *const Hosted, property: i32) -> f64 {
    if record.is_null() {
        return 0.0;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &*record };
    match property {
        ruby_prop::Z => hosted.element.get(element::Z),
        // RGSS1's `Tilemap#visible` is the object's own flag (the C++
        // `get(MKXPZ_TILEMAP_VISIBLE)`): a hidden map's elements are hidden too,
        // but `ready` gates them, so the element does not answer for it.
        ruby_prop::VISIBLE
            if hosted.object.as_ref().map(|object| object.kind()) == Some(Kind::Tilemap) =>
        {
            hosted
                .object
                .as_ref()
                .map_or(0.0, |object| object.get(tilemap::Prop::Visible as i32))
        }
        ruby_prop::VISIBLE => hosted.element.get(element::VISIBLE),
        // Only a viewport has a scene whose origin `ox`/`oy` name; a sprite's,
        // a plane's and a window's are their own object's attributes and fall
        // through to the property map below.
        ruby_prop::OX | ruby_prop::OY if hosted.scene.is_some() => {
            let geometry = hosted.scene.as_ref().expect("checked").geometry();
            if property == ruby_prop::OX {
                f64::from(geometry.orig[0])
            } else {
                f64::from(geometry.orig[1])
            }
        }
        _ => match hosted.object.as_ref() {
            Some(object) => {
                object_prop(object.kind(), property).map_or(0.0, |prop| object.get(prop))
            }
            None => 0.0,
        },
    }
}

/// `bitmap=`, `windowskin=` and `contents=`, with the shared rule
/// (`nullOrDisposed` is no bitmap, and a sprite's source rectangle takes the
/// bitmap's whole rectangle). `which` is the reference the property binds:
/// [`refs::BITMAP`], [`refs::WINDOWSKIN`] or [`refs::CONTENTS`].
unsafe fn hosted_set_bitmap(record: *mut Hosted, which: i32, bitmap: *mut c_void) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    if let Some(object) = hosted.object.as_mut() {
        set_bitmap_reference(object, which, bitmap);
    }
}

unsafe fn hosted_reference(record: *const Hosted, which: i32) -> *mut c_void {
    if record.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &*record };
    hosted
        .object
        .as_ref()
        .map_or(std::ptr::null_mut(), |object| {
            object.reference(which) as *mut c_void
        })
}

unsafe fn hosted_set_reference(record: *mut Hosted, which: i32, value: *mut c_void) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    if let Some(object) = hosted.object.as_mut() {
        object.set_reference(which, value as usize);
    }
}

/// `src_rect=`, `color=`, `tone=` and `cursor_rect=`: the argument's values are
/// copied into the element's own object (`rectAssign`, `colorAssign`,
/// `toneAssign`), so the object a script holds answers the new values and the
/// address the host reads stays the same. A sprite's source rectangle is one of
/// them: without the copy the rectangle the getter returns keeps the bitmap's
/// whole rectangle, which is what `bitmap=` puts there.
unsafe fn hosted_set_value(record: *mut Hosted, which: i32, value: *mut c_void) {
    if record.is_null() {
        return;
    }
    let kind = match which {
        refs::COLOR => ValueKind::Color,
        refs::TONE => ValueKind::Tone,
        refs::SRC_RECT | refs::CURSOR_RECT | refs::RECT => ValueKind::Rect,
        _ => return,
    };
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    let Some(object) = hosted.object.as_ref() else {
        return;
    };
    let own = object.reference(which) as *mut c_void;
    // SAFETY: both are live host objects of the kind the Ruby layer checked.
    let handles = unsafe { (Handle::from_raw(kind, own), Handle::from_raw(kind, value)) };
    if let (Some(own), Some(given)) = handles {
        values::get().assign(own, given);
    }
}

/// `viewport=`: leave the old viewport's child list, join the new one, register
/// in its scene and take that scene's geometry — the C++ `setViewport` and
/// `setScene` in one call. A window moves both of its elements (its base and
/// its controls); `Window::onViewportChange` re-inserted the controls into the
/// window's scene, which is the one call below.
unsafe fn hosted_set_viewport(record: *mut Hosted, scene: *mut Scene, joins_child: bool) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record and the scene is the engine's live
    // record (or null).
    let hosted = unsafe { &mut *record };
    unsafe {
        for element in hosted.elements_mut() {
            leave_child(element);
            if scene.is_null() {
                detach(element);
            } else {
                if joins_child {
                    join_child(scene, element);
                }
                register(scene, element);
            }
        }
    }
    if !scene.is_null() {
        // SAFETY: as above.
        hosted.set_geometry(unsafe { (*scene).geometry() });
    }
}

/// The host's `Plane` objects (`crate::plane::PlaneObjects`): the first
/// class whose object is Rust's.
pub struct HostPlanes;

// The trait's methods take the host's own handles. `susanoo_ruby` cannot see
// this crate, so the pointer is what it holds in a Plane's typed data; the
// trait documents the liveness contract, and every method here is the one that
// dereferences it (the same shape as the `unsafe extern "C"` calls above).
#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl crate::plane::PlaneObjects for HostPlanes {
    fn create(&self, scene: *mut c_void, joins_child: bool) -> *mut c_void {
        guarded(|| unsafe { hosted_create(Kind::Plane, scene.cast::<Scene>(), joins_child) }.cast())
    }

    fn destroy(&self, plane: *mut c_void) {
        guarded(|| unsafe { hosted_destroy(plane.cast::<Hosted>()) });
    }

    fn disposed(&self, plane: *const c_void) -> bool {
        if plane.is_null() {
            return true;
        }
        // SAFETY: the caller holds a live record.
        unsafe { (*(plane as *const Hosted)).disposable.is_disposed() }
    }

    fn set(&self, plane: *mut c_void, property: i32, value: f64) {
        guarded(|| unsafe { hosted_set(plane.cast::<Hosted>(), property, value) });
    }

    fn get(&self, plane: *const c_void, property: i32) -> f64 {
        guarded(|| unsafe { hosted_get(plane.cast::<Hosted>(), property) })
    }

    fn set_bitmap(&self, plane: *mut c_void, bitmap: *mut c_void) {
        guarded(|| unsafe { hosted_set_bitmap(plane.cast::<Hosted>(), refs::BITMAP, bitmap) });
    }

    fn reference(&self, plane: *const c_void, which: i32) -> *mut c_void {
        guarded(|| unsafe { hosted_reference(plane.cast::<Hosted>(), which) })
    }

    fn set_reference(&self, plane: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_reference(plane.cast::<Hosted>(), which, value) });
    }

    fn set_value(&self, plane: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_value(plane.cast::<Hosted>(), which, value) });
    }

    fn set_viewport(&self, plane: *mut c_void, scene: *mut c_void, joins_child: bool) {
        guarded(|| unsafe {
            hosted_set_viewport(plane.cast::<Hosted>(), scene.cast::<Scene>(), joins_child)
        });
    }
}

/// The host's implementation of the plane's calls, installed once at start-up
/// (`engine.rs`), as the bitmap store and the value objects are.
pub static HOST_PLANES: HostPlanes = HostPlanes;

/* ---- the sprite the engine shows itself ------------------------------- */

/// `MkxpzHostScene::engineSprite`: the frame and the letterbox a movie plays
/// with (`graphics.cpp`), made the way a script's `Sprite.new` makes one — a
/// hosted record in `scene` — so there is one implementation of a sprite and
/// the C++ class that used to be here is gone.
///
/// The object takes `bitmap` (through the shared bitmap rule, which copies its
/// rectangle into the source rectangle), `zoom` as both zooms, and its position
/// and z — what the C++ `showEngineSprite` set.
///
/// # Safety
/// `scene` is the engine's live scene record (or null); `bitmap` is a live
/// engine bitmap handle or null.
unsafe extern "C" fn engine_sprite(
    scene: *mut Scene,
    bitmap: *mut c_void,
    zoom: f64,
    x: i32,
    y: i32,
    z: i32,
) -> *mut Hosted {
    guarded(|| {
        // SAFETY: as documented.
        let record = unsafe { hosted_create(Kind::Sprite, scene, false) };
        // SAFETY: the record was just made and nothing else holds it yet.
        let hosted = unsafe { &mut *record };
        let mut sort_y = 0.0;
        if let Some(object) = hosted.object.as_mut() {
            // SAFETY: the bitmap is the engine's (see above).
            set_bitmap_reference(object, refs::BITMAP, bitmap);
            object.set(sprite::Prop::ZoomX as i32, zoom);
            object.set(sprite::Prop::ZoomY as i32, zoom);
            object.set(sprite::Prop::X as i32, f64::from(x));
            object.set(sprite::Prop::Y as i32, f64::from(y));
            // `Sprite::setY`'s tie-break: the y itself in RGSS2 and later, 0
            // before (`MKXPZ_SPRITE_SORT_Y`).
            sort_y = object.sort_y();
        }
        hosted.element.set(element::Z, f64::from(z));
        hosted.element.set(element::SPRITE_Y, sort_y);
        record
    })
}

/// `MkxpzHostScene::freeEngineSprite`: disposes the movie's sprite and releases
/// its record — what `delete sprite` did through `~Sprite`/`Disposable::dispose`.
/// The caller holds the graphics lock (the disposal frees what the frame drew
/// with, a texture included).
///
/// # Safety
/// `record` is a live hosted sprite, disposed and released here, or null.
unsafe extern "C" fn free_engine_sprite(record: *mut Hosted) {
    guarded(|| {
        // SAFETY: as documented.
        unsafe {
            hosted_dispose(record);
            hosted_destroy(record);
        }
    });
}

/* ---- the sprite's own operations -------------------------------------- */

/// `Sprite#update`: the flash's counter, then the sprite's own animation (the
/// wave). The C++ `Sprite::update` called `Flashable::update` and then the host.
unsafe fn hosted_update(record: *mut Hosted) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    hosted.flash.update();
    if let Some(object) = hosted.object.as_mut() {
        object.update();
    }
}

/// `Sprite#flash(color, duration)`: the tint is the host `Color`'s channels as
/// the renderer takes them (`colorNorm`: `/255`), or none for the empty flash
/// that hides the sprite.
unsafe fn hosted_flash(record: *mut Hosted, color: *mut c_void, duration: i32) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record and, when non-null, a live host
    // `Color` the Ruby layer checked.
    let hosted = unsafe { &mut *record };
    let tint = unsafe { Handle::from_raw(ValueKind::Color, color) }.map(|color| {
        let values = values::get();
        [0, 1, 2, 3].map(|index| values.channel(color, index) / 255.0)
    });
    hosted.flash.start(tint, duration);
}

/// `Sprite#width` and `#height`: the source rectangle's size, which is the C++
/// `rectIntRect(&getSrcRect())` read of the sprite's own `Rect`.
unsafe fn hosted_size(record: *const Hosted) -> [i32; 2] {
    if record.is_null() {
        return [0; 2];
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &*record };
    let Some(object) = hosted.object.as_ref() else {
        return [0; 2];
    };
    let rect = object.src_rect();
    // SAFETY: the reference names the live `Rect` the sprite owns; nothing is
    // kept past the call.
    let Some(rect) = (unsafe { Handle::from_raw(ValueKind::Rect, rect as *mut c_void) }) else {
        return [0; 2];
    };
    let values = values::get();
    [
        values.channel(rect, 2) as i32,
        values.channel(rect, 3) as i32,
    ]
}

/// The host's `Sprite` objects (`crate::sprite::SpriteObjects`): the
/// second class whose object is Rust's, and the one the engine also makes for
/// itself while a movie plays.
pub struct HostSprites;

// As for the planes: the trait's pointers are the host's own handles, and the
// trait documents the liveness contract every method here relies on.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl crate::sprite::SpriteObjects for HostSprites {
    fn create(&self, scene: *mut c_void, joins_child: bool) -> *mut c_void {
        guarded(|| {
            unsafe { hosted_create(Kind::Sprite, scene.cast::<Scene>(), joins_child) }.cast()
        })
    }

    fn destroy(&self, sprite: *mut c_void) {
        guarded(|| unsafe { hosted_destroy(sprite.cast::<Hosted>()) });
    }

    fn disposed(&self, sprite: *const c_void) -> bool {
        if sprite.is_null() {
            return true;
        }
        // SAFETY: the caller holds a live record.
        unsafe { (*(sprite as *const Hosted)).disposable.is_disposed() }
    }

    fn set(&self, sprite: *mut c_void, property: i32, value: f64) {
        guarded(|| unsafe { hosted_set(sprite.cast::<Hosted>(), property, value) });
    }

    fn get(&self, sprite: *const c_void, property: i32) -> f64 {
        guarded(|| unsafe { hosted_get(sprite.cast::<Hosted>(), property) })
    }

    fn set_bitmap(&self, sprite: *mut c_void, bitmap: *mut c_void) {
        guarded(|| unsafe { hosted_set_bitmap(sprite.cast::<Hosted>(), refs::BITMAP, bitmap) });
    }

    fn reference(&self, sprite: *const c_void, which: i32) -> *mut c_void {
        guarded(|| unsafe { hosted_reference(sprite.cast::<Hosted>(), which) })
    }

    fn set_reference(&self, sprite: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_reference(sprite.cast::<Hosted>(), which, value) });
    }

    fn set_value(&self, sprite: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_value(sprite.cast::<Hosted>(), which, value) });
    }

    fn set_viewport(&self, sprite: *mut c_void, scene: *mut c_void, joins_child: bool) {
        guarded(|| unsafe {
            hosted_set_viewport(sprite.cast::<Hosted>(), scene.cast::<Scene>(), joins_child)
        });
    }

    fn update(&self, sprite: *mut c_void) {
        guarded(|| unsafe { hosted_update(sprite.cast::<Hosted>()) });
    }

    fn flash(&self, sprite: *mut c_void, color: *mut c_void, duration: i32) {
        guarded(|| unsafe { hosted_flash(sprite.cast::<Hosted>(), color, duration) });
    }

    fn size(&self, sprite: *const c_void) -> [i32; 2] {
        guarded(|| unsafe { hosted_size(sprite.cast::<Hosted>()) })
    }
}

/// The host's implementation of the sprite's calls, installed once at start-up
/// (`engine.rs`), as the plane's is.
pub static HOST_SPRITES: HostSprites = HostSprites;

/* ---- the viewport ------------------------------------------------------ */

/// The rectangle a hosted viewport's own scene holds (the one its children are
/// laid out in and clipped to).
unsafe fn hosted_viewport_rect(record: *const Hosted) -> [i32; 4] {
    if record.is_null() {
        return [0; 4];
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &*record };
    hosted
        .scene
        .as_ref()
        .map_or([0; 4], |scene| scene.geometry().rect)
}

/// `Viewport#update`: the flash's counter (the C++ `Viewport::update` called
/// `Flashable::update` and nothing else).
unsafe fn hosted_viewport_update(record: *mut Hosted) {
    if record.is_null() {
        return;
    }
    // SAFETY: the caller holds a live record.
    unsafe { &mut *record }.flash.update();
}

/// The host's `Viewport` objects (`crate::viewport::ViewportObjects`):
/// the fifth class whose object is Rust's, and the one whose record owns a scene
/// of its own. The object it draws with is `susanoo_scene::viewport::Viewport`;
/// the clip and the effects of its frame are gathered here at composite time
/// ([`hosted_viewport_sync`], [`hosted_viewport_items`]), and its disposal — an
/// RGSS1 cascade included — runs through the engine's own frames
/// (`SceneRuby::dispose_hosted`).
pub struct HostViewports;

// As for the planes and sprites: the trait's pointers are the host's own
// handles, and the trait documents the liveness contract every method relies
// on.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl crate::viewport::ViewportObjects for HostViewports {
    fn create(&self, scene: *mut c_void, rect: Option<[i32; 4]>) -> *mut c_void {
        guarded(|| unsafe { hosted_create_viewport(scene.cast::<Scene>(), rect).cast::<c_void>() })
    }

    fn destroy(&self, viewport: *mut c_void) {
        guarded(|| unsafe { hosted_destroy(viewport.cast::<Hosted>()) });
    }

    fn disposed(&self, viewport: *const c_void) -> bool {
        guarded(|| {
            if viewport.is_null() {
                return true;
            }
            // SAFETY: the caller holds a live record.
            unsafe { (*(viewport as *const Hosted)).disposable.is_disposed() }
        })
    }

    fn rect(&self, viewport: *const c_void) -> [i32; 4] {
        guarded(|| unsafe { hosted_viewport_rect(viewport.cast::<Hosted>()) })
    }

    fn set(&self, viewport: *mut c_void, property: i32, value: f64) {
        guarded(|| unsafe { hosted_set(viewport.cast::<Hosted>(), property, value) });
    }

    fn get(&self, viewport: *const c_void, property: i32) -> f64 {
        guarded(|| unsafe { hosted_get(viewport.cast::<Hosted>(), property) })
    }

    fn reference(&self, viewport: *const c_void, which: i32) -> *mut c_void {
        guarded(|| unsafe { hosted_reference(viewport.cast::<Hosted>(), which) })
    }

    fn set_reference(&self, viewport: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_reference(viewport.cast::<Hosted>(), which, value) });
    }

    fn set_value(&self, viewport: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_value(viewport.cast::<Hosted>(), which, value) });
    }

    fn update(&self, viewport: *mut c_void) {
        guarded(|| unsafe { hosted_viewport_update(viewport.cast::<Hosted>()) });
    }

    fn flash(&self, viewport: *mut c_void, color: *mut c_void, duration: i32) {
        guarded(|| unsafe { hosted_flash(viewport.cast::<Hosted>(), color, duration) });
    }
}

/// The host's implementation of the viewport's calls, installed once at
/// start-up (`engine.rs`), as the plane's and the sprite's are.
pub static HOST_VIEWPORTS: HostViewports = HostViewports;

/* ---- the windows ------------------------------------------------------- */

/// The host's `Window` objects (`crate::window::WindowObjects`): RGSS1's
/// window and RGSS2/3's are one record, because they are one shape — an object
/// in a scene with a windowskin, a contents, a cursor rectangle, (RGSS2/3) a
/// tone and an offscreen target — and they differ in which attributes the
/// object has, not in how it lives. RGSS1's is the one with a second element
/// (the controls at z + 2).
///
/// `kind` says which: [`Kind::Window`] or [`Kind::WindowVx`]. The record, its
/// two elements, its disposal and its plan entries are the same for both.
pub struct HostWindows;

// As for the planes and sprites: the trait's pointers are the host's own
// handles, and the trait documents the liveness contract every method here
// relies on.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl crate::window::WindowObjects for HostWindows {
    fn create(
        &self,
        kind: crate::scene::Kind,
        scene: *mut c_void,
        joins_child: bool,
        box_: Option<[i32; 4]>,
    ) -> *mut c_void {
        guarded(|| {
            let kind = match kind {
                crate::scene::Kind::Window => Kind::Window,
                crate::scene::Kind::WindowVx => Kind::WindowVx,
                // The class only ever asks for its own kind.
                _ => return std::ptr::null_mut(),
            };
            // The defaults `WindowVX`'s constructor set: z 100 and the y that
            // orders equal z in RGSS3, 0 in RGSS2 (`DEF_Z`, `DEF_SPRITE_Y`).
            let vx = kind == Kind::WindowVx;
            let (z, sprite_y) = if vx && version() >= 3 {
                (100, i32::MAX)
            } else {
                (0, 0)
            };
            // SAFETY: the caller passes the engine's live scene record (or
            // null), as the plane's and sprite's create do.
            let record =
                unsafe { hosted_create_at(kind, scene.cast::<Scene>(), joins_child, z, sprite_y) };
            // SAFETY: the record was just made and nothing else holds it yet.
            let hosted = unsafe { &mut *record };
            let Some(object) = hosted.object.as_mut() else {
                return record.cast();
            };
            if vx {
                // Before the box: `WindowVx::set(Prop::Rgss)` resets the
                // defaults and keeps x, y, width and height.
                object.set(window_vx::Prop::Rgss as i32, f64::from(version()));
            }
            if let Some([x, y, width, height]) = box_ {
                for (prop, value) in [
                    (window_vx::Prop::X, x),
                    (window_vx::Prop::Y, y),
                    (window_vx::Prop::Width, width),
                    (window_vx::Prop::Height, height),
                ] {
                    object.set(prop as i32, f64::from(value));
                }
            }
            record.cast()
        })
    }

    fn destroy(&self, window: *mut c_void) {
        guarded(|| unsafe { hosted_destroy(window.cast::<Hosted>()) });
    }

    fn disposed(&self, window: *const c_void) -> bool {
        if window.is_null() {
            return true;
        }
        // SAFETY: the caller holds a live record.
        unsafe { (*(window as *const Hosted)).disposable.is_disposed() }
    }

    fn set(&self, window: *mut c_void, property: i32, value: f64) {
        guarded(|| unsafe { hosted_set(window.cast::<Hosted>(), property, value) });
    }

    fn get(&self, window: *const c_void, property: i32) -> f64 {
        guarded(|| unsafe { hosted_get(window.cast::<Hosted>(), property) })
    }

    fn set_bitmap(&self, window: *mut c_void, which: i32, bitmap: *mut c_void) {
        guarded(|| unsafe { hosted_set_bitmap(window.cast::<Hosted>(), which, bitmap) });
    }

    fn reference(&self, window: *const c_void, which: i32) -> *mut c_void {
        guarded(|| unsafe { hosted_reference(window.cast::<Hosted>(), which) })
    }

    fn set_reference(&self, window: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_reference(window.cast::<Hosted>(), which, value) });
    }

    fn set_value(&self, window: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_value(window.cast::<Hosted>(), which, value) });
    }

    fn set_viewport(&self, window: *mut c_void, scene: *mut c_void, joins_child: bool) {
        guarded(|| unsafe {
            hosted_set_viewport(window.cast::<Hosted>(), scene.cast::<Scene>(), joins_child)
        });
    }

    fn update(&self, window: *mut c_void) {
        guarded(|| unsafe { hosted_update(window.cast::<Hosted>()) });
    }

    fn move_window(&self, window: *mut c_void, x: i32, y: i32, width: i32, height: i32) {
        guarded(|| {
            let record = window.cast::<Hosted>();
            if record.is_null() {
                return;
            }
            // SAFETY: the caller holds a live record.
            let hosted = unsafe { &mut *record };
            if let Some(object) = hosted.object.as_mut() {
                for (prop, value) in [
                    (window_vx::Prop::X, x),
                    (window_vx::Prop::Y, y),
                    (window_vx::Prop::Width, width),
                    (window_vx::Prop::Height, height),
                ] {
                    object.set(prop as i32, f64::from(value));
                }
            }
        });
    }

    fn open(&self, window: *const c_void) -> bool {
        guarded(|| unsafe { hosted_openness(window.cast::<Hosted>()) == 255 })
    }

    fn closed(&self, window: *const c_void) -> bool {
        guarded(|| unsafe { hosted_openness(window.cast::<Hosted>()) == 0 })
    }
}

/// `Window#openness`: a VX window's, 0 for a kind that has none.
unsafe fn hosted_openness(record: *const Hosted) -> i32 {
    if record.is_null() {
        return 0;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &*record };
    let Some(object) = hosted.object.as_ref() else {
        return 0;
    };
    if object.kind() != Kind::WindowVx {
        return 0;
    }
    object.get(window_vx::Prop::Openness as i32) as i32
}

/// The host's implementation of the windows' calls, installed once at start-up
/// (`engine.rs`), as the plane's and the sprite's are.
pub static HOST_WINDOWS: HostWindows = HostWindows;

/* ---- the tilemaps ------------------------------------------------------ */

/// The host's `Tilemap` objects (`crate::tilemap::TilemapObjects`):
/// RGSS1's tilemap and RGSS2/3's are one record, because they are one shape —
/// an object in a scene, one element per layer, the objects it points at (its
/// tileset and autotiles or its nine images, its tables, its colour and tone)
/// and the atlas texture it draws through — and they differ in which
/// references and attributes the object has, not in how it lives. `kind` says
/// which, as it does for the two windows.
///
/// The layers are the elements the C++ `GroundLayer`, `ZLayer` and
/// `AboveLayer` were: the ground is the record's `element` and every other
/// layer one of `Hosted::layers`, each carrying the part a plan entry names
/// ([`element::PART_LAYERS`]). Their z and visibility are the prepare's to set,
/// so the plan orders and hides them exactly as the facades did.
pub struct HostTilemaps;

// As for the planes, sprites, viewports and windows: the trait's pointers are
// the host's own handles, and the trait documents the liveness contract every
// method relies on.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl crate::tilemap::TilemapObjects for HostTilemaps {
    fn create(
        &self,
        kind: crate::scene::Kind,
        scene: *mut c_void,
        join_child: bool,
    ) -> *mut c_void {
        guarded(|| {
            let kind = match kind {
                crate::scene::Kind::Tilemap => Kind::Tilemap,
                crate::scene::Kind::TilemapVx => Kind::TilemapVx,
                // The class only ever asks for its own kind.
                _ => return std::ptr::null_mut(),
            };
            // SAFETY: the caller passes the engine's live scene record (or
            // null), as the plane's and window's create do.
            unsafe { hosted_create(kind, scene.cast::<Scene>(), join_child) }.cast::<c_void>()
        })
    }

    fn destroy(&self, tilemap: *mut c_void) {
        guarded(|| unsafe { hosted_destroy(tilemap.cast::<Hosted>()) });
    }

    fn disposed(&self, tilemap: *const c_void) -> bool {
        if tilemap.is_null() {
            return true;
        }
        // SAFETY: the caller holds a live record.
        unsafe { (*(tilemap as *const Hosted)).disposable.is_disposed() }
    }

    fn set(&self, tilemap: *mut c_void, property: i32, value: f64) {
        guarded(|| unsafe { hosted_set(tilemap.cast::<Hosted>(), property, value) });
    }

    fn get(&self, tilemap: *const c_void, property: i32) -> f64 {
        guarded(|| unsafe { hosted_get(tilemap.cast::<Hosted>(), property) })
    }

    fn reference(&self, tilemap: *const c_void, which: i32) -> *mut c_void {
        guarded(|| unsafe { hosted_reference(tilemap.cast::<Hosted>(), which) })
    }

    fn set_reference(&self, tilemap: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_reference(tilemap.cast::<Hosted>(), which, value) });
    }

    fn set_value(&self, tilemap: *mut c_void, which: i32, value: *mut c_void) {
        guarded(|| unsafe { hosted_set_value(tilemap.cast::<Hosted>(), which, value) });
    }

    fn set_viewport(&self, tilemap: *mut c_void, scene: *mut c_void, join_child: bool) {
        guarded(|| unsafe {
            hosted_set_viewport(tilemap.cast::<Hosted>(), scene.cast::<Scene>(), join_child)
        });
    }

    fn update(&self, tilemap: *mut c_void) {
        guarded(|| unsafe { hosted_update(tilemap.cast::<Hosted>()) });
    }

    fn set_bitmap_at(
        &self,
        tilemap: *mut c_void,
        view: crate::scene::Kind,
        index: i32,
        bitmap: *mut c_void,
    ) {
        guarded(|| unsafe { hosted_set_bitmap_at(tilemap.cast::<Hosted>(), view, index, bitmap) });
    }
}

/// The reference a view's index names: the seven autotile slots of an RGSS1
/// tilemap (`Tilemap::Autotiles`) or the nine images of a VX one
/// (`Tilemap::BitmapArray`). `None` for a view the kind does not have and for
/// an index out of range — the C++ `Autotiles::set`'s and `BitmapArray::set`'s
/// own checks.
fn bitmap_slot(kind: Kind, view: crate::scene::Kind, index: i32) -> Option<i32> {
    match (kind, view) {
        (Kind::Tilemap, crate::scene::Kind::Autotiles)
            if (0..tilemap::BITMAP_SLOTS as i32 - 1).contains(&index) =>
        {
            Some(refs::AUTOTILE_0 + index)
        }
        (Kind::TilemapVx, crate::scene::Kind::BitmapArray)
            if (0..tilemap_vx::BITMAPS as i32).contains(&index) =>
        {
            Some(refs::VX_BITMAP_0 + index)
        }
        _ => None,
    }
}

/// `Tilemap#autotiles[i] = bitmap` and `Tilemap#bitmaps[i] = bitmap`: the
/// bitmap goes into the slot the view names, out of range being ignored (the
/// C++ index check) and a bitmap the host cannot draw clearing the slot (the
/// shared bitmap rule). The two views are the C++ `Tilemap::Autotiles` and
/// `TilemapVX::BitmapArray`: windows on the element that owns the slots.
///
/// # Safety
/// `record` is a live hosted record; `bitmap` is a live engine bitmap or null.
unsafe fn hosted_set_bitmap_at(
    record: *mut Hosted,
    view: crate::scene::Kind,
    index: i32,
    bitmap: *mut c_void,
) {
    if record.is_null() {
        return;
    }
    // SAFETY: as documented.
    let hosted = unsafe { &mut *record };
    let Some(object) = hosted.object.as_mut() else {
        return;
    };
    let Some(which) = bitmap_slot(object.kind(), view, index) else {
        return;
    };
    // SAFETY: as documented.
    set_bitmap_reference(object, which, bitmap);
}

/// The host's implementation of the tilemaps' calls, installed once at
/// start-up (`engine.rs`), as the plane's, the sprite's and the window's are.
pub static HOST_TILEMAPS: HostTilemaps = HostTilemaps;

/* ---- flashing elements ------------------------------------------------- */

unsafe extern "C" fn flash_create() -> *mut Flash {
    Box::into_raw(Box::new(Flash::default()))
}

/// # Safety
/// `flash` is a handle from `flash_create`, freed once.
unsafe extern "C" fn flash_free(flash: *mut Flash) {
    if !flash.is_null() {
        // SAFETY: as documented.
        drop(unsafe { Box::from_raw(flash) });
    }
}

/// # Safety
/// `flash` is a live handle; `color` points to four readable doubles when
/// `has_color` is nonzero.
unsafe extern "C" fn flash_start(
    flash: *mut Flash,
    duration: i32,
    color: *const f64,
    has_color: i32,
) {
    if flash.is_null() {
        return;
    }
    let tint = if has_color != 0 && !color.is_null() {
        // SAFETY: the caller passes four doubles (see above).
        Some(unsafe { *(color as *const [f64; 4]) })
    } else {
        None
    };
    // SAFETY: the caller passes a live handle (see above).
    unsafe { &mut *flash }.start(tint, duration);
}

/// # Safety
/// `flash` is a live handle.
unsafe extern "C" fn flash_update(flash: *mut Flash) {
    if flash.is_null() {
        return;
    }
    // SAFETY: the caller passes a live handle (see above).
    unsafe { &mut *flash }.update();
}

/// # Safety
/// `flash` is a live handle; `color` holds four writable doubles or is null.
unsafe extern "C" fn flash_state(flash: *const Flash, color: *mut f64) -> i32 {
    if flash.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a live handle (see above).
    let flash = unsafe { &*flash };
    if !color.is_null() {
        // SAFETY: the caller passes four writable doubles (see above).
        unsafe { *(color as *mut [f64; 4]) = flash.color() };
    }
    i32::from(flash.flashing()) | (i32::from(flash.empty()) << 1)
}

/// The RGSS version the game runs; every object made after this call has it.
static VERSION: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);

unsafe extern "C" fn set_version(version: i32) {
    VERSION.store(version.clamp(1, 3), std::sync::atomic::Ordering::SeqCst);
}

/// The version every new object takes.
pub fn version() -> i32 {
    VERSION.load(std::sync::atomic::Ordering::SeqCst)
}

/// Runs `f`, aborting on a panic (unwinding into C++ is not an option).
fn guarded<T>(f: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        environment().log("scene: panicked");
        std::process::abort()
    })
}

/// A fresh drawing object of `kind`, with the running RGSS version and — for
/// the kinds that draw through an offscreen target — its texture id. The
/// engine's facade used to take the id in its own constructor
/// (`HostRender::newTextureId`) and free it with itself; the host hands it out
/// here and frees it in [`destroy`]/[`hosted_destroy`].
fn new_object(kind: Kind) -> Object {
    let mut object = Object::new(kind);
    object.rgss_version = version();
    if matches!(
        kind,
        Kind::Window | Kind::WindowVx | Kind::Tilemap | Kind::TilemapVx
    ) {
        object.set_texture(environment().new_texture());
    }
    object
}

unsafe extern "C" fn create(kind: i32) -> *mut Object {
    match Kind::from_raw(kind) {
        Some(kind) => Box::into_raw(Box::new(new_object(kind))),
        None => {
            environment().log(&format!("scene: unknown kind {kind}"));
            std::process::abort()
        }
    }
}

/// # Safety
/// `object` is a live handle, not used again.
unsafe extern "C" fn destroy(object: *mut Object) {
    if !object.is_null() {
        // SAFETY: as documented; the handle came from Box::into_raw.
        let object = unsafe { Box::from_raw(object) };
        environment().free_texture(object.texture());
        drop(object);
    }
}

/// # Safety
/// `object` is a live handle.
unsafe extern "C" fn set(object: *mut Object, prop: i32, value: f64) {
    // SAFETY: as documented.
    unsafe { &mut *object }.set(prop, value);
}

/// # Safety
/// `object` is a live handle.
unsafe extern "C" fn get(object: *const Object, prop: i32) -> f64 {
    // SAFETY: as documented.
    unsafe { &*object }.get(prop)
}

/// # Safety
/// `object` is a live handle.
unsafe extern "C" fn update(object: *mut Object) {
    // SAFETY: as documented.
    unsafe { &mut *object }.update();
}

/// The per-frame work of a tilemap's object: let go of the bitmaps disposed
/// since the last frame, compare the ones that are left with what the last
/// prepare saw, and rebuild the atlas and the tile quads from what the object
/// points at. Answers the atlas work for the renderer.
fn prepare_ops(object: &mut Object) -> Vec<susanoo_scene::tilemap::AtlasOp> {
    let limit = environment().max_texture();
    match object.kind() {
        Kind::Tilemap => {
            // The host keeps what a Tilemap points at, so it gathers the
            // frame: first let go of the bitmaps disposed since the last
            // frame, then compare the ones that are left with what the last
            // prepare saw — what the C++ facade's `dropDisposedBitmaps`,
            // `tilesetSeen` and `autotilesSeen` did.
            drop_disposed_tilemap_bitmaps(object);
            object.tilemap_observe(&tilemap_slots(object));
            let frame = tilemap_frame(object, -1);
            object.tilemap_prepare(&frame, limit)
        }
        // The same for the VX tilemap, whose nine images and three tables
        // are the host's too.
        Kind::TilemapVx => {
            drop_disposed_tilemap_vx_bitmaps(object);
            object.tilemap_vx_observe(&tilemap_vx_slots(object));
            let frame = tilemap_vx_frame(object, 0);
            object.tilemap_vx_prepare(&frame, limit)
        }
        // The other kinds have no atlas.
        _ => Vec::new(),
    }
}

/// # Safety
/// `object` is a live handle; the frame the caller passes is unused (a tilemap
/// gathers its own from the objects it holds), so it may be null.
unsafe extern "C" fn prepare(object: *mut Object, _frame: *const c_void) {
    guarded(|| {
        if object.is_null() {
            return;
        }
        // SAFETY: as documented.
        let object = unsafe { &mut *object };
        let ops = prepare_ops(object);
        environment().atlas(&ops);
    })
}

/// Makes the bitmaps a tilemap draws from static, as the C++ guard did: a GIF's
/// animation would change the atlas every frame. `Ok` when each is static (or
/// gone), the engine's message when one is animated.
fn guard_static_bitmaps(object: &Object) -> Result<(), String> {
    let slots: Vec<i32> = match object.kind() {
        Kind::Tilemap => (0..tilemap::BITMAP_SLOTS).map(tilemap_slot_ref).collect(),
        Kind::TilemapVx => (0..tilemap_vx::BITMAPS).map(tilemap_vx_slot_ref).collect(),
        _ => return Ok(()),
    };
    for which in slots {
        let handle = object.reference(which) as *const c_void;
        if !bitmap_alive(handle) {
            continue;
        }
        // SAFETY: a live handle (see `bitmap_alive`).
        let Some(id) = (unsafe { crate::bitmap::handle_id(handle) }) else {
            continue;
        };
        // `MKXPZ_BITMAP_GUARD` with values[0] 1: the static-bitmap rule.
        let mut request = crate::bitmap::request(op::GUARD);
        request.values[0] = 1.0;
        environment().bitmap(id, &request)?;
    }
    Ok(())
}

/// Copies an engine message into the buffer the engine offers, NUL-terminated
/// and cut to fit: what a refusal's reason crosses the ABI with. A null buffer
/// or no room writes nothing.
fn write_message(message: *mut std::ffi::c_char, capacity: i32, text: &str) {
    if message.is_null() || capacity <= 0 {
        return;
    }
    let bytes = text.as_bytes();
    let length = bytes.len().min(capacity as usize - 1);
    // SAFETY: the caller's contract: `message` holds `capacity` writable bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), message.cast::<u8>(), length);
        *message.add(length) = 0;
    }
}

/// A tilemap's `prepare`, once a frame before the scene is drawn: the bitmaps
/// it draws from must be static (the one call that can refuse), then the atlas
/// and the quads are rebuilt and — an RGSS1 tilemap — the layers that have
/// quads are settled: which layer each draws, the z it is ordered by, and which
/// of them are shown (`TilemapPrivate::prepare`/`updateActiveLayers`).
///
/// # Safety
/// `record` is a live hosted record, or null; `message` holds `capacity`
/// writable bytes, or is null.
unsafe fn prepare_hosted_record(
    record: *mut Hosted,
    message: *mut std::ffi::c_char,
    capacity: i32,
) -> i32 {
    if record.is_null() {
        return 0;
    }
    // SAFETY: the caller holds a live record.
    let hosted = unsafe { &mut *record };
    if hosted.disposable.is_disposed() {
        return 0;
    }
    let Some(object) = hosted.object.as_mut() else {
        return 0;
    };
    if let Err(refusal) = guard_static_bitmaps(object) {
        write_message(message, capacity, &refusal);
        return 1;
    }
    let kind = object.kind();
    let ops = prepare_ops(object);
    environment().atlas(&ops);

    if kind == Kind::Tilemap {
        // `get(MKXPZ_TILEMAP_READY)` and the object's own `visible`: a layer is
        // shown only when the map has something to draw and the tilemap is not
        // hidden. The layers beyond the last one with quads stay hidden.
        let ready = object.get(tilemap::Prop::Ready as i32) != 0.0;
        let visible = object.get(tilemap::Prop::Visible as i32) != 0.0;
        let shown = ready && visible;
        let mut triples = [0i32; element::LAYER_SLOTS as usize * 3];
        let count = object.layers(&mut triples).clamp(0, element::LAYER_SLOTS);
        hosted.active_layers = count;
        for (slot, layer) in hosted.layers.iter_mut().enumerate() {
            if (slot as i32) < count {
                hosted.layer_index[slot] = triples[slot * 3];
                layer.set(element::VISIBLE, f64::from(u8::from(shown)));
                layer.set(element::Z, f64::from(triples[slot * 3 + 2]));
            } else {
                hosted.layer_index[slot] = 0;
                layer.set(element::VISIBLE, 0.0);
            }
        }
        hosted
            .element
            .set(element::VISIBLE, f64::from(u8::from(shown)));
    }
    0
}

/// `MkxpzHostScene::prepareHosted`: a tilemap's per-frame prepare, called by the
/// engine's `prepareTilemaps` for every live one, in creation order, after the
/// animated bitmaps were updated. Answers 0 when it prepared and 1 when a bitmap
/// it draws from is animated, with the engine's message written to `message`
/// (`capacity` bytes, NUL-terminated); the engine raises it as the `MKXPError`
/// the C++ guard threw, in its own frames.
///
/// # Safety
/// `record` is a live hosted record or null; `message` holds `capacity`
/// writable bytes or is null.
unsafe extern "C" fn prepare_hosted(
    record: *mut Hosted,
    message: *mut std::ffi::c_char,
    capacity: i32,
) -> i32 {
    guarded(|| unsafe { prepare_hosted_record(record, message, capacity) })
}

/// # Safety
/// `object` is a live handle, `out` holds `max` writable ints.
unsafe extern "C" fn layers(object: *mut Object, out: *mut i32, max: i32) -> i32 {
    guarded(|| {
        let max = max.max(0) as usize;
        // SAFETY: as documented.
        let out = unsafe { std::slice::from_raw_parts_mut(out, max) };
        // SAFETY: as documented.
        unsafe { &*object }.layers(out)
    })
}

/// # Safety
/// `object` is a live handle, `frame` its kind's frame, `count` writable.
unsafe extern "C" fn describe(
    object: *mut Object,
    frame: *const c_void,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        // SAFETY: as documented.
        let items = unsafe { (*object).describe(frame) };
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/// # Safety
/// Each pointer must point to four readable ints.
unsafe extern "C" fn rects_intersect(first: *const i32, second: *const i32) -> i32 {
    if first.is_null() || second.is_null() {
        return 0;
    }
    // SAFETY: the caller passes [x, y, w, h] for both (see above).
    let a: [i32; 4] = unsafe { *(first as *const [i32; 4]) };
    let b: [i32; 4] = unsafe { *(second as *const [i32; 4]) };
    i32::from(susanoo_scene::scene::rects_intersect(a, b))
}

/* ---- the objects an element points at, and its own frame ---------------- */

/// One `INFO` field of a live bitmap, or `None` when the store has no such
/// bitmap.
fn bitmap_info(id: i32, index: usize) -> Option<f64> {
    let request = crate::bitmap::request(op::INFO);
    environment()
        .bitmap(id, &request)
        .ok()
        .map(|reply| reply.values[index])
}

/// Whether a `Bitmap *` handle still names a live bitmap (`Bitmap::isDisposed`
/// inverted): false for NULL and for a disposed one.
fn bitmap_alive(handle: *const c_void) -> bool {
    // SAFETY: the handle is the engine's own `Bitmap *`: live for the call, and
    // nothing of it is kept.
    let Some(id) = (unsafe { crate::bitmap::handle_id(handle) }) else {
        return false;
    };
    let request = crate::bitmap::request(op::ALIVE);
    environment()
        .bitmap(id, &request)
        .map(|reply| reply.values[0] != 0.0)
        .unwrap_or(false)
}

/// A bitmap's size, as the sprite's source rectangle takes it (`Bitmap::rect`).
fn bitmap_size(handle: *const c_void) -> Option<[i32; 2]> {
    // SAFETY: as in [`bitmap_alive`].
    let id = unsafe { crate::bitmap::handle_id(handle) }?;
    let width = bitmap_info(id, crate::bitmap::info::WIDTH)?;
    let height = bitmap_info(id, crate::bitmap::info::HEIGHT)?;
    Some([width as i32, height as i32])
}

/// A live bitmap's texture id (`Bitmap::hostTexture`), 0 for none: the C++'s
/// `nullOrDisposed(windowskin) ? 0 : windowskin->hostTexture()`. A bitmap the
/// host keeps on the CPU (a mega one) has no texture and so answers 0 as well,
/// exactly where the C++ windows drew nothing.
fn bitmap_texture(handle: *const c_void) -> i32 {
    if !bitmap_alive(handle) {
        return 0;
    }
    // SAFETY: a live handle (see `bitmap_alive`).
    let Some(id) = (unsafe { crate::bitmap::handle_id(handle) }) else {
        return 0;
    };
    let request = crate::bitmap::request(op::TEXTURE);
    environment()
        .bitmap(id, &request)
        .map(|reply| reply.values[0] as i32)
        .unwrap_or(0)
}

/// What a sprite or a plane draws with this frame, or `None` when it draws
/// nothing: no bitmap, a disposed one, or one too big to be a texture (a mega
/// bitmap, which stays on the CPU). `what` is the element's name, for the
/// message the engine prints once.
fn bitmap_face(handle: *const c_void, what: &str, told: &AtomicBool) -> Option<refs::Bitmap> {
    if !bitmap_alive(handle) {
        return None;
    }
    // SAFETY: a live handle (see `bitmap_alive`).
    let id = unsafe { crate::bitmap::handle_id(handle) }?;
    if bitmap_info(id, crate::bitmap::info::MEGA).unwrap_or(0.0) != 0.0 {
        if !told.swap(true, Ordering::SeqCst) {
            environment().log(&format!(
                "{what}: bitmaps larger than a texture are not drawn yet"
            ));
        }
        return None;
    }
    let request = crate::bitmap::request(op::TEXTURE);
    let texture = environment().bitmap(id, &request).ok()?.values[0] as i32;
    Some(refs::Bitmap {
        texture,
        size: bitmap_size(handle)?,
    })
}

/// The four ints of the host's `Rect` a handle names (`rectValues`), zeros for
/// no object.
fn rect_values(handle: usize) -> [i32; 4] {
    // SAFETY: the handle is a live host `Rect` (the engine's own object) for the
    // call; nothing of it is kept.
    let Some(handle) = (unsafe { Handle::from_raw(ValueKind::Rect, handle as *mut c_void) }) else {
        return [0; 4];
    };
    let values = values::get();
    [0, 1, 2, 3].map(|index| values.channel(handle, index) as i32)
}

/// The four channels of the host's `Color` or `Tone` a handle names
/// (`colorValues`, `toneValues`), zeros for no object.
fn channels(handle: usize, kind: ValueKind) -> [f64; 4] {
    // SAFETY: the handle is a live host object of `kind` for the call.
    let Some(handle) = (unsafe { Handle::from_raw(kind, handle as *mut c_void) }) else {
        return [0.0; 4];
    };
    let values = values::get();
    [0, 1, 2, 3].map(|index| values.channel(handle, index))
}

/// What the element's flash adds to the frame (`Flashable::flashColor`,
/// `flashing` and `emptyFlash`).
fn flash_face(flash: *const c_void) -> flashable::Face {
    if flash.is_null() {
        return flashable::Face::default();
    }
    // SAFETY: the engine's flash handle, a box `flash_create` made and its
    // `Flashable` still holds.
    unsafe { &*flash.cast::<Flash>() }.face()
}

/// The reported-mega-bitmap flags: one message per kind, as the C++'s `static
/// bool told` had one per `draw`.
static SPRITE_MEGA_TOLD: AtomicBool = AtomicBool::new(false);
static PLANE_MEGA_TOLD: AtomicBool = AtomicBool::new(false);

/// Everything the element's own frame is built from: what the host made of the
/// objects it points at (the C++ `Sprite::draw` gathered the same numbers from
/// its own fields).
fn resolve(object: &Object) -> refs::Resolved {
    let smooth = environment().smooth_scaling();
    match object.kind() {
        Kind::Sprite => refs::Resolved {
            // SAFETY (each handle): they are the engine's own objects, live for
            // the call.
            bitmap: bitmap_face(
                object.reference(refs::BITMAP) as *const c_void,
                "sprite",
                &SPRITE_MEGA_TOLD,
            ),
            src_rect: rect_values(object.reference(refs::SRC_RECT)),
            color: channels(object.reference(refs::COLOR), ValueKind::Color),
            tone: channels(object.reference(refs::TONE), ValueKind::Tone),
            pattern: bitmap_alive(object.reference(refs::PATTERN) as *const c_void),
            smooth,
        },
        Kind::Plane => refs::Resolved {
            bitmap: bitmap_face(
                object.reference(refs::BITMAP) as *const c_void,
                "plane",
                &PLANE_MEGA_TOLD,
            ),
            color: channels(object.reference(refs::COLOR), ValueKind::Color),
            tone: channels(object.reference(refs::TONE), ValueKind::Tone),
            smooth,
            ..refs::Resolved::default()
        },
        _ => refs::Resolved::default(),
    }
}

/// Whether `which` names a bitmap (see [`set_reference`]): the ones a sprite, a
/// plane, a window and a tilemap keep take the shared bitmap rule.
fn is_bitmap_ref(which: i32) -> bool {
    matches!(which, refs::BITMAP | refs::WINDOWSKIN | refs::CONTENTS)
        || tilemap::is_bitmap_ref(which)
        || tilemap_vx::is_bitmap_ref(which)
}

/// What a window's own frame is built from: the objects it points at (its
/// windowskin, its contents with their size, its cursor rectangle and its
/// tone), resolved as the C++ `WindowPrivate::draw` used to gather them.
fn window_face(object: &Object) -> window::Face {
    // SAFETY (each handle): they are the engine's own objects, live for the
    // call; nothing of them is kept.
    let contents = object.reference(refs::CONTENTS) as *const c_void;
    let contents_size = if bitmap_alive(contents) {
        bitmap_size(contents).unwrap_or_default()
    } else {
        [0; 2]
    };
    window::Face {
        skin: bitmap_texture(object.reference(refs::WINDOWSKIN) as *const c_void),
        contents: bitmap_texture(contents),
        contents_size,
        cursor_rect: rect_values(object.reference(refs::CURSOR_RECT)),
        tone: channels(object.reference(refs::TONE), ValueKind::Tone),
    }
}

/// The object `which` names (`MKXPZ_SCENE_REF_*`), or null.
///
/// # Safety
/// `object` is a live handle.
unsafe extern "C" fn reference(object: *const Object, which: i32) -> *mut c_void {
    if object.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: as documented.
    let handle = unsafe { &*object }.reference(which);
    handle as *mut c_void
}

/// Names the object `which` is, with the rule the C++ setter had: `bitmap=` is
/// not a change when it is the same bitmap, a NULL or disposed one clears the
/// element, and a sprite takes the bitmap's whole rectangle as its source.
///
/// # Safety
/// `object` is a live handle; `value` is a live engine object of the kind the
/// property takes (a `Bitmap *`, a host `Rect`/`Color`/`Tone`), or null.
unsafe extern "C" fn set_reference(object: *mut Object, which: i32, value: *mut c_void) {
    if object.is_null() {
        return;
    }
    guarded(|| {
        // SAFETY: as documented.
        let object = unsafe { &mut *object };
        if !is_bitmap_ref(which) {
            object.set_reference(which, value as usize);
            return;
        }
        // SAFETY: as documented; `value` is a live engine bitmap or null.
        set_bitmap_reference(object, which, value);
    });
}

/// `nullOrDisposed` for a bitmap-valued reference: a bitmap the host cannot
/// draw is no bitmap (the same one again is no change), and a sprite's source
/// rectangle becomes the bitmap's own rectangle (`rectAssign(&rect,
/// &bitmap->rect())`).
///
/// The rule used to live in `Sprite::setBitmap` and `Window::setWindowskin`;
/// it is the same for every bitmap-valued slot, so the engine's C++ calls and a
/// Rust class's `bitmap=` share this one.
///
/// # Safety
/// `value` is a live engine bitmap handle, or null.
fn set_bitmap_reference(object: &mut Object, which: i32, value: *mut c_void) {
    let alive = bitmap_alive(value);
    let size = if alive { bitmap_size(value) } else { None };
    let rect = object.set_bitmap(which, value as usize, alive, size);
    let Some([width, height]) = rect else {
        return;
    };
    let src_rect = object.src_rect();
    // SAFETY: the reference names the live `Rect` the sprite owns; nothing is
    // kept past the call.
    if let Some(src_rect) = unsafe { Handle::from_raw(ValueKind::Rect, src_rect as *mut c_void) } {
        values::get().set_all(src_rect, [0.0, 0.0, f64::from(width), f64::from(height)]);
    }
}

/// The items of the object's own frame (a sprite's or a plane's), prepared from
/// what it holds and described.
///
/// # Safety
/// `object` is a live handle; `flash` the element's flash handle or null;
/// `count` holds one writable `size_t`.
unsafe extern "C" fn own_items(
    object: *mut Object,
    flash: *const c_void,
    drawable: i32,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        if object.is_null() || count.is_null() {
            return std::ptr::null();
        }
        // SAFETY: as documented.
        let object = unsafe { &mut *object };
        // An element the engine does not show has no frame at all: the C++
        // returned before it gathered one (and so does not report a mega
        // bitmap it never looked at).
        let (resolved, face) = if drawable != 0 {
            (resolve(object), flash_face(flash))
        } else {
            (refs::Resolved::default(), flashable::Face::default())
        };
        let items = object.own_items(&resolved, face);
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/* ---- a viewport: the rectangle its scene follows, and its effects ------- */

/// What a viewport's own frame is described from: the objects it holds, the
/// scene it sits in and the flash it was given.
///
/// The C++ `ViewportPrivate::drawEffects` gathered the same numbers into a
/// `MkxpzViewportFrame`; here they are read where they live, and the flash is
/// the record's own state (`Flashable` was the C++ base).
fn viewport_frame(object: &Object, face: flashable::Face) -> viewport::Frame {
    // SAFETY (each handle): they are the engine's own objects, live for the
    // call; nothing of them is kept.
    viewport::Frame {
        rect: rect_values(object.reference(refs::RECT)),
        parent: object.geometry().rect,
        screen: environment().screen_size(),
        color: channels(object.reference(refs::COLOR), ValueKind::Color),
        tone: channels(object.reference(refs::TONE), ValueKind::Tone),
        // `Flashable::flashColor()`: the colour as the flash state holds it
        // (normalised; see susanoo_scene::viewport's note).
        flash: face.color.map(f64::from),
        empty_flash: face.hides,
    }
}

/// The scene record a hosted viewport owns — the C++ `Viewport`'s `Scene` half —
/// or NULL for a hosted element that is not a viewport. The engine's nested
/// composite walks it, its cascade reads its children, and an element's
/// `viewport=` registers in it.
///
/// # Safety
/// `record` is a live hosted element, or NULL.
unsafe extern "C" fn hosted_scene(record: *mut Hosted) -> *mut Scene {
    guarded(|| {
        if record.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: as documented.
        unsafe { &*record }.inner_scene()
    })
}

/// Brings the rectangle a viewport holds into the scene record its children are
/// laid out by, and answers 1 when the geometry moved: the rectangle itself
/// (`Viewport#rect` a script changed in place, `Rect#set`) or the origin
/// (`ox=`/`oy=`), whose members the engine notifies in its own frames.
///
/// # Safety
/// `record` is a live hosted element, or NULL.
unsafe extern "C" fn hosted_viewport_sync(record: *mut Hosted) -> i32 {
    guarded(|| {
        if record.is_null() {
            return 0;
        }
        // SAFETY: as documented.
        let hosted = unsafe { &mut *record };
        let Hosted {
            object,
            scene,
            geometry_dirty,
            ..
        } = hosted;
        let mut changed = std::mem::take(geometry_dirty);
        let (Some(object), Some(scene)) = (object.as_mut(), scene.as_mut()) else {
            return i32::from(changed);
        };
        let rect = rect_values(object.reference(refs::RECT));
        changed |= object.sync_viewport_rect(rect, scene);
        i32::from(changed)
    })
}

/// A viewport's own frame: its effect items (the same `MkxpzSceneItem`s
/// `describe` answers for the other kinds), with the scissor box the engine
/// pushes around the children written to `clip`, whether a hiding flash replaces
/// the children written to `hides`, and the item count to `count`.
///
/// # Safety
/// `record` is a live hosted element; `clip` holds four writable ints or is
/// null; `hides` holds one writable int or is null; `count` holds one writable
/// `size_t`.
unsafe extern "C" fn hosted_viewport_items(
    record: *mut Hosted,
    clip: *mut i32,
    hides: *mut i32,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        if record.is_null() || count.is_null() {
            return std::ptr::null();
        }
        // SAFETY: as documented.
        let hosted = unsafe { &mut *record };
        let Some(object) = hosted.object.as_mut() else {
            // SAFETY: as documented.
            unsafe { count.write(0) };
            return std::ptr::null();
        };
        let frame = viewport_frame(object, hosted.flash.face());
        let Some(composition) = object.viewport_composition(&frame) else {
            // SAFETY: as documented.
            unsafe { count.write(0) };
            return std::ptr::null();
        };
        if !clip.is_null() {
            // SAFETY: as documented.
            unsafe { std::slice::from_raw_parts_mut(clip, 4) }.copy_from_slice(&composition.clip);
        }
        if !hides.is_null() {
            // SAFETY: as documented.
            unsafe { hides.write(i32::from(composition.hides)) };
        }
        let items = object.viewport_items(&frame);
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/* ---- a tilemap: what it points at, and the layer it draws --------------- */

/// One bitmap of a tilemap as a frame needs it: the host bitmap's id (for its
/// pixel rows), the texture id the atlas copies from (0 for a bitmap that lives
/// on the CPU), its size, whether it is such a CPU bitmap (a "mega" one) and its
/// pixel change counter.
struct TilemapBitmap {
    id: i32,
    texture: i32,
    size: [i32; 2],
    mega: bool,
    changes: u32,
}

/// A live bitmap of a tilemap, or `None` for no bitmap and for a disposed one
/// (`nullOrDisposed`): the C++ `fillFrame` skipped both.
fn tilemap_bitmap(handle: *const c_void) -> Option<TilemapBitmap> {
    if !bitmap_alive(handle) {
        return None;
    }
    // SAFETY: a live handle (see `bitmap_alive`).
    let id = unsafe { crate::bitmap::handle_id(handle) }?;
    let size = bitmap_size(handle)?;
    let mega = bitmap_info(id, crate::bitmap::info::MEGA).unwrap_or(0.0) != 0.0;
    // `MKXPZ_BITMAP_TEXTURE`: the host uploads the pixels first when they
    // changed, which is what the facade's `hostTexture()` did.
    let texture = if mega { 0 } else { bitmap_texture(handle) };
    let changes = bitmap_info(id, crate::bitmap::info::CHANGES).unwrap_or(0.0) as u32;
    Some(TilemapBitmap {
        id,
        texture,
        size,
        mega,
        changes,
    })
}

/// A mega bitmap's RGBA rows (`MKXPZ_BITMAP_PIXELS`): they belong to the host
/// and live as long as the bitmap does. Null for a bitmap that has a texture.
fn bitmap_rows(id: i32) -> *const u8 {
    let request = crate::bitmap::request(op::PIXELS);
    environment()
        .bitmap(id, &request)
        .map(|reply| reply.text.cast())
        .unwrap_or(std::ptr::null())
}

/// The reference that names bitmap slot `index`: the tileset first, then the
/// seven autotiles (`Tilemap::Autotiles`).
fn tilemap_slot_ref(index: usize) -> i32 {
    if index == 0 {
        refs::TILESET
    } else {
        refs::AUTOTILE_0 + (index as i32 - 1)
    }
}

/// The reference that names VX bitmap slot `index`: the nine images, A1..A5
/// first and then B..E (`Tilemap::BitmapArray`).
fn tilemap_vx_slot_ref(index: usize) -> i32 {
    refs::VX_BITMAP_0 + index as i32
}

/// A tilemap's frame for one layer, gathered from what it points at: the same
/// numbers the C++ `TilemapPrivate::fillFrame` read out of its own fields.
fn tilemap_frame(object: &Object, layer: i32) -> tilemap::Frame {
    let geometry = object.geometry();
    let mut frame = tilemap::Frame {
        // The atlas is the object's own texture, handed out when it was made.
        atlas: object.texture(),
        tileset: 0,
        tileset_size: [0; 2],
        tileset_pixels: std::ptr::null(),
        tileset_pitch: 0,
        autotiles: [0; 7],
        autotile_size: [[0; 2]; 7],
        map_data: object.reference(refs::MAP_DATA) as *const c_void,
        priorities: object.reference(refs::PRIORITIES) as *const c_void,
        flash_data: object.reference(refs::FLASH_DATA) as *const c_void,
        scene_rect: geometry.rect,
        // What the quads are shifted by: the rectangle's position minus the
        // scene's origin (`Scene::Geometry::offset`), as `fillFrame` read it.
        scene_origin: geometry.offset(),
        layer,
        inset: environment().framebuffer_scaling(),
        // SAFETY (each handle): they are the engine's own value objects, live
        // for the call.
        color: channels(object.reference(refs::COLOR), ValueKind::Color),
        tone: channels(object.reference(refs::TONE), ValueKind::Tone),
    };
    // SAFETY (each handle): they are the engine's own bitmaps, live for the
    // call; nothing of them is kept.
    if let Some(tileset) = tilemap_bitmap(object.reference(refs::TILESET) as *const c_void) {
        frame.tileset = tileset.texture;
        frame.tileset_size = tileset.size;
        if tileset.mega {
            // A tileset taller than any texture stays in memory: the atlas
            // copies its rows instead (`Bitmap::megaSurface`, rows of width * 4
            // bytes).
            frame.tileset_pixels = bitmap_rows(tileset.id);
            frame.tileset_pitch = tileset.size[0] * 4;
        }
    }
    for index in 0..7 {
        // SAFETY: as above.
        let bitmap = tilemap_bitmap(object.reference(tilemap_slot_ref(index + 1)) as *const c_void);
        if let Some(bitmap) = bitmap {
            // An autotile the host keeps on the CPU has nothing to copy into
            // the atlas from (the C++ skipped it the same way).
            if !bitmap.mega {
                frame.autotiles[index] = bitmap.texture;
                frame.autotile_size[index] = bitmap.size;
            }
        }
    }
    frame
}

/// What each of the tilemap's bitmaps is now, as its next `prepare` compares it
/// with the last one: its address and its pixel change counter.
fn bitmap_slots<const N: usize>(
    object: &Object,
    slot_ref: impl Fn(usize) -> i32,
) -> [tilemap::BitmapSlot; N] {
    let mut slots = [tilemap::BitmapSlot::default(); N];
    for (index, slot) in slots.iter_mut().enumerate() {
        let handle = object.reference(slot_ref(index));
        // SAFETY: the handle is the engine's own bitmap, live for the call.
        if let Some(bitmap) = tilemap_bitmap(handle as *const c_void) {
            *slot = tilemap::BitmapSlot {
                handle,
                changes: bitmap.changes,
            };
        }
    }
    slots
}

fn tilemap_slots(object: &Object) -> [tilemap::BitmapSlot; tilemap::BITMAP_SLOTS] {
    bitmap_slots(object, tilemap_slot_ref)
}

/// The same for a VX tilemap and its nine images.
fn tilemap_vx_slots(object: &Object) -> [tilemap::BitmapSlot; tilemap_vx::BITMAPS] {
    bitmap_slots(object, tilemap_vx_slot_ref)
}

/// Lets go of the bitmaps disposed since the last frame (`nullOrDisposed`): the
/// C++ `dropDisposedBitmaps` cleared the slot once and touched the atlas; here
/// clearing the slot is enough for the change to be seen, since the slots
/// compare the address.
fn drop_disposed_bitmaps(object: &mut Object, slot_ref: impl Fn(usize) -> i32, count: usize) {
    for index in 0..count {
        let which = slot_ref(index);
        let handle = object.reference(which);
        // SAFETY: the handle is the engine's own bitmap, live for the call.
        if handle != 0 && !bitmap_alive(handle as *const c_void) {
            object.set_reference(which, 0);
        }
    }
}

/// A Tilemap's disposed bitmaps.
fn drop_disposed_tilemap_bitmaps(object: &mut Object) {
    drop_disposed_bitmaps(object, tilemap_slot_ref, tilemap::BITMAP_SLOTS);
}

/// A VX Tilemap's disposed bitmaps.
fn drop_disposed_tilemap_vx_bitmaps(object: &mut Object) {
    drop_disposed_bitmaps(object, tilemap_vx_slot_ref, tilemap_vx::BITMAPS);
}

/// A Tilemap's own frame for one layer: the items of that layer (`layer` -1 is
/// the ground, anything else a z-layer index), described from what the host
/// gathers of the objects the tilemap points at. The C++ `TilemapPrivate::draw`
/// filled the same frame and described it through `drawObject`; the facade
/// marshals nothing now and keeps no object.
///
/// # Safety
/// `object` is a live handle; `count` holds one writable `size_t`.
unsafe extern "C" fn tilemap_items(
    object: *mut Object,
    layer: i32,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        if object.is_null() || count.is_null() {
            return std::ptr::null();
        }
        // SAFETY: as documented.
        let object = unsafe { &mut *object };
        let frame = tilemap_frame(object, layer);
        let items = object.tilemap_items(&frame);
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/// A VX tilemap's frame for one layer, gathered from what it points at: the
/// same numbers the C++ `TilemapVXPrivate::fillFrame` read out of its own
/// fields.
fn tilemap_vx_frame(object: &Object, layer: i32) -> tilemap_vx::Frame {
    let geometry = object.geometry();
    let mut frame = tilemap_vx::Frame {
        // The atlas is the object's own texture, handed out when it was made.
        atlas: object.texture(),
        bitmaps: [0; tilemap_vx::BITMAPS],
        bitmap_size: [[0; 2]; tilemap_vx::BITMAPS],
        map_data: object.reference(refs::MAP_DATA) as *const c_void,
        flags: object.reference(refs::FLAGS) as *const c_void,
        flash_data: object.reference(refs::FLASH_DATA) as *const c_void,
        scene_rect: geometry.rect,
        // What the quads are shifted by: the rectangle's position minus the
        // scene's origin (`Scene::Geometry::offset`), as `fillFrame` read it.
        scene_origin: geometry.offset(),
        layer,
        // The atlas' shadow set is RGSS3's, so the version has to come along.
        rgss_version: object.rgss_version,
        inset: environment().framebuffer_scaling(),
    };
    // SAFETY (each handle): they are the engine's own bitmaps, live for the
    // call; nothing of them is kept.
    for index in 0..tilemap_vx::BITMAPS {
        let handle = object.reference(tilemap_vx_slot_ref(index));
        if let Some(bitmap) = tilemap_bitmap(handle as *const c_void) {
            // A bitmap the host keeps on the CPU has texture 0 and so nothing
            // to copy into the atlas from (the C++ skipped it the same way).
            frame.bitmaps[index] = bitmap.texture;
            frame.bitmap_size[index] = bitmap.size;
        }
    }
    frame
}

/// A VX Tilemap's own frame for one layer: the items of that layer (`layer` 0
/// is the ground, 1 the tiles drawn over the player), described from what the
/// host gathers of the nine images and the three tables. The C++
/// `TilemapVXPrivate::drawLayer` filled the same frame and described it through
/// `drawObject`; the facade marshals nothing now and keeps no object.
///
/// # Safety
/// `object` is a live handle; `count` holds one writable `size_t`.
unsafe extern "C" fn tilemap_vx_items(
    object: *mut Object,
    layer: i32,
    count: *mut usize,
) -> *const Item {
    guarded(|| {
        if object.is_null() || count.is_null() {
            return std::ptr::null();
        }
        // SAFETY: as documented.
        let object = unsafe { &mut *object };
        let frame = tilemap_vx_frame(object, layer);
        let items = object.tilemap_vx_items(&frame);
        // SAFETY: as documented.
        unsafe { count.write(items.len()) };
        items.as_ptr()
    })
}

/* ---- the frame sequencer's view of a scene ------------------------------ */

/* `crates/susanoo-app/src/frame_host.rs` composites the screen: the scene root,
 * a nested viewport's clip, the plan and the effects. It reads the records
 * through these calls, which are the table's own entries without the ABI's
 * two-phase buffers — one implementation, and no C++ frame in between, so
 * nothing here can hand a C++ exception a Rust frame to unwind through. */

/// One of the host's two-phase `out, capacity` lists: asks for the count, then
/// fills it. The list may change between the two calls, as it could for the
/// engine's own `hostEntries`.
///
/// # Safety
/// `fill` writes at most `capacity` entries and answers the total.
unsafe fn entries(fill: impl Fn(*mut SceneEntry, i32) -> i32) -> Vec<SceneEntry> {
    let total = fill(std::ptr::null_mut(), 0);
    if total <= 0 {
        return Vec::new();
    }
    let mut out = vec![SceneEntry::default(); total as usize];
    // `out` holds `total` writable entries.
    fill(out.as_mut_ptr(), total);
    out
}

/// A scene record's geometry: `[x, y, w, h, origin x, origin y]`.
///
/// # Safety
/// `scene` is a live record or null.
pub unsafe fn geometry(scene: *const Scene) -> [i32; 6] {
    let mut values = [0; 6];
    // SAFETY: the record is live and `values` holds the six ints.
    unsafe { scene_geometry(scene, values.as_mut_ptr()) };
    values
}

/// The members of a scene record in insertion order.
///
/// # Safety
/// `scene` is a live record or null.
pub unsafe fn members(scene: *const Scene) -> Vec<SceneEntry> {
    // SAFETY: as documented; `scene_members` only reads the record.
    unsafe { entries(|out, capacity| scene_members(scene, out, capacity)) }
}

/// The frame's composition plan: the visible members in draw order, one
/// [`SceneEntry`] each.
///
/// # Safety
/// `scene` is a live record or null.
pub unsafe fn plan(scene: *const Scene) -> Vec<SceneEntry> {
    let version = version();
    // SAFETY: as documented; `scene_plan` only reads the record.
    unsafe { entries(|out, capacity| scene_plan(scene, version, out, capacity)) }
}

/// Tells every member of a scene record that its geometry changed, in
/// insertion order and with the geometry read once.
///
/// # Safety
/// `scene` is a live record or null; every member is a live record.
pub unsafe fn notify_geometry(scene: *mut Scene) {
    // SAFETY: as documented.
    let values = unsafe { geometry(scene) };
    // SAFETY: as documented.
    for entry in unsafe { members(scene) } {
        // SAFETY: a member is a live hosted record, and the values are six ints.
        unsafe { set_hosted_geometry(entry.owner.cast(), values.as_ptr()) };
    }
}

/// A hosted element's frame: the items its record describes for a plan
/// entry's `flags` (the drawable bit and the part). An empty slice for a
/// record with nothing to draw.
///
/// The slice is the record's own buffer and stays valid until the next call
/// for that record, as it did for the engine: draw it before asking again.
///
/// # Safety
/// `record` is a live hosted element; `flags` is the plan entry's.
pub unsafe fn items<'a>(record: *mut c_void, flags: i32) -> &'a [Item] {
    let mut count = 0usize;
    // SAFETY: as documented; `count` holds one writable size.
    let first = unsafe { describe_hosted(record.cast(), flags, &mut count) };
    if first.is_null() {
        &[]
    } else {
        // SAFETY: the host answered `count` items at `first` for this record,
        // valid until the next call for it.
        unsafe { std::slice::from_raw_parts(first, count) }
    }
}

/// The scene record a hosted viewport owns, or null for any other kind.
///
/// # Safety
/// `record` is a live hosted element or null.
pub unsafe fn viewport_scene(record: *mut c_void) -> *mut Scene {
    // SAFETY: as documented.
    unsafe { hosted_scene(record.cast()) }
}

/// Brings a viewport's rectangle into its scene record; true when the geometry
/// moved (the members must then be told).
///
/// # Safety
/// `record` is a live hosted element or null.
pub unsafe fn viewport_sync(record: *mut c_void) -> bool {
    // SAFETY: as documented.
    unsafe { hosted_viewport_sync(record.cast()) != 0 }
}

/// A viewport's drawing: the clip around its children, whether a hiding flash
/// replaces them, and the items of its effects.
///
/// # Safety
/// `record` is a live hosted element; the items have [`items`]'s lifetime.
pub unsafe fn viewport_drawing<'a>(record: *mut c_void) -> ([i32; 4], bool, &'a [Item]) {
    let mut clip = [0i32; 4];
    let mut hides = 0i32;
    let mut count = 0usize;
    // SAFETY: as documented; the three out-parameters are writable.
    let first =
        unsafe { hosted_viewport_items(record.cast(), clip.as_mut_ptr(), &mut hides, &mut count) };
    let items = if first.is_null() {
        &[][..]
    } else {
        // SAFETY: as in `items`.
        unsafe { std::slice::from_raw_parts(first, count) }
    };
    (clip, hides != 0, items)
}

/// Every live tilemap's `prepare`, in the order the tilemaps were made; the
/// first refusal is the `MKXPError` message the engine raises. A bitmap that
/// cannot be made static is the only failure.
pub fn prepare_all() -> Result<(), String> {
    // SAFETY: the list holds live hosted records only.
    for entry in unsafe { entries(|out, capacity| prepared(out, capacity)) } {
        let mut message = [0 as std::ffi::c_char; 256];
        // SAFETY: the record is one the prepare list holds, and the buffer is
        // the host's own size.
        let status = unsafe {
            prepare_hosted(
                entry.owner.cast(),
                message.as_mut_ptr(),
                message.len() as i32,
            )
        };
        if status != 0 {
            let bytes: Vec<u8> = message
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| *byte as u8)
                .collect();
            return Err(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    Ok(())
}

/// A scene record's geometry change, as the engine's `Scene` asks for it.
///
/// # Safety
/// `scene` is a live record or null.
unsafe extern "C" fn scene_notify_geometry(scene: *mut Scene) {
    // SAFETY: as documented.
    guarded(|| unsafe { notify_geometry(scene) });
}

#[cfg(test)]
#[path = "scene_records_tests.rs"]
mod tests;
