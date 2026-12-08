//! The typed data and the allocators of `Color`, `Tone`, `Rect` and `Table`,
//! owned by Rust (`binding/value-types.cpp` had them before).
//!
//! A Ruby object of one of the four classes carries a host handle
//! ([`crate::values::Handle`]) in its typed data: the allocator makes the
//! default object through [`ValueObjects::make`], the free function releases it
//! through [`ValueObjects::destroy`], and everything in between reads and
//! writes it through [`ValueObjects`]. The `rb_data_type_t` is a static here,
//! one per class, and is also the identity `rb_typeddata_is_kind_of` checks —
//! which is why the engine's C++ asks for the pointers
//! (`MkxpzHostRuby.valueDataType`): its font binding wraps its own `Color`
//! objects as ivars, and they must be *these* class types, not a second
//! struct with the same name.
//!
//! **The pointer may be borrowed.** The engine's scene elements hold the same
//! addresses the typed data does (`Sprite::srcRect`, `Tilemap::mapData`); the
//! Ruby object is the only owner, but the engine reads through the pointer
//! every frame. Replacing the typed data of such an object therefore frees an
//! object the engine still points at. The rule:
//!
//! - [`adopt_raw`] may *replace* a non-null pointer only when it came from this
//!   class's allocator and was never handed to the engine (a fresh
//!   `Object#allocate`, or `_load`'s `rb_obj_alloc`);
//! - a value object that may be attached is *updated in place* (see
//!   [`crate::binding::init_copy`], which copies into the existing object
//!   instead of adopting a new one).
//!
//! The four classes are defined by [`define_values`], before the engine's font
//! binding runs (it looks `Color` up while it starts). Their methods come
//! later, in [`crate::etc::define`] and [`crate::table::define`], as before.
//!
//! `Font` is typed data of this module's kind too, but not one of the four:
//! its payload is the engine's `Font` object (`crate::font`) and its free
//! function is that module's, so the pieces they share are the generic ones
//! here ([`DataType::new`], [`is_type`], [`data_of_type`], [`adopt_type`],
//! [`wrap_property`]).
//!
//! Ruby's RAPI is 3.1 here (mkxp-z's fork), and RAPI has no setter for a typed
//! data object's pointer: `RTYPEDDATA_DATA(obj) = p` is a macro. [`adopt_raw`]
//! (and, for a type of its own, [`adopt_type`]) therefore writes the field
//! through the `RTypedData` layout rb-sys generates from that version's
//! headers, and checks the write against rb-sys's own stable getter
//! (`RTYPEDDATA_GET_DATA`) whenever debug assertions are on. The engine and this
//! crate are built against the same Ruby, so the two can only disagree if the
//! whole workspace is rebuilt against another one.

use std::ffi::c_void;

use magnus::rb_sys::AsRawValue;
use magnus::{Error, Ruby};
use rb_sys::VALUE;

use crate::engine::Kind;
use crate::values::{Handle, try_get};

/// A `rb_data_type_t` that can live in a `static`: it is written once, before
/// the VM uses it, and never mutated.
pub struct DataType(rb_sys::rb_data_type_t);

// SAFETY: the value is a constant, produced at compile time and never written
// after the program starts; Ruby reads it. The raw pointers it holds are to
// statics.
unsafe impl Sync for DataType {}

impl DataType {
    /// The type Ruby's C API takes.
    pub fn as_ptr(&self) -> *const rb_sys::rb_data_type_t {
        &self.0
    }

    /// A typed data for a class whose objects are Rust's, with `name` as
    /// `wrap_struct_name` (`raiseDisposedAccess` reads it: `disposed font`) and
    /// `free` as the `RUBY_DATA_FUNC`.
    ///
    /// `const`, so the type of a class that is not one of the four value
    /// classes can be a `static` of its own ([`crate::font::data_type`]).
    pub const fn new(name: &'static [u8], free: unsafe extern "C" fn(*mut c_void)) -> DataType {
        DataType(rb_sys::rb_data_type_t {
            wrap_struct_name: name.as_ptr().cast(),
            function: rb_sys::rb_data_type_struct__bindgen_ty_1 {
                dmark: None,
                dfree: Some(free),
                dsize: None,
                dcompact: None,
                reserved: [std::ptr::null_mut(); 1],
            },
            parent: std::ptr::null(),
            data: std::ptr::null_mut(),
            flags: 0,
        })
    }
}

