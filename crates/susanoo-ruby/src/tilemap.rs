//! `Tilemap` (RGSS1) and its `autotiles`: the class, its typed data and its
//! methods — the sixth scene element whose object is Rust's.
//!
//! A Ruby `Tilemap` holds the host's record in its typed data: the scene
//! object (`susanoo_scene::tilemap`: the atlas, the tile geometry, the
//! priorities that decide which of 21 z-layers a tile goes to, autotile
//! animation and the flashing tiles), the *elements* that put it in a scene —
//! the ground at z 0 and one per z-layer, as the C++ `GroundLayer` and
//! `ZLayer`s were — the disposable record `Graphics.reset` and a viewport's
//! RGSS1 cascade reach, and the objects it points at (its tileset, its seven
//! autotiles, its map, priorities and flash data, its colour and tone). The
//! prepare that rebuilds the atlas and settles the layers once a frame is the
//! host's (`MkxpzHostScene::prepareHosted`); the engine's frame loop asks for it
//! after the animated bitmaps have been updated, as `SharedState::prepareDraw`
//! did.
//!
//! The host is `crates/susanoo-app`, which this crate cannot depend on, so the
//! calls are a trait here and an implementation there ([`TilemapObjects`],
//! installed once at start-up, the same shape as [`crate::sprite::SpriteObjects`]
//! and [`crate::window::WindowObjects`]). One trait serves both tilemaps: they
//! are one record, and `kind` says which references and attributes the object
//! has.
//!
//! Behaviour kept from the C++ facade and the binding: `initialize` takes an
//! optional viewport, joins the viewport's RGSS1 child list, registers every
//! layer in its scene, takes the scene's geometry, and makes the colour and
//! tone the tilemap owns (`Tilemap#color`, `#tone`); `autotiles` is a window on
//! the element that owns its seven slots, with its own `array` of them;
//! `tileset=`, `map_data=`, `flash_data=` and `priorities=` are the shared
//! object rule (nil clears, the same object is no change), and `color=`/
//! `tone=` copy into the objects the tilemap owns; every accessor checks
//! disposal first; `z` is not an attribute of RGSS's tilemaps.

use std::ffi::c_void;
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::engine::Kind as ValueKind;
use crate::scene::{self, Expected, Kind, prop};
use crate::typed;

/// `MKXPZ_SCENE_REF_*`: the slots the host keeps the objects a tilemap points
/// at in (`crates/susanoo-scene/src/refs.rs`). Not the Ruby property numbers
/// the binding used (`prop::*`): the host's object names its references by
/// these.
pub mod reference {
    /// `Tilemap#color`, a host `Color`.
    pub const COLOR: i32 = 3;
    /// `Tilemap#tone`, a host `Tone`.
    pub const TONE: i32 = 4;
    /// `Tilemap#tileset`, a `Bitmap *`.
    pub const TILESET: i32 = 9;
    /// `Tilemap#autotiles[0]`, a `Bitmap *` (`reference::AUTOTILE_0 + i`).
    pub const AUTOTILE_0: i32 = 10;
    /// `Tilemap#map_data`, a host `Table`.
    pub const MAP_DATA: i32 = 17;
    /// `Tilemap#flash_data`, a host `Table`.
    pub const FLASH_DATA: i32 = 18;
    /// `Tilemap#priorities`, a host `Table`.
    pub const PRIORITIES: i32 = 19;
    /// A VX tilemap's nine images (`BitmapArray`), a `Bitmap *` each.
    pub const VX_BITMAP_0: i32 = 20;
    /// A VX tilemap's flags (or `passages`), a host `Table`.
    pub const FLAGS: i32 = 29;
}

/// How many autotiles an RGSS1 tilemap has (the C++ `autotileCount`).
pub const AUTOTILES: i32 = 7;
/// How many images a VX tilemap has (A1..A5, B..E).
pub const VX_BITMAPS: i32 = 9;

