//! `Font`: the methods of `runtime/mkxp-z/binding/font-binding.cpp`, and the
//! `Font` objects themselves.
//!
//! A Ruby `Font` holds one [`FontHandle`] in its typed data: the identity of one
//! of the host's Font objects. Everything else — the size, the names, the flags,
//! the hires multiplier, the faces the object resolved and its two `Color`
//! objects — is the host's registry, which this module reaches through
//! [`FontRegistry`] (the host is `crates/susanoo-app`, which this crate cannot
//! depend on, so the calls are a trait here and an implementation there).
//!
//! **The object is Rust's.** The typed data, the allocator and the free
//! function are this module's, as the four value classes' are
//! [`crate::typed`]'s: the allocator makes a `T_DATA` that holds no font yet,
//! `initialize` adopts one, and the free function releases it (the host's
//! attributes and the two `Color`s the object owns). The engine's C++ keeps a
//! facade (`runtime/mkxp-z/src/display/font.h`) with the same single `int id`,
//! because `Bitmap` holds a `Font *` and reads its colours for every text
//! packet; the two sides pass the same handle to each other, and only this
//! module makes or destroys it.
//!
//! Behaviour kept from the C++:
//! - `Font.new(names = nil, size = 0)`: with no names (or nil) the receiver's
//!   class's `default_name` is used; the names are a String or the Strings of an
//!   Array, read as `RSTRING_PTR` reads them (a name ends at its first NUL), and
//!   anything else selects no name at all. `#name` is the object that was
//!   passed, not a copy — the quirk every RM shares.
//! - `initialize` on an object that already has a font assigns into it instead
//!   of replacing it; `initialize_copy` copies the font and does not set the
//!   `name` ivar, exactly as the C++ did (so a duplicate reads `nil` there).
//! - `size=` checks the argument count before the object, `name=` checks the
//!   object before the count, and `color=` checks the count, then the object,
//!   then its argument — the C++ order. The messages are binding-util.h's
//!   (`wrong number of arguments (N for 1)`, `Argument 0: Expected fixnum`).
//! - the attributes exist as the RGSS version has them: `shadow` from RGSS2,
//!   `outline` and `out_color` from RGSS3, and the class defaults the same way.
//! - `Font` is not disposable in this engine: it has no `dispose`.
//!
//! The `Color` owners are the C++ ones: the object owns its two `Tmp` colours
//! (the host frees them with it), and the pair Ruby reads as `#color` and
//! `#out_color` is a clone of them that the *Ruby* `Color` object owns — hence
//! `init_dyn_attribs` makes the clones and the wrapping happens here, while a
//! second `initialize` replaces them the way `wrapProperty` always did.

use std::ffi::{CString, c_void};
use std::ptr::NonNull;
use std::sync::OnceLock;

use magnus::rb_sys::{AsRawValue, FromRawValue};
use magnus::{Error, RArray, RString, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, ArgError, Failure};
use crate::engine::{self, Kind};
use crate::typed;
use crate::values::Handle;

/// The payload of a Ruby `Font`'s typed data: one host object's id.
///
/// Its layout is the engine's `Font` (`runtime/mkxp-z/src/display/font.h`),
/// which has this field and no other, because `Bitmap` keeps a `Font *` and
/// both languages read it: `Bitmap#draw_text` names the object by this id. A
/// Rust `Font` is allocated by this module (the allocator and `initialize`) and
/// released by its free function; the engine's default font is a C++ `new
/// Font` with the same field. `font.h` pins the size and alignment with
/// `static_assert`s, and the test at the bottom of this file pins them here.
pub struct FontHandle {
    id: i32,
}

/// A live [`FontHandle`]: the font a Ruby object holds, or the engine's default
/// font. It owns nothing (the host object it names does), so it may not outlive
/// the Ruby object or C++ `Font` it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FontId(NonNull<FontHandle>);

impl FontId {
    /// A handle this module made. The host object is made by
    /// [`FontRegistry::create_object`] or [`FontRegistry::clone_object`], which
    /// give the id.
    fn new(id: i32) -> FontId {
        let handle = Box::into_raw(Box::new(FontHandle { id }));
        // SAFETY: `Box::into_raw` never answers NULL.
        FontId(NonNull::new(handle.cast::<FontHandle>()).expect("a box is not null"))
    }

    /// The handle a Ruby object's typed data holds, or `None` for NULL.
    ///
    /// # Safety
    /// `raw` is a `FontHandle` this module made, it is live, and it is not
    /// released while the handle is used.
    unsafe fn from_raw(raw: *mut c_void) -> Option<FontId> {
        NonNull::new(raw.cast::<FontHandle>()).map(FontId)
    }

    /// The host id the registry keys the object on.
    fn id(self) -> i32 {
        // SAFETY: the handle is live (see the type's contract).
        unsafe { self.0.as_ref().id }
    }

