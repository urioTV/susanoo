//! The scene kinds, the properties they define and the few engine calls the
//! scene classes still share ([`SceneRuby`], installed by the host crate from
//! `crates/susanoo-app/src/scene_host.rs`'s `HOST_SCENES`: there is no C table
//! any more).
//!
//! Every scene class is Rust's now: `Sprite`, `Plane`, `Viewport`, both
//! `Window`s and both `Tilemap`s hold the host's records and reach them through
//! their own traits ([`crate::sprite::SpriteObjects`],
//! [`crate::plane::PlaneObjects`], [`crate::viewport::ViewportObjects`],
//! [`crate::window::WindowObjects`], [`crate::tilemap::TilemapObjects`]). What is
//! left here is what they have in common and what the engine owns:
//!
//! - [`Kind`] and `prop`, the numbers the classes' methods and the plan speak;
//! - [`Expected`], the argument rule of an object property (`bitmap=`,
//!   `tileset=`, `viewport=` and the tables), checked against the class's own
//!   typed data;
//! - the instance-variable, argument and frozen-receiver helpers every class
//!   uses (`rb_iv_get`/`rb_iv_set`, `rb_check_argc`, `rb_check_frozen`);
//! - the screen's scene record and a viewport's, and a hosted element's
//!   disposal with the engine's graphics lock held
//!   ([`dispose_hosted`]/[`dispose_hosted_raw`]), which is all the classes ask
//!   the engine's table for.
//!
//! Behaviour kept from the C++: the property getters raise
//! `RGSSError: disposed <name>` for an object that holds nothing; a property
//! setter checks exactly one argument first (`rb_check_argc`, whose message is
//! `wrong number of arguments (N for 1)`), then disposal, then the coercion, and
//! returns the argument as given; the object properties are the instance
//! variable, so the same Ruby object comes back; nil clears the element.

// The functions below take the engine's objects as raw pointers. Every such
// pointer is one a class's host record handed out or one the engine's own table
// returns, and the callers document what it may be; a caller cannot make one any
// other way, so they stay safe functions.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{CString, c_int, c_void};
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, RClass, Ruby, Value, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Failure};
use crate::engine::{self, Kind as ValueKind};
use crate::engine_module::{self, RubyFailure};
use crate::typed;

/// A scene element, or one of the objects it holds, as the plan and the classes
/// know it (`MKXPZ_RUBY_SCENE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sprite,
    Plane,
    Viewport,
    Window,
    WindowVx,
    Tilemap,
    TilemapVx,
    Autotiles,
    BitmapArray,
    Bitmap,
}

impl Kind {
    /// The `MKXPZ_RUBY_SCENE_*` number.
    pub fn abi(self) -> c_int {
        match self {
            Kind::Sprite => 0,
            Kind::Plane => 1,
            Kind::Viewport => 2,
            Kind::Window => 3,
            Kind::WindowVx => 4,
            Kind::Tilemap => 5,
            Kind::TilemapVx => 6,
            Kind::Autotiles => 7,
            Kind::BitmapArray => 8,
            Kind::Bitmap => 9,
        }
    }

    /// The name a `disposed` message and a conversion error use. The RGSS3
    /// Window and Tilemap keep the names their C++ wrappers had.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Sprite => "Sprite",
            Kind::Plane => "Plane",
            Kind::Viewport => "Viewport",
            Kind::Window | Kind::WindowVx => "Window",
            Kind::Tilemap | Kind::TilemapVx => "Tilemap",
            Kind::Autotiles => "TilemapAutotiles",
            Kind::BitmapArray => "BitmapArray",
            Kind::Bitmap => "Bitmap",
        }
    }

    /// The class a fresh object of the kind is allocated from.
    pub fn class_name(self) -> &'static str {
        match self {
            Kind::WindowVx => "Window",
            Kind::TilemapVx => "Tilemap",
            other => other.name(),
        }
    }

    /// The typed data a value of the kind carries, for the kinds a property
    /// argument can be (`bitmap=`, `viewport=`). The classes' own types are
    /// their modules' (`crate::viewport::data_type`,
    /// `crate::bitmap::data_type`); a kind no property takes answers `None`.
    fn data_type(self) -> Option<*const rb_sys::rb_data_type_t> {
        match self {
            Kind::Bitmap => Some(crate::bitmap::data_type()),
            Kind::Viewport => Some(crate::viewport::data_type()),
            _ => None,
        }
    }
}

