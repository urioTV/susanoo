//! `Sprite`: the class, its typed data and its methods — the second scene
//! element whose object is Rust's, after `Plane`.
//!
//! A Ruby `Sprite` holds the host's record in its typed data: the scene object
//! (`susanoo_scene::sprite`), the element record that puts it in a scene, the
//! disposable record `Graphics.reset` and a viewport's RGSS1 cascade reach, the
//! viewport links and the flash. Everything the sprite draws with — its bitmap,
//! pattern, source rectangle, colour and tone, the geometry its parent scene
//! gives it — is the host's, as it already was before this move. What is new is
//! that the *object* is not a C++ facade any more: there is no `Sprite` class in
//! `binding/scene-ruby.cpp`, no `Sprite` typed data there, no `Sprite` case in
//! the engine's switchboard. The engine reaches the object only where it draws
//! the frame it is in: the plan entry a hosted element's record produces
//! (`MKXPZ_SCENE_ENTRY_HOST`) is drawn, re-geometried or disposed through the
//! host's own calls — and, for the two sprites a movie plays with, through
//! `MkxpzHostScene::engineSprite`/`freeEngineSprite`.
//!
//! The host is `crates/susanoo-app`, which this crate cannot depend on, so the
//! calls are a trait here and an implementation there ([`SpriteObjects`],
//! installed once at start-up, the same shape as [`crate::plane::PlaneObjects`]).
//!
//! Behaviour kept from the C++ facade and the binding (each method names the
//! call it replaces): `initialize` takes an optional viewport, joins the
//! viewport's RGSS1 child list, registers the element in its scene, takes the
//! scene's geometry and makes the source rectangle, colour and tone the sprite
//! owns (`SpritePrivate::initDynAttribs`); every accessor checks disposal first
//! (a property setter checks its argument count first, as `rb_check_argc` did);
//! `z=` and `visible=` return the coerced value while the other setters return
//! their argument as given; `y=` also moves the element record's sprite y in
//! RGSS2 and later (the tie-break of equal z); `color=` and `tone=` copy into
//! the sprite's own objects, whose identity Ruby keeps, and `bitmap=` applies
//! the shared bitmap rule (the same bitmap is no change, a disposed or absent
//! one clears the sprite, and one it can draw takes its whole rectangle as the
//! source rectangle).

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

/// `MKXPZ_SCENE_REF_*`: the slots the host keeps the objects a sprite points at
/// in (`crates/susanoo-scene/src/refs.rs`). Not the Ruby property numbers the
/// binding used (`prop::*`): the host's object names its references by these.
pub mod reference {
    /// `Sprite#bitmap`, a `Bitmap *`.
    pub const BITMAP: i32 = 0;
    /// `Sprite#pattern`, a `Bitmap *`.
    pub const PATTERN: i32 = 1;
    /// `Sprite#src_rect`, a host `Rect`.
    pub const SRC_RECT: i32 = 2;
    /// `Sprite#color`, a host `Color`.
    pub const COLOR: i32 = 3;
    /// `Sprite#tone`, a host `Tone`.
    pub const TONE: i32 = 4;
}

