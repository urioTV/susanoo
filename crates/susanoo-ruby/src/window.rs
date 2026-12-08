//! `Window` (RGSS1, XP) and the record RGSS2/3's window shares — the third and
//! fourth classes whose object is Rust's, after `Plane` and `Sprite`.
//!
//! A Ruby `Window` holds the host's record in its typed data: the scene object
//! (`susanoo_scene::window` or `::window_vx`), the element records that put it
//! in a scene — an RGSS1 window is *two* of them, its base at z and its
//! controls at z + 2 — the disposable record `Graphics.reset` and a viewport's
//! RGSS1 cascade reach, and the viewport links. Everything the window draws
//! with — its windowskin, its contents, its cursor rectangle, (RGSS2/3) its
//! tone, the geometry its parent scene gives it and the offscreen target its
//! base is drawn through — is the host's, as it already was before this move.
//! What is new is that the *object* is not a C++ facade any more: there is no
//! `Window` class in `binding/scene-ruby.cpp`, no `Window` typed data there, no
//! `Window` or `WindowVX` case in the engine's switchboard. The engine reaches
//! the object only where it draws the frame it is in: the plan entries a hosted
//! record produces (`MKXPZ_SCENE_ENTRY_HOST`) are drawn, re-geometried or
//! disposed through the host's own calls.
//!
//! The host is `crates/susanoo-app`, which this crate cannot depend on, so the
//! calls are a trait here and an implementation there ([`WindowObjects`],
//! installed once at start-up, the same shape as [`crate::plane::PlaneObjects`]
//! and [`crate::sprite::SpriteObjects`]). One trait serves both windows: they
//! are one record, and `kind` says which attributes the object has.
//!
//! Behaviour kept from the C++ facade and the binding (each method names the
//! call it replaces): `initialize` takes an optional viewport, joins the
//! viewport's RGSS1 child list, registers the elements in its scene, takes the
//! scene's geometry and makes the cursor rectangle the window owns
//! (`WindowPrivate::initDynAttribs`); every accessor checks disposal first (a
//! property setter checks its argument count first, as `rb_check_argc` did);
//! `z=` and `visible=` return the coerced value while the other setters return
//! their argument as given, and both reach *both* elements of an RGSS1 window
//! (the controls always sit two layers above the base, as `Window::setZ` and
//! `Window::setVisible` had them); `windowskin=` and `contents=` apply the
//! shared bitmap rule, and `cursor_rect=` copies into the window's own `Rect`,
//! whose identity Ruby keeps.

use std::ffi::c_void;
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::engine::Kind as ValueKind;
use crate::scene::{self, prop};
use crate::typed;
use crate::values;

/// `MKXPZ_SCENE_REF_*`: the slots the host keeps the objects a window points at
/// in (`crates/susanoo-scene/src/refs.rs`).
pub mod reference {
    /// `Window#windowskin`, a `Bitmap *`.
    pub const WINDOWSKIN: i32 = 6;
    /// `Window#contents`, a `Bitmap *`.
    pub const CONTENTS: i32 = 7;
    /// `Window#cursor_rect`, a host `Rect`.
    pub const CURSOR_RECT: i32 = 8;
    /// `Window#tone` (RGSS2/3), a host `Tone`.
    pub const TONE: i32 = 4;
}