    /// The handle as the engine's `Font *`.
    ///
    /// # Safety
    /// The pointer is only for the typed data that adopts it, or for a call
    /// that does not keep it: the box is released with this handle.
    unsafe fn raw(self) -> *mut c_void {
        self.0.as_ptr().cast()
    }
}

/// `MKXPZ_RUBY_FONT_*`: the boolean attributes of a Font.
pub mod flag {
    pub const BOLD: i32 = 0;
    pub const ITALIC: i32 = 1;
    pub const SHADOW: i32 = 2;
    pub const OUTLINE: i32 = 3;
}

/// A boolean attribute of a Font, by name. The registry turns it into the
/// host's style bit or defaults field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Bold,
    Italic,
    Shadow,
    Outline,
}

impl Flag {
    /// The flag an `MKXPZ_RUBY_FONT_*` value names; `None` for any other value,
    /// which the binding never sends.
    pub fn from_ruby(which: i32) -> Option<Flag> {
        match which {
            flag::BOLD => Some(Flag::Bold),
            flag::ITALIC => Some(Flag::Italic),
            flag::SHADOW => Some(Flag::Shadow),
            flag::OUTLINE => Some(Flag::Outline),
            _ => None,
        }
    }
}

/// Why the registry refused a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontFailure {
    /// The size is out of the range the registry takes: `ArgumentError`
    /// "bad value for size".
    Illegal,
    /// Anything else the host reports: `SDLError`, with the host's message.
    Host(String),
}

/// What the Font methods ask of the host's font registry and Font objects.
///
/// Names are the bytes the Ruby strings hold, up to their first NUL, and are
/// not checked for UTF-8: the registry reads them as it always did. The
/// `object` arguments are [`FontId::id`] values; `color` handles are the host's
/// `Color` objects (`crate::values::Handle`, `Kind::Color`).
pub trait FontRegistry: Sync {
    /// `Font#name=`: the names the object takes. Names the registry has no file
    /// for are reported, and the first one found is kept.
    fn set_name(&self, object: i32, names: &[Vec<u8>]) -> Result<(), FontFailure>;
    /// `Font#size`, and `Font#size=` (the range check is the registry's).
    fn size(&self, object: i32) -> Result<i32, FontFailure>;
    fn set_size(&self, object: i32, value: i32) -> Result<(), FontFailure>;
    /// `Font#bold` and the other attributes, and their setters.
    fn flag(&self, object: i32, which: Flag) -> Result<bool, FontFailure>;
    fn set_flag(&self, object: i32, which: Flag, value: bool) -> Result<(), FontFailure>;
    /// `Font.default_size` and the class attributes.
    fn default_size(&self) -> Result<i32, FontFailure>;
    fn set_default_size(&self, value: i32) -> Result<(), FontFailure>;
    fn default_flag(&self, which: Flag) -> Result<bool, FontFailure>;
    fn set_default_flag(&self, which: Flag, value: bool) -> Result<(), FontFailure>;
    /// `Font.default_name=`.
    fn set_default_name(&self, names: &[Vec<u8>]) -> Result<(), FontFailure>;
    /// `Font.exist?(name)`: whether the registry has the family.
    fn does_exist(&self, name: &[u8]) -> Result<bool, FontFailure>;

    /// `new Font(size)`: a new Font object with its two `Tmp` colours, made
    /// from the current class defaults. `None` when the host cannot make one.
    fn create_object(&self, size: i32) -> Option<i32>;
    /// `new Font(other)`: a copy of the other object — its attributes and a
    /// copy of the colours it holds (the faces stay with the original when the
    /// size and the name did not change).
    fn clone_object(&self, source: i32) -> Option<i32>;
    /// `*object = *other`: the attributes and the colours, written into
    /// `object` so that the `Color` objects Ruby holds stay the same objects
    /// (`Font::operator=`).
    fn assign_object(&self, object: i32, other: i32);
    /// Releases an object nobody adopted, and the two colours it owns.
    fn destroy_object(&self, object: i32);
    /// The `Color` the object reads as `#color` (`out_color` false) or
    /// `#out_color`. Before `init_dyn_attribs` it is the object's own colour;
    /// afterwards it is the clone the Ruby `Color` object owns.
    fn color(&self, object: i32, out_color: bool) -> Option<Handle>;
    /// `Font#color=` and `#out_color=`: the values of `color` copied into the
    /// object's own colour.
    fn set_color(&self, object: i32, out_color: bool, color: Handle);
    /// `Font::initDynAttribs`: replaces the two colours Ruby reads with clones
    /// of the `Tmp` pair, for the version's set (`out_color` from RGSS3).
    fn init_dyn_attribs(&self, object: i32, rgss_version: i32);
    /// The class-level `Color` (`Font.default_color`, `#default_out_color`):
    /// the current one, which is the object the class ivar wraps.
    fn default_color(&self, out_color: bool) -> Option<Handle>;
    /// `Font.default_color=` and `#default_out_color=`: the values copied into
    /// that object, in place.
    fn set_default_color(&self, out_color: bool, color: Handle);
    /// `Font::initDefaultDynAttribs`: replaces the class-level colours with
    /// clones of the process-lifetime pair, before the class ivars wrap them.
    fn init_default_dyn_attribs(&self, rgss_version: i32);
    /// `Font.getInitialDefaultNames()`: the names the class starts with, as
    /// `Font::initDefaults` left them.
    fn initial_default_names(&self) -> Vec<String>;
}