/// What a Ruby `Tilemap` asks of the host's record, without the host's crate in
/// the way. One trait for RGSS1's tilemap and RGSS2/3's: `kind` picks the
/// object, and the object knows which references and attributes it has.
///
/// Every pointer is a handle the host handed out (`create`) or an engine object
/// the caller already holds (a `Bitmap`, a `Table`, a `Color`/`Tone`, a
/// `Viewport`'s record); none of them is dereferenced by this crate.
pub trait TilemapObjects: Sync {
    /// `Tilemap.new`: makes the tilemap of `kind`, registers its layers in
    /// `scene` — the viewport's record, or the screen's — and joins that
    /// scene's RGSS1 child list when `join_child`. The answer is the host's
    /// handle.
    fn create(&self, kind: scene::Kind, scene: *mut c_void, join_child: bool) -> *mut c_void;
    /// Releases the record for good: the Ruby object holding it was collected
    /// (or `initialize` replaced it), after a disposal.
    fn destroy(&self, tilemap: *mut c_void);
    /// `disposed?`.
    fn disposed(&self, tilemap: *const c_void) -> bool;
    /// One attribute (`MKXPZ_RUBY_SCENE_PROP_*`). The object's own
    /// (`susanoo_scene::tilemap::Prop` / `::tilemap_vx::Prop`); `visible` moves
    /// every layer an RGSS1 tilemap shows.
    fn set(&self, tilemap: *mut c_void, property: i32, value: f64);
    fn get(&self, tilemap: *const c_void, property: i32) -> f64;
    /// The object a reference property names (`MKXPZ_SCENE_REF_*`), or NULL.
    fn reference(&self, tilemap: *const c_void, which: i32) -> *mut c_void;
    /// Names a reference: `tileset=` and its three table siblings, and the
    /// colour and tone the tilemap owns.
    fn set_reference(&self, tilemap: *mut c_void, which: i32, value: *mut c_void);
    /// `color=`/`tone=`: copies the argument's values into the tilemap's own
    /// object (their identity is what Ruby keeps, so the address the host reads
    /// stays the same).
    fn set_value(&self, tilemap: *mut c_void, which: i32, value: *mut c_void);
    /// `viewport=` (RGSS2/3): moves every layer into `scene` (the new
    /// viewport's record, or the screen's) and re-joins the RGSS1 child list
    /// when `join_child`.
    fn set_viewport(&self, tilemap: *mut c_void, scene: *mut c_void, join_child: bool);
    /// `update`: the flashing tiles and the autotile animation.
    fn update(&self, tilemap: *mut c_void);
    /// `TilemapAutotiles#[]=` and `Tilemap::BitmapArray#[]=`: the bitmap into
    /// the slot of the element the view names (`view` is
    /// [`Kind::Autotiles`] or [`Kind::BitmapArray`]), out of range being
    /// ignored.
    fn set_bitmap_at(
        &self,
        tilemap: *mut c_void,
        view: scene::Kind,
        index: i32,
        bitmap: *mut c_void,
    );
}

static TILEMAPS: OnceLock<&'static dyn TilemapObjects> = OnceLock::new();

/// Installs the host's implementation. The first one installed is kept.
pub fn install(objects: &'static dyn TilemapObjects) {
    let _ = TILEMAPS.set(objects);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_objects() -> Option<&'static dyn TilemapObjects> {
    TILEMAPS.get().copied()
}

pub(crate) fn objects(ruby: &Ruby) -> Result<&'static dyn TilemapObjects, Error> {
    try_objects().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host's tilemaps were not installed",
        )
    })
}

// ==== the object: typed data, allocator and free function ====