/// What a property of a kind is, so a class module can say it once.
/// The numbers are `MKXPZ_RUBY_SCENE_PROP_*`.
pub mod prop {
    use std::ffi::c_int;

    pub const X: c_int = 0;
    pub const Y: c_int = 1;
    pub const OX: c_int = 2;
    pub const OY: c_int = 3;
    pub const Z: c_int = 4;
    pub const VISIBLE: c_int = 5;
    pub const ZOOM_X: c_int = 6;
    pub const ZOOM_Y: c_int = 7;
    pub const ANGLE: c_int = 8;
    pub const MIRROR: c_int = 9;
    pub const BUSH_DEPTH: c_int = 10;
    pub const BUSH_OPACITY: c_int = 11;
    pub const OPACITY: c_int = 12;
    pub const BLEND_TYPE: c_int = 13;
    pub const INVERT: c_int = 14;
    pub const WAVE_AMP: c_int = 15;
    pub const WAVE_LENGTH: c_int = 16;
    pub const WAVE_SPEED: c_int = 17;
    pub const WAVE_PHASE: c_int = 18;
    pub const PATTERN_BLEND_TYPE: c_int = 19;
    pub const PATTERN_TILE: c_int = 20;
    pub const PATTERN_OPACITY: c_int = 21;
    pub const PATTERN_SCROLL_X: c_int = 22;
    pub const PATTERN_SCROLL_Y: c_int = 23;
    pub const PATTERN_ZOOM_X: c_int = 24;
    pub const PATTERN_ZOOM_Y: c_int = 25;
    pub const BITMAP: c_int = 26;
    pub const PATTERN: c_int = 27;
    pub const VIEWPORT: c_int = 28;
    pub const WINDOWSKIN: c_int = 29;
    pub const CONTENTS: c_int = 30;
    pub const TILESET: c_int = 31;
    pub const MAP_DATA: c_int = 32;
    pub const FLASH_DATA: c_int = 33;
    pub const PRIORITIES: c_int = 34;
    pub const FLAGS: c_int = 35;
    pub const SRC_RECT: c_int = 36;
    pub const COLOR: c_int = 37;
    pub const TONE: c_int = 38;
    pub const RECT: c_int = 39;
    pub const CURSOR_RECT: c_int = 40;
    pub const AUTOTILES: c_int = 41;
    pub const BITMAP_ARRAY: c_int = 42;
    pub const STRETCH: c_int = 43;
    pub const ACTIVE: c_int = 44;
    pub const PAUSE: c_int = 45;
    pub const BACK_OPACITY: c_int = 46;
    pub const CONTENTS_OPACITY: c_int = 47;
    pub const PADDING: c_int = 48;
    pub const PADDING_BOTTOM: c_int = 49;
    pub const OPENNESS: c_int = 50;
    pub const ARROWS_VISIBLE: c_int = 51;
    pub const WIDTH: c_int = 52;
    pub const HEIGHT: c_int = 53;
}

/// The host's table (`crates/susanoo-app/src/scene_host.rs`'s `HOST_SCENES`):
/// the three calls the scene classes still make on the engine. It was a C
/// table (`susanoo-host-ruby-scene.h`) until `display/graphics.cpp` went.
#[repr(C)]
pub struct SceneRuby {
    /// The screen's `Scene` record (`SharedState::screen()`): where an element
    /// with no viewport registers.
    pub screen_scene: unsafe extern "C" fn() -> *mut c_void,
    /// The `Scene` record a viewport owns (its children register in it, and
    /// its rectangle is their clip), for an element that joins it. NULL for a
    /// NULL viewport.
    pub viewport_scene: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    /// Disposes a hosted element with the engine's graphics lock held, as
    /// `Disposable::dispose` held it for a C++ facade, and with an RGSS1
    /// viewport's cascade. Answers 0 when it was disposed; the host's refusal
    /// (which nothing produces any more) would fill `failure` for Rust to raise,
    /// so no exception unwinds through a Rust frame.
    pub dispose_hosted: unsafe extern "C" fn(*mut c_void, *mut RubyFailure) -> c_int,
}