static REGISTRY: OnceLock<&'static dyn FontRegistry> = OnceLock::new();

/// Installs the registry the Font methods use. The first one installed is kept.
pub fn install_registry(registry: &'static dyn FontRegistry) {
    let _ = REGISTRY.set(registry);
}

/// The installed registry, or `None` before [`install_registry`].
fn try_registry() -> Option<&'static dyn FontRegistry> {
    REGISTRY.get().copied()
}

/// The installed registry. Calling a method before [`install_registry`] is a
/// host bug.
pub(crate) fn registry() -> &'static dyn FontRegistry {
    try_registry().expect("susanoo-ruby: the Font registry is not installed")
}

/// The host object id a Ruby `Font` value holds, or `None` for a value that is
/// not a `Font` and for one that holds no object (`Font.allocate`). What a
/// `Bitmap`'s `@font` stands for, and `Bitmap#font=`'s source.
pub fn object_id(value: rb_sys::VALUE) -> Option<i32> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value, FONT_TYPE.as_ptr()) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: the typed data is a `FontHandle` this module made, and the Ruby
    // value keeps it alive for the caller's borrow.
    Some(unsafe { (*raw.cast::<FontHandle>()).id })
}

/// `rb_check_argc`: exactly `expected` arguments. The message is
/// binding-util.h's own, not Ruby's (`N for M`, not `given N, expected M`).
fn check_argc(ruby: &Ruby, given: usize, expected: usize) -> Result<(), Error> {
    match argc_message(given, expected) {
        None => Ok(()),
        Some(message) => Err(Error::new(ruby.exception_arg_error(), message)),
    }
}

/// The message `rb_check_argc` raises, or `None` when the count is right.
fn argc_message(given: usize, expected: usize) -> Option<String> {
    if given == expected {
        None
    } else {
        Some(format!(
            "wrong number of arguments ({given} for {expected})"
        ))
    }
}

/// A name as the engine takes it: everything before the first NUL, because the
/// C++ handed `RSTRING_PTR` to `std::string`.
fn name_bytes(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|byte| *byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// `collectStrings`: a String, or the Strings of an Array (everything else is
/// ignored, as the C++ ignored it).
fn collect_names(value: Value) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    if let Some(string) = RString::from_value(value) {
        names.push(name_of(&string));
        return names;
    }
    if let Some(array) = RArray::from_value(value) {
        for item in array {
            if let Some(string) = RString::from_value(item) {
                names.push(name_of(&string));
            }
        }
    }
    names
}

/// One name's bytes: up to the first NUL.
fn name_of(string: &RString) -> Vec<u8> {
    let bytes = unsafe { string.as_slice() };
    name_bytes(bytes).to_vec()
}

/// `rb_iv_get`: an instance variable, by the name the C++ passed. The ID is the
/// name as written, not `@name` (Ruby's `rb_iv_get` interns it as it is), so the
/// variables the binding keeps are the same ones it kept before — and, as
/// before, Ruby code reads them through the getters, not through `@name`.
fn ivar_get(_ruby: &Ruby, object: Value, name: &str) -> Result<Value, Error> {
    let c_name = CString::new(name).unwrap_or_default();
    let raw = object.as_raw();
    binding::protect_raw(|| unsafe { rb_sys::rb_ivar_get(raw, rb_sys::rb_intern(c_name.as_ptr())) })
}

/// `rb_iv_set`: the same, and it raises `FrozenError` for a frozen receiver,
/// which `rb_iv_set` did too.
fn ivar_set(_ruby: &Ruby, object: Value, name: &str, value: Value) -> Result<(), Error> {
    let c_name = CString::new(name).unwrap_or_default();
    let (raw, value) = (object.as_raw(), value.as_raw());
    binding::protect_raw(|| unsafe {
        rb_sys::rb_ivar_set(raw, rb_sys::rb_intern(c_name.as_ptr()), value)
    })
    .map(|_| ())
}

// ==== the Font objects: typed data, allocator and free function ====

/// Runs `body` with a panic guard: the engine's C ABI calls these, so nothing
/// may unwind out of them, and a `Font` released from the GC may not abort a
/// running game.
fn guarded<T>(what: &str, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a Font panicked");
            std::process::abort()
        }
    }
}