/// The `NUL`-terminated names, as `wrap_struct_name` wants them: the class
/// names, which `raiseDisposedAccess` turns into `disposed color` and so on.
static NAMES: [&[u8]; 4] = [b"Color\0", b"Tone\0", b"Rect\0", b"Table\0"];

/// One `rb_data_type_t` per class: `rb_typeddata_is_kind_of` compares the
/// pointer, so four distinct types are what tell a Ruby `Color` from a `Rect`.
macro_rules! data_type {
    ($name:ident, $index:expr, $free:ident) => {
        pub static $name: DataType = DataType::new(NAMES[$index], $free);
    };
}

/// Aborts instead of unwinding into Ruby: a free function runs from the GC and
/// an allocator from `rb_obj_alloc`, and neither may see a Rust panic cross a
/// C frame.
fn guarded<T>(body: impl FnOnce() -> T, what: &str) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("susanoo: the {what} of a value class panicked");
            std::process::abort()
        }
    }
}

/// Releases the object a Ruby object held (`RUBY_DATA_FUNC`). The kind is the
/// one the type belongs to, so the handle needs no check beyond liveness.
macro_rules! free_fn {
    ($name:ident, $kind:expr) => {
        /// # Safety
        /// `data` is a handle from this class's allocator, `make` or `adopt`,
        /// and it is released exactly once: Ruby calls the free function when
        /// the object is collected, and nothing else releases that object.
        unsafe extern "C" fn $name(data: *mut c_void) {
            if data.is_null() {
                return;
            }
            guarded(
                || {
                    let kind = $kind;
                    // SAFETY: the caller's contract; the type is this class's.
                    let object = unsafe { Handle::from_raw(kind, data) };
                    if let (Some(object), Some(values)) = (object, try_get()) {
                        // SAFETY: the free function's contract: `data` is this
                        // class's object, owned by the dying Ruby object, and
                        // this is its one release.
                        unsafe { values.destroy(object) }
                    }
                },
                "free function",
            );
        }
    };
}

free_fn!(free_color, Kind::Color);
free_fn!(free_tone, Kind::Tone);
free_fn!(free_rect, Kind::Rect);
free_fn!(free_table, Kind::Table);

data_type!(COLOR_TYPE, 0, free_color);
data_type!(TONE_TYPE, 1, free_tone);
data_type!(RECT_TYPE, 2, free_rect);
data_type!(TABLE_TYPE, 3, free_table);

/// The `rb_data_type_t` of one of the four classes, for the engine's own
/// binding (`MkxpzHostRuby.valueDataType`).
pub fn data_type(kind: Kind) -> &'static DataType {
    match kind {
        Kind::Color => &COLOR_TYPE,
        Kind::Tone => &TONE_TYPE,
        Kind::Rect => &RECT_TYPE,
        Kind::Table => &TABLE_TYPE,
    }
}

/// `rb_typeddata_is_kind_of`: whether `value` is an instance of the class,
/// subclass included, and carries this class's typed data.
pub fn is_kind(value: VALUE, kind: Kind) -> bool {
    // SAFETY: the four types are statics of this module.
    unsafe { is_type(value, data_type(kind).as_ptr()) }
}

/// [`is_kind`] for a type that is not one of the four ([`DataType::new`]).
///
/// # Safety
/// `data_type` must be a live `rb_data_type_t` (a static, as the four are and
/// as `crate::font::data_type` is).
pub unsafe fn is_type(value: VALUE, data_type: *const rb_sys::rb_data_type_t) -> bool {
    // SAFETY: the caller's contract; Ruby only reads the type. A non-typed-data
    // value answers false, as the macro does.
    unsafe { rb_sys::rb_typeddata_is_kind_of(value, data_type) != 0 }
}

/// `RTYPEDDATA_DATA`: the object `value` holds, or NULL when it is of the right
/// class but holds nothing (`Object#allocate`d and never initialised, or
/// disposed). `NULL` for a value of another class.
pub fn data_of(value: VALUE, kind: Kind) -> *mut c_void {
    // SAFETY: as in `is_kind`.
    unsafe { data_of_type(value, data_type(kind).as_ptr()) }
}

