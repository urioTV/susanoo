//! `Bitmap`: the methods of `runtime/mkxp-z/binding/bitmap-binding.cpp`, and
//! the objects themselves.
//!
//! A Ruby `Bitmap` holds one [`BitmapHandle`] in its typed data: the id of one
//! of the host's bitmap objects. Everything else — the pixels, the animation
//! state and its frame cache, the hires/lores twins, the change counter, the
//! per-bitmap `Font` object and the mega (CPU) pixels — is the host's
//! (`crates/susanoo-app/src/bitmap_host.rs`), which this module reaches through
//! [`Bitmaps`] (the host is `crates/susanoo-app`, which this crate cannot
//! depend on, so the calls are a trait here and an implementation there).
//!
//! **The object is Rust's.** The typed data, the allocator, the free function
//! and `dispose`/`disposed?` are this module's, as `Font`'s are
//! [`crate::font`]'s. The engine's C++ keeps a stateless facade
//! (`runtime/mkxp-z/src/display/bitmap.h`) with the same single `int id`,
//! because a scene element and `Graphics` hold a `Bitmap *`; the two sides pass
//! the same handle to each other and only this module makes or releases it.
//! `display/bitmap.cpp` and the engine's `MkxpzEngineRubyBitmap` table are gone
//! with this move.
//!
//! Behaviour kept from the C++ (each method's comment names the C++ it
//! replaces):
//! - every method first reads the receiver's object (`getPrivateData`): with no
//!   object, or one whose host bitmap is gone (`dispose`, a twin's disposal, a
//!   `Graphics.reset`), it raises `RGSSError: disposed bitmap` before any
//!   argument is read, except where the C++ read its arguments first (noted per
//!   method);
//! - `rb_check_argc` raises `wrong number of arguments (N for M)`; `rb_get_args`
//!   and `rb_scan_args` raise the messages `arguments.rs`/`binding.rs` reproduce;
//! - a host failure is raised with the class the engine named: `MKXPError` for
//!   what the C++ `Bitmap::run` failed with, `SDLError` for an image the engine
//!   could not open (`Exception::HostError`, "Error loading image '<path>'");
//! - `draw_text` and `text_size` call `to_s` on the text from RGSS2 on, and read
//!   a C string (`z`) before that; the text is cut at its first NUL, as C does;
//! - the text packet carries the bitmap's own `Font` values and colours, and the
//!   `Font` object of the hires twin after the bitmap's values were copied into
//!   it (`setFont` did that before every draw).

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::OnceLock;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, Float, RClass, RString, Ruby, Value, method, prelude::*};
use rb_sys::VALUE;

use crate::binding::{self, Args, Failure};
use crate::engine::{self, Kind};
use crate::font;
use crate::typed;
use crate::values;

// --- The host's requests and replies (MkxpzBitmapRequest, susanoo-host.h) -----

/// `MkxpzBitmapOp`: what a request asks the host's bitmap store for. The
/// numbers are the engine header's, and `Bitmap`'s C++ facade sends the first
/// half of them (`runtime/mkxp-z/src/display/bitmap.h`).
pub mod op {
    pub const CREATE: i32 = 0;
    pub const LOAD: i32 = 1;
    pub const CLONE: i32 = 2;
    pub const FREE: i32 = 3;
    pub const INFO: i32 = 4;
    pub const TEXTURE: i32 = 5;
    pub const PIXELS: i32 = 6;
    pub const BLIT: i32 = 7;
    pub const FILL: i32 = 8;
    pub const GRADIENT: i32 = 9;
    pub const CLEAR: i32 = 10;
    pub const BLUR: i32 = 11;
    pub const RADIAL: i32 = 12;
    pub const HUE: i32 = 13;
    pub const GET_PIXEL: i32 = 14;
    pub const SET_PIXEL: i32 = 15;
    pub const RAW: i32 = 16;
    pub const REPLACE: i32 = 17;
    pub const SAVE: i32 = 18;
    pub const TEXT: i32 = 19;
    pub const TEXT_SIZE: i32 = 20;
    pub const PLAY: i32 = 21;
    pub const STOP: i32 = 22;
    pub const SEEK: i32 = 23;
    pub const NEXT: i32 = 24;
    pub const PREVIOUS: i32 = 25;
    pub const FPS: i32 = 26;
    pub const LOOP: i32 = 27;
    pub const ADD_FRAME: i32 = 28;
    pub const REMOVE_FRAME: i32 = 29;
    pub const HIRES: i32 = 30;
    pub const CHILD_CREATE: i32 = 31;
    pub const CHILD_UPDATE: i32 = 32;
    pub const TAINT: i32 = 33;
    pub const GUARD: i32 = 34;
    pub const HIRES_PATH: i32 = 35;
    pub const UPDATE: i32 = 36;
    pub const KEEP: i32 = 37;
    pub const UPDATE_ALL: i32 = 38;
    /// 1 when the bitmap is still alive (`values[0]`), 0 for a disposed one.
    pub const ALIVE: i32 = 39;
    /// Disposes every live bitmap (`Graphics.reset`).
    pub const DISPOSE_ALL: i32 = 40;
    /// The bitmap's own `Font` object id (`values[0]`; 0 is the engine's
    /// default font).
    pub const FONT: i32 = 41;
    /// Sets the bitmap's own `Font` object (`source`).
    pub const SET_FONT: i32 = 42;
    /// `Bitmap.new(path)`: the host resolves the name as `openRead` does and
    /// decodes the file (see `named`).
    pub const LOAD_NAME: i32 = 43;
}

/// What `op::LOAD_NAME` answers in `values[1]`.
pub mod named {
    /// The bitmap was made (`values[0]`).
    pub const LOADED: f64 = 0.0;
    /// No file the name can mean exists: `Errno::ENOENT`.
    pub const NO_FILE: f64 = 1.0;
    /// A file was found but could not be read: `SDLError` "Error loading image".
    pub const UNREADABLE: f64 = 2.0;
}

/// `MKXPZ_BITMAP_*`: the `INFO` fields (`values`).
pub mod info {
    pub const WIDTH: usize = 0;
    pub const HEIGHT: usize = 1;
    pub const MEGA: usize = 2;
    pub const ANIMATED: usize = 3;
    pub const PLAYING: usize = 4;
    pub const FRAMES: usize = 5;
    pub const CURRENT_FRAME: usize = 6;
    pub const FRAME_RATE: usize = 7;
    pub const LOOPING: usize = 8;
    /// The hires twin's id (0 when there is none).
    pub const HIRES: usize = 9;
    /// The hires multiplier.
    pub const HIRES_MULT: usize = 10;
    /// `changeCount`: every change to the pixels bumps it.
    pub const CHANGES: usize = 11;
}

/// `MKXPZ_RUBY_BITMAP_BLT_*` (`Bitmap::BitmapBltMode`).
pub const BLT_NORMAL: i32 = 0;
pub const BLT_KGL_SUBTRACT: i32 = 1;

/// `MKXPZ_TEXT_*`: what of a text packet only the caller knows
/// (`runtime/mkxp-z/src/susanoo-host.h`).
pub const TEXT_DEFAULT_FONT: i32 = 1;
pub const TEXT_HIRES_DEFAULT_FONT: i32 = 2;
pub const TEXT_OUTLINE_CROP: i32 = 4;
pub const TEXT_KERNING: i32 = 8;

/// `MkxpzBitmapRequest`: one request to the host's bitmap store. Raw pointers
/// stay valid for the duration of the call only.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Request {
    pub op: i32,
    pub source: i32,
    pub rect: [i32; 4],
    pub other: [i32; 4],
    pub values: [f64; 8],
    pub now: f64,
    pub data: *const c_void,
    pub length: usize,
    pub text: *const c_char,
    pub result: *mut c_void,
}

/// `MkxpzBitmapReply`: what a request answers.
#[repr(C)]
pub struct Reply {
    pub values: [f64; 16],
    pub text: *const c_char,
}

impl Default for Reply {
    fn default() -> Self {
        Self {
            values: [0.0; 16],
            text: ptr::null(),
        }
    }
}

/// An empty request for `op`, as the C++ facade's `request(op)` built one
/// (`now` was the engine's frame clock, which only the animation steps read).
pub fn request(op: i32) -> Request {
    Request {
        op,
        source: 0,
        rect: [0; 4],
        other: [0; 4],
        values: [0.0; 8],
        now: 0.0,
        data: ptr::null(),
        length: 0,
        text: ptr::null(),
        result: ptr::null_mut(),
    }
}

// --- What the host answers beyond the packets ---------------------------------

/// The engine configuration the packets carry (`shState->config()`), read from
/// the host's resolved configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knobs {
    /// `Config::enableHires`: whether a bitmap gets a hires companion.
    pub enable_hires: bool,
    /// `Config::textureScalingFactor`: the companion's scale.
    pub texture_scaling_factor: f64,
    /// `Config::fontKerning` (the `MKXPZ_TEXT_KERNING` bit).
    pub font_kerning: bool,
    /// `Config::fontOutlineCrop` (the `MKXPZ_TEXT_OUTLINE_CROP` bit).
    pub font_outline_crop: bool,
    /// `Config::fontHeightReporting`, as text packets carry it.
    pub font_height_reporting: i32,
    /// `Config::bitmapSmoothScaling`: how a sprite or a plane scales its bitmap
    /// up (0 nearest, 1 bilinear).
    pub bitmap_smooth_scaling: i32,
    /// `Config::bitmapSmoothScalingDown`: and how it scales one down.
    pub bitmap_smooth_scaling_down: i32,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            enable_hires: false,
            texture_scaling_factor: 1.0,
            font_kerning: true,
            font_outline_crop: false,
            font_height_reporting: 0,
            bitmap_smooth_scaling: 0,
            bitmap_smooth_scaling_down: 0,
        }
    }
}

