//! `Viewport`: the class, its typed data and its methods — the fifth scene
//! element whose object is Rust's, and the one that is a scene itself.
//!
//! A Ruby `Viewport` holds the host's record in its typed data: the scene
//! object (`susanoo_scene::viewport`: its rectangle, colour, tone, the geometry
//! it is laid out by and the effects it draws), the element record that puts it
//! in the screen's scene, the scene record of the children it holds, the
//! disposable record `Graphics.reset` and an RGSS1 cascade reach, and the
//! flash. Everything it draws — the clip its children go inside and the
//! effects over them — is the host's; the engine's frame loop only walks the
//! plan the host hands it (docs/cpp-free.md, "Viewport with no C++ object").
//!
//! The host is `crates/susanoo-app`, which this crate cannot depend on, so the
//! calls are a trait here and an implementation there ([`ViewportObjects`],
//! installed once at start-up, the same shape as [`crate::plane::PlaneObjects`]).
//!
//! Behaviour kept from the C++ facade and the binding: `initialize` takes no
//! arguments (RGSS3), one `Rect` or four ints; the three objects a viewport
//! owns — its rectangle, colour and tone — are made here and wrapped for Ruby,
//! which owns them from then on, so the address the host reads is the object a
//! script mutates (`rect.set`, `viewport.rect.x = 5`) and the geometry follows
//! it; `ox=`/`oy=` move the origin its scene is laid out by and tell the
//! members; `z=`, `visible=`, `dispose`, `disposed?`, `flash` and `update` are
//! the element's own, checked for disposal the way the C++ checked them.

use std::ffi::c_void;
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::engine::Kind as ValueKind;
use crate::scene::{self, Expected, prop};
use crate::typed;
use crate::values;

/// `MKXPZ_SCENE_REF_*`: the slots the host keeps the objects a viewport points
/// at in (`crates/susanoo-scene/src/refs.rs`). Not the Ruby property numbers
/// the binding used (`prop::*`): the host's object names its references by
/// these.
pub mod reference {
    /// `Viewport#color`, a host `Color`.
    pub const COLOR: i32 = 3;
    /// `Viewport#tone`, a host `Tone`.
    pub const TONE: i32 = 4;
    /// `Viewport#rect`, a host `Rect`: the clip and the children's layout.
    pub const RECT: i32 = 5;
}

/// What a Ruby `Viewport` asks of the host's object, without the host's crate
/// in the way.
///
/// Every pointer is a handle the host handed out (`create`) or an engine object
/// the caller already holds (a `Rect`, `Color` or `Tone`); none of them is
/// dereferenced by this crate.
pub trait ViewportObjects: Sync {
    /// `Viewport.new`: makes the viewport, its own scene record and its element,
    /// and registers the element in `scene` — the screen's. `rect` is the
    /// rectangle it starts with; `None` is the screen's size (the no-argument
    /// form, RGSS3 only), which the host resolves.
    fn create(&self, scene: *mut c_void, rect: Option<[i32; 4]>) -> *mut c_void;
    /// Releases the record for good: the Ruby object holding it was collected
    /// (or `initialize` replaced it), after a disposal.
    fn destroy(&self, viewport: *mut c_void);
    /// `disposed?`.
    fn disposed(&self, viewport: *const c_void) -> bool;
    /// The rectangle the viewport's scene record holds: what its `rect` object
    /// is made with, and the clip its children are drawn inside.
    fn rect(&self, viewport: *const c_void) -> [i32; 4];
    /// One attribute. `z` and `visible` are the element record's
    /// (`susanoo_scene::element`), `ox`/`oy` the origin of the scene record the
    /// viewport is (`MKXPZ_RUBY_SCENE_PROP_*` numbers).
    fn set(&self, viewport: *mut c_void, property: i32, value: f64);
    fn get(&self, viewport: *const c_void, property: i32) -> f64;
    /// The object a reference property names (`MKXPZ_SCENE_REF_*`), or NULL.
    fn reference(&self, viewport: *const c_void, which: i32) -> *mut c_void;
    /// Names a reference: `initialize` points the viewport at the `Rect`,
    /// `Color` and `Tone` objects it owns.
    fn set_reference(&self, viewport: *mut c_void, which: i32, value: *mut c_void);
    /// `rect=`, `color=` and `tone=`: copies the argument's values into the
    /// viewport's own object (their identity is what Ruby keeps, so the address
    /// the host reads stays the same).
    fn set_value(&self, viewport: *mut c_void, which: i32, value: *mut c_void);
    /// `update`: the flash's counter.
    fn update(&self, viewport: *mut c_void);
    /// `flash(color, duration)`: `color` is the host `Color` to fade, or NULL
    /// for the empty flash that hides the children.
    fn flash(&self, viewport: *mut c_void, color: *mut c_void, duration: i32);
}