static SCENE: OnceLock<&'static SceneRuby> = OnceLock::new();

/// Installs the engine's table. The first table installed is kept.
pub fn install(scene: *const SceneRuby) {
    if scene.is_null() {
        return;
    }
    // SAFETY: the engine's table is static, valid while the engine is loaded.
    let _ = SCENE.set(unsafe { &*scene });
}

/// Whether the engine's scene table is installed. Without it (a host that does
/// not run the elements' engine) the classes are left alone.
pub fn installed() -> bool {
    SCENE.get().is_some()
}

fn table() -> &'static SceneRuby {
    SCENE
        .get()
        .copied()
        .expect("susanoo-ruby: the engine's scene table is not installed")
}

// --- the object behind a Ruby value ------------------------------------------

/// Whether `value` is an instance of the kind's class (a subclass included).
pub fn is_kind(value: Value, kind: Kind) -> bool {
    match kind.data_type() {
        // SAFETY: the type is the class's own static.
        Some(data_type) => unsafe { typed::is_type(value.as_raw(), data_type) },
        None => false,
    }
}

/// The object `value` holds, or NULL when it is not of the kind's class or
/// holds nothing (`RTYPEDDATA_DATA`).
pub fn data_of(value: Value, kind: Kind) -> *mut c_void {
    match kind.data_type() {
        // SAFETY: the type is the class's own static.
        Some(data_type) => unsafe { typed::data_of_type(value.as_raw(), data_type) },
        None => std::ptr::null_mut(),
    }
}

/// `getPrivateDataCheck`: a type check, then the object. A value that holds
/// nothing gives NULL, as the C++ did (there the null pointer was cleared by
/// the setter).
pub fn checked(ruby: &Ruby, value: Value, kind: Kind) -> Result<*mut c_void, Error> {
    if !is_kind(value, kind) {
        return Err(wrong_class(ruby, value, kind.name()));
    }
    Ok(data_of(value, kind))
}

fn wrong_class(ruby: &Ruby, value: Value, name: &str) -> Error {
    Error::new(
        ruby.exception_type_error(),
        format!("Can't convert {} into {name}", binding::class_name(value)),
    )
}

fn fail_disposed(ruby: &Ruby, kind: Kind) -> Error {
    binding::fail(ruby, Failure::Rgss(binding::disposed_message(kind.name())))
}

/// What an object property's argument must be: one of the scene elements (a
/// `Bitmap`, a `Viewport`) or one of wave 1's value classes (`Rect`, `Color`,
/// `Tone`, `Table`).
#[derive(Clone, Copy)]
pub enum Expected {
    Scene(Kind),
    Engine(ValueKind),
}

impl Expected {
    pub fn name(self) -> &'static str {
        match self {
            Expected::Scene(kind) => kind.name(),
            Expected::Engine(kind) => kind.name(),
        }
    }

    /// `getPrivateDataCheck`: the object, possibly NULL.
    pub fn checked(self, ruby: &Ruby, value: Value) -> Result<*mut c_void, Error> {
        match self {
            Expected::Scene(kind) => checked(ruby, value, kind),
            Expected::Engine(kind) => {
                if !binding::is_kind(value, kind) {
                    return Err(wrong_class(ruby, value, kind.name()));
                }
                Ok(binding::object_or_none(value, kind))
            }
        }
    }

    /// `getPrivateDataCheck` followed by the C++'s `*prop`: a value that holds
    /// nothing raises `disposed <name>` here instead of dereferencing NULL.
    pub fn checked_owned(self, ruby: &Ruby, value: Value) -> Result<*mut c_void, Error> {
        let ptr = self.checked(ruby, value)?;
        if ptr.is_null() {
            return Err(binding::fail(
                ruby,
                Failure::Rgss(binding::disposed_message(self.name())),
            ));
        }
        Ok(ptr)
    }
}

/// `checkDisposed` for a class whose record the caller already has: the
/// `RGSSError: disposed <name>` an accessor raises on a disposed element.
pub fn check_disposed(ruby: &Ruby, disposed: bool, kind: Kind) -> Result<(), Error> {
    if disposed {
        Err(fail_disposed(ruby, kind))
    } else {
        Ok(())
    }
}