/// Runs `body` with a panic guard: a free function runs from the GC and an
/// allocator from `rb_obj_alloc`, and neither may see a Rust panic cross a C
/// frame.
fn guarded<T>(what: &str, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a Tilemap panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Tilemap`'s record (`RUBY_DATA_FUNC`): disposal first (the engine
/// takes its graphics lock for it, as `Disposable::dispose` did, and runs an
/// RGSS1 cascade in its own frames), then the record itself.
///
/// # Safety
/// `data` is a handle [`TilemapObjects::create`] made, released exactly once.
pub(crate) unsafe extern "C" fn free_tilemap(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(tilemaps) = try_objects() {
            // A tilemap still alive when its Ruby object is collected is
            // disposed first, as `~Tilemap` called `dispose()`. Its cascade
            // runs in the engine's frames; a refusal there cannot be raised
            // from the GC, which is the C++ destructor's `terminate`.
            if !tilemaps.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Tilemap's disposal failed while it was collected");
                std::process::abort();
            }
            tilemaps.destroy(data);
        }
    })
}

/// Releases a view (`TilemapAutotiles`, `BitmapArray`). The view only names the
/// element that owns the slots — the C++ types were `RUBY_TYPED_NEVER_FREE` —
/// so there is nothing to release; the record is the tilemap object's.
///
/// # Safety
/// `data` is never dereferenced: it is the tilemap's handle, owned elsewhere.
pub(crate) unsafe extern "C" fn free_view(_data: *mut c_void) {}

/// The typed data of `Tilemap`. Not one of the four value classes, so it is not
/// `crate::typed::data_type`'s: the free function is this module's.
static TILEMAP_TYPE: typed::DataType = typed::DataType::new(b"Tilemap\0", free_tilemap);
/// The typed data of `TilemapAutotiles`: a window on the tilemap's slots.
static AUTOTILES_TYPE: typed::DataType = typed::DataType::new(b"TilemapAutotiles\0", free_view);

/// The allocator both tilemap classes (and RGSS2/3's one, which keeps a type of
/// its own) hand to `rb_define_alloc_func`: a typed-data object that holds no
/// record yet.
///
/// # Safety
/// Called by Ruby's allocator protocol with the class the type belongs to.
pub(crate) unsafe extern "C" fn allocate_with(
    klass: VALUE,
    data_type: *const rb_sys::rb_data_type_t,
) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together (the caller's
        // contract); the object holds NULL, which every free function accepts.
        unsafe { rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), data_type) }
    })
}

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    TILEMAP_TYPE.as_ptr()
}

/// `Tilemap.allocate`: a typed-data object that holds no tilemap yet
/// (`classAllocate`), so the accessors raise `RGSSError: disposed tilemap`
/// until `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Tilemap` class.
unsafe extern "C" fn allocate_tilemap(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // tilemap yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), TILEMAP_TYPE.as_ptr())
        }
    })
}

/// `TilemapAutotiles.allocate`: the same, with no tilemap behind it. A view is
/// never made by hand in practice; one that is answers nothing.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `TilemapAutotiles` class.
unsafe extern "C" fn allocate_autotiles(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: as in `allocate_tilemap`.
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), AUTOTILES_TYPE.as_ptr())
        }
    })
}

// ==== the record behind a Ruby value, for this class and the RGSS2/3 one ====

/// The tilemap a Ruby value holds (`data_type` is the class's own typed data):
/// `getPrivateData`, which raises `RGSSError: disposed tilemap` when it holds
/// none (an `Object#allocate`d one, or a disposed one).
pub(crate) fn record_of(
    ruby: &Ruby,
    value: Value,
    data_type: *const rb_sys::rb_data_type_t,
) -> Result<*mut c_void, Error> {
    // SAFETY: `data_type` is the caller's class's static type.
    let raw = unsafe { typed::data_of_type(value.as_raw(), data_type) };
    if raw.is_null() || objects(ruby)?.disposed(raw) {
        return Err(binding::fail(
            ruby,
            Failure::Rgss(binding::disposed_message("Tilemap")),
        ));
    }
    Ok(raw)
}

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
pub(crate) fn dispose_record(
    ruby: &Ruby,
    value: Value,
    data_type: *const rb_sys::rb_data_type_t,
) -> Result<Value, Error> {
    // SAFETY: as in `record_of`.
    let raw = unsafe { typed::data_of_type(value.as_raw(), data_type) };
    if !raw.is_null() {
        let tilemaps = objects(ruby)?;
        if !tilemaps.disposed(raw) {
            scene::dispose_hosted(ruby, raw)?;
        }
    }
    Ok(ruby.qnil().as_value())
}

/// Whether the receiver holds a tilemap that is not disposed (`disposed?`: a
/// missing object counts as disposed).
pub(crate) fn is_disposed(
    ruby: &Ruby,
    value: Value,
    data_type: *const rb_sys::rb_data_type_t,
) -> Result<bool, Error> {
    // SAFETY: as in `record_of`.
    let raw = unsafe { typed::data_of_type(value.as_raw(), data_type) };
    if raw.is_null() {
        return Ok(true);
    }
    Ok(objects(ruby)?.disposed(raw))
}

/// `checkDisposed`: `RGSSError: disposed tilemap` when the record is disposed.
pub(crate) fn check_disposed(
    ruby: &Ruby,
    value: Value,
    data_type: *const rb_sys::rb_data_type_t,
) -> Result<(), Error> {
    record_of(ruby, value, data_type).map(|_| ())
}

/// One of the value objects a tilemap owns — its colour and its tone —
/// wrapped for Ruby and named by the host (`TilemapPrivate::initDynAttribs`
/// made the same two).
pub(crate) fn own_value(
    ruby: &Ruby,
    this: Value,
    tilemap: *mut c_void,
    name: &str,
    kind: ValueKind,
    which: i32,
) -> Result<(), Error> {
    let object = crate::values::try_get()
        .and_then(|values| values.make(kind, None))
        .ok_or_else(|| {
            Error::new(
                ruby.exception_runtime_error(),
                format!("susanoo-ruby: the host made no {name} object"),
            )
        })?;
    // SAFETY: the host handed the object over (nothing else owns it) and a live
    // type static is passed; the new Ruby object owns it from here.
    let raw = unsafe { object.raw() };
    unsafe {
        typed::wrap_property(
            this.as_raw(),
            kind.name(),
            typed::data_type(kind).as_ptr(),
            raw,
            name,
        )
    }?;
    // The tilemap names the object the Ruby object now owns; the receiver was
    // checked for frozen before either, so the variable write cannot fail and
    // leave the tilemap pointing at a freed object.
    objects(ruby)?.set_reference(tilemap, which, raw);
    Ok(())
}

/// Wraps the view the host named (an `Autotiles`- or `BitmapArray`-shaped
/// object) for Ruby: the class type, the tilemap's record in its typed data —
/// which is what makes the view answer for the element that owns the slots —
/// and the instance variable the getter reads.
pub(crate) fn wrap_view(
    _ruby: &Ruby,
    this: Value,
    class: RClass,
    data_type: *const rb_sys::rb_data_type_t,
    ivar: &str,
    record: *mut c_void,
) -> Result<Value, Error> {
    // A view made for a frozen receiver would become garbage when the variable
    // write failed; refuse before making it.
    scene::check_frozen(this)?;
    let ivar = std::ffi::CString::new(ivar).unwrap_or_default();
    let wrapped = binding::protect_raw(|| {
        // SAFETY: the class and the type belong together (the caller's
        // contract), and the view only names the record, which the tilemap owns.
        unsafe {
            let view = rb_sys::rb_data_typed_object_wrap(class.as_raw(), record, data_type);
            rb_sys::rb_ivar_set(this.as_raw(), rb_sys::rb_intern(ivar.as_ptr()), view);
            view
        }
    })?;
    Ok(wrapped)
}

/// Clears a view's record, for an `initialize` that replaces the tilemap: the
/// old view must not name a record that is about to be freed.
pub(crate) fn clear_view(this: Value, ivar: &str, data_type: *const rb_sys::rb_data_type_t) {
    let old = match scene::ivar_get(this, ivar) {
        Ok(old) => old,
        Err(_) => return,
    };
    if !old.is_nil() {
        // SAFETY: the value is the view's own typed-data object (the type is
        // this module's static); its record is owned by the tilemap.
        unsafe { typed::adopt_type(old.as_raw(), data_type, std::ptr::null_mut()) };
    }
}

// ==== the attributes ====

/// `DEF_GFX_PROP`'s getter for an int attribute (the property numbers are the
/// Ruby binding's: `MKXPZ_RUBY_SCENE_PROP_*`).
pub(crate) fn get_int(
    ruby: &Ruby,
    this: Value,
    data_type: *const rb_sys::rb_data_type_t,
    property: i32,
) -> Result<i64, Error> {
    let tilemap = record_of(ruby, this, data_type)?;
    Ok(objects(ruby)?.get(tilemap, property) as i64)
}

/// `DEF_GFX_PROP`'s setter for an int attribute: one argument
/// (`rb_check_argc`), disposal, the `i` coercion, and the argument back.
pub(crate) fn set_int(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    property: i32,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let tilemap = record_of(ruby, this, data_type)?;
    let args = binding::scan(ruby, argv, "i")?;
    objects(ruby)?.set(tilemap, property, f64::from(args.int(0)));
    Ok(argv[0])
}

/// `DEF_GFX_PROP`'s getter for a bool attribute.
pub(crate) fn get_bool(
    ruby: &Ruby,
    this: Value,
    data_type: *const rb_sys::rb_data_type_t,
    property: i32,
) -> Result<bool, Error> {
    let tilemap = record_of(ruby, this, data_type)?;
    Ok(objects(ruby)?.get(tilemap, property) != 0.0)
}

/// `DEF_GFX_PROP`'s setter for a bool attribute.
pub(crate) fn set_bool(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    property: i32,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let tilemap = record_of(ruby, this, data_type)?;
    let args = binding::scan(ruby, argv, "b")?;
    let value = if binding::bool_arg_of(&args, 0) {
        1.0
    } else {
        0.0
    };
    objects(ruby)?.set(tilemap, property, value);
    Ok(argv[0])
}

/// `DEF_GFX_PROP_OBJ_REF`'s setter (a bitmap or a table): one argument, nil
/// clears, otherwise it must be of `expected`; the element is told, the
/// variable holds the argument, and the argument comes back.
pub(crate) fn set_object(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    which: i32,
    expected: Expected,
    ivar: &str,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let tilemap = record_of(ruby, this, data_type)?;
    let argument = argv[0];
    let value = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        expected.checked(ruby, argument)?
    };
    // The element is changed before the instance variable (so a refusal leaves
    // both as they were), which is only safe while the second step cannot fail
    // for a frozen receiver.
    scene::check_frozen(this)?;
    objects(ruby)?.set_reference(tilemap, which, value);
    scene::ivar_set(this, ivar, argument)?;
    Ok(argument)
}