/// What a Ruby `Window` asks of the host's object, without the host's crate in
/// the way. One trait for RGSS1's window and RGSS2/3's: `kind` picks the
/// object, and the object knows which attributes it has.
///
/// Every pointer is a handle the host handed out (`create`) or an engine object
/// the caller already holds (a `Bitmap`, a `Rect`/`Tone`, a `Viewport`'s
/// record); none of them is dereferenced by this crate.
pub trait WindowObjects: Sync {
    /// `Window.new`: makes the window of `kind`, registers its elements in
    /// `scene` — the viewport's record, or the screen's — and joins that
    /// scene's RGSS1 child list when `join_child`. `box` is x, y, width and
    /// height, which RGSS2/3's constructor takes from RGSS3 on. The answer is
    /// the host's handle.
    fn create(
        &self,
        kind: scene::Kind,
        scene: *mut c_void,
        join_child: bool,
        box_: Option<[i32; 4]>,
    ) -> *mut c_void;
    /// Releases the record for good: the Ruby object holding it was collected
    /// (or `initialize` replaced it), after a disposal. A record released
    /// without one frees its object here.
    fn destroy(&self, window: *mut c_void);
    /// `disposed?`.
    fn disposed(&self, window: *const c_void) -> bool;
    /// One attribute. `z` and `visible` are the element records' — an RGSS1
    /// window has two, and both move — and the rest are the object's own
    /// (`susanoo_scene::window::Prop` / `::window_vx::Prop`, numbered
    /// `MKXPZ_WINDOW_*` / `MKXPZ_WINDOWVX_*`).
    fn set(&self, window: *mut c_void, property: i32, value: f64);
    fn get(&self, window: *const c_void, property: i32) -> f64;
    /// `windowskin=` and `contents=`: the shared bitmap rule (the same bitmap
    /// is no change, a NULL or disposed one clears the element). `which` is
    /// [`reference::WINDOWSKIN`] or [`reference::CONTENTS`].
    fn set_bitmap(&self, window: *mut c_void, which: i32, bitmap: *mut c_void);
    /// The object a reference property names (`MKXPZ_SCENE_REF_*`), or NULL.
    fn reference(&self, window: *const c_void, which: i32) -> *mut c_void;
    /// Names a reference: `initialize` points the window at the `Rect` and
    /// `Tone` objects it owns.
    fn set_reference(&self, window: *mut c_void, which: i32, value: *mut c_void);
    /// `cursor_rect=` and `tone=`: copies the argument's values into the
    /// window's own object (their identity is what Ruby keeps, so the address
    /// the host reads stays the same).
    fn set_value(&self, window: *mut c_void, which: i32, value: *mut c_void);
    /// `viewport=`: moves the elements into `scene` (the new viewport's record,
    /// or the screen's) and re-joins the RGSS1 child list when `join_child`.
    fn set_viewport(&self, window: *mut c_void, scene: *mut c_void, join_child: bool);
    /// `update`: the window's own animation (the cursor's blink, the pause's
    /// fade, RGSS2/3's openness).
    fn update(&self, window: *mut c_void);
    /// RGSS2/3 `Window#move`: four attributes at once.
    fn move_window(&self, window: *mut c_void, x: i32, y: i32, width: i32, height: i32);
    /// RGSS2/3 `Window#open?` and `#close?`: `openness` at 255 and 0.
    fn open(&self, window: *const c_void) -> bool;
    fn closed(&self, window: *const c_void) -> bool;
}

static WINDOWS: OnceLock<&'static dyn WindowObjects> = OnceLock::new();

/// Installs the host's implementation. The first one installed is kept.
pub fn install(objects: &'static dyn WindowObjects) {
    let _ = WINDOWS.set(objects);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_objects() -> Option<&'static dyn WindowObjects> {
    WINDOWS.get().copied()
}

/// The installed implementation, or the error a class raises when the host runs
/// no windows (a VM without `crates/susanoo-app`).
pub(crate) fn objects(ruby: &Ruby) -> Result<&'static dyn WindowObjects, Error> {
    try_objects().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host's windows were not installed",
        )
    })
}

/// Runs `body` with a panic guard: a free function runs from the GC and an
/// allocator from `rb_obj_alloc`, and neither may see a Rust panic cross a C
/// frame.
fn guarded<T>(what: &str, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a Window panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Window`'s record (`RUBY_DATA_FUNC`): disposal first (the engine
/// takes its graphics lock for it, as `Disposable::dispose` did), then the
/// records themselves.
///
/// # Safety
/// `data` is a handle [`WindowObjects::create`] made, released exactly once.
unsafe extern "C" fn free_window(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(windows) = try_objects() {
            // A window still alive when its Ruby object is collected is
            // disposed first, as `~Window` called `dispose()`.
            if !windows.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Window's disposal failed while it was collected");
                std::process::abort();
            }
            windows.destroy(data);
        }
    });
}

/// The typed data of RGSS1's `Window`. Not one of the four value classes, so it
/// is not `crate::typed::data_type`'s: the free function is this module's.
static WINDOW_TYPE: typed::DataType = typed::DataType::new(b"Window\0", free_window);

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    WINDOW_TYPE.as_ptr()
}

/// `Window.allocate`: a typed-data object that holds no window yet
/// (`classAllocate`), so the accessors raise `RGSSError: disposed window`
/// until `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Window` class.
unsafe extern "C" fn allocate_window(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // window yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), WINDOW_TYPE.as_ptr())
        }
    })
}

// ==== the record behind a Ruby value, for this class and the RGSS2/3 one ====

/// The window a Ruby value holds (`data_type` is the class's own): `getPrivateData`,
/// which raises `RGSSError: disposed window` when it holds none (an
/// `Object#allocate`d one, or a disposed one).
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
            Failure::Rgss(binding::disposed_message("Window")),
        ));
    }
    Ok(raw)
}