/// What a Ruby `Sprite` asks of the host's object, without the host's crate in
/// the way.
///
/// Every pointer is a handle the host handed out (`create`) or an engine object
/// the caller already holds (a `Bitmap`, a `Color`, a `Viewport`'s record); none
/// of them is dereferenced by this crate.
pub trait SpriteObjects: Sync {
    /// `Sprite.new`: makes the sprite, registers its element in `scene` — the
    /// viewport's record, or the screen's — and joins that scene's RGSS1 child
    /// list when `join_child`. The answer is the host's handle.
    fn create(&self, scene: *mut c_void, join_child: bool) -> *mut c_void;
    /// Releases the record for good: the Ruby object holding it was collected
    /// (or `initialize` replaced it), after a disposal. A record released
    /// without one frees its object here.
    fn destroy(&self, sprite: *mut c_void);
    /// `disposed?`.
    fn disposed(&self, sprite: *const c_void) -> bool;
    /// One attribute. `z` and `visible` are the element record's
    /// (`susanoo_scene::element`); the rest are the sprite's own
    /// (`susanoo_scene::sprite::Prop`, numbered `MKXPZ_SPRITE_*`), and `y`
    /// also moves the element's sprite y.
    fn set(&self, sprite: *mut c_void, property: i32, value: f64);
    fn get(&self, sprite: *const c_void, property: i32) -> f64;
    /// `bitmap=`: the shared bitmap rule (the same bitmap is no change, a NULL
    /// or disposed one clears the element), followed by the source rectangle's
    /// copy of the bitmap's size.
    fn set_bitmap(&self, sprite: *mut c_void, bitmap: *mut c_void);
    /// The object a reference property names (`MKXPZ_SCENE_REF_*`), or NULL.
    fn reference(&self, sprite: *const c_void, which: i32) -> *mut c_void;
    /// Names a reference with no rule of its own: `pattern=`, and the objects
    /// `initialize` points the sprite at.
    fn set_reference(&self, sprite: *mut c_void, which: i32, value: *mut c_void);
    /// `src_rect=`, `color=` and `tone=`: copies the argument's values into the
    /// sprite's own object (their identity is what Ruby keeps, so the address
    /// the host reads stays the same).
    fn set_value(&self, sprite: *mut c_void, which: i32, value: *mut c_void);
    /// `viewport=`: moves the element into `scene` (the new viewport's record,
    /// or the screen's) and re-joins the RGSS1 child list when `join_child`.
    fn set_viewport(&self, sprite: *mut c_void, scene: *mut c_void, join_child: bool);
    /// `update`: the flash's counter and the sprite's own animation (the wave).
    fn update(&self, sprite: *mut c_void);
    /// `flash(color, duration)`: `color` is the host `Color` to fade, or NULL
    /// for the empty flash that hides the sprite.
    fn flash(&self, sprite: *mut c_void, color: *mut c_void, duration: i32);
    /// `width` and `height`: the source rectangle's size, as the C++
    /// `rectIntRect` read it.
    fn size(&self, sprite: *const c_void) -> [i32; 2];
}

static SPRITES: OnceLock<&'static dyn SpriteObjects> = OnceLock::new();

/// Installs the host's implementation. The first one installed is kept.
pub fn install(objects: &'static dyn SpriteObjects) {
    let _ = SPRITES.set(objects);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_objects() -> Option<&'static dyn SpriteObjects> {
    SPRITES.get().copied()
}

fn objects(ruby: &Ruby) -> Result<&'static dyn SpriteObjects, Error> {
    try_objects().ok_or_else(|| {
        Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host's sprites were not installed",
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
            eprintln!("susanoo: the {what} of a Sprite panicked");
            std::process::abort()
        }
    }
}

/// Releases a `Sprite`'s record (`RUBY_DATA_FUNC`): disposal first (the engine
/// takes its graphics lock for it, as `Disposable::dispose` did), then the
/// records themselves.
///
/// # Safety
/// `data` is a handle [`SpriteObjects::create`] made, released exactly once.
unsafe extern "C" fn free_sprite(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        if let Some(sprites) = try_objects() {
            // A sprite still alive when its Ruby object is collected is
            // disposed first, as `~Sprite` called `dispose()`: the engine's
            // call, so the lock is around what the host frees.
            if !sprites.disposed(data) && !scene::dispose_hosted_raw(data) {
                eprintln!("susanoo: a Sprite's disposal failed while it was collected");
                std::process::abort();
            }
            sprites.destroy(data);
        }
    });
}

/// The typed data of `Sprite`. Not one of the four value classes, so it is not
/// `crate::typed::data_type`'s: the free function is this module's.
static SPRITE_TYPE: typed::DataType = typed::DataType::new(b"Sprite\0", free_sprite);

/// The `rb_data_type_t` the class is made with (the allocator and `adopt`).
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    SPRITE_TYPE.as_ptr()
}

/// `Sprite.allocate`: a typed-data object that holds no sprite yet
/// (`classAllocate`), so the accessors raise `RGSSError: disposed sprite` until
/// `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Sprite` class.
unsafe extern "C" fn allocate_sprite(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // sprite yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), SPRITE_TYPE.as_ptr())
        }
    })
}