/// `DEF_GFX_PROP_OBJ_VAL`'s setter (`color=`, `tone=`): one argument, which
/// must be of `expected`, copied into the tilemap's own object, and handed
/// back.
pub(crate) fn set_value(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    which: i32,
    expected: Expected,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let tilemap = record_of(ruby, this, data_type)?;
    let value = expected.checked_owned(ruby, argv[0])?;
    objects(ruby)?.set_value(tilemap, which, value);
    Ok(argv[0])
}

/// `SceneElement#visible`-style reader: `checkDisposed`, then the attribute.
pub(crate) fn get_value_property(
    ruby: &Ruby,
    this: Value,
    data_type: *const rb_sys::rb_data_type_t,
    ivar: &str,
) -> Result<Value, Error> {
    check_disposed(ruby, this, data_type)?;
    scene::ivar_get(this, ivar)
}

/// One int attribute, defined the way `INIT_PROP_BIND` defined it: a getter and
/// a setter, both with arity -1, under the Ruby attribute's name.
macro_rules! int_property {
    ($class:expr, $name:literal, $type:expr, $property:expr) => {{
        fn get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
            $crate::tilemap::get_int(ruby, this, $type, $property)
        }
        fn set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            $crate::tilemap::set_int(ruby, this, argv, $type, $property)
        }
        $class.define_method($name, method!(get, -1))?;
        $class.define_method(concat!($name, "="), method!(set, -1))?;
    }};
}

