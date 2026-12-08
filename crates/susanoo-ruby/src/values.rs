//! What the Ruby value classes ask of the engine's objects, without the
//! engine's C++ in the way.
//!
//! `Color`, `Tone`, `Rect` and `Table` are the host's objects (Rust, in
//! `crates/susanoo-app`); this crate cannot depend on that one, so the calls
//! are a trait here and an implementation there, installed once at start-up
//! (the same shape as [`crate::font::FontRegistry`]).
//!
//! The objects themselves stay opaque, but not untyped: a [`Handle`] is a
//! non-null pointer *and* the class it belongs to, and only [`Handle::from_raw`]
//! can make one, which is where the caller promises the pointer is live. Every
//! method of [`ValueObjects`] then takes handles and slices, never bare
//! pointers, so the only `unsafe` in this file is the constructor and its
//! contract.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

use crate::engine::Kind;

/// One of the host's value objects: a live pointer and the class it belongs
/// to (`Color`, `Tone`, `Rect` or `Table`).
///
/// It is `Copy` and owns nothing: the object belongs to the Ruby object whose
/// typed data holds it, and the typed data's free function releases it (see
/// [`crate::typed`]). A handle must therefore not outlive the Ruby object it
/// came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    kind: Kind,
    raw: NonNull<c_void>,
}

impl Handle {
    /// A handle to a live object of `kind`, or `None` for a null pointer.
    ///
    /// # Safety
    /// `raw` must be a live handle of one of the four classes, produced by
    /// [`ValueObjects::make`], [`ValueObjects::copy`] or
    /// [`ValueObjects::marshal_read`], or read from the typed data of a Ruby
    /// object of that class. It must stay live for as long as the handle is
    /// used: the Ruby object that owns it must not be collected, and nothing
    /// may release it through [`ValueObjects::destroy`] meanwhile.
    pub unsafe fn from_raw(kind: Kind, raw: *mut c_void) -> Option<Handle> {
        NonNull::new(raw).map(|raw| Handle { kind, raw })
    }

    /// The class the object belongs to.
    pub fn kind(self) -> Kind {
        self.kind
    }

    /// The pointer, for the few places that hand an object to the engine's ABI
    /// (an engine call that still takes `void *`).
    ///
    /// # Safety
    /// The pointer may only be used while the Ruby object the handle came from
    /// is alive and the object has not been released. Keeping the pointer
    /// (rather than the handle) past that point is exactly what
    /// [`Handle::from_raw`]'s contract exists to prevent, so taking it is
    /// `unsafe` too.
    pub unsafe fn raw(self) -> *mut c_void {
        self.raw.as_ptr()
    }
}

/// The value objects' operations: `Color`, `Tone`, `Rect` and `Table`.
///
/// Every method but [`ValueObjects::destroy`] is safe: it takes handles, and a
/// handle is only the result of [`Handle::from_raw`]'s contract. The
/// implementation is the host (`crates/susanoo-app/src/values_host.rs`), whose
/// objects the handles point at.
pub trait ValueObjects: Sync {
    /// One channel of a Color, Tone or Rect, as the object holds it.
    fn channel(&self, object: Handle, index: i32) -> f64;
    /// `Color#red=` and the other channel setters.
    fn set_channel(&self, object: Handle, index: i32, value: f64);
    /// `Color#set` and the four-argument constructors.
    fn set_all(&self, object: Handle, values: [f64; 4]);
    /// `color = other`: a copy of the other object's values. For a `Table` it
    /// is the sizes and elements too, written into `object` itself so the
    /// address a scene element holds stays valid.
    fn assign(&self, object: Handle, other: Handle);
    /// A new object, with `values` (four), or the class's default object when
    /// `values` is `None`. `None` also when the host cannot make one.
    fn make(&self, kind: Kind, values: Option<[f64; 4]>) -> Option<Handle>;
    /// A new object that is a copy of `other` (`initialize_copy`).
    fn copy(&self, other: Handle) -> Option<Handle>;
    /// `==` and `eql?`.
    fn equal(&self, one: Handle, other: Handle) -> bool;
    /// `Rect#empty`.
    fn rect_empty(&self, object: Handle);
    /// Releases an object nobody adopted (`initialize` run twice, a form that
    /// could not be attached). Called by the typed data's free function too.
    ///
    /// # Safety
    /// `object` must be owned: a fresh object from [`ValueObjects::make`],
    /// [`ValueObjects::copy`] or [`ValueObjects::marshal_read`], or one read
    /// from the typed data of a Ruby object that is being collected and held
    /// nothing the engine borrows (an element's `src_rect`, a tilemap's
    /// `map_data`). It must be released exactly once, and no [`Handle`] to it
    /// may be used afterwards. A `Handle` is `Copy`, so neither the type nor
    /// the borrow checker can enforce this.
    unsafe fn destroy(&self, object: Handle);

    /// The size of the object's Marshal form (`_dump`).
    fn marshal_size(&self, object: Handle) -> i32;
    /// Writes the Marshal form into `out`; 0, or -1 when it cannot be written
    /// (a buffer shorter than [`ValueObjects::marshal_size`], or a table whose
    /// values cannot be encoded).
    fn marshal_write(&self, object: Handle, out: &mut [u8]) -> i32;
    /// A new object read from a Marshal form (`_load`), or `None` for data the
    /// engine refuses.
    fn marshal_read(&self, kind: Kind, data: &[u8]) -> Option<Handle>;

    /// `Table#[]`.
    fn table_get(&self, table: Handle, x: i32, y: i32, z: i32) -> i16;
    /// `Table#[]=`.
    fn table_set(&self, table: Handle, value: i32, x: i32, y: i32, z: i32);
    /// `Table#xsize` and friends.
    fn table_size(&self, table: Handle) -> [i32; 3];
    /// `Table#resize`.
    fn table_resize(&self, table: Handle, x: i32, y: i32, z: i32);
}

static VALUES: OnceLock<&'static dyn ValueObjects> = OnceLock::new();

/// Installs the implementation. The first one installed is kept.
pub fn install(values: &'static dyn ValueObjects) {
    let _ = VALUES.set(values);
}

/// The installed implementation, or `None` before [`install`].
pub fn try_get() -> Option<&'static dyn ValueObjects> {
    VALUES.get().copied()
}

/// The installed implementation. Calling it before [`install`] is a host bug.
pub fn get() -> &'static dyn ValueObjects {
    try_get().expect("susanoo-ruby: the value objects are not installed")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pointer that is never dereferenced: the tests below only pass handles
    /// around, and the stub implementation reads nothing.
    fn polite(kind: Kind) -> Handle {
        // SAFETY: the stub below never reads through the pointer.
        unsafe { Handle::from_raw(kind, std::ptr::NonNull::<u8>::dangling().as_ptr().cast()) }
            .expect("a dangling pointer is still non-null")
    }

    #[test]
    fn a_null_pointer_is_no_handle() {
        // SAFETY: a null pointer is never dereferenced here.
        assert_eq!(
            unsafe { Handle::from_raw(Kind::Color, std::ptr::null_mut()) },
            None
        );
    }

    #[test]
    fn a_handle_keeps_its_kind() {
        for kind in [Kind::Color, Kind::Tone, Kind::Rect, Kind::Table] {
            assert_eq!(polite(kind).kind(), kind);
        }
    }
}