/// The sprite a Ruby value holds: `getPrivateData`, which raises
/// `RGSSError: disposed sprite` when it holds none (an `Object#allocate`d one,
/// or a disposed one).
fn sprite_of(ruby: &Ruby, value: Value) -> Result<*mut c_void, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), SPRITE_TYPE.as_ptr()) };
    if raw.is_null() || objects(ruby)?.disposed(raw) {
        return Err(binding::fail(
            ruby,
            Failure::Rgss(binding::disposed_message("Sprite")),
        ));
    }
    Ok(raw)
}

/// Whether the receiver holds a sprite that is not disposed (`disposed?`: a
/// missing object counts as disposed).
fn is_disposed(ruby: &Ruby, value: Value) -> Result<bool, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), SPRITE_TYPE.as_ptr()) };
    if raw.is_null() {
        return Ok(true);
    }
    Ok(objects(ruby)?.disposed(raw))
}

fn check_disposed(ruby: &Ruby, value: Value) -> Result<(), Error> {
    sprite_of(ruby, value).map(|_| ())
}

// ==== the constructor and the class ====

/// One of the three objects a sprite owns, wrapped for Ruby and named by the
/// host (`SpritePrivate::initDynAttribs` made the same three).
///
/// The host makes it (`values::make`), the new Ruby object takes it over
/// (`typed::wrap_property`, which the free function of the value classes
/// releases) and the sprite points at the address the Ruby object owns.
fn own_value(
    ruby: &Ruby,
    this: Value,
    sprite: *mut c_void,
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
    // The sprite names the object the Ruby object now owns; the receiver was
    // checked for frozen before either, so the variable write cannot fail and
    // leave the sprite pointing at a freed object.
    objects(ruby)?.set_reference(sprite, which, raw);
    Ok(())
}

/// `Sprite#initialize`: the optional viewport (`|o`, extra arguments ignored and
/// only the first counted), the element in its scene, the viewport's RGSS1
/// child list, and the source rectangle, colour and tone the sprite owns.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_frozen(this)?;
    let sprites = objects(ruby)?;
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
    let sprite = sprites.create(scene_record, join_child);
    if sprite.is_null() {
        return Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo-ruby: the host made no Sprite",
        ));
    }
    // SAFETY: the receiver is a `Sprite`'s typed-data object (its allocator
    // made it, or this method ran before); the record's ownership passes to it.
    unsafe { typed::adopt_type(this.as_raw(), SPRITE_TYPE.as_ptr(), sprite) };
    scene::ivar_set(this, "viewport", viewport)?;

    for (name, kind, which) in [
        ("src_rect", ValueKind::Rect, reference::SRC_RECT),
        ("color", ValueKind::Color, reference::COLOR),
        ("tone", ValueKind::Tone, reference::TONE),
    ] {
        own_value(ruby, this, sprite, name, kind, which)?;
    }
    Ok(this)
}

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(this.as_raw(), SPRITE_TYPE.as_ptr()) };
    if !raw.is_null() {
        let sprites = objects(ruby)?;
        if !sprites.disposed(raw) {
            scene::dispose_hosted(ruby, raw)?;
        }
    }
    Ok(ruby.qnil().as_value())
}

fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    is_disposed(ruby, this)
}

/// `flash(color, duration)`: no argument raises, nil is the empty flash, a
/// Color is the flash colour (`Flashable::flash`).
fn flash(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let sprite = sprite_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "oi")?;
    let color = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let duration = args.int(1);
    let tint = if color.is_nil() {
        std::ptr::null_mut()
    } else {
        Expected::Engine(ValueKind::Color).checked_owned(ruby, color)?
    };
    objects(ruby)?.flash(sprite, tint, duration);
    Ok(ruby.qnil().as_value())
}

/// `update`: the flash's counter, then the sprite's own animation
/// (`Sprite::update`).
fn update(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let sprite = sprite_of(ruby, this)?;
    objects(ruby)?.update(sprite);
    Ok(ruby.qnil().as_value())
}

// ==== the attributes ====