/// A bool attribute, the same way.
macro_rules! bool_property {
    ($class:expr, $name:literal, $type:expr, $property:expr) => {{
        fn get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
            $crate::tilemap::get_bool(ruby, this, $type, $property)
        }
        fn set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            $crate::tilemap::set_bool(ruby, this, argv, $type, $property)
        }
        $class.define_method($name, method!(get, -1))?;
        $class.define_method(concat!($name, "="), method!(set, -1))?;
    }};
}

/// An object attribute (`tileset`, `map_data`, ...): the instance variable,
/// nil allowed.
macro_rules! object_property {
    ($class:expr, $name:literal, $type:expr, $which:expr, $expected:expr) => {{
        fn get(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
            $crate::scene::get_object_ivar(this, $name)
        }
        fn set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            $crate::tilemap::set_object(ruby, this, argv, $type, $which, $expected, $name)
        }
        $class.define_method($name, method!(get, -1))?;
        $class.define_method(concat!($name, "="), method!(set, -1))?;
    }};
}

/// A value attribute (`color`, `tone`): copied into the tilemap's own object.
#[allow(unused_macros)]
macro_rules! value_property {
    ($class:expr, $name:literal, $type:expr, $which:expr, $expected:expr) => {{
        fn get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
            $crate::tilemap::get_value_property(ruby, this, $type, $name)
        }
        fn set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            $crate::tilemap::set_value(ruby, this, argv, $type, $which, $expected)
        }
        $class.define_method($name, method!(get, -1))?;
        $class.define_method(concat!($name, "="), method!(set, -1))?;
    }};
}