/// Why the host refused a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BitmapError {
    /// The receiver's host bitmap is gone (`RGSSError: disposed bitmap`).
    Disposed(String),
    /// The engine's `Exception::HostError`: `SDLError`, "Error loading image
    /// '<path>'" (what `Bitmap.new(path)` raised for a file it could not open).
    Host(String),
    /// The engine's `Exception::MKXPError`: the host's own message.
    Mkxp(String),
}

impl BitmapError {
    fn into_failure(self) -> Failure {
        match self {
            BitmapError::Disposed(message) => Failure::Rgss(message),
            BitmapError::Host(message) => Failure::Host(message),
            BitmapError::Mkxp(message) => Failure::Mkxp(message),
        }
    }
}

/// What the Bitmap methods ask of the host's bitmap store.
///
/// `run` is one packet (`MkxpzBitmapRequest`/`Reply`), the same call the C++
/// facade makes through `MkxpzHostBitmap`: the store owns the pixels, the
/// animation, the twins and the font, and answers a failure as its message.
pub trait Bitmaps: Sync {
    /// Runs `request` on the bitmap `id` (`0` for the calls that make one).
    fn run(&self, id: i32, request: &Request) -> Result<Reply, String>;
    /// The engine configuration the packets carry.
    fn knobs(&self) -> Knobs;
    /// `Graphics.frame_rate`: what a loaded animation and a new frame play at.
    fn frame_rate(&self) -> i32;
    /// The id of the engine's own default `Font` object: what a bitmap draws
    /// with before it is given one (and what `0` in a font slot means).
    fn default_font(&self) -> i32;
}

static HOST: OnceLock<&'static dyn Bitmaps> = OnceLock::new();

/// Installs the bitmap store the methods use. The first one installed is kept.
pub fn install(bitmaps: &'static dyn Bitmaps) {
    let _ = HOST.set(bitmaps);
}

/// The installed store, or `None` before [`install`].
pub fn try_host() -> Option<&'static dyn Bitmaps> {
    HOST.get().copied()
}

/// The installed store. Calling a method before [`install`] is a host bug.
fn objects() -> &'static dyn Bitmaps {
    try_host().expect("susanoo-ruby: the Bitmap store is not installed")
}

// --- The Bitmap objects: typed data, allocator and free function --------------

/// The payload of a Ruby `Bitmap`'s typed data: one host bitmap's id, and
/// nothing else.
///
/// Its layout is the engine's `Bitmap` (`runtime/mkxp-z/src/display/bitmap.h`),
/// which has this field and no other, because a scene element holds a
/// `Bitmap *` and its methods read the id: the two sides pass the same handle
/// to each other. A Rust `Bitmap` is allocated by this module (the allocator)
/// and released by its free function; the C++ facade allocates its own handles
/// for the bitmaps `Graphics` makes itself. The size and alignment are pinned
/// below and by `bitmap.h`'s `static_assert`s.
#[repr(C)]
pub struct BitmapHandle {
    id: i32,
}

/// A live [`BitmapHandle`]: the bitmap a Ruby object or a `Bitmap *` holds. It
/// owns nothing (the host's store owns the object it names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BitmapId(std::ptr::NonNull<BitmapHandle>);

impl BitmapId {
    /// A handle this module made for the host bitmap `id`.
    fn new(id: i32) -> BitmapId {
        let handle = Box::into_raw(Box::new(BitmapHandle { id }));
        // SAFETY: `Box::into_raw` never answers NULL.
        BitmapId(std::ptr::NonNull::new(handle.cast()).expect("a box is not null"))
    }

    /// The handle a Ruby object's typed data holds, or `None` for NULL.
    fn from_raw(raw: *mut c_void) -> Option<BitmapId> {
        std::ptr::NonNull::new(raw.cast::<BitmapHandle>()).map(BitmapId)
    }

    /// The host bitmap id.
    fn id(self) -> i32 {
        // SAFETY: the handle is live (see the type's contract).
        unsafe { self.0.as_ref().id }
    }

    /// The handle as the engine's `Bitmap *`.
    ///
    /// # Safety
    /// The pointer is only for the typed data that adopts it: the box is
    /// released with this handle.
    unsafe fn raw(self) -> *mut c_void {
        self.0.as_ptr().cast()
    }
}

/// The host bitmap id a `Bitmap *` handle names, or `None` for NULL.
///
/// The handle is the one the engine's facades hold: a scene element's
/// `bitmap=` (which then asks the store whether it is still alive), the texture
/// a frame draws. It stays owned by whoever made it — this reads the id out and
/// keeps nothing, which is what the C++ `bitmap->hostId()` did.
///
/// # Safety
/// `handle` is NULL or a live `Bitmap *` (a `BitmapHandle` this module made, or
/// one `Bitmap::adopt` did), not yet freed.
pub unsafe fn handle_id(handle: *const c_void) -> Option<i32> {
    // SAFETY: the caller's contract.
    unsafe { handle.cast::<BitmapHandle>().as_ref() }.map(|handle| handle.id)
}

/// Runs `body` with a panic guard: the C ABI calls these, so nothing may unwind
/// out of them and into Ruby's frames. A panic here is a host bug rather than a
/// script's error, so it is reported and the process aborts.
fn guarded<T>(what: &str, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a Bitmap panicked");
            std::process::abort()
        }
    }
}

/// Releases a Bitmap object (`RUBY_DATA_FUNC`): the host's bitmap first (its
/// pixels and its twins), then the handle itself. A bitmap disposed before is
/// released again harmlessly (`FREE` on a gone object does nothing).
///
/// # Safety
/// `data` is a `BitmapHandle` this module made, released exactly once.
unsafe extern "C" fn free_bitmap(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    guarded("free function", || {
        // SAFETY: the caller's contract; the handle came from `BitmapId::new`.
        let Some(bitmap) = BitmapId::from_raw(data) else {
            return;
        };
        if let Some(objects) = try_host() {
            let _ = objects.run(bitmap.id(), &request(op::FREE));
        }
        // SAFETY: this function is the one release of the box.
        drop(unsafe { Box::from_raw(bitmap.0.as_ptr()) });
    });
}

/// The typed data of `Bitmap`. Not one of the four value classes, so it is not
/// `crate::typed::data_type`'s: the free function is this module's, and the
/// class is `Bitmap`.
static BITMAP_TYPE: typed::DataType = typed::DataType::new(b"Bitmap\0", free_bitmap);

/// The `rb_data_type_t` the engine's side asks for
/// (`MkxpzHostRuby::valueDataType` with `MKXPZ_RUBY_BITMAP`): a scene element
/// reads the handle a Ruby `Bitmap` holds out of it.
pub fn data_type() -> *const rb_sys::rb_data_type_t {
    BITMAP_TYPE.as_ptr()
}

/// `Bitmap.allocate`: an object that holds no bitmap yet (`classAllocate`), so
/// the methods raise `RGSSError: disposed bitmap` until `initialize` runs.
///
/// # Safety
/// Called by Ruby's allocator protocol with the `Bitmap` class.
unsafe extern "C" fn allocate_bitmap(klass: VALUE) -> VALUE {
    guarded("allocator", || {
        // SAFETY: the class and the type belong together; the object holds no
        // bitmap yet, which the free function accepts (NULL).
        unsafe { rb_sys::rb_data_typed_object_wrap(klass, ptr::null_mut(), BITMAP_TYPE.as_ptr()) }
    })
}

// --- Exceptions ---------------------------------------------------------------

/// Raises `message` as the engine's exception class number `which`
/// (`RbException`; [`crate::exceptions`] holds the classes).
fn raise_class(ruby: &Ruby, which: c_int, message: String) -> Error {
    Error::new(crate::exceptions::class(ruby, which), message)
}

/// `RGSSError: disposed <class>`, the `getPrivateData` failure. The class is
/// the receiver's own name, as `raiseDisposedAccess` reads it with
/// `rb_obj_classname`: a subclass of Bitmap says its own name.
fn disposed_of(ruby: &Ruby, value: Value) -> Error {
    raise_class(
        ruby,
        crate::exceptions::RGSS,
        binding::disposed_message(&binding::class_name(value)),
    )
}

/// A host refusal as the Ruby exception the C++ raised for it.
fn failed(ruby: &Ruby, error: BitmapError) -> Error {
    binding::fail(ruby, error.into_failure())
}

/// `rb_check_argc`, as binding-util.h writes it: `wrong number of arguments
/// (N for M)`.
fn check_argc(ruby: &Ruby, given: usize, expected: usize) -> Result<(), Error> {
    if given == expected {
        Ok(())
    } else {
        Err(Error::new(
            ruby.exception_arg_error(),
            check_argc_message(given, expected),
        ))
    }
}

/// The text of [`check_argc`]'s failure.
pub fn check_argc_message(given: usize, expected: usize) -> String {
    format!("wrong number of arguments ({given} for {expected})")
}

/// `rb_scan_args(argc, argv, "<required><optional>")`: the count rule, with
/// `rb_error_arity`'s messages.
fn scan_args(ruby: &Ruby, argv: &[Value], required: usize, optional: usize) -> Result<(), Error> {
    let given = argv.len();
    let outcome = if optional == 0 {
        binding::arity(given, required)
    } else {
        binding::arity_range(given, required, required + optional)
    };
    outcome.map_err(|error| binding::arg_error(ruby, error))
}