/// `SceneElement#z` (`DEF_ATTR_RD_SIMPLE` on the element record).
fn z(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let sprite = sprite_of(ruby, this)?;
    Ok(objects(ruby)?.get(sprite, prop::Z) as i64)
}

/// `SceneElement#z=`: the coerced integer comes back (`rb_fix_new(z)`).
fn z_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let sprite = sprite_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    objects(ruby)?.set(sprite, prop::Z, f64::from(value));
    Ok(ruby.integer_from_i64(i64::from(value)).as_value())
}

/// `SceneElement#visible`.
fn visible(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    let sprite = sprite_of(ruby, this)?;
    Ok(objects(ruby)?.get(sprite, prop::VISIBLE) != 0.0)
}

/// `SceneElement#visible=`: the coerced value comes back as true or false.
fn visible_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let sprite = sprite_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "b")?;
    let on = binding::bool_arg_of(&args, 0);
    objects(ruby)?.set(sprite, prop::VISIBLE, f64::from(u8::from(on)));
    Ok(if on {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    })
}

/// `Sprite#viewport`: the instance variable, after the disposal check.
fn viewport(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "viewport")
}

/// `Sprite#viewport=`: nil or a `Viewport` (`rb_get_args "o"`).
fn viewport_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let sprite = sprite_of(ruby, this)?;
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
    objects(ruby)?.set_viewport(sprite, scene_record, join_child);
    scene::ivar_set(this, "viewport", argument)?;
    Ok(argument)
}

/// `Sprite#width` and `#height`.
fn width(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let sprite = sprite_of(ruby, this)?;
    Ok(i64::from(objects(ruby)?.size(sprite)[0]))
}

fn height(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let sprite = sprite_of(ruby, this)?;
    Ok(i64::from(objects(ruby)?.size(sprite)[1]))
}

/// `Sprite#bitmap`: the instance variable (the same Ruby object).
fn bitmap(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "bitmap")
}

/// `Sprite#bitmap=`: one argument, nil or a `Bitmap`, and the host's rule for a
/// bitmap it cannot draw — which also copies the bitmap's rectangle into the
/// sprite's own `src_rect`.
fn bitmap_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let sprite = sprite_of(ruby, this)?;
    let argument = argv[0];
    let bitmap = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        Expected::Scene(scene::Kind::Bitmap).checked(ruby, argument)?
    };
    scene::check_frozen(this)?;
    objects(ruby)?.set_bitmap(sprite, bitmap);
    scene::ivar_set(this, "bitmap", argument)?;
    Ok(argument)
}

/// `Sprite#pattern`: the instance variable.
fn pattern(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    scene::get_object_ivar(this, "pattern")
}

/// `Sprite#pattern=`: nil or a `Bitmap`, named as the pattern with no rule of
/// its own (`Sprite::setPattern`: a disposed pattern stays named).
fn pattern_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let sprite = sprite_of(ruby, this)?;
    let argument = argv[0];
    let bitmap = if argument.is_nil() {
        std::ptr::null_mut()
    } else {
        Expected::Scene(scene::Kind::Bitmap).checked(ruby, argument)?
    };
    scene::check_frozen(this)?;
    objects(ruby)?.set_reference(sprite, reference::PATTERN, bitmap);
    scene::ivar_set(this, "pattern", argument)?;
    Ok(argument)
}

/// `Sprite#src_rect`, `#color` and `#tone`: `checkDisposed`, then the instance
/// variable.
fn src_rect(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "src_rect")
}

fn color(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "color")
}

fn tone(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    check_disposed(ruby, this)?;
    scene::ivar_get(this, "tone")
}

/// `Sprite#src_rect=` / `#color=` / `#tone=`: the argument's values are copied
/// into the sprite's own object (`rectAssign`/`colorAssign`/`toneAssign`), and
/// the argument comes back.
fn src_rect_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    value_set(ruby, this, argv, ValueKind::Rect, reference::SRC_RECT)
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
    let sprite = sprite_of(ruby, this)?;
    let value = Expected::Engine(kind).checked_owned(ruby, argv[0])?;
    objects(ruby)?.set_value(sprite, property, value);
    Ok(argv[0])
}