pub(crate) use {bool_property, int_property, object_property};

// ==== RGSS1's Tilemap =====================================================

/// `Tilemap#initialize`: the optional viewport (`|o`), the record with its
/// layers in the viewport's scene (or the screen's), the viewport's RGSS1 child
/// list, the `autotiles` view and the colour and tone the tilemap owns.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let tilemaps = objects(ruby)?;
    let (viewport, viewport_object) = scene::viewport_argument(ruby, argv)?;
    let scene_record = if viewport_object.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport_object)
    };
    let join_child = !viewport_object.is_null() && scene::rgss_version() == 1;
    let tilemap = tilemaps.create(Kind::Tilemap, scene_record, join_child);
    if tilemap.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Tilemap",
        ));
    }
    // SAFETY: the receiver is a `Tilemap`'s typed-data object; the record's
    // ownership passes to it (and the one it held is released).
    unsafe { typed::adopt_type(this.as_raw(), TILEMAP_TYPE.as_ptr(), tilemap) };
    scene::ivar_set(this, "viewport", viewport)?;

    // Reinitialising: the old view holds a pointer into the element that has
    // just been replaced, so it is cleared before the new one is made.
    clear_view(this, "autotiles", AUTOTILES_TYPE.as_ptr());

    // The objects the tilemap owns: its colour and tone, which the host points
    // at from here (`TilemapPrivate::initDynAttribs` made the same two).
    own_value(
        ruby,
        this,
        tilemap,
        "color",
        ValueKind::Color,
        reference::COLOR,
    )?;
    own_value(
        ruby,
        this,
        tilemap,
        "tone",
        ValueKind::Tone,
        reference::TONE,
    )?;

    // The autotiles view, its own `array` of the seven bitmaps, and the
    // circular reference that keeps both objects alive together.
    let view = wrap_view(
        ruby,
        this,
        scene::top_class(ruby, Kind::Autotiles.class_name())?,
        AUTOTILES_TYPE.as_ptr(),
        "autotiles",
        tilemap,
    )?;
    let array = ruby.ary_new_capa(AUTOTILES as usize);
    for _ in 0..AUTOTILES {
        array.push(ruby.qnil())?;
    }
    scene::ivar_set(view, "array", array.as_value())?;
    scene::ivar_set(view, "tilemap", this)?;
    Ok(this)
}

fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    dispose_record(ruby, this, TILEMAP_TYPE.as_ptr())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    is_disposed(ruby, this, TILEMAP_TYPE.as_ptr())
}

/// `autotiles`: the instance variable, with no disposal check (the C++ had
/// none, so a disposed tilemap still answers with its view).
fn autotiles(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "autotiles")
}

/// `viewport`: the instance variable, after the disposal check
/// (`viewportElementGetViewport`; RGSS1's tilemap has no `viewport=`).
fn viewport(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this, TILEMAP_TYPE.as_ptr())?;
    scene::ivar_get(this, "viewport")
}

fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let tilemap = record_of(ruby, this, TILEMAP_TYPE.as_ptr())?;
    objects(ruby)?.update(tilemap);
    Ok(ruby.qnil().as_value())
}

// ==== Tilemap::Autotiles ==================================================

/// `TilemapAutotiles#[]=`: the bitmap into the slot (`scene::set_bitmap_at`'s
/// rules: an out of range index is ignored, and a view with no element answers
/// without storing).
fn autotiles_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    // SAFETY: the type is this module's static.
    let tilemap = unsafe { typed::data_of_type(this.as_raw(), AUTOTILES_TYPE.as_ptr()) };
    if tilemap.is_null() {
        return Ok(this);
    }
    let args = binding::scan(ruby, argv, "io")?;
    let index = args.int(0);
    let bitmap_value = args.value(1).unwrap_or_else(|| ruby.qnil().as_value());
    let bitmap = scene::checked(ruby, bitmap_value, Kind::Bitmap)?;
    objects(ruby)?.set_bitmap_at(tilemap, Kind::Autotiles, index, bitmap);
    let list = scene::ivar_get(this, "array")?;
    if let Some(list) = magnus::RArray::from_value(list) {
        list.store(index as isize, bitmap_value)?;
    }
    Ok(this)
}