// --- Values -------------------------------------------------------------------

fn nil(ruby: &Ruby) -> Value {
    ruby.qnil().as_value()
}

fn int(ruby: &Ruby, n: i64) -> Value {
    ruby.integer_from_i64(n).as_value()
}

fn boolean(ruby: &Ruby, b: bool) -> Value {
    if b {
        ruby.qtrue().as_value()
    } else {
        ruby.qfalse().as_value()
    }
}

fn float(ruby: &Ruby, f: f64) -> Value {
    ruby.float_from_f64(f).as_value()
}

/// The argument at `i` as a value (an `o`), or nil.
fn value_at(ruby: &Ruby, args: &Args, i: usize) -> Value {
    args.value(i).unwrap_or_else(|| nil(ruby))
}

/// A flag argument (a `b`, already checked by the scan): true only for `true`,
/// nil and false read as false, and `default` when it was not given.
fn flag_at(argv: &[Value], i: usize, default: bool) -> bool {
    match argv.get(i) {
        Some(value) => value.as_raw() == rb_sys::ruby_special_consts::RUBY_Qtrue as VALUE,
        None => default,
    }
}

/// `NUM2INT` of an optional frame argument: nil (or none) is -1, and add/remove
/// clamp a negative frame to 0 (`clamp_frame`).
fn frame_position(value: Option<Value>) -> Result<i32, Error> {
    match value {
        Some(value) if !value.is_nil() => Ok(clamp_frame(binding::num2int(value)?)),
        _ => Ok(-1),
    }
}

/// `add_frame` and `remove_frame`: a negative position is the first frame.
pub fn clamp_frame(position: i32) -> i32 {
    position.max(0)
}

/// `C` strings are cut at the first NUL, as `const char*` reads them.
pub fn c_text(bytes: &[u8]) -> CString {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    CString::new(&bytes[..end]).expect("no NUL is left in the slice")
}

/// The bytes of a Ruby string, as the engine reads them. They are valid while
/// the string is, and no Ruby call runs while the host reads them.
fn bytes_of(text: &RString) -> &[u8] {
    // SAFETY: the string is alive for the borrow; the host does not call Ruby.
    unsafe { text.as_slice() }
}

/// `z`, or `s` in the scan: a string argument as a C string.
fn cstr_arg(args: &Args, i: usize) -> CString {
    match args.string(i) {
        Some(text) => c_text(bytes_of(&text)),
        None => CString::default(),
    }
}

/// `rb_obj_as_string` followed by the C string read (`objAsStringPtr`).
fn to_s_text(value: Value) -> Result<CString, Error> {
    let raw = value.as_raw();
    let text = binding::protect_raw(|| unsafe { rb_sys::rb_obj_as_string(raw) })?;
    let text = RString::from_value(text).expect("rb_obj_as_string returns a String");
    Ok(c_text(bytes_of(&text)))
}

/// `SafeStringValue`: the argument as a String, converted with `to_str` the way
/// `StringValue` does (a TypeError for anything else).
fn string_value(value: Value) -> Result<RString, Error> {
    let mut raw = value.as_raw();
    let text = binding::protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw) })?;
    Ok(RString::from_value(text).expect("rb_string_value returns a String"))
}

/// `rgssVer` (SharedState::rgssVersion).
fn rgss_version() -> i32 {
    unsafe { (engine::get().rgss_version)() }
}

/// `rb_iv_get(self, name)`: a slot the C++ keeps as an instance variable without
/// the `@` (bitmapInitProps: `rb_iv_set(self, "font", ...)`), nil when unset.
fn ivar(this: Value, name: &str) -> Result<Value, Error> {
    let raw = this.as_raw();
    let id = unsafe { rb_sys::rb_intern2(name.as_ptr() as *const c_char, name.len() as _) };
    binding::protect_raw(|| unsafe { rb_sys::rb_ivar_get(raw, id) })
}

/// `rb_iv_set(self, name, value)`: the same slots as [`ivar`].
fn set_ivar(this: Value, name: &str, value: Value) -> Result<(), Error> {
    let raw = this.as_raw();
    let value_raw = value.as_raw();
    let id = unsafe { rb_sys::rb_intern2(name.as_ptr() as *const c_char, name.len() as _) };
    binding::protect_raw(|| unsafe { rb_sys::rb_ivar_set(raw, id, value_raw) }).map(|_| ())
}

// --- Object references --------------------------------------------------------

/// `getPrivateData<Bitmap>`: the handle of the receiver, or `disposed bitmap`.
fn self_bitmap(ruby: &Ruby, this: Value) -> Result<BitmapId, Error> {
    match bitmap_data(this) {
        Some(bitmap) => Ok(bitmap),
        None => Err(disposed_of(ruby, this)),
    }
}

/// The handle a value holds, or `None` (`getPrivateData` without the raise).
fn bitmap_data(value: Value) -> Option<BitmapId> {
    // SAFETY: the type is a static of this module; a non-Bitmap answers NULL.
    let raw = unsafe { typed::data_of_type(value.as_raw(), BITMAP_TYPE.as_ptr()) };
    BitmapId::from_raw(raw)
}

/// `getPrivateDataCheck<Bitmap>`: an argument that is a Bitmap, or a TypeError.
/// `None` when the Bitmap holds no object (the C++ then skipped the call).
fn bitmap_arg(ruby: &Ruby, value: Value) -> Result<Option<BitmapId>, Error> {
    // SAFETY: the type is a static of this module.
    if !unsafe { typed::is_type(value.as_raw(), BITMAP_TYPE.as_ptr()) } {
        return Err(Error::new(
            ruby.exception_type_error(),
            format!("Can't convert {} into Bitmap", binding::class_name(value)),
        ));
    }
    Ok(bitmap_data(value))
}

/// `getPrivateDataCheck<Font>`: an argument that is a Font, or a TypeError. The
/// Font's host object id, or `None` when it holds none (`Font.allocate`): the
/// C++ read that as "no font" and skipped the call.
fn font_arg(ruby: &Ruby, value: Value) -> Result<Option<i32>, Error> {
    if !is_any_font(value) {
        return Err(Error::new(
            ruby.exception_type_error(),
            format!("Can't convert {} into Font", binding::class_name(value)),
        ));
    }
    Ok(font::object_id(value.as_raw()))
}

/// Whether `value` is a `Font` (subclasses included), holding an object or not.
fn is_any_font(value: Value) -> bool {
    // SAFETY: the Font type is a static of `crate::font`.
    unsafe { typed::is_type(value.as_raw(), font::data_type()) }
}

/// `getPrivateDataCheck<Rect>` read as an IntRect: x, y, width, height.
fn rect_of(ruby: &Ruby, value: Value) -> Result<[i32; 4], Error> {
    let object = binding::checked_object(ruby, value, Kind::Rect)?;
    let read = |index| values::get().channel(object, index) as i32;
    Ok([
        read(RECT_X),
        read(RECT_Y),
        read(RECT_WIDTH),
        read(RECT_HEIGHT),
    ])
}

/// `getPrivateDataCheck<Color>`: the host's Color object, whose values the
/// packets carry.
fn color_of(ruby: &Ruby, value: Value) -> Result<values::Handle, Error> {
    binding::checked_object(ruby, value, Kind::Color)
}

/// `MKXPZ_ETC_X`..`MKXPZ_ETC_HEIGHT`: the fields of a Rect (susanoo-host-etc.h).
const RECT_X: i32 = 0;
const RECT_Y: i32 = 1;
const RECT_WIDTH: i32 = 2;
const RECT_HEIGHT: i32 = 3;

/// The colour's channels as given (`colorValues`): what text packets carry.
fn color_values(color: values::Handle) -> [f64; 4] {
    std::array::from_fn(|index| values::get().channel(color, index as i32))
}

/// The colour's normalised form (`colorNorm`), which the pixel operations take:
/// `(channel / 255)` as the host's `Color` stores it, in `f32` then widened.
fn color_norm(color: values::Handle) -> [f64; 4] {
    std::array::from_fn(|index| {
        let channel = values::get().channel(color, index as i32);
        f64::from((channel / 255.0) as f32)
    })
}

/// `new Rect(x, y, w, h)` as a Ruby object.
fn new_rect(ruby: &Ruby, values: [i32; 4]) -> Result<Value, Error> {
    let floats = values.map(f64::from);
    let owned = values::get().make(Kind::Rect, Some(floats));
    wrap_value(ruby, "Rect", Kind::Rect, owned)
}

/// `new Color(r, g, b, a)` as a Ruby object.
fn new_color(ruby: &Ruby, values: [f64; 4]) -> Result<Value, Error> {
    let owned = values::get().make(Kind::Color, Some(values));
    wrap_value(ruby, "Color", Kind::Color, owned)
}

/// A new Ruby object of `class_name` holding `owned` (`wrapObject`): the class
/// is looked up as `rb_const_get(rb_cObject, ...)`, allocated without
/// `initialize`, and adopts the object.
fn wrap_value(
    ruby: &Ruby,
    class_name: &str,
    kind: Kind,
    owned: Option<values::Handle>,
) -> Result<Value, Error> {
    let class: RClass = match ruby.class_object().const_get(class_name) {
        Ok(class) => class,
        Err(error) => {
            if let Some(owned) = owned {
                // SAFETY: a fresh object from `make` that no Ruby object took.
                unsafe { values::get().destroy(owned) };
            }
            return Err(error);
        }
    };
    let class_raw = class.as_raw();
    let object = match binding::protect_raw(|| unsafe { rb_sys::rb_obj_alloc(class_raw) }) {
        Ok(object) => object,
        Err(error) => {
            if let Some(owned) = owned {
                // SAFETY: as above.
                unsafe { values::get().destroy(owned) };
            }
            return Err(error);
        }
    };
    // SAFETY: `object` is of `kind`'s class (it was just allocated from it),
    // and `owned` is a fresh object nobody else keeps; the allocator's default
    // was never handed to the host.
    unsafe { binding::adopt(object, kind, owned) };
    Ok(object)
}