// --- the engine's calls ------------------------------------------------------

/// `dispose`: nothing for an object that holds nothing, as the C++ did.
pub fn dispose_hosted(ruby: &Ruby, object: *mut c_void) -> Result<(), Error> {
    let mut failure = RubyFailure {
        class_index: engine_module::NO_FAILURE,
        message: std::ptr::null_mut(),
    };
    // SAFETY: the handle is a live hosted record or NULL (the engine ignores
    // NULL), and `failure` is a writable struct for the call.
    let status = unsafe { (table().dispose_hosted)(object, &mut failure) };
    if status == 0 {
        return Ok(());
    }
    engine_module::failure_error(ruby, failure)
}

/// [`dispose_hosted`] for the free function, which runs from the GC and cannot
/// raise: an engine refusal is reported as `false`, and the caller terminates as
/// a throwing C++ destructor would have.
pub fn dispose_hosted_raw(object: *mut c_void) -> bool {
    // SAFETY: as [`dispose_hosted`]; a NULL failure only reports the refusal.
    unsafe { (table().dispose_hosted)(object, std::ptr::null_mut()) == 0 }
}

/// The RGSS version the game runs (1, 2 or 3), which decides which classes
/// exist and what the constructors take.
pub fn rgss_version() -> i32 {
    unsafe { (engine::get().rgss_version)() }
}

/// The screen's `Scene` record: where an element with no viewport registers
/// (`ViewportElement`'s `*shState->screen()`).
pub fn screen_scene() -> *mut c_void {
    unsafe { (table().screen_scene)() }
}

/// The `Scene` record of the viewport `viewport` (`Scene::record`), or NULL for
/// a NULL viewport. A Rust element registers in it exactly where the C++
/// `SceneElement(viewport ? *viewport : *shState->screen())` did.
pub fn viewport_scene(viewport: *const c_void) -> *mut c_void {
    unsafe { (table().viewport_scene)(viewport) }
}

// --- arguments and variables --------------------------------------------------

/// `rb_check_argc`: exactly `expected` arguments, else
/// `ArgumentError: wrong number of arguments (given N for expected)`.
pub fn check_argc(ruby: &Ruby, argv: &[Value], expected: usize) -> Result<(), Error> {
    if argv.len() == expected {
        Ok(())
    } else {
        Err(Error::new(
            ruby.exception_arg_error(),
            format!("wrong number of arguments ({} for {expected})", argv.len()),
        ))
    }
}

/// The optional viewport argument of `viewportElementInitialize` (`|o`): the
/// argument as it was given (nil when it was not) and the object, or NULL. The
/// C++ set the instance variable to the argument even when it was nil. Extra
/// arguments are ignored, as the measured C++ build did.
pub fn viewport_argument(ruby: &Ruby, argv: &[Value]) -> Result<(Value, *mut c_void), Error> {
    let args = binding::scan(ruby, argv, "|o")?;
    let value = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let pointer = if value.is_nil() {
        std::ptr::null_mut()
    } else {
        checked(ruby, value, Kind::Viewport)?
    };
    Ok((value, pointer))
}

/// `rb_iv_get` / `rb_iv_set`: the names are the C++ binding's, without the
/// `@` (a game sees the same variables it saw before).
pub fn ivar_get(this: Value, name: &str) -> Result<Value, Error> {
    let id = ivar_id(name);
    binding::protect_raw(|| unsafe { rb_sys::rb_ivar_get(this.as_raw(), id) })
}

pub fn ivar_set(this: Value, name: &str, value: Value) -> Result<(), Error> {
    let id = ivar_id(name);
    binding::protect_raw(|| unsafe { rb_sys::rb_ivar_set(this.as_raw(), id, value.as_raw()) })
        .map(|_| ())
}

/// `DEF_GFX_PROP_OBJ_REF`'s getter: the instance variable, so the same Ruby
/// object comes back. No disposal check, as the C++ had none.
pub fn get_object_ivar(this: Value, name: &str) -> Result<Value, Error> {
    ivar_get(this, name)
}