static VIEWPORTS: OnceLock<&'static dyn ViewportObjects> = OnceLock::new();

/// Installs the host's implementation. The first one installed is kept.
pub fn install(objects: &'static dyn ViewportObjects) {
    let _ = VIEWPORTS.set(objects);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_objects() -> Option<&'static dyn ViewportObjects> {
    VIEWPORTS.get().copied()
}

fn objects(ruby: &Ruby) -> Result<&'static dyn ViewportObjects, Error> {
    try_objects().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host's viewports were not installed",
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
            eprintln!("susanoo: the {what} of a Viewport panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Viewport`'s record (`RUBY_DATA_FUNC`): disposal first (the engine
/// takes its graphics lock for it, as `Disposable::dispose` did, and runs an
/// RGSS1 cascade in its own frames), then the records themselves.
///
/// # Safety
/// `data` is a handle [`ViewportObjects::create`] made, released exactly once.
unsafe extern "C" fn free_viewport(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(viewports) = try_objects() {
            // A viewport still alive when its Ruby object is collected is
            // disposed first, as `~Viewport` called `dispose()`. Its cascade
            // runs in the engine's frames; a refusal there cannot be raised
            // from the GC, which is the C++ destructor's `terminate`.
            if !viewports.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Viewport's disposal failed while it was collected");
                std::process::abort();
            }
            viewports.destroy(data);
        }
    })
}

/// The typed data of `Viewport`. Not one of the four value classes, so it is
/// not `crate::typed::data_type`'s: the free function is this module's.
static VIEWPORT_TYPE: typed::DataType = typed::DataType::new(b"Viewport\0", free_viewport);

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    VIEWPORT_TYPE.as_ptr()
}

/// `Viewport.allocate`: a typed-data object that holds no viewport yet
/// (`classAllocate`), so the accessors raise `RGSSError: disposed viewport`
/// until `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Viewport` class.
unsafe extern "C" fn allocate_viewport(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // viewport yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), VIEWPORT_TYPE.as_ptr())
        }
    })
}

/// The viewport a Ruby value holds: `getPrivateData`, which raises
/// `RGSSError: disposed viewport` when it holds none (an `Object#allocate`d one,
/// or a disposed one).
fn viewport_of(ruby: &Ruby, value: Value) -> Result<*mut c_void, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), VIEWPORT_TYPE.as_ptr()) };
    if raw.is_null() || objects(ruby)?.disposed(raw) {
        return Err(binding::fail(
            ruby,
            Failure::Rgss(binding::disposed_message("Viewport")),
        ));
    }
    Ok(raw)
}

fn is_disposed(ruby: &Ruby, value: Value) -> Result<bool, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), VIEWPORT_TYPE.as_ptr()) };
    if raw.is_null() {
        return Ok(true);
    }
    Ok(objects(ruby)?.disposed(raw))
}

fn check_disposed(ruby: &Ruby, value: Value) -> Result<(), Error> {
    viewport_of(ruby, value).map(|_| ())
}

// ==== the constructor and the class ====

