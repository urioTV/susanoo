//! `Plane`: the class, its typed data and its methods — the first scene element
//! whose object is Rust's.
//!
//! A Ruby `Plane` holds the host's record in its typed data: the scene object
//! (`susanoo_scene::plane`), the element record that puts it in a scene, the
//! disposable record `Graphics.reset` and a viewport's RGSS1 cascade reach, and
//! the viewport links. Everything the plane draws with — its bitmap, its
//! colour and tone, the geometry its parent scene gives it — is the host's, as
//! it already was before this move. What is new is that the *object* is not a
//! C++ facade any more: there is no `Plane` class in `scene-ruby.cpp`, no
//! `MkxpzRUBY_SCENE_PLANE` typed data there, no `Plane` case in the engine's
//! switchboard. The engine reaches the object only where it draws the frame it
//! is in: the plan entry a hosted element's record produces
//! (`MKXPZ_SCENE_ENTRY_HOST`) is drawn, re-geometried or disposed through the
//! host's own calls.
//!
//! The host is `crates/susanoo-app`, which this crate cannot depend on, so the
//! calls are a trait here and an implementation there ([`PlaneObjects`],
//! installed once at start-up, the same shape as [`crate::bitmap::Bitmaps`]).
//!
//! Behaviour kept from the C++ facade and the binding (each method names the
//! call it replaces): `initialize` takes an optional viewport, joins the
//! viewport's RGSS1 child list, registers the element in its scene and takes
//! the scene's geometry; every accessor checks disposal first (a property
//! setter checks its argument count first, as `rb_check_argc` did); `z=` and
//! `visible=` return the coerced value while the other setters return their
//! argument as given; `color=` and `tone=` copy into the plane's own objects,
//! whose identity Ruby keeps, and `bitmap=` applies the shared bitmap rule.

use std::ffi::c_void;
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::engine::Kind as ValueKind;
use crate::scene::{self, Expected, prop};

/// `MKXPZ_SCENE_REF_*`: the slots the host keeps the objects a plane points at
/// in (`crates/susanoo-scene/src/refs.rs`). Not the Ruby property numbers the
/// binding used (`prop::*`): the host's object names its references by these.
pub mod reference {
    /// `Plane#bitmap`, a `Bitmap *`.
    pub const BITMAP: i32 = 0;
    /// `Plane#color`, a host `Color`.
    pub const COLOR: i32 = 3;
    /// `Plane#tone`, a host `Tone`.
    pub const TONE: i32 = 4;
}
use crate::typed;
use crate::values;

/// What a Ruby `Plane` asks of the host's object, without the host's crate in
/// the way.
///
/// Every pointer is a handle the host handed out (`create`) or an engine object
/// the caller already holds (a `Bitmap` or a `Color`); none of them is
/// dereferenced by this crate.
pub trait PlaneObjects: Sync {
    /// `Plane.new`: makes the plane, registers its element in `scene` — the
    /// viewport's record, or the screen's — and joins that scene's RGSS1 child
    /// list when `join_child`. The answer is the host's handle.
    fn create(&self, scene: *mut c_void, join_child: bool) -> *mut c_void;
    /// Releases the record for good: the Ruby object holding it was collected
    /// (or `initialize` replaced it), after a disposal. A record released
    /// without one frees its object here.
    fn destroy(&self, plane: *mut c_void);
    /// `disposed?`.
    fn disposed(&self, plane: *const c_void) -> bool;
    /// One attribute. `z` and `visible` are the element record's
    /// (`susanoo_scene::element`); the rest are the plane's own
    /// (`susanoo_scene::plane::Prop`, numbered `MKXPZ_PLANE_*`).
    fn set(&self, plane: *mut c_void, property: i32, value: f64);
    fn get(&self, plane: *const c_void, property: i32) -> f64;
    /// `bitmap=`: the shared bitmap rule (the same bitmap is no change, a NULL
    /// or disposed one clears the element).
    fn set_bitmap(&self, plane: *mut c_void, bitmap: *mut c_void);
    /// The object a reference property names (`MKXPZ_SCENE_REF_*`), or NULL.
    fn reference(&self, plane: *const c_void, which: i32) -> *mut c_void;
    /// Names a reference: `initialize` points the plane at the `Color` and
    /// `Tone` objects it owns.
    fn set_reference(&self, plane: *mut c_void, which: i32, value: *mut c_void);
    /// `color=` and `tone=`: copies the argument's values into the plane's own
    /// object (their identity is what Ruby keeps, so the address the host reads
    /// stays the same).
    fn set_value(&self, plane: *mut c_void, which: i32, value: *mut c_void);
    /// `viewport=`: moves the element into `scene` (the new viewport's record,
    /// or the screen's) and re-joins the RGSS1 child list when `join_child`.
    fn set_viewport(&self, plane: *mut c_void, scene: *mut c_void, join_child: bool);
}