// --- The host calls -----------------------------------------------------------

/// One request on the bitmap `id`, its failure kinded.
fn request_host(id: i32, packet: &Request) -> Result<Reply, BitmapError> {
    objects().run(id, packet).map_err(BitmapError::Mkxp)
}

/// One request on a bitmap, its failure kinded.
fn run(bitmap: BitmapId, packet: &Request) -> Result<Reply, BitmapError> {
    request_host(bitmap.id(), packet)
}

/// [`run`], the failure as the Ruby error it stands for.
fn call(ruby: &Ruby, bitmap: BitmapId, packet: &Request) -> Result<Reply, Error> {
    run(bitmap, packet).map_err(|error| failed(ruby, error))
}

/// The reply's `values[index]` of the `INFO` request of bitmap `id`.
fn info_of(id: i32, index: usize) -> i32 {
    request_host(id, &request(op::INFO))
        .map(|reply| reply.values[index] as i32)
        .unwrap_or(0)
}

/// The reply's `values[index]` of a bitmap's `INFO` request.
fn info(bitmap: BitmapId, index: usize) -> i32 {
    info_of(bitmap.id(), index)
}

/// A single query of the engine's Bitmap (`query`): `width`, `mega?` and so on.
fn query(ruby: &Ruby, bitmap: BitmapId, index: usize) -> Result<f64, Error> {
    Ok(call(ruby, bitmap, &request(op::INFO))?.values[index])
}

/// `isDisposed`: whether the host still has the bitmap.
fn alive(bitmap: BitmapId) -> bool {
    alive_id(bitmap.id())
}

/// [`alive`] for a host bitmap id.
fn alive_id(id: i32) -> bool {
    request_host(id, &request(op::ALIVE))
        .map(|reply| reply.values[0] != 0.0)
        .unwrap_or(false)
}

/// `getPrivateData`'s disposal check, after the receiver was read.
fn guard_alive(ruby: &Ruby, this: Value, bitmap: BitmapId) -> Result<(), Error> {
    if alive(bitmap) {
        Ok(())
    } else {
        Err(disposed_of(ruby, this))
    }
}

/// The bitmap's own `Font` object id (`0`: the engine's default font).
fn font_object(bitmap: BitmapId) -> i32 {
    font_object_of(bitmap.id())
}

/// [`font_object`] for a host bitmap id.
fn font_object_of(id: i32) -> i32 {
    request_host(id, &request(op::FONT))
        .map(|reply| reply.values[0] as i32)
        .unwrap_or(0)
}

/// `setInitFont` and `Bitmap#font=`: the bitmap's font becomes `font`.
fn set_font_object(bitmap: BitmapId, font: i32) -> Result<(), BitmapError> {
    set_font_object_of(bitmap.id(), font)
}

/// [`set_font_object`] for a host bitmap id.
fn set_font_object_of(id: i32, font: i32) -> Result<(), BitmapError> {
    let mut packet = request(op::SET_FONT);
    packet.source = font;
    request_host(id, &packet).map(|_| ())
}

/// The id the packets name for a font slot: the engine's default font when the
/// bitmap has no object of its own.
fn font_slot(font: i32) -> i32 {
    if font == 0 {
        objects().default_font()
    } else {
        font
    }
}

/// The `MKXPZ_TEXT_*` bits of a text packet: which font it is, and the two
/// configuration flags the host's text module reads.
fn text_flags(font: i32, hires_font: Option<i32>) -> i32 {
    let knobs = objects().knobs();
    let mut flags = 0;
    if font == 0 {
        flags |= TEXT_DEFAULT_FONT;
    }
    if hires_font == Some(0) {
        flags |= TEXT_HIRES_DEFAULT_FONT;
    }
    if knobs.font_outline_crop {
        flags |= TEXT_OUTLINE_CROP;
    }
    if knobs.font_kerning {
        flags |= TEXT_KERNING;
    }
    flags
}

/// The two colour sets of a text packet (`setColors`): the bitmap's font
/// colours as their objects hold them.
fn set_colors(packet: &mut Request, font: i32) -> Result<(), BitmapError> {
    let font = font_slot(font);
    let values = font::registry()
        .color(font, false)
        .ok_or_else(|| BitmapError::Mkxp(format!("no Font object {font}")))?;
    let outline = font::registry()
        .color(font, true)
        .ok_or_else(|| BitmapError::Mkxp(format!("no Font object {font}")))?;
    let (color, outline_color) = (color_values(values), color_values(outline));
    packet.values[..4].copy_from_slice(&color);
    packet.values[4..8].copy_from_slice(&outline_color);
    Ok(())
}

/// `new Font()` as a Ruby object, and its host object id (`bitmapInitProps`).
fn new_font(ruby: &Ruby) -> Result<(Value, i32), Error> {
    let class: RClass = ruby.class_object().const_get("Font")?;
    let object: Value = class.funcall("new", ())?;
    match font::object_id(object.as_raw()) {
        Some(id) => Ok((object, id)),
        None => Err(Error::new(
            ruby.exception_runtime_error(),
            "susanoo: Font.new made a Font with no object",
        )),
    }
}

/// A new Ruby Bitmap object of `class_name` holding the host bitmap `id`: what
/// `wrapObject` + `bitmapInitProps` did (`Graphics.snap_to_bitmap`, the hires
/// twin). The handle is owned by the new object from here.
fn wrap_bitmap(ruby: &Ruby, class_name: &str, id: i32) -> Result<Value, Error> {
    let handle = BitmapId::new(id);
    let class: RClass = match ruby.class_object().const_get(class_name) {
        Ok(class) => class,
        Err(error) => {
            release(handle);
            return Err(error);
        }
    };
    let class_raw = class.as_raw();
    let object = match binding::protect_raw(|| unsafe { rb_sys::rb_obj_alloc(class_raw) }) {
        Ok(object) => object,
        Err(error) => {
            release(handle);
            return Err(error);
        }
    };
    // SAFETY: the object is of `class_name`'s class (just allocated from it),
    // and `handle` is nobody else's; ownership passes to the Ruby object.
    unsafe { typed::adopt_type(object.as_raw(), BITMAP_TYPE.as_ptr(), handle.raw()) };
    init_props(ruby, object, handle)?;
    Ok(object)
}

/// Releases a handle nobody adopted (`destroy`, as the C++ `delete`d it).
fn release(bitmap: BitmapId) {
    let _ = objects().run(bitmap.id(), &request(op::FREE));
    // SAFETY: the caller owns the handle and gives it up here.
    drop(unsafe { Box::from_raw(bitmap.0.as_ptr()) });
}

/// `Bitmap.new(path)`: the host finds the file the name can mean (the engine's
/// `openRead` search: extension, case, the archives) and decodes it. The three
/// ways that goes are the C++ ones: no such file is `Errno::ENOENT` with the
/// name (the engine's `NoFileError`), a file that is found but cannot be read is
/// the `HostError` "Error loading image", and a decoder's error is its own.
fn load_bitmap(ruby: &Ruby, path: &CString) -> Result<BitmapId, Error> {
    let mut packet = request(op::LOAD_NAME);
    packet.text = path.as_ptr();
    packet.values[0] = f64::from(objects().frame_rate());
    let reply = objects()
        .run(0, &packet)
        .map_err(|message| failed(ruby, BitmapError::Mkxp(message)))?;
    if reply.values[1] == named::NO_FILE {
        return Err(crate::filesystem::no_file(ruby, path.as_bytes()));
    }
    if reply.values[1] == named::UNREADABLE {
        let shown = path.to_string_lossy().into_owned();
        return Err(failed(
            ruby,
            BitmapError::Host(format!("Error loading image '{shown}'")),
        ));
    }
    Ok(BitmapId::new(reply.values[0] as i32))
}

/// `Bitmap.new(width, height)`: the host makes the bitmap (and its hires
/// companion, when the configuration wants one).
fn create_bitmap(ruby: &Ruby, width: i32, height: i32) -> Result<BitmapId, Error> {
    let knobs = objects().knobs();
    let mut packet = request(op::CREATE);
    packet.rect[2] = width;
    packet.rect[3] = height;
    packet.values[1] = f64::from(i32::from(knobs.enable_hires));
    packet.values[2] = knobs.texture_scaling_factor;
    let id = objects()
        .run(0, &packet)
        .map_err(|message| failed(ruby, BitmapError::Mkxp(message)))?;
    Ok(BitmapId::new(id.values[0] as i32))
}

/// `new Bitmap(source, frame)`: a copy of the source's pixels (not a shared
/// handle). -2 copies every frame, -1 the current one.
fn clone_bitmap(ruby: &Ruby, source: BitmapId, frame: i32) -> Result<BitmapId, Error> {
    let mut packet = request(op::CLONE);
    packet.values[0] = f64::from(frame);
    let id = objects()
        .run(source.id(), &packet)
        .map_err(|message| failed(ruby, BitmapError::Mkxp(message)))?;
    Ok(BitmapId::new(id.values[0] as i32))
}