/// `TilemapAutotiles#[]`: out of range is nil; otherwise the `array`
/// variable's entry.
fn autotiles_get(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    let index = args.int(0);
    if !(0..AUTOTILES).contains(&index) {
        return Ok(ruby.qnil().as_value());
    }
    let list = scene::ivar_get(this, "array")?;
    match magnus::RArray::from_value(list) {
        Some(list) => list.entry(index as isize),
        // The C++ would have read a non-array; a view made by hand has none.
        None => Ok(ruby.qnil().as_value()),
    }
}

/// Defines `TilemapAutotiles` and `Tilemap` (RGSS1), in the order
/// `tilemapBindingInit` defined them: the view first, then the tilemap.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let autotiles_class = ruby.define_class("TilemapAutotiles", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a view
    // that holds no tilemap yet.
    unsafe { rb_sys::rb_define_alloc_func(autotiles_class.as_raw(), Some(allocate_autotiles)) };
    autotiles_class.define_method("[]=", method!(autotiles_set, -1))?;
    autotiles_class.define_method("[]", method!(autotiles_get, -1))?;

    let klass = ruby.define_class("Tilemap", ruby.class_object())?;
    // SAFETY: as above, for the tilemap itself.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_tilemap)) };

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("initialize", method!(initialize, -1))?;
    klass.define_method("autotiles", method!(autotiles, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;

    object_property!(
        klass,
        "tileset",
        data_type(),
        reference::TILESET,
        Expected::Scene(Kind::Bitmap)
    );
    object_property!(
        klass,
        "map_data",
        data_type(),
        reference::MAP_DATA,
        Expected::Engine(ValueKind::Table)
    );
    object_property!(
        klass,
        "flash_data",
        data_type(),
        reference::FLASH_DATA,
        Expected::Engine(ValueKind::Table)
    );
    object_property!(
        klass,
        "priorities",
        data_type(),
        reference::PRIORITIES,
        Expected::Engine(ValueKind::Table)
    );
    bool_property!(klass, "visible", data_type(), prop::VISIBLE);
    int_property!(klass, "ox", data_type(), prop::OX);
    int_property!(klass, "oy", data_type(), prop::OY);
    int_property!(klass, "opacity", data_type(), prop::OPACITY);
    int_property!(klass, "blend_type", data_type(), prop::BLEND_TYPE);
    value_property!(
        klass,
        "color",
        data_type(),
        reference::COLOR,
        Expected::Engine(ValueKind::Color)
    );
    value_property!(
        klass,
        "tone",
        data_type(),
        reference::TONE,
        Expected::Engine(ValueKind::Tone)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn the_type_is_the_tilemap_class() {
        let data = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Tilemap");
        assert!(data.parent.is_null());
        assert!(data.function.dfree.is_some(), "the host record is released");
        assert!(data.function.dmark.is_none(), "a Tilemap holds no VALUE");
    }

    #[test]
    fn the_payload_is_one_pointer() {
        assert_eq!(size_of::<*mut c_void>(), size_of::<usize>());
    }

    /// The host's reference slots and the Ruby property numbers are two
    /// namespaces, as for the viewport: the class parses the first and the host
    /// object names the second.
    #[test]
    fn the_references_are_the_hosts_slots() {
        assert_eq!(reference::COLOR, 3);
        assert_eq!(reference::TONE, 4);
        assert_eq!(reference::TILESET, 9);
        assert_eq!(reference::AUTOTILE_0, 10);
        assert_eq!(reference::AUTOTILE_0 + AUTOTILES - 1, 16);
        assert_eq!(reference::MAP_DATA, 17);
        assert_eq!(reference::PRIORITIES, 19);
        assert_eq!(reference::VX_BITMAP_0, 20);
        assert_eq!(reference::VX_BITMAP_0 + VX_BITMAPS - 1, 28);
        assert_eq!(reference::FLAGS, 29);
        assert_eq!(prop::VISIBLE, 5);
        assert_eq!(prop::OPACITY, 12);
        assert_eq!(prop::BLEND_TYPE, 13);
    }
}