/// [`data_of`] for a type that is not one of the four.
///
/// # Safety
/// As [`is_type`].
pub unsafe fn data_of_type(value: VALUE, data_type: *const rb_sys::rb_data_type_t) -> *mut c_void {
    // SAFETY: the caller's contract.
    if !unsafe { is_type(value, data_type) } {
        return std::ptr::null_mut();
    }
    // SAFETY: a typed-data object of the class, checked just above.
    unsafe { rb_sys::RTYPEDDATA_GET_DATA(value) }
}

/// The handle `value` holds, if it holds one.
pub fn handle_of(value: VALUE, kind: Kind) -> Option<Handle> {
    let data = data_of(value, kind);
    // SAFETY: the pointer is this object's own typed data, and the object is
    // alive for as long as the caller holds the Ruby value.
    unsafe { Handle::from_raw(kind, data) }
}

/// `setPrivateData`: `value` holds `object`, and the object it held before is
/// released (unless it is the same one). A NULL object empties it.
///
/// # Safety
/// `value` must be an instance of the class `kind` names (the callers have
/// just checked with [`is_kind`], or looked the class up by name), and
/// `object` must be a handle nobody else owns — ownership passes to the Ruby
/// object. Replacing a non-null pointer also frees the old object, so the old
/// one must never have been handed to the engine: a value object the scene
/// layer borrows is updated in place instead (see the module note).
// `RTYPEDDATA_DATA(obj) = p` has no function form in RAPI and rb-sys exposes
// the field only through the (deprecated) internal struct; its `stable`
// counterpart is opaque. This is the one place the layout is touched.
#[allow(deprecated)]
pub unsafe fn adopt_raw(value: VALUE, kind: Kind, object: *mut c_void) {
    debug_assert!(
        is_kind(value, kind),
        "adopt_raw on something that is not a {}",
        kind.name()
    );
    // SAFETY: the caller's contract: a typed-data object of the class.
    unsafe { adopt_type(value, data_type(kind).as_ptr(), object) }
}

/// [`adopt_raw`] for a type that is not one of the four: `value` holds
/// `object`, and the object it held before is released unless it is the same
/// one.
///
/// # Safety
/// `value` must be an instance of the class `data_type` belongs to, and
/// `object` must be a handle nobody else owns — ownership passes to the Ruby
/// object.
#[allow(deprecated)]
pub unsafe fn adopt_type(
    value: VALUE,
    data_type: *const rb_sys::rb_data_type_t,
    object: *mut c_void,
) {
    debug_assert!(
        // SAFETY: the caller's contract (a live type static).
        unsafe { is_type(value, data_type) },
        "adopt_type on a value of another type"
    );
    // SAFETY: the caller's contract: a typed-data object of the class.
    unsafe {
        let old = rb_sys::RTYPEDDATA_GET_DATA(value);
        if !old.is_null()
            && old != object
            && let Some(dfree) = (*rb_sys::RTYPEDDATA_TYPE(value)).function.dfree
        {
            dfree(old);
        }
        // `RTYPEDDATA_DATA(value) = object`, which rb-sys exposes as a getter
        // only: this is the 3.1 struct from its own bindings (see the note at
        // the top of the file). Reading it back through rb-sys's stable getter
        // is the cross-check that the layout is the linked Ruby's.
        let typed = value as *mut rb_sys::RTypedData;
        (*typed).data = object;
        debug_assert_eq!(
            rb_sys::RTYPEDDATA_GET_DATA(value),
            object,
            "the RTypedData layout is not this Ruby's"
        );
    }
}

/// `wrapProperty` (`binding-util.h`): a new Ruby object of `class_name`, whose
/// typed data is `data_type` and which holds `object`, becomes the receiver's
/// ivar `name`.
///
/// `object`'s ownership passes to the new Ruby object: its free function
/// releases it, so it must not be released twice. The class is looked up by
/// name (`rb_const_get(rb_cObject, ...)`), as `wrapObject` did; a VM without
/// it raises `NameError`, as that call did.
///
/// # Safety
/// As [`adopt_type`] for `data_type` and `object`: a live type static, and an
/// object nobody else owns and nothing else releases.
pub unsafe fn wrap_property(
    receiver: VALUE,
    class_name: &str,
    data_type: *const rb_sys::rb_data_type_t,
    object: *mut c_void,
    name: &str,
) -> Result<(), Error> {
    let (class_name, name) = (
        std::ffi::CString::new(class_name).unwrap_or_default(),
        std::ffi::CString::new(name).unwrap_or_default(),
    );
    crate::binding::protect_raw(|| {
        // SAFETY: the two C strings live for the call; the class and the type
        // belong together (the caller's contract), and the new object owns
        // `object`.
        unsafe {
            let klass =
                rb_sys::rb_const_get(rb_sys::rb_cObject, rb_sys::rb_intern(class_name.as_ptr()));
            let wrapped = rb_sys::rb_data_typed_object_wrap(klass, object, data_type);
            rb_sys::rb_ivar_set(receiver, rb_sys::rb_intern(name.as_ptr()), wrapped);
            rb_sys::ruby_special_consts::RUBY_Qnil as VALUE
        }
    })
    .map(|_| ())
}