/// `Bitmap.new(path)`'s hires replacement (`Hires/<name>` with `enableHires`):
/// a second bitmap the host finds and loads, twinned with the first.
fn link_hires(ruby: &Ruby, bitmap: BitmapId, path: &CString) {
    let mut packet = request(op::HIRES_PATH);
    packet.text = path.as_ptr();
    packet.values[0] = f64::from(i32::from(objects().knobs().enable_hires));
    let Ok(reply) = objects().run(bitmap.id(), &packet) else {
        return;
    };
    if reply.text.is_null() {
        return;
    }
    // SAFETY: the host keeps the path alive until the next request.
    let replacement = unsafe { CStr::from_ptr(reply.text) };
    if replacement.is_empty() {
        return;
    }
    // A hires image that will not load is not fatal (`try { ... } catch`). The
    // name is copied first: the next request may overwrite the host's reply.
    let Ok(twin) = load_bitmap(ruby, &CString::from(replacement)) else {
        return;
    };
    let mut link = request(op::HIRES);
    link.source = twin.id();
    if request_host(bitmap.id(), &link).is_err() {
        release(twin);
    }
}

// --- Object lifetime ----------------------------------------------------------

/// `initialize`: a bitmap from a path (one argument) or from a size (two). The
/// Bitmap is adopted before its properties are made, as the C++ does.
fn initialize(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = if argv.len() == 1 {
        let args = binding::scan(ruby, argv, "s")?;
        let path = cstr_arg(&args, 0);
        let bitmap = load_bitmap(ruby, &path)?;
        link_hires(ruby, bitmap, &path);
        bitmap
    } else {
        let args = binding::scan(ruby, argv, "ii")?;
        create_bitmap(ruby, args.int(0), args.int(1))?
    };
    // SAFETY: the object is a `Bitmap` (its allocator made it), and the handle
    // is nobody else's; ownership passes to the Ruby object.
    unsafe { typed::adopt_type(this.as_raw(), BITMAP_TYPE.as_ptr(), bitmap.raw()) };
    init_props(ruby, this, bitmap)?;
    Ok(this)
}

/// `bitmapInitProps`: the Font (and the hires twin with its own Font) of a new
/// bitmap. The Font objects are Ruby's, so this runs Ruby: an exception comes
/// back as an error, and the adopted bitmap stays with the receiver (the GC
/// releases it).
fn init_props(ruby: &Ruby, this: Value, bitmap: BitmapId) -> Result<(), Error> {
    let (font_obj, font_id) = new_font(ruby)?;
    set_ivar(this, "font", font_obj)?;

    let hires = info(bitmap, info::HIRES);
    if hires != 0 {
        let (hires_font_obj, hires_font_id) = new_font(ruby)?;
        set_font_object_of(hires, hires_font_id).map_err(|error| failed(ruby, error))?;
        let hires_obj = wrap_bitmap(ruby, "Bitmap", hires)?;
        set_ivar(this, "hires", hires_obj)?;
        set_ivar(hires_obj, "font", hires_font_obj)?;
    }

    set_font_object(bitmap, font_id).map_err(|error| failed(ruby, error))?;
    Ok(())
}

/// `initialize_copy`: `rb_obj_init_copy`, then a copy of the pixels (not a shared
/// handle) with the source's font.
fn initialize_copy(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let orig = argv[0];
    let this_raw = this.as_raw();
    let orig_raw = orig.as_raw();
    binding::protect_raw(|| unsafe { rb_sys::rb_obj_init_copy(this_raw, orig_raw) })?;
    let source = match bitmap_data(orig) {
        Some(source) => source,
        None => return Err(disposed_of(ruby, orig)),
    };
    guard_alive(ruby, orig, source)?;
    let copy = clone_bitmap(ruby, source, -2)?;
    if let Err(error) = init_props(ruby, this, copy) {
        release(copy);
        return Err(error);
    }
    // `b->setFont(orig->getFont())`: the values of the source's font into the
    // copy's own font object (the two keep their identities).
    if let Err(error) = set_font_object(copy, font_object(source)) {
        release(copy);
        return Err(failed(ruby, error));
    }
    // SAFETY: as in `initialize`.
    unsafe { typed::adopt_type(this_raw, BITMAP_TYPE.as_ptr(), copy.raw()) };
    Ok(this)
}

/// `snap_to_bitmap([frame])`: a new object of the receiver's class, holding a
/// copy of the frame (-1 by default: the current one).
fn snap_to_bitmap(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 0, 1)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let position = match argv.first() {
        Some(value) if !value.is_nil() => binding::num2int(*value)?,
        _ => -1,
    };
    let copy = clone_bitmap(ruby, bitmap, position)?;
    let class_raw = this.class().as_raw();
    let object = match binding::protect_raw(|| unsafe { rb_sys::rb_obj_alloc(class_raw) }) {
        Ok(object) => object,
        Err(error) => {
            release(copy);
            return Err(error);
        }
    };
    // SAFETY: the object is of the receiver's class (just allocated from it),
    // and `copy` is nobody else's; ownership passes to the Ruby object.
    unsafe { typed::adopt_type(object.as_raw(), BITMAP_TYPE.as_ptr(), copy.raw()) };
    init_props(ruby, object, copy)?;
    Ok(object)
}

/// `dispose`: the host frees the pixels (and, with the lores twin, the hires
/// one), and every later method raises `disposed bitmap`. A second `dispose` is
/// harmless.
fn dispose(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    if let Some(bitmap) = bitmap_data(this) {
        let _ = run(bitmap, &request(op::FREE));
    }
    Ok(nil(ruby))
}

/// `disposed?`: true for an object with no bitmap, and for one the host has
/// freed (a `dispose`, the twin of a disposed lores bitmap, a `Graphics.reset`).
fn disposed(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let disposed = match bitmap_data(this) {
        Some(bitmap) => !alive(bitmap),
        None => true,
    };
    Ok(boolean(ruby, disposed))
}

// --- Size and rectangle -------------------------------------------------------

/// `width`: no arguments are read, so none are checked.
fn width(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(int(ruby, query(ruby, bitmap, info::WIDTH)? as i64))
}

fn height(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(int(ruby, query(ruby, bitmap, info::HEIGHT)? as i64))
}

/// `rect`: a new Rect of (0, 0, width, height).
fn rect(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let width = query(ruby, bitmap, info::WIDTH)? as i32;
    let height = query(ruby, bitmap, info::HEIGHT)? as i32;
    new_rect(ruby, [0, 0, width, height])
}

// --- Pixels -------------------------------------------------------------------

/// `blt(x, y, source, source_rect [, opacity])`. A source that holds no object
/// or is disposed is skipped (the C++ tested `src` before it read the
/// rectangle).
fn blt(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "iioo|i")?;
    let source = bitmap_arg(ruby, value_at(ruby, &args, 2))?;
    if let Some(source) = source.filter(|source| alive(*source)) {
        let rect = rect_of(ruby, value_at(ruby, &args, 3))?;
        let opacity = args.int_or(4, 255);
        let mut packet = request(op::BLIT);
        packet.source = source.id();
        packet.rect[0] = args.int(0);
        packet.rect[1] = args.int(1);
        packet.other = rect;
        packet.values[0] = f64::from(opacity);
        packet.values[3] = 1.0;
        call(ruby, bitmap, &packet)?;
    }
    Ok(this)
}

/// `stretch_blt(dest_rect, source, source_rect [, opacity])`.
fn stretch_blt(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "ooo|i")?;
    let source = bitmap_arg(ruby, value_at(ruby, &args, 1))?;
    if let Some(source) = source.filter(|source| alive(*source)) {
        let dest = rect_of(ruby, value_at(ruby, &args, 0))?;
        let src = rect_of(ruby, value_at(ruby, &args, 2))?;
        let opacity = args.int_or(3, 255);
        call(
            ruby,
            bitmap,
            &stretch_packet(source, dest, src, opacity, false, BLT_NORMAL),
        )?;
    }
    Ok(this)
}

/// The packet `blt`/`stretch_blt`/`_kgl_subtract_rect` share.
fn stretch_packet(
    source: BitmapId,
    dest: [i32; 4],
    src: [i32; 4],
    opacity: i32,
    smooth: bool,
    mode: i32,
) -> Request {
    let mut packet = request(op::BLIT);
    packet.source = source.id();
    packet.rect = dest;
    packet.other = src;
    packet.values[0] = f64::from(opacity);
    packet.values[1] = f64::from(i32::from(smooth));
    packet.values[2] = f64::from(mode);
    packet
}

/// `_kgl_subtract_rect(x, y, source, source_rect [, opacity])`: the destination
/// is `(x, y, |w|, |h|)` of the source rectangle.
fn kgl_subtract_rect(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "iioo|i")?;
    let source = bitmap_arg(ruby, value_at(ruby, &args, 2))?;
    if let Some(source) = source.filter(|source| alive(*source)) {
        let src = rect_of(ruby, value_at(ruby, &args, 3))?;
        let [dx, dy, dw, dh] = subtract_destination(args.int(0), args.int(1), src[2], src[3]);
        let opacity = args.int_or(4, 255);
        call(
            ruby,
            bitmap,
            &stretch_packet(
                source,
                [dx, dy, dw, dh],
                src,
                opacity,
                false,
                BLT_KGL_SUBTRACT,
            ),
        )?;
    }
    Ok(nil(ruby))
}