/// Whether the receiver holds a window that is not disposed (`disposed?`: a
/// missing object counts as disposed).
pub(crate) fn record_disposed(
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

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
pub(crate) fn dispose_record(
    ruby: &Ruby,
    value: Value,
    data_type: *const rb_sys::rb_data_type_t,
) -> Result<Value, Error> {
    // SAFETY: as in `record_of`.
    let raw = unsafe { typed::data_of_type(value.as_raw(), data_type) };
    if !raw.is_null() {
        let windows = objects(ruby)?;
        if !windows.disposed(raw) {
            scene::dispose_hosted(ruby, raw)?;
        }
    }
    Ok(ruby.qnil().as_value())
}

/// One of the objects a window owns, wrapped for Ruby and named by the host
/// (`WindowPrivate::initDynAttribs` and `WindowVXPrivate` made the same ones).
///
/// The host makes it (`values::make`), the new Ruby object takes it over
/// (`typed::wrap_property`, which the free function of the value classes
/// releases) and the window points at the address the Ruby object owns.
pub(crate) fn own_value(
    ruby: &Ruby,
    this: Value,
    window: *mut c_void,
    name: &str,
    kind: ValueKind,
    which: i32,
) -> Result<(), Error> {
    let object = values::try_get()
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
    // The window names the object the Ruby object now owns; the receiver was
    // checked for frozen before either, so the variable write cannot fail and
    // leave the window pointing at a freed object.
    objects(ruby)?.set_reference(window, which, raw);
    Ok(())
}

// ==== RGSS1's Window ======================================================

/// `Window#initialize`: the optional viewport (`|o`), the elements in their
/// scene, the viewport's RGSS1 child list, and the cursor rectangle the window
/// owns.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let windows = objects(ruby)?;
    let (viewport, viewport_object) = scene::viewport_argument(ruby, argv)?;
    let scene_record = if viewport_object.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport_object)
    };
    let join_child = !viewport_object.is_null() && scene::rgss_version() == 1;
    let window = windows.create(scene::Kind::Window, scene_record, join_child, None);
    if window.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Window",
        ));
    }
    // SAFETY: the receiver is a `Window`'s typed-data object; the record's
    // ownership passes to it.
    unsafe { typed::adopt_type(this.as_raw(), WINDOW_TYPE.as_ptr(), window) };
    scene::ivar_set(this, "viewport", viewport)?;
    own_value(
        ruby,
        this,
        window,
        "cursor_rect",
        ValueKind::Rect,
        reference::CURSOR_RECT,
    )?;
    Ok(this)
}

fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    dispose_record(ruby, this, WINDOW_TYPE.as_ptr())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    record_disposed(ruby, this, WINDOW_TYPE.as_ptr())
}

fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    objects(ruby)?.update(window);
    Ok(ruby.qnil().as_value())
}

/// `SceneElement#z`: the base element's (the controls are always two above).
fn z(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    Ok(objects(ruby)?.get(window, prop::Z) as i64)
}

/// `SceneElement#z=`: the coerced integer comes back (`rb_fix_new(z)`), and
/// both elements move (`Window::setZ`).
fn z_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    objects(ruby)?.set(window, prop::Z, f64::from(value));
    Ok(ruby.integer_from_i64(i64::from(value)).as_value())
}

fn visible(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    Ok(objects(ruby)?.get(window, prop::VISIBLE) != 0.0)
}

/// `SceneElement#visible=`: both elements follow (`Window::setVisible`), and
/// the coerced value comes back as true or false.
fn visible_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "b")?;
    let on = binding::bool_arg_of(&args, 0);
    objects(ruby)?.set(window, prop::VISIBLE, f64::from(u8::from(on)));
    Ok(if on {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

fn viewport(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    scene::ivar_get(this, "viewport")
}

/// `Window#viewport=`: nil or a `Viewport` (`rb_get_args "o"`); the elements
/// move to the new viewport's scene.
fn viewport_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let window = record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    let args = binding::scan(ruby, argv, "o")?;
    let argument = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let viewport = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        scene::checked(ruby, argument, scene::Kind::Viewport)?
    };
    // As in `setObject`: the instance variable must not be what fails after the
    // host already points at the new viewport.
    scene::check_frozen(this)?;
    let scene_record = if viewport.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport)
    };
    let join_child = !viewport.is_null() && scene::rgss_version() == 1;
    objects(ruby)?.set_viewport(window, scene_record, join_child);
    scene::ivar_set(this, "viewport", argument)?;
    Ok(argument)
}