static PLANES: OnceLock<&'static dyn PlaneObjects> = OnceLock::new();

/// Installs the host's implementation. The first one installed is kept.
pub fn install(objects: &'static dyn PlaneObjects) {
    let _ = PLANES.set(objects);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_objects() -> Option<&'static dyn PlaneObjects> {
    PLANES.get().copied()
}

fn objects(ruby: &Ruby) -> Result<&'static dyn PlaneObjects, Error> {
    try_objects().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host's planes were not installed",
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
            eprintln!("susanoo: the {what} of a Plane panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Plane`'s record (`RUBY_DATA_FUNC`): disposal first (the engine
/// takes its graphics lock for it, as `Disposable::dispose` did), then the
/// records themselves.
///
/// # Safety
/// `data` is a handle [`PlaneObjects::create`] made, released exactly once.
unsafe extern "C" fn free_plane(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(planes) = try_objects() {
            // A plane still alive when its Ruby object is collected is disposed
            // first, as `~Plane` called `dispose()`: the engine's call, so the
            // lock is around what the host frees.
            if !planes.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Plane's disposal failed while it was collected");
                std::process::abort();
            }
            planes.destroy(data);
        }
    });
}

/// The typed data of `Plane`. Not one of the four value classes, so it is not
/// `crate::typed::data_type`'s: the free function is this module's.
static PLANE_TYPE: typed::DataType = typed::DataType::new(b"Plane\0", free_plane);

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    PLANE_TYPE.as_ptr()
}

/// `Plane.allocate`: a typed-data object that holds no plane yet
/// (`classAllocate`), so the accessors raise `RGSSError: disposed plane` until
/// `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Plane` class.
unsafe extern "C" fn allocate_plane(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // plane yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), PLANE_TYPE.as_ptr())
        }
    })
}

/// The plane a Ruby value holds: `getPrivateData`, which raises
/// `RGSSError: disposed plane` when it holds none (an `Object#allocate`d one, or
/// a disposed one).
fn plane_of(ruby: &Ruby, value: Value) -> Result<*mut c_void, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), PLANE_TYPE.as_ptr()) };
    if raw.is_null() || objects(ruby)?.disposed(raw) {
        return Err(binding::fail(
            ruby,
            Failure::Rgss(binding::disposed_message("Plane")),
        ));
    }
    Ok(raw)
}

/// Whether the receiver holds a plane that is not disposed (`disposed?`: a
/// missing object counts as disposed).
fn is_disposed(ruby: &Ruby, value: Value) -> Result<bool, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), PLANE_TYPE.as_ptr()) };
    if raw.is_null() {
        return Ok(true);
    }
    Ok(objects(ruby)?.disposed(raw))
}

fn check_disposed(ruby: &Ruby, value: Value) -> Result<(), Error> {
    plane_of(ruby, value).map(|_| ())
}

// ==== the constructor and the class ====

/// `Plane#initialize`: the optional viewport (`|o`, extra arguments ignored and
/// only the first counted), the element in its scene, the viewport's RGSS1
/// child list, and the colour and tone objects the plane owns.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let planes = objects(ruby)?;
    let (viewport, viewport_object) = scene::viewport_argument(ruby, argv)?;
    // The record the element joins: the viewport's scene, or the screen's. In
    // RGSS1 a viewport disposes the children that joined it; RGSS2/3 have no
    // such list, as `ViewportElement::joinViewport` had none.
    let scene_record = if viewport_object.is_null() {
        scene::screen_scene()
    } else {
        scene::viewport_scene(viewport_object)
    };
    let join_child = !viewport_object.is_null() && scene::rgss_version() == 1;
    let plane = planes.create(scene_record, join_child);
    if plane.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Plane",
        ));
    }
    // SAFETY: the receiver is a `Plane`'s typed-data object (its allocator made
    // it, or this method ran before); the record's ownership passes to it.
    unsafe { typed::adopt_type(this.as_raw(), PLANE_TYPE.as_ptr(), plane) };
    scene::ivar_set(this, "viewport", viewport)?;

    // The colour and the tone the plane owns: the host's value objects, wrapped
    // as the Ruby objects a script reads (`PlanePrivate::initDynAttribs` made
    // the same pair for `Color`/`Tone`).
    for (name, kind, which) in [
        ("color", ValueKind::Color, reference::COLOR),
        ("tone", ValueKind::Tone, reference::TONE),
    ] {
        let object = values::try_get()
            .and_then(|values| values.make(kind, None))
            .ok_or_else(|| {
                Error::new(
                    ruby.exception_runtime_error(),
                    format!("susanoo-ruby: the host made no {name} object"),
                )
            })?;
        // SAFETY: the host handed the object over (nothing else owns it) and a
        // live type static is passed; the new Ruby object owns it from here.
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
        // The plane names the object the Ruby object now owns; the receiver was
        // checked for frozen before either, so the variable write cannot fail
        // and leave the plane pointing at a freed object.
        planes.set_reference(plane, which, raw);
    }
    Ok(this)
}

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(this.as_raw(), PLANE_TYPE.as_ptr()) };
    if !raw.is_null() {
        let planes = objects(ruby)?;
        if !planes.disposed(raw) {
            scene::dispose_hosted(ruby, raw)?;
        }
    }
    Ok(ruby.qnil().as_value())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    is_disposed(ruby, this)
}