/// Releases a Font object (`RUBY_DATA_FUNC`): the host's object first (its
/// attributes and the two colours it owns), then the handle itself. The
/// colours Ruby reads are not this object's any more (`init_dyn_attribs` gave
/// each to its `Color` object, which the GC releases itself).
///
/// # Safety
/// `data` is a `FontHandle` this module made, released exactly once.
unsafe extern "C" fn free_font(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        // SAFETY: the caller's contract; the handle came from `FontId::new`.
        let handle = data.cast::<FontHandle>();
        // SAFETY: the handle is live until the box is dropped below.
        let id = unsafe { (*handle).id };
        if let Some(objects) = try_registry() {
            objects.destroy_object(id);
        }
        // SAFETY: this function is the one release of the box.
        drop(unsafe { Box::from_raw(handle) });
    });
}

/// The typed data of `Font`. Not one of the four value classes, so it is not
/// `crate::typed::data_type`'s: the free function is this module's, and the
/// class is `Font`.
static FONT_TYPE: typed::DataType = typed::DataType::new(b"Font\0", free_font);

/// The `rb_data_type_t` the engine's side asks for
/// (`MkxpzHostRuby::valueDataType` with `MKXPZ_RUBY_FONT`): `Bitmap#font=`
/// checks the argument with it, and `Bitmap`'s C++ reads the handle out of it.
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    FONT_TYPE.as_ptr()
}

/// `Font.allocate`: an object that holds no font yet (`classAllocate`), so the
/// accessors raise `RGSSError: disposed font` until `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Font` class.
unsafe extern "C" fn allocate_font(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // font yet, which the type's free function accepts (NULL).
        unsafe {
            rb_sys::rb_data_typed_object_wrap(klass, std::ptr::null_mut(), FONT_TYPE.as_ptr())
        }
    })
}

/// The `Font` a Ruby value holds: `getPrivateData`, which raises
/// `RGSSError: disposed font` when it holds none.
fn font_of(ruby: &Ruby, value: Value) -> Result<FontId, Error> {
    // SAFETY: the type is a static of this module.
    let raw = unsafe { typed::data_of_type(value.as_raw(), FONT_TYPE.as_ptr()) };
    match unsafe { FontId::from_raw(raw) } {
        Some(font) => Ok(font),
        None => Err(binding::fail(
            ruby,
            Failure::Rgss(binding::disposed_message("Font")),
        )),
    }
}

/// `new Font(size)`, as the C++ constructor made one. A refusal is the engine's
/// `HostError`, which the C++ constructor raised.
fn make_font(ruby: &Ruby, size: i32) -> Result<FontId, Error> {
    let id = registry().create_object(size).ok_or_else(|| {
        failed(
            ruby,
            FontFailure::Host("the host made no Font object".to_string()),
        )
    })?;
    Ok(FontId::new(id))
}

/// Releases a font nobody adopted (`destroy`, as the C++ `delete`d it).
fn release_font(font: FontId) {
    registry().destroy_object(font.id());
    // SAFETY: the caller owns the handle and gives it up here.
    drop(unsafe { Box::from_raw(font.raw().cast::<FontHandle>()) });
}

/// `initProperties`: `Font::initDynAttribs`, then the two `Color` objects Ruby
/// reads back as `#color` (and `#out_color` from RGSS3), wrapped as ivars.
fn init_properties(ruby: &Ruby, this: Value, font: FontId) -> Result<(), Error> {
    let version = rgss_version();
    let id = font.id();
    registry().init_dyn_attribs(id, version);
    wrap_color(ruby, this, font, false)?;
    if version >= 3 {
        wrap_color(ruby, this, font, true)?;
    }
    Ok(())
}

/// One `wrapProperty`: the object's colour as a new Ruby `Color`, in the ivar
/// of that name. Ownership of the colour passes to the Ruby object (the
/// registry made it for this).
fn wrap_color(ruby: &Ruby, this: Value, font: FontId, out_color: bool) -> Result<(), Error> {
    let name = if out_color { "out_color" } else { "color" };
    let color = registry().color(font.id(), out_color).ok_or_else(|| {
        failed(
            ruby,
            FontFailure::Host(format!("the Font object has no {name}")),
        )
    })?;
    // SAFETY: the registry handed the colour over and a live type static is
    // passed; the new Ruby object owns the colour from here.
    unsafe {
        typed::wrap_property(
            this.as_raw(),
            "Color",
            typed::data_type(Kind::Color).as_ptr(),
            color.raw(),
            name,
        )
    }
}

// ==== the class and its methods ====

/// `SharedState::rgssVersion`, which decides which attributes exist.
fn rgss_version() -> i32 {
    unsafe { (engine::get().rgss_version)() }
}