/// `Sprite#y`: the attribute, as `SceneElement` never had it.
fn y(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let sprite = sprite_of(ruby, this)?;
    Ok(objects(ruby)?.get(sprite, prop::Y) as i64)
}

/// `Sprite#y=`: the attribute is the sprite's, and the element record keeps the
/// y RGSS2 and later order sprites of equal z by (`setSpriteY`, worked out from
/// `MKXPZ_SPRITE_SORT_Y` by the host).
fn y_set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scene::check_argc(ruby, argv, 1)?;
    let sprite = sprite_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    objects(ruby)?.set(sprite, prop::Y, f64::from(args.int(0)));
    Ok(argv[0])
}

/// One integer attribute: `rb_check_argc(1)`, disposal, the coercion, the
/// host's setter, and the argument back.
macro_rules! int_property {
    ($get:ident, $set:ident, $property:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
            let sprite = sprite_of(ruby, this)?;
            Ok(objects(ruby)?.get(sprite, $property) as i64)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let sprite = sprite_of(ruby, this)?;
            let args = binding::scan(ruby, argv, "i")?;
            objects(ruby)?.set(sprite, $property, f64::from(args.int(0)));
            Ok(argv[0])
        }
    };
}

/// One float attribute, `DEF_GFX_PROP`'s `f`.
macro_rules! float_property {
    ($get:ident, $set:ident, $property:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<f64, Error> {
            let sprite = sprite_of(ruby, this)?;
            Ok(objects(ruby)?.get(sprite, $property))
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let sprite = sprite_of(ruby, this)?;
            let args = binding::scan(ruby, argv, "f")?;
            objects(ruby)?.set(sprite, $property, args.float(0));
            Ok(argv[0])
        }
    };
}

/// One boolean attribute, `DEF_GFX_PROP`'s `b`: the coerced value comes back.
macro_rules! bool_property {
    ($get:ident, $set:ident, $property:expr) => {
        fn $get(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
            let sprite = sprite_of(ruby, this)?;
            Ok(objects(ruby)?.get(sprite, $property) != 0.0)
        }
        fn $set(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
            scene::check_argc(ruby, argv, 1)?;
            let sprite = sprite_of(ruby, this)?;
            let args = binding::scan(ruby, argv, "b")?;
            let on = binding::bool_arg_of(&args, 0);
            objects(ruby)?.set(sprite, $property, f64::from(u8::from(on)));
            Ok(argv[0])
        }
    };
}

int_property!(x, x_set, prop::X);
int_property!(ox, ox_set, prop::OX);
int_property!(oy, oy_set, prop::OY);
int_property!(bush_depth, bush_depth_set, prop::BUSH_DEPTH);
int_property!(bush_opacity, bush_opacity_set, prop::BUSH_OPACITY);
int_property!(opacity, opacity_set, prop::OPACITY);
int_property!(blend_type, blend_type_set, prop::BLEND_TYPE);
int_property!(
    pattern_blend_type,
    pattern_blend_type_set,
    prop::PATTERN_BLEND_TYPE
);
int_property!(pattern_opacity, pattern_opacity_set, prop::PATTERN_OPACITY);
int_property!(
    pattern_scroll_x,
    pattern_scroll_x_set,
    prop::PATTERN_SCROLL_X
);
int_property!(
    pattern_scroll_y,
    pattern_scroll_y_set,
    prop::PATTERN_SCROLL_Y
);
int_property!(wave_amp, wave_amp_set, prop::WAVE_AMP);
int_property!(wave_length, wave_length_set, prop::WAVE_LENGTH);
int_property!(wave_speed, wave_speed_set, prop::WAVE_SPEED);

float_property!(zoom_x, zoom_x_set, prop::ZOOM_X);
float_property!(zoom_y, zoom_y_set, prop::ZOOM_Y);
float_property!(angle, angle_set, prop::ANGLE);
float_property!(pattern_zoom_x, pattern_zoom_x_set, prop::PATTERN_ZOOM_X);
float_property!(pattern_zoom_y, pattern_zoom_y_set, prop::PATTERN_ZOOM_Y);
float_property!(wave_phase, wave_phase_set, prop::WAVE_PHASE);