// ==== the attributes ====

/// `SceneElement#z` (`DEF_ATTR_RD_SIMPLE` on the element record).
fn z(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let plane = plane_of(ruby, this)?;
    Ok(objects(ruby)?.get(plane, prop::Z) as i64)
}

/// `SceneElement#z=`: the coerced integer comes back (`rb_fix_new(z)`).
fn z_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let plane = plane_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    objects(ruby)?.set(plane, prop::Z, f64::from(value));
    Ok(ruby.integer_from_i64(i64::from(value)).as_value())
}

/// `SceneElement#visible`.
fn visible(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let plane = plane_of(ruby, this)?;
    Ok(objects(ruby)?.get(plane, prop::VISIBLE) != 0.0)
}

/// `SceneElement#visible=`: the coerced value comes back as true or false.
fn visible_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let plane = plane_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "b")?;
    let on = binding::bool_arg_of(&args, 0);
    objects(ruby)?.set(plane, prop::VISIBLE, f64::from(u8::from(on)));
    Ok(if on {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

/// `Plane#viewport`: the instance variable, after the disposal check.
fn viewport(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "viewport")
}

/// `Plane#viewport=`: nil or a `Viewport` (`rb_get_args "o"`).
fn viewport_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let plane = plane_of(ruby, this)?;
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
    objects(ruby)?.set_viewport(plane, scene_record, join_child);
    scene::ivar_set(this, "viewport", argument)?;
    Ok(argument)
}

/// `Plane#bitmap`: the instance variable (the same Ruby object).
fn bitmap(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "bitmap")
}

/// `Plane#bitmap=`: one argument, nil or a `Bitmap`, and the host's rule for a
/// bitmap it cannot draw.
fn bitmap_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let plane = plane_of(ruby, this)?;
    let argument = argv[0];
    let bitmap = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        Expected::Scene(scene::Kind::Bitmap).checked(ruby, argument)?
    };
    scene::check_frozen(this)?;
    objects(ruby)?.set_bitmap(plane, bitmap);
    scene::ivar_set(this, "bitmap", argument)?;
    Ok(argument)
}

/// `Plane#color` / `#tone`: `checkDisposed`, then the instance variable.
fn color(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "color")
}

fn tone(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "tone")
}

/// `Plane#color=` / `#tone=`: the argument's values are copied into the plane's
/// own object (`colorAssign`/`toneAssign`), and the argument comes back.
fn color_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(ruby, this, argv, ValueKind::Color, reference::COLOR)
}

fn tone_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(ruby, this, argv, ValueKind::Tone, reference::TONE)
}

fn value_set(
    ruby: &Ruby,
    this: Value,
    argv: &[Value],
    kind: ValueKind,
    property: i32,
) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let plane = plane_of(ruby, this)?;
    let value = Expected::Engine(kind).checked_owned(ruby, argv[0])?;
    objects(ruby)?.set_value(plane, property, value);
    Ok(argv[0])
}

/// One integer attribute: `rb_check_argc(1)`, disposal, the coercion, the
/// host's setter, and the argument back.
macro_rules! int_property {
    ($get:ident, $set:ident, $property:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
            let plane = plane_of(ruby, this)?;
            Ok(objects(ruby)?.get(plane, $property) as i64)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let plane = plane_of(ruby, this)?;
            let args = binding::scan(ruby, argv, "i")?;
            objects(ruby)?.set(plane, $property, f64::from(args.int(0)));
            Ok(argv[0])
        }
    };
}

/// One float attribute, `DEF_GFX_PROP`'s `f`.
macro_rules! float_property {
    ($get:ident, $set:ident, $property:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<f64, Error> {
            let plane = plane_of(ruby, this)?;
            Ok(objects(ruby)?.get(plane, $property))
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let plane = plane_of(ruby, this)?;
            let args = binding::scan(ruby, argv, "f")?;
            objects(ruby)?.set(plane, $property, args.float(0));
            Ok(argv[0])
        }
    };
}