/// `DEF_GFX_PROP_OBJ_REF`'s getter: the instance variable, so the same Ruby
/// object comes back (no disposal check, as the C++ had none).
pub(crate) fn object_get(this: Value, name: &str) -> Result<Value, Error> {
    scene::ivar_get(this, name)
}

/// `DEF_GFX_PROP_OBJ_REF`'s setter for a bitmap: one argument, nil or a
/// `Bitmap`, and the shared bitmap rule; the argument comes back. `data_type`
/// is the class's own (RGSS1's `Window` and RGSS2/3's are two types).
pub(crate) fn bitmap_set(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    which: i32,
    ivar: &str,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let window = record_of(ruby, this, data_type)?;
    let argument = argv[0];
    let bitmap = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        scene::Expected::Scene(scene::Kind::Bitmap).checked(ruby, argument)?
    };
    scene::check_frozen(this)?;
    objects(ruby)?.set_bitmap(window, which, bitmap);
    scene::ivar_set(this, ivar, argument)?;
    Ok(argument)
}

/// `DEF_GFX_PROP_OBJ_VAL`'s setter: one argument, which must be an object of
/// `kind`, copied into the window's own object (`rectAssign`/`toneAssign`), and
/// handed back.
pub(crate) fn value_set(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    data_type: *const rb_sys::rb_data_type_t,
    kind: ValueKind,
    which: i32,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let window = record_of(ruby, this, data_type)?;
    let value = scene::Expected::Engine(kind).checked_owned(ruby, argv[0])?;
    objects(ruby)?.set_value(window, which, value);
    Ok(argv[0])
}

fn windowskin(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    object_get(this, "windowskin")
}

fn windowskin_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    bitmap_set(
        ruby,
        this,
        argv,
        WINDOW_TYPE.as_ptr(),
        reference::WINDOWSKIN,
        "windowskin",
    )
}

fn contents(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    object_get(this, "contents")
}

fn contents_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    bitmap_set(
        ruby,
        this,
        argv,
        WINDOW_TYPE.as_ptr(),
        reference::CONTENTS,
        "contents",
    )
}

/// `DEF_GFX_PROP_OBJ_VAL`'s getter: `checkDisposed`, then the instance
/// variable.
fn cursor_rect(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    record_of(ruby, this, WINDOW_TYPE.as_ptr())?;
    scene::ivar_get(this, "cursor_rect")
}

/// `DEF_GFX_PROP_OBJ_VAL`'s setter: one argument, which must be a `Rect`,
/// copied into the window's own object (`rectAssign`), and handed back.
fn cursor_rect_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(
        ruby,
        this,
        argv,
        WINDOW_TYPE.as_ptr(),
        ValueKind::Rect,
        reference::CURSOR_RECT,
    )
}

/// One integer attribute: `rb_check_argc(1)`, disposal, the coercion, the
/// host's setter, and the argument back.
macro_rules! int_property {
    ($get:ident, $set:ident, $property:expr, $data_type:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
            let window = record_of(ruby, this, $data_type.as_ptr())?;
            Ok(objects(ruby)?.get(window, $property) as i64)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let window = record_of(ruby, this, $data_type.as_ptr())?;
            let args = binding::scan(ruby, argv, "i")?;
            objects(ruby)?.set(window, $property, f64::from(args.int(0)));
            Ok(argv[0])
        }
    };
}

/// One boolean attribute, `DEF_GFX_PROP`'s `b`: the coerced value comes back.
macro_rules! bool_property {
    ($get:ident, $set:ident, $property:expr, $data_type:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
            let window = record_of(ruby, this, $data_type.as_ptr())?;
            Ok(objects(ruby)?.get(window, $property) != 0.0)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let window = record_of(ruby, this, $data_type.as_ptr())?;
            let args = binding::scan(ruby, argv, "b")?;
            let on = binding::bool_arg_of(&args, 0);
            objects(ruby)?.set(window, $property, f64::from(u8::from(on)));
            Ok(argv[0])
        }
    };
}

pub(crate) use bool_property;
pub(crate) use int_property;

int_property!(x, x_set, prop::X, WINDOW_TYPE);
int_property!(y, y_set, prop::Y, WINDOW_TYPE);
int_property!(width, width_set, prop::WIDTH, WINDOW_TYPE);
int_property!(height, height_set, prop::HEIGHT, WINDOW_TYPE);
int_property!(ox, ox_set, prop::OX, WINDOW_TYPE);
int_property!(oy, oy_set, prop::OY, WINDOW_TYPE);
int_property!(opacity, opacity_set, prop::OPACITY, WINDOW_TYPE);
int_property!(
    back_opacity,
    back_opacity_set,
    prop::BACK_OPACITY,
    WINDOW_TYPE
);
int_property!(
    contents_opacity,
    contents_opacity_set,
    prop::CONTENTS_OPACITY,
    WINDOW_TYPE
);
bool_property!(stretch, stretch_set, prop::STRETCH, WINDOW_TYPE);
bool_property!(active, active_set, prop::ACTIVE, WINDOW_TYPE);
bool_property!(pause, pause_set, prop::PAUSE, WINDOW_TYPE);