/// `Font`'s class, its allocator and its class-level ivars: what
/// `fontBindingInit` did in C++.
///
/// The engine calls this on its game thread before the game's scripts run, in
/// the place `fontBindingInit` had (after the value classes, which it needs for
/// `Color`, and before the Bitmap binding, which makes Font objects while it
/// starts). [`define`] adds the methods later, as before.
pub fn define_class(ruby: &Ruby) -> Result<(), Error> {
    let version = rgss_version();
    let font = ruby.define_class("Font", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Font
    // that holds no font yet.
    unsafe { rb_sys::rb_define_alloc_func(font.as_raw(), Some(allocate_font)) };

    /* Font::initDefaultDynAttribs, then the class-level Color objects wrapped as
     * class ivars (`rb_iv_set` on the class). */
    registry().init_default_dyn_attribs(version);
    let default_color = registry().default_color(false).ok_or_else(|| {
        failed(
            ruby,
            FontFailure::Host("the host has no default colour".to_string()),
        )
    })?;
    // SAFETY: the registry handed the colour over and a live type static is
    // passed; the new Ruby object owns the colour from here.
    unsafe {
        typed::wrap_property(
            font.as_raw(),
            "Color",
            typed::data_type(Kind::Color).as_ptr(),
            default_color.raw(),
            "default_color",
        )
    }?;

    /* Initialize default names */
    let names = registry().initial_default_names();
    let name: Value = if names.len() == 1 {
        ruby.enc_str_new(names[0].as_bytes(), ruby.utf8_encindex())
            .as_value()
    } else {
        let array = ruby.ary_new_capa(names.len());
        for name in &names {
            let string = ruby.enc_str_new(name.as_bytes(), ruby.utf8_encindex());
            array.push(string)?;
        }
        array.as_value()
    };
    ivar_set(ruby, font.as_value(), "default_name", name)?;

    if version >= 3 {
        let default_out_color = registry().default_color(true).ok_or_else(|| {
            failed(
                ruby,
                FontFailure::Host("the host has no default out colour".to_string()),
            )
        })?;
        // SAFETY: as above.
        unsafe {
            typed::wrap_property(
                font.as_raw(),
                "Color",
                typed::data_type(Kind::Color).as_ptr(),
                default_out_color.raw(),
                "default_out_color",
            )
        }?;
    }
    Ok(())
}

/// A registry refusal as the Ruby exception the C++ raised for it.
fn failed(ruby: &Ruby, failure: FontFailure) -> Error {
    match failure {
        FontFailure::Illegal => {
            binding::fail(ruby, Failure::Argument("bad value for size".to_string()))
        }
        FontFailure::Host(message) => binding::fail(ruby, Failure::Host(message)),
    }
}

/// `Font#initialize`: `(|oi)` names and size.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "|oi")?;
    let names_obj = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let size = args.int(1);
    let (name_ivar, made) = if names_obj.is_nil() {
        // The receiver's class's default_name, read before the font is made.
        let class = unsafe { Value::from_raw(rb_sys::rb_obj_class(this.as_raw())) };
        let default = ivar_get(ruby, class, "default_name")?;
        let made = make_font(ruby, size)?;
        (default, made)
    } else {
        let names = collect_names(names_obj);
        let made = make_font(ruby, size)?;
        // The names are the object's, set as the C++ constructor set them; a
        // refusal releases the object that was never adopted.
        if let Err(failure) = registry().set_name(made.id(), &names) {
            release_font(made);
            return Err(failed(ruby, failure));
        }
        (names_obj, made)
    };
    /* Semantically wrong on purpose: #name is the object that was passed, not a
     * duplicate of it, in every RM. */
    ivar_set(ruby, this, "name", name_ivar)?;
    // SAFETY: the type is a static of this module.
    let existing = unsafe { typed::data_of_type(this.as_raw(), FONT_TYPE.as_ptr()) };
    if existing.is_null() {
        // SAFETY: the object holds no font (checked just above), and `made` is
        // nobody else's; ownership passes to the Ruby object.
        unsafe { typed::adopt_type(this.as_raw(), FONT_TYPE.as_ptr(), made.raw()) };
        init_properties(ruby, this, made)?;
    } else {
        // The receiver already holds one: the C++ assigned into it (the Color
        // objects stay the receiver's own) and released the new object.
        let existing = font_of(ruby, this)?;
        registry().assign_object(existing.id(), made.id());
        release_font(made);
        init_properties(ruby, this, existing)?;
    }
    Ok(this)
}