/// The destination of `_kgl_subtract_rect`: `(x, y, |w|, |h|)`, with C's `abs`
/// (`INT_MIN` stays negative, as it does on the engine's platforms).
pub fn subtract_destination(x: i32, y: i32, w: i32, h: i32) -> [i32; 4] {
    [x, y, w.wrapping_abs(), h.wrapping_abs()]
}

/// `fill_rect(x, y, w, h, color)` or `fill_rect(rect, color)`.
fn fill_rect(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let (rect, color) = if argv.len() == 2 {
        let args = binding::scan(ruby, argv, "oo")?;
        let rect = rect_of(ruby, value_at(ruby, &args, 0))?;
        let color = color_of(ruby, value_at(ruby, &args, 1))?;
        (rect, color)
    } else {
        let args = binding::scan(ruby, argv, "iiiio")?;
        let color = color_of(ruby, value_at(ruby, &args, 4))?;
        ([args.int(0), args.int(1), args.int(2), args.int(3)], color)
    };
    call(ruby, bitmap, &fill_packet(rect, color_norm(color)))?;
    Ok(this)
}

/// A `FILL` packet: the rectangle and the four normalised channels.
fn fill_packet(rect: [i32; 4], color: [f64; 4]) -> Request {
    let mut packet = request(op::FILL);
    packet.rect = rect;
    packet.values[..4].copy_from_slice(&color);
    packet
}

/// `gradient_fill_rect(rect, color1, color2 [, vertical])` or the four
/// coordinates in place of the rectangle.
fn gradient_fill_rect(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let (rect, color1, color2, vertical) = if argv.len() == 3 || argv.len() == 4 {
        let args = binding::scan(ruby, argv, "ooo|b")?;
        let rect = rect_of(ruby, value_at(ruby, &args, 0))?;
        let color1 = color_of(ruby, value_at(ruby, &args, 1))?;
        let color2 = color_of(ruby, value_at(ruby, &args, 2))?;
        (rect, color1, color2, flag_at(argv, 3, false))
    } else {
        let args = binding::scan(ruby, argv, "iiiioo|b")?;
        let color1 = color_of(ruby, value_at(ruby, &args, 4))?;
        let color2 = color_of(ruby, value_at(ruby, &args, 5))?;
        (
            [args.int(0), args.int(1), args.int(2), args.int(3)],
            color1,
            color2,
            flag_at(argv, 6, false),
        )
    };
    let mut packet = request(op::GRADIENT);
    packet.rect = rect;
    packet.values[..4].copy_from_slice(&color_norm(color1));
    packet.values[4..].copy_from_slice(&color_norm(color2));
    packet.source = i32::from(vertical);
    call(ruby, bitmap, &packet)?;
    Ok(this)
}

/// `clear_rect(rect)` or `clear_rect(x, y, w, h)`: `fillRect` with a zero
/// colour.
fn clear_rect(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let rect = if argv.len() == 1 {
        let args = binding::scan(ruby, argv, "o")?;
        rect_of(ruby, value_at(ruby, &args, 0))?
    } else {
        let args = binding::scan(ruby, argv, "iiii")?;
        [args.int(0), args.int(1), args.int(2), args.int(3)]
    };
    call(ruby, bitmap, &fill_packet(rect, [0.0; 4]))?;
    Ok(this)
}

/// `clear`: no arguments are read, so none are checked.
fn clear(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::CLEAR))?;
    Ok(this)
}

/// `get_pixel(x, y)`: a new Color.
fn get_pixel(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "ii")?;
    let mut packet = request(op::GET_PIXEL);
    packet.rect[0] = args.int(0);
    packet.rect[1] = args.int(1);
    let reply = call(ruby, bitmap, &packet)?;
    let rgba: [f64; 4] = std::array::from_fn(|index| reply.values[index]);
    new_color(ruby, rgba)
}

/// `set_pixel(x, y, color)`.
fn set_pixel(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "iio")?;
    let color = color_of(ruby, value_at(ruby, &args, 2))?;
    let mut packet = request(op::SET_PIXEL);
    packet.rect[0] = args.int(0);
    packet.rect[1] = args.int(1);
    packet.values[..4].copy_from_slice(&color_values(color));
    call(ruby, bitmap, &packet)?;
    Ok(this)
}

/// `hue_change(hue)`.
fn hue_change(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "i")?;
    let mut packet = request(op::HUE);
    packet.values[0] = f64::from(args.int(0));
    call(ruby, bitmap, &packet)?;
    Ok(this)
}

/// `blur`: no arguments are read, so none are checked. Returns nil.
fn blur(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::BLUR))?;
    Ok(nil(ruby))
}

/// `radial_blur(angle, divisions)`. Returns nil.
fn radial_blur(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "ii")?;
    let mut packet = request(op::RADIAL);
    packet.values[0] = f64::from(args.int(0));
    packet.values[1] = f64::from(args.int(1));
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

/// `hires`: the hires bitmap the Ruby object holds (no check).
fn get_hires(_ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    ivar(this, "hires")
}

/// `hires=(bitmap_or_nil)`: arity first, then the receiver, then the argument.
fn set_hires(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let value = argv[0];
    let hires = if value.is_nil() {
        None
    } else {
        bitmap_arg(ruby, value)?
    };
    if let Some(hires) = hires {
        guard_alive(ruby, value, hires)?;
    }
    let mut packet = request(op::HIRES);
    packet.source = hires.map_or(0, BitmapId::id);
    call(ruby, bitmap, &packet)?;
    set_ivar(this, "hires", value)?;
    Ok(value)
}

/// `font`: the Font object the bitmap holds. Raises when disposed.
fn get_font(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    if let Some(bitmap) = bitmap_data(this)
        && alive(bitmap)
    {
        return ivar(this, "font");
    }
    Err(disposed_of(ruby, this))
}

/// `font=(font)`: the bitmap's font takes the Font's values, and the Ruby Font
/// object the bitmap holds takes the name, size and style ivars of the new one.
/// A Font object with no data (`Font.allocate`) is returned untouched: the C++
/// tests the Font pointer before it copies anything.
fn set_font(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 1)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let value = argv[0];
    let font = font_arg(ruby, value)?;
    let Some(font) = font else {
        return Ok(value);
    };
    let own = font_object(bitmap);
    font::registry().assign_object(own, font);
    let own: Value = ivar(this, "font")?;
    let mut names = vec!["name", "size", "bold", "italic"];
    if rgss_version() >= 2 {
        names.push("shadow");
    }
    if rgss_version() >= 3 {
        names.push("outline");
    }
    for name in names {
        let copied = ivar(value, name)?;
        set_ivar(own, name, copied)?;
    }
    Ok(value)
}

// --- Text ---------------------------------------------------------------------

/// The rectangle of a `draw_text`: a `Rect` argument, or the four integers.
fn text_rect(ruby: &Ruby, args: &Args, rect_first: bool) -> Result<[i32; 4], Error> {
    if rect_first {
        rect_of(ruby, value_at(ruby, args, 0))
    } else {
        Ok([args.int(0), args.int(1), args.int(2), args.int(3)])
    }
}

/// `draw_text(rect, text [, align])` or `draw_text(x, y, w, h, text [, align])`.
/// From RGSS2 the text is `to_s`'d; before it must be a String (`z`).
fn draw_text(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let rgss2 = rgss_version() >= 2;
    let rect_first = argv.len() == 2 || argv.len() == 3;
    let (rect, text, align) = match (rect_first, rgss2) {
        (true, true) => {
            let args = binding::scan(ruby, argv, "oo|i")?;
            let text = to_s_text(value_at(ruby, &args, 1))?;
            (text_rect(ruby, &args, true)?, text, args.int_or(2, 0))
        }
        (true, false) => {
            let args = binding::scan(ruby, argv, "os|i")?;
            let text = cstr_arg(&args, 1);
            (text_rect(ruby, &args, true)?, text, args.int_or(2, 0))
        }
        (false, true) => {
            let args = binding::scan(ruby, argv, "iiiio|i")?;
            let text = to_s_text(value_at(ruby, &args, 4))?;
            (text_rect(ruby, &args, false)?, text, args.int_or(5, 0))
        }
        (false, false) => {
            let args = binding::scan(ruby, argv, "iiiis|i")?;
            let text = cstr_arg(&args, 4);
            (text_rect(ruby, &args, false)?, text, args.int_or(5, 0))
        }
    };
    draw_text_packet(ruby, bitmap, rect, &text, align, true)?;
    Ok(this)
}

/// The `TEXT` (and `TEXT_SIZE`) packet: the font slots, the flags and the two
/// colour sets. `with_hires` copies this bitmap's font into the hires twin's
/// font before the packet, as `drawText` always did.
fn draw_text_packet(
    ruby: &Ruby,
    bitmap: BitmapId,
    rect: [i32; 4],
    text: &CString,
    align: i32,
    with_hires: bool,
) -> Result<Reply, Error> {
    let font = font_object(bitmap);
    let mut hires_font = None;
    if with_hires {
        let hires = info(bitmap, info::HIRES);
        if hires != 0 {
            let hires_font_id = font_object_of(hires);
            font::registry().assign_object(hires_font_id, font);
            hires_font = Some(hires_font_id);
        }
    }
    let mut packet = request(if with_hires { op::TEXT } else { op::TEXT_SIZE });
    packet.source = font_slot(font);
    packet.rect = rect;
    packet.other[0] = hires_font.map_or(0, font_slot);
    packet.other[1] = align;
    packet.other[2] = text_flags(font, hires_font);
    packet.other[3] = objects().knobs().font_height_reporting;
    set_colors(&mut packet, font).map_err(|error| failed(ruby, error))?;
    packet.text = text.as_ptr();
    call(ruby, bitmap, &packet)
}

