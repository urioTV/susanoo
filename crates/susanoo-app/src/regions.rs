//! Bitmap regions for the engine, kept by `susanoo_core::region`.
//!
//! When the engine is built with `host_region` its bitmaps track their
//! non-transparent ("tainted") area through these functions instead of pixman
//! (see `MkxpzHostRegion` in the old host ABI). A handle is a boxed `Region`,
//! owned by the engine until it destroys it. Every entry point is caught: a
//! panic never unwinds across the C boundary.

use std::ffi::{c_int, c_void};
use std::panic::{self, AssertUnwindSafe};

use susanoo_core::region::Region;

/// `MkxpzHostRegion` from the old host ABI.
#[repr(C)]
pub struct HostRegion {
    create: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void, *mut c_void),
    copy: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void),
    clear: unsafe extern "C" fn(*mut c_void, *mut c_void),
    union_rect: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_int, c_int),
    subtract_from_rect: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_int, c_int),
    touches: unsafe extern "C" fn(*mut c_void, *const c_void, c_int, c_int, c_int, c_int) -> c_int,
    user: *mut c_void,
}

/// The table handed to the engine.
pub const HOST_REGION: HostRegion = HostRegion {
    create,
    destroy,
    copy,
    clear,
    union_rect,
    subtract_from_rect,
    touches,
    user: std::ptr::null_mut(),
};

/// Runs `f` on the region behind `handle`, swallowing panics.
fn with<R>(handle: *mut c_void, fallback: R, f: impl FnOnce(&mut Region) -> R) -> R {
    if handle.is_null() {
        return fallback;
    }
    // SAFETY: a non-null handle comes from `create` and is alive until
    // `destroy`; the engine uses it from one thread at a time.
    let region = unsafe { &mut *handle.cast::<Region>() };
    panic::catch_unwind(AssertUnwindSafe(|| f(region))).unwrap_or(fallback)
}

unsafe extern "C" fn create(_user: *mut c_void) -> *mut c_void {
    Box::into_raw(Box::new(Region::new())).cast()
}

/// # Safety
/// `region` must come from `create` and not be used afterwards.
unsafe extern "C" fn destroy(_user: *mut c_void, region: *mut c_void) {
    if !region.is_null() {
        // SAFETY: from `create` (see above).
        drop(unsafe { Box::from_raw(region.cast::<Region>()) });
    }
}

/// # Safety
/// Both handles must come from `create`.
unsafe extern "C" fn copy(_user: *mut c_void, dest: *mut c_void, src: *const c_void) {
    if src.is_null() || std::ptr::eq(dest, src) {
        return;
    }
    // SAFETY: from `create`, a different region than `dest` (checked above).
    let source = unsafe { &*src.cast::<Region>() }.clone();
    with(dest, (), |region| *region = source);
}

/// # Safety
/// `region` must come from `create`.
unsafe extern "C" fn clear(_user: *mut c_void, region: *mut c_void) {
    with(region, (), Region::clear);
}

/// # Safety
/// `region` must come from `create`.
unsafe extern "C" fn union_rect(
    _user: *mut c_void,
    region: *mut c_void,
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
) {
    with(region, (), |region| region.union_rect(x, y, w, h));
}

/// Replaces the region with the rectangle minus the region: the engine's
/// `pixman_region_subtract(&tainted, &rect, &tainted)`, kept as it is.
///
/// # Safety
/// `region` must come from `create`.
unsafe extern "C" fn subtract_from_rect(
    _user: *mut c_void,
    region: *mut c_void,
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
) {
    with(region, (), |region| {
        *region = region.subtracted_from(&Region::from_rect(x, y, w, h));
    });
}

/// # Safety
/// `region` must come from `create`.
unsafe extern "C" fn touches(
    _user: *mut c_void,
    region: *const c_void,
    x1: c_int,
    y1: c_int,
    x2: c_int,
    y2: c_int,
) -> c_int {
    // When in doubt, say yes: the engine then blends, which is always right.
    with(region.cast_mut(), 1, |region| {
        c_int::from(region.touches(x1, y1, x2, y2))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_tracks_a_bitmap_like_the_engine_does() {
        let t = &HOST_REGION;
        // SAFETY: handles from `create`, destroyed once at the end.
        unsafe {
            let tainted = (t.create)(std::ptr::null_mut());
            (t.union_rect)(std::ptr::null_mut(), tainted, 0, 0, 32, 32);
            assert_eq!((t.touches)(std::ptr::null_mut(), tainted, 4, 4, 8, 8), 1);

            let saved = (t.create)(std::ptr::null_mut());
            (t.copy)(std::ptr::null_mut(), saved, tainted);
            (t.clear)(std::ptr::null_mut(), tainted);
            assert_eq!((t.touches)(std::ptr::null_mut(), tainted, 4, 4, 8, 8), 0);
            (t.copy)(std::ptr::null_mut(), tainted, saved);
            assert_eq!((t.touches)(std::ptr::null_mut(), tainted, 4, 4, 8, 8), 1);

            // rect - tainted, as the engine's subtract call computes it.
            (t.subtract_from_rect)(std::ptr::null_mut(), tainted, 16, 0, 32, 32);
            assert_eq!((t.touches)(std::ptr::null_mut(), tainted, 4, 4, 8, 8), 0);
            assert_eq!((t.touches)(std::ptr::null_mut(), tainted, 40, 4, 44, 8), 1);

            (t.destroy)(std::ptr::null_mut(), saved);
            (t.destroy)(std::ptr::null_mut(), tainted);
            assert_eq!(
                (t.touches)(std::ptr::null_mut(), std::ptr::null(), 0, 0, 1, 1),
                1
            );
        }
    }
}