/// The four fields of a host `Rect`, from the object's values (`Rect#x`,
/// `#y`, `#width`, `#height`).
fn rect_values(raw: *mut c_void) -> [i32; 4] {
    // SAFETY: the caller passes a live host `Rect` the Ruby layer checked.
    let Some(rect) = (unsafe { values::Handle::from_raw(ValueKind::Rect, raw) }) else {
        return [0; 4];
    };
    let values = values::get();
    [0, 1, 2, 3].map(|index| values.channel(rect, index) as i32)
}

/// `Viewport#initialize`: none (RGSS3), one `Rect`, or four ints. The
/// rectangle only sizes the viewport; the `rect` property is the object made
/// below, which the host points at from then on.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let viewports = objects(ruby)?;
    let rect = if argv.is_empty() && scene::rgss_version() >= 3 {
        None
    } else if argv.len() == 1 {
        let args = binding::scan(ruby, argv, "o")?;
        let value = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
        let object = Expected::Engine(ValueKind::Rect).checked_owned(ruby, value)?;
        Some(rect_values(object))
    } else {
        let args = binding::scan(ruby, argv, "iiii")?;
        Some([args.int(0), args.int(1), args.int(2), args.int(3)])
    };
    let viewport = viewports.create(scene::screen_scene(), rect);
    if viewport.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Viewport",
        ));
    }
    // SAFETY: the receiver is a `Viewport`'s typed-data object (its allocator
    // made it, or this method ran before); the record's ownership passes to it.
    unsafe { typed::adopt_type(this.as_raw(), VIEWPORT_TYPE.as_ptr(), viewport) };

    // The objects the viewport owns: its rectangle (the one it was made with),
    // colour and tone. The host's object points at them from here, and the
    // Ruby object owns them (`ViewportPrivate::initDynAttribs` made the same
    // three).
    let rect = viewports.rect(viewport);
    let wanted = [
        (
            "rect",
            ValueKind::Rect,
            reference::RECT,
            Some(rect.map(|value| value as f64)),
        ),
        ("color", ValueKind::Color, reference::COLOR, None),
        ("tone", ValueKind::Tone, reference::TONE, None),
    ];
    for (name, kind, which, initial) in wanted {
        let object = values::try_get()
            .and_then(|values| values.make(kind, initial))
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
        // The viewport names the object the Ruby object now owns; the receiver
        // was checked for frozen before either.
        viewports.set_reference(viewport, which, raw);
    }
    Ok(this)
}

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(this.as_raw(), VIEWPORT_TYPE.as_ptr()) };
    if !raw.is_null() {
        let viewports = objects(ruby)?;
        if !viewports.disposed(raw) {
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
    let viewport = viewport_of(ruby, this)?;
    Ok(objects(ruby)?.get(viewport, prop::Z) as i64)
}

/// `SceneElement#z=`: the coerced integer comes back (`rb_fix_new(z)`).
fn z_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    objects(ruby)?.set(viewport, prop::Z, f64::from(value));
    Ok(ruby.integer_from_i64(i64::from(value)).as_value())
}

/// `SceneElement#visible`.
fn visible(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let viewport = viewport_of(ruby, this)?;
    Ok(objects(ruby)?.get(viewport, prop::VISIBLE) != 0.0)
}

/// `SceneElement#visible=`: the coerced value comes back as true or false.
fn visible_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "b")?;
    let on = binding::bool_arg_of(&args, 0);
    objects(ruby)?.set(viewport, prop::VISIBLE, f64::from(u8::from(on)));
    Ok(if on {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

/// `Viewport#ox` / `#oy`: the origin of the scene record, which its members
/// are laid out by.
fn ox(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let viewport = viewport_of(ruby, this)?;
    Ok(objects(ruby)?.get(viewport, prop::OX) as i64)
}

fn ox_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    objects(ruby)?.set(viewport, prop::OX, f64::from(args.int(0)));
    Ok(argv[0])
}

fn oy(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let viewport = viewport_of(ruby, this)?;
    Ok(objects(ruby)?.get(viewport, prop::OY) as i64)
}

fn oy_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    objects(ruby)?.set(viewport, prop::OY, f64::from(args.int(0)));
    Ok(argv[0])
}