/// `text_size(text)`: a new Rect of the text's box.
fn text_size(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let text = if rgss_version() >= 2 {
        let args = binding::scan(ruby, argv, "o")?;
        to_s_text(value_at(ruby, &args, 0))?
    } else {
        let args = binding::scan(ruby, argv, "s")?;
        cstr_arg(&args, 0)
    };
    // The size is that of the primary font, as the engine always measured it:
    // no hires counterpart, no alignment.
    let reply = draw_text_packet(ruby, bitmap, [0; 4], &text, 0, false)?;
    let the_box: [i32; 4] = std::array::from_fn(|index| reply.values[index] as i32);
    new_rect(ruby, the_box)
}

// --- Raw pixels and files -----------------------------------------------------

/// `raw_data`: a binary String of width * height * 4 bytes. No arguments are
/// read, so none are checked.
fn raw_data(ruby: &Ruby, this: Value, _argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let width = query(ruby, bitmap, info::WIDTH)? as i32;
    let height = query(ruby, bitmap, info::HEIGHT)? as i32;
    let size = width.wrapping_mul(height).wrapping_mul(4);
    let raw = binding::protect_raw(|| unsafe {
        rb_sys::rb_str_new(ptr::null(), size as std::ffi::c_long)
    })?;
    let out = unsafe { rb_sys::RSTRING_PTR(raw.as_raw()) } as *mut u8;
    let mut packet = request(op::RAW);
    packet.result = out.cast();
    packet.length = size as usize;
    call(ruby, bitmap, &packet)?;
    Ok(raw)
}

/// `raw_data=(string)`: the pixels replaced by the string's bytes. The argument
/// is checked before the receiver.
fn set_raw_data(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 1, 0)?;
    let text = string_value(argv[0])?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let bytes = bytes_of(&text);
    let mut packet = request(op::REPLACE);
    packet.data = bytes.as_ptr().cast();
    packet.length = bytes.len();
    call(ruby, bitmap, &packet)?;
    Ok(this)
}

/// `to_file(path)`: the file the bitmap is written to. Returns nil.
fn to_file(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 1, 0)?;
    let path = string_value(argv[0])?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let path = c_text(bytes_of(&path));
    let mut packet = request(op::SAVE);
    packet.text = path.as_ptr();
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

// --- Animation ----------------------------------------------------------------

/// `mega?`: no arguments allowed.
fn mega(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(boolean(ruby, query(ruby, bitmap, info::MEGA)? != 0.0))
}

fn animated(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(boolean(ruby, query(ruby, bitmap, info::ANIMATED)? != 0.0))
}

/// `playing`: no arguments allowed.
fn get_playing(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(boolean(ruby, query(ruby, bitmap, info::PLAYING)? != 0.0))
}

/// `playing=(flag)`: plays or stops. The argument is read first. Returns nil.
fn set_playing(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::scan(ruby, argv, "b")?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let flag = flag_at(argv, 0, false);
    let op = if flag { op::PLAY } else { op::STOP };
    call(ruby, bitmap, &request(op))?;
    Ok(nil(ruby))
}

fn play(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::PLAY))?;
    Ok(nil(ruby))
}

fn stop(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::STOP))?;
    Ok(nil(ruby))
}

/// `goto_and_stop(frame)`: the argument is read first.
fn goto_and_stop(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let mut packet = request(op::SEEK);
    packet.values[0] = f64::from(args.int(0));
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

/// `goto_and_play(frame)`: the argument is read first.
fn goto_and_play(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let args = binding::scan(ruby, argv, "i")?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let mut packet = request(op::SEEK);
    packet.values[0] = f64::from(args.int(0));
    packet.values[1] = 1.0;
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

fn frame_count(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(int(ruby, query(ruby, bitmap, info::FRAMES)? as i64))
}

fn current_frame(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(int(ruby, query(ruby, bitmap, info::CURRENT_FRAME)? as i64))
}

/// `add_frame(source [, position])`: the source is checked as a Bitmap first;
/// one with no object is a disposed bitmap. Returns the new frame's index.
fn add_frame(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 1, 1)?;
    let source = match bitmap_arg(ruby, argv[0])? {
        Some(source) => source,
        None => return Err(disposed_of(ruby, argv[0])),
    };
    guard_alive(ruby, argv[0], source)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let position = frame_position(argv.get(1).copied())?;
    let mut packet = request(op::ADD_FRAME);
    packet.source = source.id();
    packet.values[0] = f64::from(position);
    packet.values[1] = f64::from(objects().frame_rate());
    let reply = call(ruby, bitmap, &packet)?;
    Ok(int(ruby, reply.values[0] as i64))
}

/// `remove_frame([position])`. Returns nil.
fn remove_frame(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 0, 1)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let position = frame_position(argv.first().copied())?;
    let mut packet = request(op::REMOVE_FRAME);
    packet.values[0] = f64::from(position);
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

/// `next_frame`: advances, and returns the new current frame.
fn next_frame(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::NEXT))?;
    Ok(int(ruby, query(ruby, bitmap, info::CURRENT_FRAME)? as i64))
}

/// `previous_frame`: steps back, and returns the new current frame.
fn previous_frame(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    call(ruby, bitmap, &request(op::PREVIOUS))?;
    Ok(int(ruby, query(ruby, bitmap, info::CURRENT_FRAME)? as i64))
}

/// `frame_rate`: a Float.
fn get_frame_rate(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(float(ruby, query(ruby, bitmap, info::FRAME_RATE)?))
}