/// `Font#initialize_copy`: a copy of the other font, with its own Color ivars.
/// The `name` ivar is not set, which the C++ also did not do.
fn initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "o")?;
    let original = args.value(0).ok_or_else(|| {
        binding::arg_error(
            ruby,
            ArgError::WrongNumber {
                given: argv.len(),
                min: 1,
                max: 1,
            },
        )
    })?;
    let (this_raw, original_raw) = (this.as_raw(), original.as_raw());
    binding::protect_raw(|| unsafe { rb_sys::rb_obj_init_copy(this_raw, original_raw) })?;
    let source = font_of(ruby, original)?;
    let copy_id = registry().clone_object(source.id()).ok_or_else(|| {
        failed(
            ruby,
            FontFailure::Host("the host cloned no Font object".to_string()),
        )
    })?;
    let copy = FontId::new(copy_id);
    // SAFETY: the receiver holds no font (`initialize_copy` runs on a fresh
    // object, and the C++ adopted unconditionally too); ownership passes.
    unsafe { typed::adopt_type(this.as_raw(), FONT_TYPE.as_ptr(), copy.raw()) };
    init_properties(ruby, this, copy)?;
    Ok(this)
}

/// `Font#name`: the ivar, which is the object the font was made with.
fn get_name(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    ivar_get(ruby, this, "name")
}

/// `Font#name=`: the object first (a disposed font raises), then one argument.
fn set_name(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let font = font_of(ruby, this)?;
    check_argc(ruby, argv.len(), 1)?;
    let value = argv[0];
    let names = collect_names(value);
    registry()
        .set_name(font.id(), &names)
        .map_err(|failure| failed(ruby, failure))?;
    ivar_set(ruby, this, "name", value)?;
    Ok(value)
}

/// `Font#size`: `DEF_PROP`'s getter, which reads through `getPrivateData`.
fn get_size(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<i64, Error> {
    let font = font_of(ruby, this)?;
    registry()
        .size(font.id())
        .map(i64::from)
        .map_err(|failure| failed(ruby, failure))
}

/// `Font#size=`: the count first, then the object, then an `i`.
fn set_size(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let font = font_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    registry()
        .set_size(font.id(), value)
        .map_err(|failure| failed(ruby, failure))?;
    Ok(argv[0])
}

/// One of the boolean attributes: `DEF_PROP_B`'s getter.
fn get_flag(ruby: &Ruby, this: Value, which: Flag) -> Result<bool, Error> {
    let font = font_of(ruby, this)?;
    registry()
        .flag(font.id(), which)
        .map_err(|failure| failed(ruby, failure))
}

/// `DEF_PROP_B`'s setter: the count, the object, then a boolean.
fn set_flag(ruby: &Ruby, this: Value, argv: &[Value], which: Flag) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let font = font_of(ruby, this)?;
    let args = binding::scan(ruby, argv, "b")?;
    let value = binding::argument_bool(&args, 0);
    registry()
        .set_flag(font.id(), which, value)
        .map_err(|failure| failed(ruby, failure))?;
    Ok(argv[0])
}

fn get_bold(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_flag(ruby, this, Flag::Bold)
}
fn set_bold(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_flag(ruby, this, argv, Flag::Bold)
}
fn get_italic(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_flag(ruby, this, Flag::Italic)
}
fn set_italic(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_flag(ruby, this, argv, Flag::Italic)
}
fn get_shadow(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_flag(ruby, this, Flag::Shadow)
}
fn set_shadow(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_flag(ruby, this, argv, Flag::Shadow)
}
fn get_outline(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_flag(ruby, this, Flag::Outline)
}
fn set_outline(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_flag(ruby, this, argv, Flag::Outline)
}

/// `Font#color` and `#out_color`: the Color ivar, with no dispose check (the
/// `checkDisposed` called there was a local no-op template in
/// font-binding.cpp).
fn get_color(ruby: &Ruby, this: Value, ivar: &str) -> Result<Value, Error> {
    ivar_get(ruby, this, ivar)
}

/// `Font#color=`: the count, then the object, then the Color the argument
/// holds (`getPrivateDataCheck<Color>`).
fn set_color(ruby: &Ruby, this: Value, argv: &[Value], out_color: bool) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let font = font_of(ruby, this)?;
    let color = binding::checked_object(ruby, argv[0], Kind::Color)?;
    // DEF_PROP_OBJ_VAL copies channels, not the Ruby reference. The ivar
    // owns the allocation the font still uses; replacing it lets GC free it.
    registry().set_color(font.id(), out_color, color);
    Ok(argv[0])
}

fn get_own_color(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    get_color(ruby, this, "color")
}
fn set_own_color(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_color(ruby, this, argv, false)
}
fn get_own_out_color(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    get_color(ruby, this, "out_color")
}
fn set_own_out_color(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    set_color(ruby, this, argv, true)
}

/// `Font.exist?(name)`: one argument. Only a String names a family, and a
/// String with a NUL in it is refused by `rb_string_value_cstr`. Anything else
/// is no family at all, which the C++ answered `false` for.
fn exist(ruby: &Ruby, _class: Value, argv: &[Value]) -> Result<bool, Error> {
    let args = binding::scan(ruby, argv, "o")?;
    if let Some(value) = args.value(0)
        && let Some(string) = RString::from_value(value)
    {
        let bytes = unsafe { string.as_slice() };
        if bytes.contains(&0) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "string contains null byte",
            ));
        }
        return registry()
            .does_exist(bytes)
            .map_err(|failure| failed(ruby, failure));
    }
    Ok(false)
}