int_property!(ox, ox_set, prop::OX);
int_property!(oy, oy_set, prop::OY);
int_property!(opacity, opacity_set, prop::OPACITY);
int_property!(blend_type, blend_type_set, prop::BLEND_TYPE);
float_property!(zoom_x, zoom_x_set, prop::ZOOM_X);
float_property!(zoom_y, zoom_y_set, prop::ZOOM_Y);

/// Defines the class, its typed data and its allocator: what `planeBindingInit`
/// did in C++ (`rb_define_class`, then `rb_define_alloc_func`).
///
/// The engine no longer defines `Plane` itself: `scene::define` calls this
/// where the C++ bootstrap called `planeBindingInit`, so the class exists
/// before a script can name it. Its position among `Object`'s constants is the
/// only thing that moved (it is now made with the other host classes, after the
/// engine's Window and Tilemap), which no script behaviour depends on.
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let klass: RClass = ruby.define_class("Plane", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Plane
    // that holds no plane yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_plane)) };
    Ok(())
}

/// Defines `Plane` and its methods, in the order the C++ binding defined them.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    define_class(ruby)?;
    let klass: RClass = ruby.class_object().const_get("Plane")?;

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("z", method!(z, -1))?;
    klass.define_method("z=", method!(z_set, -1))?;
    klass.define_method("visible", method!(visible, -1))?;
    klass.define_method("visible=", method!(visible_set, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;
    klass.define_method("viewport=", method!(viewport_set, -1))?;

    klass.define_method("initialize", method!(initialize, -1))?;

    klass.define_method("bitmap", method!(bitmap, -1))?;
    klass.define_method("bitmap=", method!(bitmap_set, -1))?;
    klass.define_method("color", method!(color, -1))?;
    klass.define_method("color=", method!(color_set, -1))?;
    klass.define_method("tone", method!(tone, -1))?;
    klass.define_method("tone=", method!(tone_set, -1))?;
    klass.define_method("ox", method!(ox, -1))?;
    klass.define_method("ox=", method!(ox_set, -1))?;
    klass.define_method("oy", method!(oy, -1))?;
    klass.define_method("oy=", method!(oy_set, -1))?;
    klass.define_method("zoom_x", method!(zoom_x, -1))?;
    klass.define_method("zoom_x=", method!(zoom_x_set, -1))?;
    klass.define_method("zoom_y", method!(zoom_y, -1))?;
    klass.define_method("zoom_y=", method!(zoom_y_set, -1))?;
    klass.define_method("opacity", method!(opacity, -1))?;
    klass.define_method("opacity=", method!(opacity_set, -1))?;
    klass.define_method("blend_type", method!(blend_type, -1))?;
    klass.define_method("blend_type=", method!(blend_type_set, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn the_type_is_the_plane_class() {
        let data = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Plane");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Plane holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host record is released");
        assert!(data.function.dsize.is_none());
        assert_ne!(
            data_type(),
            typed::data_type(ValueKind::Color).as_ptr(),
            "a Plane is not a Color"
        );
    }

    /// The typed data holds one pointer, as the four value classes' do, and the
    /// type itself is a `rb_data_type_t` (the allocator and `adopt` hand it to
    /// Ruby).
    #[test]
    fn the_payload_is_one_pointer() {
        assert_eq!(size_of::<*mut c_void>(), size_of::<usize>());
        assert_eq!(
            size_of::<*const rb_sys::rb_data_type_t>(),
            size_of::<usize>()
        );
    }

    /// `z` and `visible` belong to the element record, and they are the two
    /// numbers of `MKXPZ_ELEMENT_*` the facade forwarded; the rest are the
    /// plane's own, numbered `MKXPZ_PLANE_*` (0..5) in the host's object, which
    /// is a different namespace from the Ruby prop ids the binding used.
    #[test]
    fn the_properties_are_the_bindings_numbers() {
        assert_eq!(prop::OX, 2);
        assert_eq!(prop::OY, 3);
        assert_eq!(prop::Z, 4);
        assert_eq!(prop::VISIBLE, 5);
        assert_eq!(prop::ZOOM_X, 6);
        assert_eq!(prop::ZOOM_Y, 7);
        assert_eq!(prop::OPACITY, 12);
        assert_eq!(prop::BLEND_TYPE, 13);
        // The host object's references are a third namespace: the slots
        // `MKXPZ_SCENE_REF_*` (`crates/susanoo-scene/src/refs.rs`).
        assert_eq!(reference::BITMAP, 0);
        assert_eq!(reference::COLOR, 3);
        assert_eq!(reference::TONE, 4);
    }
}