/// `frame_rate=(fps)`: a Float as it is, otherwise an Integer. Returns nil.
fn set_frame_rate(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    scan_args(ruby, argv, 1, 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let fps = argv[0];
    let rate = match Float::from_value(fps) {
        Some(float) => float.to_f64(),
        None => f64::from(binding::num2int(fps)?),
    };
    let mut packet = request(op::FPS);
    packet.values[0] = rate;
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

/// `looping`: a Boolean.
fn get_looping(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    Ok(boolean(ruby, query(ruby, bitmap, info::LOOPING)? != 0.0))
}

/// `looping=(flag)`: returns the flag as the Boolean it is.
fn set_looping(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    binding::scan(ruby, argv, "b")?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let flag = flag_at(argv, 0, false);
    let mut packet = request(op::LOOP);
    packet.values[0] = f64::from(i32::from(flag));
    call(ruby, bitmap, &packet)?;
    Ok(boolean(ruby, flag))
}

// --- The KGL extensions -------------------------------------------------------

fn kgl_invert(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let mut packet = request(op::TAINT);
    packet.source = 1;
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

fn kgl_compress_alpha(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let mut packet = request(op::TAINT);
    packet.source = 2;
    call(ruby, bitmap, &packet)?;
    Ok(nil(ruby))
}

/// `_kgl_shadow_shader_h(x1, x2, y, soft)`: the engine's result as an Integer.
fn kgl_shadow_shader_h(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "iiib")?;
    let mut packet = request(op::TAINT);
    packet.source = 3;
    packet.rect[0] = args.int(0);
    packet.rect[1] = args.int(1);
    packet.rect[2] = args.int(2);
    packet.values[0] = f64::from(i32::from(flag_at(argv, 3, false)));
    let reply = call(ruby, bitmap, &packet)?;
    Ok(int(ruby, reply.values[0] as i64))
}

/// `_kgl_shadow_shader_v(y1, y2, x, wall, soft)`.
fn kgl_shadow_shader_v(ruby: &Ruby, this: Value, argv: &[Value]) -> Result<Value, Error> {
    let bitmap = self_bitmap(ruby, this)?;
    guard_alive(ruby, this, bitmap)?;
    let args = binding::scan(ruby, argv, "iiibb")?;
    let mut packet = request(op::TAINT);
    packet.source = 4;
    packet.rect[0] = args.int(0);
    packet.rect[1] = args.int(1);
    packet.rect[2] = args.int(2);
    packet.values[0] = f64::from(i32::from(flag_at(argv, 3, false)));
    packet.values[1] = f64::from(i32::from(flag_at(argv, 4, false)));
    let reply = call(ruby, bitmap, &packet)?;
    Ok(int(ruby, reply.values[0] as i64))
}

/// `Bitmap.max_size`: no arguments allowed.
fn max_size(ruby: &Ruby, _this: Value, argv: &[Value]) -> Result<Value, Error> {
    check_argc(ruby, argv.len(), 0)?;
    let reply = objects()
        .run(0, &request(op::INFO))
        .map_err(|message| failed(ruby, BitmapError::Mkxp(message)))?;
    Ok(int(ruby, reply.values[info::WIDTH] as i64))
}

// --- Definition ---------------------------------------------------------------

/// Defines the `Bitmap` class, its allocator and its methods: what the engine's
/// `bitmapBindingInit` and `bitmap-binding.cpp` did. The engine calls this in
/// the place `bitmapBindingInit` had, after `Font` (which it makes while it
/// starts) and before the scene classes.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let bitmap = ruby.define_class("Bitmap", ruby.class_object())?;
    // SAFETY: the class lives in the running VM; the allocator answers a Bitmap
    // that holds no bitmap yet.
    unsafe { rb_sys::rb_define_alloc_func(bitmap.as_raw(), Some(allocate_bitmap)) };

    bitmap.define_method("initialize", method!(initialize, -1))?;
    bitmap.define_method("initialize_copy", method!(initialize_copy, -1))?;
    bitmap.define_method("dispose", method!(dispose, -1))?;
    bitmap.define_method("disposed?", method!(disposed, -1))?;
    bitmap.define_method("width", method!(width, -1))?;
    bitmap.define_method("height", method!(height, -1))?;
    bitmap.define_method("rect", method!(rect, -1))?;
    bitmap.define_method("hires", method!(get_hires, -1))?;
    bitmap.define_method("hires=", method!(set_hires, -1))?;
    bitmap.define_method("blt", method!(blt, -1))?;
    bitmap.define_method("stretch_blt", method!(stretch_blt, -1))?;
    bitmap.define_method("fill_rect", method!(fill_rect, -1))?;
    bitmap.define_method("clear", method!(clear, -1))?;
    bitmap.define_method("get_pixel", method!(get_pixel, -1))?;
    bitmap.define_method("set_pixel", method!(set_pixel, -1))?;
    bitmap.define_method("hue_change", method!(hue_change, -1))?;
    bitmap.define_method("draw_text", method!(draw_text, -1))?;
    bitmap.define_method("text_size", method!(text_size, -1))?;
    bitmap.define_method("raw_data", method!(raw_data, -1))?;
    bitmap.define_method("raw_data=", method!(set_raw_data, -1))?;
    bitmap.define_method("to_file", method!(to_file, -1))?;
    bitmap.define_method("gradient_fill_rect", method!(gradient_fill_rect, -1))?;
    bitmap.define_method("clear_rect", method!(clear_rect, -1))?;
    bitmap.define_method("blur", method!(blur, -1))?;
    bitmap.define_method("radial_blur", method!(radial_blur, -1))?;
    bitmap.define_method("mega?", method!(mega, -1))?;
    bitmap.define_singleton_method("max_size", method!(max_size, -1))?;
    bitmap.define_method("animated?", method!(animated, -1))?;
    bitmap.define_method("playing", method!(get_playing, -1))?;
    bitmap.define_method("playing=", method!(set_playing, -1))?;
    bitmap.define_method("play", method!(play, -1))?;
    bitmap.define_method("stop", method!(stop, -1))?;
    bitmap.define_method("goto_and_stop", method!(goto_and_stop, -1))?;
    bitmap.define_method("goto_and_play", method!(goto_and_play, -1))?;
    bitmap.define_method("frame_count", method!(frame_count, -1))?;
    bitmap.define_method("current_frame", method!(current_frame, -1))?;
    bitmap.define_method("add_frame", method!(add_frame, -1))?;
    bitmap.define_method("remove_frame", method!(remove_frame, -1))?;
    bitmap.define_method("next_frame", method!(next_frame, -1))?;
    bitmap.define_method("previous_frame", method!(previous_frame, -1))?;
    bitmap.define_method("frame_rate", method!(get_frame_rate, -1))?;
    bitmap.define_method("frame_rate=", method!(set_frame_rate, -1))?;
    bitmap.define_method("looping", method!(get_looping, -1))?;
    bitmap.define_method("looping=", method!(set_looping, -1))?;
    bitmap.define_method("snap_to_bitmap", method!(snap_to_bitmap, -1))?;
    bitmap.define_method("font", method!(get_font, -1))?;
    bitmap.define_method("font=", method!(set_font, -1))?;
    bitmap.define_method("_kgl_invert", method!(kgl_invert, -1))?;
    bitmap.define_method("_kgl_compress_alpha", method!(kgl_compress_alpha, -1))?;
    bitmap.define_method("_kgl_subtract_rect", method!(kgl_subtract_rect, -1))?;
    bitmap.define_method("_kgl_shadow_shader_h", method!(kgl_shadow_shader_h, -1))?;
    bitmap.define_method("_kgl_shadow_shader_v", method!(kgl_shadow_shader_v, -1))?;
    Ok(())
}

/// `Graphics.snap_to_bitmap`: a new Ruby Bitmap holding the host bitmap `id`,
/// already given its ivars (`wrapObject` + `bitmapInitProps`).
pub fn wrap_snapshot(ruby: &Ruby, id: i32) -> Result<Value, Error> {
    wrap_bitmap(ruby, "Bitmap", id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The payload is the engine's `Bitmap` (`bitmap.h`): one `int id` and
    /// nothing else. A field added here, or a different pointer width on the
    /// C++ side, breaks the `Bitmap *` a scene element holds.
    #[test]
    fn the_handle_is_the_engines_bitmap() {
        assert_eq!(size_of::<BitmapHandle>(), size_of::<i32>());
        assert_eq!(offset_of!(BitmapHandle, id), 0);
    }

    /// The typed data is `Bitmap`'s: `raiseDisposedAccess` reads that name back
    /// as "disposed bitmap", and the free function is this module's.
    #[test]
    fn the_type_is_the_bitmap_class() {
        let data_type = data_type();
        // SAFETY: the type is a static this test owns; Ruby only reads it.
        let data = unsafe { &*data_type };
        // SAFETY: `wrap_struct_name` is the NUL-terminated literal above.
        let name = unsafe { std::ffi::CStr::from_ptr(data.wrap_struct_name) };
        assert_eq!(name.to_str().unwrap(), "Bitmap");
        assert!(data.parent.is_null());
        assert_eq!(data.flags, 0);
        assert!(data.function.dmark.is_none(), "a Bitmap holds no VALUE");
        assert!(data.function.dfree.is_some(), "the host bitmap is released");
        assert!(data.function.dsize.is_none());
        assert_ne!(
            data_type,
            typed::data_type(Kind::Color).as_ptr(),
            "a Bitmap is not a Color"
        );
    }

    /// `MkxpzBitmapRequest`/`MkxpzBitmapReply` are the engine header's structs
    /// (the old host ABI): the packet a C++ facade sends is the one this module
    /// builds.
    #[test]
    fn the_packets_are_the_headers() {
        assert_eq!(size_of::<Request>(), 144, "MkxpzBitmapRequest");
        assert_eq!(size_of::<Reply>(), 136, "MkxpzBitmapReply");
        assert_eq!(offset_of!(Request, op), 0);
        assert_eq!(offset_of!(Request, source), 4);
        assert_eq!(offset_of!(Request, rect), 8);
        assert_eq!(offset_of!(Request, other), 24);
        assert_eq!(offset_of!(Request, values), 40);
        assert_eq!(offset_of!(Request, now), 104);
        assert_eq!(offset_of!(Reply, values), 0);
        assert_eq!(offset_of!(Reply, text), 128);
    }

    /// `MkxpzBitmapOp`'s numbers, which the C++ facade and the store share.
    #[test]
    fn the_ops_are_the_headers_numbers() {
        assert_eq!(op::CREATE, 0);
        assert_eq!(op::INFO, 4);
        assert_eq!(op::TEXT, 19);
        assert_eq!(op::HIRES, 30);
        assert_eq!(op::HIRES_PATH, 35);
        assert_eq!(op::UPDATE_ALL, 38);
        assert_eq!(op::ALIVE, 39);
        assert_eq!(op::DISPOSE_ALL, 40);
        assert_eq!(op::FONT, 41);
        assert_eq!(op::SET_FONT, 42);
        assert_eq!(op::LOAD_NAME, 43);
    }

    #[test]
    fn argument_count_messages_match_the_cpp() {
        // rb_check_argc: "(N for M)".
        assert_eq!(
            check_argc_message(1, 0),
            "wrong number of arguments (1 for 0)"
        );
        assert_eq!(
            check_argc_message(0, 1),
            "wrong number of arguments (0 for 1)"
        );
        // rb_error_arity is shared with the rest of the crate.
        assert_eq!(
            binding::arity_range(2, 0, 1).unwrap_err().message(),
            "wrong number of arguments (given 2, expected 0..1)"
        );
    }

    #[test]
    fn a_negative_frame_is_the_first_one() {
        assert_eq!(clamp_frame(-3), 0);
        assert_eq!(clamp_frame(0), 0);
        assert_eq!(clamp_frame(4), 4);
    }

    #[test]
    fn c_strings_stop_at_the_first_nul() {
        assert_eq!(c_text(b"abc").as_bytes(), b"abc");
        assert_eq!(c_text(b"ab\0cd").as_bytes(), b"ab");
        assert_eq!(c_text(b"\0").as_bytes(), b"");
        assert_eq!(c_text(b"").as_bytes(), b"");
    }

    #[test]
    fn kgl_subtract_uses_the_absolute_size() {
        assert_eq!(subtract_destination(3, 4, -5, 6), [3, 4, 5, 6]);
        assert_eq!(subtract_destination(0, 0, 2, -2), [0, 0, 2, 2]);
        // C's abs(INT_MIN) is INT_MIN; wrapping_abs keeps that.
        assert_eq!(subtract_destination(0, 0, i32::MIN, 1)[2], i32::MIN);
    }

    #[test]
    fn the_disposed_message_is_the_engines() {
        assert_eq!(binding::disposed_message("Bitmap"), "disposed bitmap");
        // raiseDisposedAccess lowercases the first letter of the class name, so
        // a subclass of Bitmap names itself.
        assert_eq!(
            binding::disposed_message("TileBitmap"),
            "disposed tileBitmap"
        );
    }

    /// The text bits are the engine header's.
    #[test]
    fn the_text_flags_are_the_headers_numbers() {
        assert_eq!(TEXT_DEFAULT_FONT, 1);
        assert_eq!(TEXT_HIRES_DEFAULT_FONT, 2);
        assert_eq!(TEXT_OUTLINE_CROP, 4);
        assert_eq!(TEXT_KERNING, 8);
    }
}