/// The class defaults, `Font.default_*`: the registry's statics, read and
/// written with the same coercions the C++ used.
fn get_default_size(ruby: &Ruby, _class: Value, _argv: &[Value]) -> Result<i64, Error> {
    registry()
        .default_size()
        .map(i64::from)
        .map_err(|failure| failed(ruby, failure))
}

/// The class setters return the value they coerced, not the argument
/// (`DEF_KLASS_PROP` returned `rb_fix_new(value)` / `rb_bool_new(value)`),
/// unlike the instance setters, which return the argument as it was given.
fn set_default_size(ruby: &Ruby, _class: Value, argv: &[Value]) -> Result<i64, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    let value = args.int(0);
    registry()
        .set_default_size(value)
        .map_err(|failure| failed(ruby, failure))?;
    Ok(value as i64)
}

fn get_default_flag(ruby: &Ruby, _class: Value, which: Flag) -> Result<bool, Error> {
    registry()
        .default_flag(which)
        .map_err(|failure| failed(ruby, failure))
}

fn set_default_flag(
    ruby: &Ruby,
    _class: Value,
    argv: &[Value],
    which: Flag,
) -> Result<bool, Error> {
    let args = binding::scan(ruby, argv, "b")?;
    let value = binding::argument_bool(&args, 0);
    registry()
        .set_default_flag(which, value)
        .map_err(|failure| failed(ruby, failure))?;
    Ok(value)
}