/// `Viewport#rect` / `#color` / `#tone`: `checkDisposed`, then the instance
/// variable (the same wrapped object).
fn rect(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "rect")
}

fn color(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "color")
}

fn tone(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "tone")
}

/// `Viewport#rect=` / `#color=` / `#tone=`: the argument's values are copied
/// into the viewport's own object (`rectAssign`, `colorAssign`, `toneAssign`),
/// and the argument comes back.
fn rect_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(ruby, this, argv, ValueKind::Rect, reference::RECT)
}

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
    let viewport = viewport_of(ruby, this)?;
    let value = Expected::Engine(kind).checked_owned(ruby, argv[0])?;
    objects(ruby)?.set_value(viewport, property, value);
    Ok(argv[0])
}

/// `Viewport#flash`: no argument raises, nil is the empty flash, a Color is the
/// flash colour (`Flashable::flash`).
fn flash(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "oi")?;
    let color = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let duration = args.int(1);
    let tint = if color.is_nil() {
        std::ptr::null_mut()
    } else {
        Expected::Engine(ValueKind::Color).checked_owned(ruby, color)?
    };
    objects(ruby)?.flash(viewport, tint, duration);
    Ok(ruby.qnil().as_value())
}

/// `Viewport#update`: the flash's counter.
fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let viewport = viewport_of(ruby, this)?;
    objects(ruby)?.update(viewport);
    Ok(ruby.qnil().as_value())
}

/// Defines the class, its typed data and its allocator: what
/// `viewportBindingInit` did in C++ (`rb_define_class`, then
/// `rb_define_alloc_func`).
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let klass: RClass = ruby.define_class("Viewport", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a
    // Viewport that holds no viewport yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_viewport)) };
    Ok(())
}

/// Defines `Viewport` and its methods, in the order the binding defined them.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    define_class(ruby)?;
    let klass: RClass = ruby.class_object().const_get("Viewport")?;

    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("flash", method!(flash, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("z", method!(z, -1))?;
    klass.define_method("z=", method!(z_set, -1))?;
    klass.define_method("visible", method!(visible, -1))?;
    klass.define_method("visible=", method!(visible_set, -1))?;

    klass.define_method("initialize", method!(initialize, -1))?;

    klass.define_method("rect", method!(rect, -1))?;
    klass.define_method("rect=", method!(rect_set, -1))?;
    klass.define_method("ox", method!(ox, -1))?;
    klass.define_method("ox=", method!(ox_set, -1))?;
    klass.define_method("oy", method!(oy, -1))?;
    klass.define_method("oy=", method!(oy_set, -1))?;
    klass.define_method("color", method!(color, -1))?;
    klass.define_method("color=", method!(color_set, -1))?;
    klass.define_method("tone", method!(tone, -1))?;
    klass.define_method("tone=", method!(tone_set, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn the_type_is_the_viewport_class() {
        let data = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Viewport");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Viewport holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host record is released");
        assert!(data.function.dsize.is_none());
        assert_ne!(
            data_type(),
            typed::data_type(ValueKind::Color).as_ptr(),
            "a Viewport is not a Color"
        );
    }

    #[test]
    fn the_payload_is_one_pointer() {
        assert_eq!(size_of::<*mut c_void>(), size_of::<usize>());
    }

    /// The Ruby property numbers and the host reference slots are two
    /// namespaces, as for the plane: the class parses the first and the host
    /// object names the second.
    #[test]
    fn the_properties_are_the_bindings_numbers() {
        assert_eq!(prop::OX, 2);
        assert_eq!(prop::OY, 3);
        assert_eq!(prop::Z, 4);
        assert_eq!(prop::VISIBLE, 5);
        assert_eq!(reference::COLOR, 3);
        assert_eq!(reference::TONE, 4);
        assert_eq!(reference::RECT, 5);
    }
}