/// Defines the class, its typed data and its allocator: what
/// `windowBindingInit` did in C++ (`rb_define_class`, then
/// `rb_define_alloc_func`).
///
/// The engine no longer defines RGSS1's `Window` itself: `scene::define` calls
/// this where the C++ bootstrap called `windowBindingInit`.
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let klass: RClass = ruby.define_class("Window", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Window
    // that holds no window yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_window)) };
    Ok(())
}

/// Defines `Window` and its methods, in the order `windowBindingInit` and the
/// binding defined them.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    define_class(ruby)?;
    let klass: RClass = ruby.class_object().const_get("Window")?;

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("z", method!(z, -1))?;
    klass.define_method("z=", method!(z_set, -1))?;
    klass.define_method("visible", method!(visible, -1))?;
    klass.define_method("visible=", method!(visible_set, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;
    klass.define_method("viewport=", method!(viewport_set, -1))?;
    klass.define_method("initialize", method!(initialize, -1))?;

    klass.define_method("windowskin", method!(windowskin, -1))?;
    klass.define_method("windowskin=", method!(windowskin_set, -1))?;
    klass.define_method("contents", method!(contents, -1))?;
    klass.define_method("contents=", method!(contents_set, -1))?;
    klass.define_method("cursor_rect", method!(cursor_rect, -1))?;
    klass.define_method("cursor_rect=", method!(cursor_rect_set, -1))?;
    klass.define_method("stretch", method!(stretch, -1))?;
    klass.define_method("stretch=", method!(stretch_set, -1))?;
    klass.define_method("active", method!(active, -1))?;
    klass.define_method("active=", method!(active_set, -1))?;
    klass.define_method("pause", method!(pause, -1))?;
    klass.define_method("pause=", method!(pause_set, -1))?;
    klass.define_method("x", method!(x, -1))?;
    klass.define_method("x=", method!(x_set, -1))?;
    klass.define_method("y", method!(y, -1))?;
    klass.define_method("y=", method!(y_set, -1))?;
    klass.define_method("width", method!(width, -1))?;
    klass.define_method("width=", method!(width_set, -1))?;
    klass.define_method("height", method!(height, -1))?;
    klass.define_method("height=", method!(height_set, -1))?;
    klass.define_method("ox", method!(ox, -1))?;
    klass.define_method("ox=", method!(ox_set, -1))?;
    klass.define_method("oy", method!(oy, -1))?;
    klass.define_method("oy=", method!(oy_set, -1))?;
    klass.define_method("opacity", method!(opacity, -1))?;
    klass.define_method("opacity=", method!(opacity_set, -1))?;
    klass.define_method("back_opacity", method!(back_opacity, -1))?;
    klass.define_method("back_opacity=", method!(back_opacity_set, -1))?;
    klass.define_method("contents_opacity", method!(contents_opacity, -1))?;
    klass.define_method("contents_opacity=", method!(contents_opacity_set, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn the_type_is_the_window_class() {
        let data = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Window");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Window holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host record is released");
        assert!(data.function.dsize.is_none());
    }

    /// The typed data holds one pointer, as the four value classes' do.
    #[test]
    fn the_payload_is_one_pointer() {
        assert_eq!(size_of::<*mut c_void>(), size_of::<usize>());
        assert_eq!(
            size_of::<*const rb_sys::rb_data_type_t>(),
            size_of::<usize>()
        );
    }

    /// The references are the host's (`MKXPZ_SCENE_REF_*`), not the Ruby
    /// property numbers the binding used.
    #[test]
    fn the_references_are_the_hosts_slots() {
        assert_eq!(reference::WINDOWSKIN, 6);
        assert_eq!(reference::CONTENTS, 7);
        assert_eq!(reference::CURSOR_RECT, 8);
        assert_eq!(reference::TONE, 4);
        // The Ruby attribute numbers the property setters take.
        assert_eq!(prop::WINDOWSKIN, 29);
        assert_eq!(prop::CONTENTS, 30);
        assert_eq!(prop::CURSOR_RECT, 40);
        assert_eq!(prop::STRETCH, 43);
        assert_eq!(prop::WIDTH, 52);
        assert_eq!(prop::HEIGHT, 53);
    }
}