bool_property!(mirror, mirror_set, prop::MIRROR);
bool_property!(pattern_tile, pattern_tile_set, prop::PATTERN_TILE);
bool_property!(invert, invert_set, prop::INVERT);

/// Defines the class, its typed data and its allocator: what `spriteBindingInit`
/// did in C++ (`rb_define_class`, then `rb_define_alloc_func`).
///
/// The engine no longer defines `Sprite` itself: `scene::define` calls this
/// where the C++ bootstrap called `spriteBindingInit`, so the class exists
/// before a script can name it.
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let klass: RClass = ruby.define_class("Sprite", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Sprite
    // that holds no sprite yet.
    unsafe { rb_sys::rb_define_alloc_func(klass.as_raw(), Some(allocate_sprite)) };
    Ok(())
}

/// Defines `Sprite` and its methods, in the order the C++ binding defined them.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    define_class(ruby)?;
    let klass: RClass = ruby.class_object().const_get("Sprite")?;

    // disposableBindingInit, flashableBindingInit, viewportElementBindingInit
    klass.define_method("dispose", method!(dispose, -1))?;
    klass.define_method("disposed?", method!(disposed, -1))?;
    klass.define_method("flash", method!(flash, -1))?;
    klass.define_method("update", method!(update, -1))?;
    klass.define_method("z", method!(z, -1))?;
    klass.define_method("z=", method!(z_set, -1))?;
    klass.define_method("visible", method!(visible, -1))?;
    klass.define_method("visible=", method!(visible_set, -1))?;
    klass.define_method("viewport", method!(viewport, -1))?;
    klass.define_method("viewport=", method!(viewport_set, -1))?;

    klass.define_method("initialize", method!(initialize, -1))?;

    klass.define_method("bitmap", method!(bitmap, -1))?;
    klass.define_method("bitmap=", method!(bitmap_set, -1))?;
    klass.define_method("src_rect", method!(src_rect, -1))?;
    klass.define_method("src_rect=", method!(src_rect_set, -1))?;
    klass.define_method("x", method!(x, -1))?;
    klass.define_method("x=", method!(x_set, -1))?;
    klass.define_method("y", method!(y, -1))?;
    klass.define_method("y=", method!(y_set, -1))?;
    klass.define_method("ox", method!(ox, -1))?;
    klass.define_method("ox=", method!(ox_set, -1))?;
    klass.define_method("oy", method!(oy, -1))?;
    klass.define_method("oy=", method!(oy_set, -1))?;
    klass.define_method("zoom_x", method!(zoom_x, -1))?;
    klass.define_method("zoom_x=", method!(zoom_x_set, -1))?;
    klass.define_method("zoom_y", method!(zoom_y, -1))?;
    klass.define_method("zoom_y=", method!(zoom_y_set, -1))?;
    klass.define_method("angle", method!(angle, -1))?;
    klass.define_method("angle=", method!(angle_set, -1))?;
    klass.define_method("mirror", method!(mirror, -1))?;
    klass.define_method("mirror=", method!(mirror_set, -1))?;
    klass.define_method("bush_depth", method!(bush_depth, -1))?;
    klass.define_method("bush_depth=", method!(bush_depth_set, -1))?;
    klass.define_method("opacity", method!(opacity, -1))?;
    klass.define_method("opacity=", method!(opacity_set, -1))?;
    klass.define_method("blend_type", method!(blend_type, -1))?;
    klass.define_method("blend_type=", method!(blend_type_set, -1))?;
    klass.define_method("color", method!(color, -1))?;
    klass.define_method("color=", method!(color_set, -1))?;
    klass.define_method("tone", method!(tone, -1))?;
    klass.define_method("tone=", method!(tone_set, -1))?;

    klass.define_method("width", method!(width, -1))?;
    klass.define_method("height", method!(height, -1))?;

    klass.define_method("bush_opacity", method!(bush_opacity, -1))?;
    klass.define_method("bush_opacity=", method!(bush_opacity_set, -1))?;
    klass.define_method("pattern", method!(pattern, -1))?;
    klass.define_method("pattern=", method!(pattern_set, -1))?;
    klass.define_method("pattern_blend_type", method!(pattern_blend_type, -1))?;
    klass.define_method("pattern_blend_type=", method!(pattern_blend_type_set, -1))?;
    klass.define_method("pattern_tile", method!(pattern_tile, -1))?;
    klass.define_method("pattern_tile=", method!(pattern_tile_set, -1))?;
    klass.define_method("pattern_opacity", method!(pattern_opacity, -1))?;
    klass.define_method("pattern_opacity=", method!(pattern_opacity_set, -1))?;
    klass.define_method("pattern_scroll_x", method!(pattern_scroll_x, -1))?;
    klass.define_method("pattern_scroll_x=", method!(pattern_scroll_x_set, -1))?;
    klass.define_method("pattern_scroll_y", method!(pattern_scroll_y, -1))?;
    klass.define_method("pattern_scroll_y=", method!(pattern_scroll_y_set, -1))?;
    klass.define_method("pattern_zoom_x", method!(pattern_zoom_x, -1))?;
    klass.define_method("pattern_zoom_x=", method!(pattern_zoom_x_set, -1))?;
    klass.define_method("pattern_zoom_y", method!(pattern_zoom_y, -1))?;
    klass.define_method("pattern_zoom_y=", method!(pattern_zoom_y_set, -1))?;
    klass.define_method("invert", method!(invert, -1))?;
    klass.define_method("invert=", method!(invert_set, -1))?;

    klass.define_method("wave_amp", method!(wave_amp, -1))?;
    klass.define_method("wave_amp=", method!(wave_amp_set, -1))?;
    klass.define_method("wave_length", method!(wave_length, -1))?;
    klass.define_method("wave_length=", method!(wave_length_set, -1))?;
    klass.define_method("wave_speed", method!(wave_speed, -1))?;
    klass.define_method("wave_speed=", method!(wave_speed_set, -1))?;
    klass.define_method("wave_phase", method!(wave_phase, -1))?;
    klass.define_method("wave_phase=", method!(wave_phase_set, -1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn the_type_is_the_sprite_class() {
        let data = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Sprite");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Sprite holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host record is released");
        assert!(data.function.dsize.is_none());
        assert_ne!(
            data_type(),
            typed::data_type(ValueKind::Color).as_ptr(),
            "a Sprite is not a Color"
        );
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

    /// `z` and `visible` belong to the element record; the rest are the
    /// sprite's own, numbered `MKXPZ_SPRITE_*` in the host's object, which is a
    /// different namespace from the Ruby prop ids the binding used and from the
    /// references (`MKXPZ_SCENE_REF_*`).
    #[test]
    fn the_properties_are_the_bindings_numbers() {
        assert_eq!(prop::X, 0);
        assert_eq!(prop::Y, 1);
        assert_eq!(prop::OX, 2);
        assert_eq!(prop::OY, 3);
        assert_eq!(prop::Z, 4);
        assert_eq!(prop::VISIBLE, 5);
        assert_eq!(prop::ZOOM_X, 6);
        assert_eq!(prop::ZOOM_Y, 7);
        assert_eq!(prop::ANGLE, 8);
        assert_eq!(prop::MIRROR, 9);
        assert_eq!(prop::BUSH_DEPTH, 10);
        assert_eq!(prop::BUSH_OPACITY, 11);
        assert_eq!(prop::OPACITY, 12);
        assert_eq!(prop::BLEND_TYPE, 13);
        assert_eq!(prop::INVERT, 14);
        assert_eq!(prop::WAVE_AMP, 15);
        assert_eq!(prop::WAVE_PHASE, 18);
        assert_eq!(prop::PATTERN_ZOOM_X, 24);
        assert_eq!(prop::PATTERN_ZOOM_Y, 25);
        assert_eq!(prop::SRC_RECT, 36);
        assert_eq!(prop::COLOR, 37);
        assert_eq!(prop::TONE, 38);
        // The host object's references are a third namespace.
        assert_eq!(reference::BITMAP, 0);
        assert_eq!(reference::PATTERN, 1);
        assert_eq!(reference::SRC_RECT, 2);
        assert_eq!(reference::COLOR, 3);
        assert_eq!(reference::TONE, 4);
    }
}