/// `setPrivateData` for a handle.
///
/// # Safety
/// As [`adopt_raw`]; the handle's ownership passes to the Ruby object.
pub unsafe fn adopt(value: VALUE, object: Handle) {
    // SAFETY: the caller's contract.
    unsafe { adopt_raw(value, object.kind(), object.raw()) };
}

/// `allocateColor` and the three others: the class's default object.
macro_rules! allocator {
    ($name:ident, $kind:expr, $type:ident) => {
        /// # Safety
        /// Called by Ruby's allocator protocol with a class of this type;
        /// nothing else calls it.
        unsafe extern "C" fn $name(klass: VALUE) -> VALUE {
            guarded(
                || {
                    let kind = $kind;
                    let object = try_get()
                        .and_then(|values| values.make(kind, None))
                        // SAFETY: the object is owned by the new Ruby object,
                        // which lives for as long as this pointer is used.
                        .map_or(std::ptr::null_mut(), |object| unsafe { object.raw() });
                    // SAFETY: the class and the static type belong together;
                    // the object, if any, is owned by the new Ruby object.
                    unsafe { rb_sys::rb_data_typed_object_wrap(klass, object, $type.as_ptr()) }
                },
                "allocator",
            )
        }
    };
}

allocator!(allocate_color, Kind::Color, COLOR_TYPE);
allocator!(allocate_tone, Kind::Tone, TONE_TYPE);
allocator!(allocate_rect, Kind::Rect, RECT_TYPE);
allocator!(allocate_table, Kind::Table, TABLE_TYPE);

/// Defines `Color`, `Tone`, `Rect` and `Table` and installs their allocators,
/// in the order `valueTypesInit` did.
///
/// The engine calls this before its font binding (`valueTypesInit`'s position
/// in `mriBindingInit`): `fontBindingInit` wraps its `Color` objects as ivars,
/// which needs the class and its typed data to exist.
pub fn define_values(ruby: &Ruby) -> Result<(), Error> {
    // One array, so the order is visible: Color, Tone, Rect, Table.
    let classes = [
        (
            "Color",
            allocate_color as unsafe extern "C" fn(VALUE) -> VALUE,
        ),
        ("Tone", allocate_tone as _),
        ("Rect", allocate_rect as _),
        ("Table", allocate_table as _),
    ];
    for (name, allocate) in classes {
        let class = ruby.define_class(name, ruby.class_object())?;
        // SAFETY: the class lives in the running VM; the allocator answers an
        // object of that class with the class's typed data.
        unsafe { rb_sys::rb_define_alloc_func(class.as_raw(), Some(allocate)) };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the class identity depends on: four distinct types, each with the
    /// class name Ruby reads back (`raiseDisposedAccess`) and no parent, as
    /// `DEF_TYPE_CUSTOMFREE` made them in C++.
    #[test]
    fn the_types_are_the_four_classes() {
        let mut seen = Vec::new();
        for kind in Kind::ALL {
            let data = data_type(kind);
            // SAFETY: a static this test owns.
            let name = unsafe { std::ffi::CStr::from_ptr(data.0.wrap_struct_name) };
            assert_eq!(
                name.to_str().unwrap(),
                kind.name(),
                "what raiseDisposedAccess reads"
            );
            assert!(data.0.parent.is_null());
            assert_eq!(data.0.flags, 0);
            assert!(data.0.function.dmark.is_none(), "a value holds no VALUE");
            assert!(data.0.function.dfree.is_some(), "the host object is freed");
            assert!(data.0.function.dsize.is_none());
            seen.push(data.as_ptr() as usize);
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 4, "one type per class");
    }
}