/// `rb_check_frozen`: the `FrozenError` a write to the receiver would raise.
///
/// The scene setters change the host's record first and the instance variable
/// second (a failing host call then leaves both untouched). That order is only
/// safe when the instance-variable write cannot fail for a frozen receiver:
/// otherwise the record keeps a pointer whose only owner was the argument
/// (`viewport=`), or a property wrapper nobody holds frees the element's own
/// object (`wrap_property` during `initialize`). Checked before either, the
/// frozen receiver still gets the same error `rb_ivar_set` would have raised.
pub fn check_frozen(this: Value) -> Result<(), Error> {
    binding::protect_raw(|| {
        // SAFETY: a live Ruby value; `rb_check_frozen` only raises.
        unsafe { rb_sys::rb_check_frozen(this.as_raw()) };
        rb_sys::ruby_special_consts::RUBY_Qnil as VALUE
    })
    .map(|_| ())
}

fn ivar_id(name: &str) -> rb_sys::ID {
    let name = CString::new(name).expect("an instance variable name");
    unsafe { rb_sys::rb_intern(name.as_ptr()) }
}

/// The top-level class `name` (`rb_const_get(rb_cObject, ...)`).
pub fn top_class(ruby: &Ruby, name: &str) -> Result<RClass, Error> {
    ruby.class_object().const_get(name)
}

/// Defines the scene classes, in the order the engine defined them: Sprite,
/// Viewport and Plane always; then the RGSS1 Window and Tilemap, or the RGSS2/3
/// ones. Without the engine's table (a host that runs no elements) the classes
/// are left as they are.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    if !installed() {
        return Ok(());
    }
    crate::sprite::define(ruby)?;
    crate::viewport::define(ruby)?;
    crate::plane::define(ruby)?;
    if rgss_version() == 1 {
        crate::window::define(ruby)?;
        crate::tilemap::define(ruby)?;
    } else {
        crate::window_vx::define(ruby)?;
        crate::tilemap_vx::define(ruby)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_the_headers_numbers() {
        assert_eq!(Kind::Sprite.abi(), 0);
        assert_eq!(Kind::BitmapArray.abi(), 8);
        assert_eq!(Kind::Bitmap.abi(), 9);
        assert_eq!(Kind::Window.abi(), 3);
        assert_eq!(Kind::WindowVx.abi(), 4);
        assert_eq!(Kind::WindowVx.name(), "Window");
        assert_eq!(Kind::TilemapVx.name(), "Tilemap");
        assert_eq!(Kind::Autotiles.name(), "TilemapAutotiles");
    }

    #[test]
    fn properties_are_the_headers_numbers() {
        assert_eq!(prop::X, 0);
        assert_eq!(prop::BITMAP, 26);
        assert_eq!(prop::SRC_RECT, 36);
        assert_eq!(prop::AUTOTILES, 41);
        assert_eq!(prop::WIDTH, 52);
        assert_eq!(prop::HEIGHT, 53);
    }

    /// Only the two kinds a property argument can be carry a typed data now:
    /// every class's object is its own module's.
    #[test]
    fn only_the_argument_kinds_have_a_type() {
        assert!(Kind::Bitmap.data_type().is_some());
        assert!(Kind::Viewport.data_type().is_some());
        assert!(Kind::Sprite.data_type().is_none());
        assert!(Kind::Tilemap.data_type().is_none());
        assert_eq!(Kind::Bitmap.data_type(), Some(crate::bitmap::data_type()));
        assert_eq!(
            Kind::Viewport.data_type(),
            Some(crate::viewport::data_type())
        );
    }

    /// The table's layout: one function pointer per field, in the order the C
    /// header had (screen, viewport, disposal).
    #[test]
    fn the_table_has_the_headers_layout() {
        use std::mem::{offset_of, size_of};
        let word = size_of::<usize>();
        assert_eq!(size_of::<SceneRuby>(), 3 * word);
        assert_eq!(offset_of!(SceneRuby, screen_scene), 0);
        assert_eq!(offset_of!(SceneRuby, viewport_scene), word);
        assert_eq!(offset_of!(SceneRuby, dispose_hosted), 2 * word);
    }
}