fn get_default_bold(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_default_flag(ruby, class, Flag::Bold)
}
fn set_default_bold(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<bool, Error> {
    set_default_flag(ruby, class, argv, Flag::Bold)
}
fn get_default_italic(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_default_flag(ruby, class, Flag::Italic)
}
fn set_default_italic(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<bool, Error> {
    set_default_flag(ruby, class, argv, Flag::Italic)
}
fn get_default_shadow(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_default_flag(ruby, class, Flag::Shadow)
}
fn set_default_shadow(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<bool, Error> {
    set_default_flag(ruby, class, argv, Flag::Shadow)
}
fn get_default_outline(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<bool, Error> {
    get_default_flag(ruby, class, Flag::Outline)
}
fn set_default_outline(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<bool, Error> {
    set_default_flag(ruby, class, argv, Flag::Outline)
}

/// `Font.default_color` and `Font.default_out_color`: the class ivars the
/// initialisation wrapped around the host's class-level Colors, so the getter is
/// the ivar and the setter copies the Color it is given.
fn get_default_color(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<Value, Error> {
    ivar_get(ruby, class, "default_color")
}
fn set_default_color(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    set_default_color_ivar(ruby, class, argv, false)
}
fn get_default_out_color(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<Value, Error> {
    ivar_get(ruby, class, "default_out_color")
}
fn set_default_out_color(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    set_default_color_ivar(ruby, class, argv, true)
}

fn set_default_color_ivar(
    ruby: &Ruby,
    _class: Value,
    argv: &[Value],
    out_color: bool,
) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "o")?;
    let value = args.value(0).unwrap_or_else(|| ruby.qnil().as_value());
    let color = binding::checked_object(ruby, value, Kind::Color)?;
    registry().set_default_color(out_color, color);
    Ok(argv[0])
}

/// `Font.default_name`: the class ivar, which is the object it was set to.
fn get_default_name(ruby: &Ruby, class: Value, _argv: &[Value]) -> Result<Value, Error> {
    ivar_get(ruby, class, "default_name")
}

/// `Font.default_name=`: one argument, the names through the registry.
fn set_default_name(ruby: &Ruby, class: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let value = argv[0];
    let names = collect_names(value);
    registry()
        .set_default_name(&names)
        .map_err(|failure| failed(ruby, failure))?;
    ivar_set(ruby, class, "default_name", value)?;
    Ok(value)
}

/// Defines Font's methods. The class, its allocator and its class-level ivars
/// exist already ([`define_class`]); this adds the methods the C++ defined, with
/// the RGSS version's set.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let version = rgss_version();
    let font = ruby.define_class("Font", ruby.class_object())?;
    font.define_singleton_method("default_name", method!(get_default_name, -1))?;
    font.define_singleton_method("default_name=", method!(set_default_name, -1))?;
    font.define_singleton_method("default_size", method!(get_default_size, -1))?;
    font.define_singleton_method("default_size=", method!(set_default_size, -1))?;
    font.define_singleton_method("default_bold", method!(get_default_bold, -1))?;
    font.define_singleton_method("default_bold=", method!(set_default_bold, -1))?;
    font.define_singleton_method("default_italic", method!(get_default_italic, -1))?;
    font.define_singleton_method("default_italic=", method!(set_default_italic, -1))?;
    font.define_singleton_method("default_color", method!(get_default_color, -1))?;
    font.define_singleton_method("default_color=", method!(set_default_color, -1))?;
    font.define_singleton_method("exist?", method!(exist, -1))?;
    if version >= 2 {
        font.define_singleton_method("default_shadow", method!(get_default_shadow, -1))?;
        font.define_singleton_method("default_shadow=", method!(set_default_shadow, -1))?;
    }
    if version >= 3 {
        font.define_singleton_method("default_outline", method!(get_default_outline, -1))?;
        font.define_singleton_method("default_outline=", method!(set_default_outline, -1))?;
        font.define_singleton_method("default_out_color", method!(get_default_out_color, -1))?;
        font.define_singleton_method("default_out_color=", method!(set_default_out_color, -1))?;
    }
    font.define_method("initialize", method!(initialize, -1))?;
    font.define_method("initialize_copy", method!(initialize_copy, -1))?;
    font.define_method("name", method!(get_name, -1))?;
    font.define_method("name=", method!(set_name, -1))?;
    font.define_method("size", method!(get_size, -1))?;
    font.define_method("size=", method!(set_size, -1))?;
    font.define_method("bold", method!(get_bold, -1))?;
    font.define_method("bold=", method!(set_bold, -1))?;
    font.define_method("italic", method!(get_italic, -1))?;
    font.define_method("italic=", method!(set_italic, -1))?;
    font.define_method("color", method!(get_own_color, -1))?;
    font.define_method("color=", method!(set_own_color, -1))?;
    if version >= 2 {
        font.define_method("shadow", method!(get_shadow, -1))?;
        font.define_method("shadow=", method!(set_shadow, -1))?;
    }
    if version >= 3 {
        font.define_method("outline", method!(get_outline, -1))?;
        font.define_method("outline=", method!(set_outline, -1))?;
        font.define_method("out_color", method!(get_own_out_color, -1))?;
        font.define_method("out_color=", method!(set_own_out_color, -1))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The payload is the engine's `Font` (`font.h`): one `int id` and nothing
    /// else. A field added here, or a different pointer width on the C++ side,
    /// breaks the objects the two sides pass to each other.
    #[test]
    fn the_handle_is_the_engines_font() {
        assert_eq!(size_of::<FontHandle>(), size_of::<i32>());
        assert_eq!(offset_of!(FontHandle, id), 0);
    }

    /// The typed data is `Font`'s: `raiseDisposedAccess` reads that name back
    /// as "disposed font", and the free function is this module's.
    #[test]
    fn the_type_is_the_font_class() {
        let data_type = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data_type };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Font");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Font holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host object is released");
        assert!(data.function.dsize.is_none());
        assert_ne!(
            data_type,
            typed::data_type(Kind::Color).as_ptr(),
            "a Font is not a Color"
        );
    }

    /// `rb_check_argc`'s message is not Ruby's: it names the count and the
    /// expectation as `N for M`.
    #[test]
    fn the_argument_count_message_is_the_cpp_one() {
        assert_eq!(argc_message(1, 1), None);
        assert_eq!(
            argc_message(2, 1).as_deref(),
            Some("wrong number of arguments (2 for 1)")
        );
        assert_eq!(
            argc_message(0, 1).as_deref(),
            Some("wrong number of arguments (0 for 1)")
        );
    }

    /// A name ends at its first NUL, as `std::string(RSTRING_PTR)` did.
    #[test]
    fn a_name_ends_at_its_first_nul() {
        assert_eq!(name_bytes(b"Arial"), b"Arial");
        assert_eq!(name_bytes(b"A\0B"), b"A");
        assert_eq!(name_bytes(b""), b"");
        assert_eq!(name_bytes(b"\0"), b"");
    }

    #[test]
    fn the_attributes_are_the_headers_numbers() {
        assert_eq!(flag::BOLD, 0);
        assert_eq!(flag::ITALIC, 1);
        assert_eq!(flag::SHADOW, 2);
        assert_eq!(flag::OUTLINE, 3);
    }

    /// The Ruby flag numbers map to the flags the registry is asked for.
    #[test]
    fn the_ruby_flag_numbers_name_their_flags() {
        assert_eq!(Flag::from_ruby(flag::BOLD), Some(Flag::Bold));
        assert_eq!(Flag::from_ruby(flag::ITALIC), Some(Flag::Italic));
        assert_eq!(Flag::from_ruby(flag::SHADOW), Some(Flag::Shadow));
        assert_eq!(Flag::from_ruby(flag::OUTLINE), Some(Flag::Outline));
        assert_eq!(Flag::from_ruby(4), None);
        assert_eq!(Flag::from_ruby(-1), None);
    }
}
