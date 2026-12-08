//! The engine's file system, kept by `susanoo_core::vfs`.
//!
//! When the engine is built with `host_vfs` its `filesystem.cpp` mounts,
//! lists, stats and reads game files through these functions instead of
//! PhysFS (see `MkxpzHostVfs` in the old host ABI). There is one search path
//! per process, as with PhysFS. Every entry point is caught: a panic gives
//! the engine an error, never an unwind across the C boundary.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

use susanoo_core::vfs::{Kind, Vfs, VfsError, VfsFile};

/// Error codes of `MkxpzHostVfs` (`MKXPZ_VFS_*`).
const OK: c_int = 0;
const ERR_NOT_FOUND: c_int = -1;
const ERR_BAD_FILENAME: c_int = -2;
const ERR_UNSUPPORTED: c_int = -3;
const ERR_IO: c_int = -4;
const ERR_NOT_A_FILE: c_int = -5;

static VFS: Mutex<Option<Vfs>> = Mutex::new(None);

fn vfs() -> MutexGuard<'static, Option<Vfs>> {
    VFS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn code(err: VfsError) -> c_int {
    match err {
        VfsError::NotFound => ERR_NOT_FOUND,
        VfsError::BadFilename => ERR_BAD_FILENAME,
        VfsError::Unsupported => ERR_UNSUPPORTED,
        VfsError::Io => ERR_IO,
        VfsError::NotAFile => ERR_NOT_A_FILE,
    }
}

/// A fresh search path, as the engine's `FileSystem` construction made it:
/// empty, with symbolic links allowed or not.
pub(crate) fn reset_to(allow_symlinks: bool) {
    // SAFETY: the entry point takes the flag and touches no pointer.
    unsafe { reset(c_int::from(allow_symlinks)) };
}

/// Mounts `path` at `point` (None is the root); 0 or an `ERR_*` code.
pub(crate) fn mount_path(path: &str, point: Option<&str>) -> c_int {
    let Ok(path) = CString::new(path) else {
        return ERR_BAD_FILENAME;
    };
    let point = match point.map(CString::new) {
        None => None,
        Some(Ok(point)) => Some(point),
        Some(Err(_)) => return ERR_BAD_FILENAME,
    };
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        mount(
            path.as_ptr(),
            point
                .as_ref()
                .map_or(std::ptr::null(), |point| point.as_ptr()),
        )
    }
}

/// Unmounts `path`; 0 or an `ERR_*` code.
pub(crate) fn unmount_path(path: &str) -> c_int {
    let Ok(path) = CString::new(path) else {
        return ERR_BAD_FILENAME;
    };
    // SAFETY: the string is NUL-terminated and outlives the call.
    unsafe { unmount(path.as_ptr()) }
}

/// Runs `f` with the search path the engine mounted, without changing it.
///
/// The engine's file system policy (`crate::files`) answers what a name can
/// mean and which files are fonts from here, where PhysFS's enumeration came
/// from. `None` when the engine built its own file system (no host).
pub(crate) fn with<T>(f: impl FnOnce(&Vfs) -> T) -> Option<T> {
    vfs().as_ref().map(f)
}

/// Reads a whole file of the search path, for a name the host has already
/// named (the engine's `openRead` read it this way for audio). A read that fails
/// part way keeps the bytes read so far, as the engine's `physRead` did. `Err` is
/// the host error code (`ERR_*`) the open failed with.
pub(crate) fn read_whole(path: &[u8]) -> Result<Vec<u8>, c_int> {
    let Ok(path) = std::str::from_utf8(path) else {
        return Err(ERR_BAD_FILENAME);
    };
    let file = with(|vfs| vfs.open(path))
        .ok_or(ERR_NOT_FOUND)?
        .map_err(code)?;
    Ok(crate::files::read_asset(path, file))
}

/// The text PhysFS gave for a host error code (the engine's `vfsErrorText`).
pub(crate) fn error_text(code: c_int) -> &'static str {
    match code {
        OK => "no error",
        ERR_NOT_FOUND => "not found",
        ERR_BAD_FILENAME => "bad filename",
        ERR_UNSUPPORTED => "unsupported",
        ERR_NOT_A_FILE => "not a file",
        ERR_IO => "i/o error",
        _ => "unknown error",
    }
}

/// What a name in the search path is: 1 for a file, 2 for a folder, 0 for
/// nothing and a negative error code otherwise — the numbers the host's `stat`
/// entry answers (`System.file_exist?`).
pub(crate) fn stat_now(path: &str) -> c_int {
    guarded(ERR_IO, || match vfs().as_ref().map(|v| v.stat(path)) {
        Some(Ok(Some(Kind::File))) => 1,
        Some(Ok(Some(Kind::Directory))) => 2,
        Some(Ok(None)) | None => 0,
        Some(Err(err)) => code(err),
    })
}

/// Opens a game file for reading: the host's handle, or NULL when it cannot be
/// opened (the engine's `openReadRaw` answer, which `open_read` of the Ruby
/// file table gives to `crates/susanoo-ruby`).
pub(crate) fn open_now(path: &str) -> *mut c_void {
    guarded(std::ptr::null_mut(), || {
        match vfs().as_ref().map(|v| v.open(path)) {
            Some(Ok(file)) => Box::into_raw(Box::new(file)).cast(),
            _ => std::ptr::null_mut(),
        }
    })
}

/// A C string argument, or `None` for NULL or a name that is not UTF-8
/// (game paths come from Ruby strings, which the engine keeps as UTF-8).
///
/// # Safety
/// `ptr` must be NULL or NUL-terminated.
unsafe fn arg<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: as documented.
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// `MkxpzHostVfs` from the old host ABI.
#[repr(C)]
pub struct HostVfs {
    reset: unsafe extern "C" fn(c_int),
    mount: unsafe extern "C" fn(*const c_char, *const c_char) -> c_int,
    unmount: unsafe extern "C" fn(*const c_char) -> c_int,
    search_path:
        unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void, *const u8, usize)),
    stat: unsafe extern "C" fn(*const c_char) -> c_int,
    list: unsafe extern "C" fn(
        *const c_char,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, *const u8, usize),
    ) -> c_int,
    open: unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void,
    read: unsafe extern "C" fn(*mut c_void, *mut u8, u64) -> i64,
    seek: unsafe extern "C" fn(*mut c_void, u64) -> c_int,
    tell: unsafe extern "C" fn(*mut c_void) -> i64,
    length: unsafe extern "C" fn(*mut c_void) -> i64,
    close: unsafe extern "C" fn(*mut c_void),
}

/// The table handed to the engine.
pub const HOST_VFS: HostVfs = HostVfs {
    reset,
    mount,
    unmount,
    search_path,
    stat,
    list,
    open,
    read,
    seek,
    tell,
    length,
    close,
};

/// A fresh, empty search path (PhysFS's init); `allow_symlinks` as
/// `permitSymbolicLinks`.
unsafe extern "C" fn reset(allow_symlinks: c_int) {
    guarded((), || {
        let mut fresh = Vfs::new();
        fresh.permit_symlinks(allow_symlinks != 0);
        *vfs() = Some(fresh);
    });
}

/// # Safety
/// `path` and `point` must be NULL or NUL-terminated (NULL point is the root).
unsafe extern "C" fn mount(path: *const c_char, point: *const c_char) -> c_int {
    // SAFETY: as documented.
    let (Some(path), point) = (unsafe { arg(path) }, unsafe { arg(point) }) else {
        return ERR_BAD_FILENAME;
    };
    guarded(ERR_IO, || {
        let mut guard = vfs();
        let vfs = guard.get_or_insert_with(Vfs::new);
        match vfs.mount(path, point.unwrap_or("")) {
            Ok(()) => OK,
            Err(err) => code(err),
        }
    })
}

/// # Safety
/// `path` must be NUL-terminated.
unsafe extern "C" fn unmount(path: *const c_char) -> c_int {
    // SAFETY: as documented.
    let Some(path) = (unsafe { arg(path) }) else {
        return ERR_BAD_FILENAME;
    };
    guarded(ERR_IO, || match vfs().as_mut().map(|v| v.unmount(path)) {
        Some(Ok(())) => OK,
        Some(Err(err)) => code(err),
        None => ERR_NOT_FOUND,
    })
}

/// Calls `each(ctx, name, len)` for every mount, in search order.
///
/// # Safety
/// `each` must be callable with `ctx`; it must not call back into this table.
unsafe extern "C" fn search_path(
    ctx: *mut c_void,
    each: unsafe extern "C" fn(*mut c_void, *const u8, usize),
) {
    let names = guarded(Vec::new(), || {
        vfs().as_ref().map(Vfs::search_path).unwrap_or_default()
    });
    for name in names {
        // SAFETY: as documented; the lock is released before calling out.
        unsafe { each(ctx, name.as_ptr(), name.len()) };
    }
}

/// 0 nothing, 1 file, 2 folder, or a negative error.
///
/// # Safety
/// `path` must be NUL-terminated.
unsafe extern "C" fn stat(path: *const c_char) -> c_int {
    // SAFETY: as documented.
    let Some(path) = (unsafe { arg(path) }) else {
        return ERR_BAD_FILENAME;
    };
    guarded(ERR_IO, || match vfs().as_ref().map(|v| v.stat(path)) {
        Some(Ok(Some(Kind::File))) => 1,
        Some(Ok(Some(Kind::Directory))) => 2,
        Some(Ok(None)) | None => 0,
        Some(Err(err)) => code(err),
    })
}

/// Calls `each(ctx, name, len)` for every name in folder `dir`. The names
/// are collected first, so `each` may call back into this table.
///
/// # Safety
/// `dir` must be NUL-terminated; `each` must be callable with `ctx`.
unsafe extern "C" fn list(
    dir: *const c_char,
    ctx: *mut c_void,
    each: unsafe extern "C" fn(*mut c_void, *const u8, usize),
) -> c_int {
    // SAFETY: as documented.
    let Some(dir) = (unsafe { arg(dir) }) else {
        return ERR_BAD_FILENAME;
    };
    let names = guarded(Err(VfsError::Io), || {
        vfs().as_ref().map_or(Ok(Vec::new()), |v| v.list(dir))
    });
    match names {
        Ok(names) => {
            for name in names {
                // SAFETY: as documented; the lock is released.
                unsafe { each(ctx, name.as_ptr(), name.len()) };
            }
            OK
        }
        Err(err) => code(err),
    }
}

/// Opens a file; NULL with `*error` set when it cannot.
///
/// # Safety
/// `path` must be NUL-terminated; `error` NULL or writable.
unsafe extern "C" fn open(path: *const c_char, error: *mut c_int) -> *mut c_void {
    let set = |value: c_int| {
        if !error.is_null() {
            // SAFETY: writable (see above).
            unsafe { *error = value };
        }
    };
    // SAFETY: as documented.
    let Some(path) = (unsafe { arg(path) }) else {
        set(ERR_BAD_FILENAME);
        return std::ptr::null_mut();
    };
    let opened = guarded(Err(VfsError::Io), || {
        vfs()
            .as_ref()
            .map_or(Err(VfsError::NotFound), |v| v.open(path))
    });
    match opened {
        Ok(file) => {
            set(OK);
            Box::into_raw(Box::new(file)).cast()
        }
        Err(err) => {
            set(code(err));
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `file` must come from `open` and not be closed.
unsafe fn file<'a>(file: *mut c_void) -> Option<&'a mut VfsFile> {
    // SAFETY: as documented.
    unsafe { file.cast::<VfsFile>().as_mut() }
}

/// Reads up to `len` bytes; the count, 0 at the end, -1 on error.
///
/// # Safety
/// `f` from `open`; `buf` writable for `len` bytes.
unsafe extern "C" fn read(f: *mut c_void, buf: *mut u8, len: u64) -> i64 {
    // SAFETY: as documented.
    let Some(f) = (unsafe { file(f) }) else {
        return -1;
    };
    if buf.is_null() || len == 0 {
        return 0;
    }
    let Ok(len) = usize::try_from(len) else {
        return -1;
    };
    // SAFETY: writable for `len` bytes (see above).
    let out = unsafe { std::slice::from_raw_parts_mut(buf, len) };
    guarded(-1, || {
        // Fill as much as there is, as PhysFS's readBytes does.
        let mut total = 0;
        while total < out.len() {
            match f.read(&mut out[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return if total == 0 { -1 } else { total as i64 },
            }
        }
        total as i64
    })
}

/// Moves to `pos` from the start; 1 on success, 0 on failure (PhysFS).
///
/// # Safety
/// `f` from `open`.
unsafe extern "C" fn seek(f: *mut c_void, pos: u64) -> c_int {
    // SAFETY: as documented.
    let Some(f) = (unsafe { file(f) }) else {
        return 0;
    };
    guarded(0, || {
        let len = f.len().unwrap_or(0);
        if pos > len {
            return 0;
        }
        c_int::from(f.seek(SeekFrom::Start(pos)).is_ok())
    })
}

/// # Safety
/// `f` from `open`.
unsafe extern "C" fn tell(f: *mut c_void) -> i64 {
    // SAFETY: as documented.
    let Some(f) = (unsafe { file(f) }) else {
        return -1;
    };
    guarded(-1, || {
        f.stream_position()
            .ok()
            .and_then(|p| i64::try_from(p).ok())
            .unwrap_or(-1)
    })
}

/// # Safety
/// `f` from `open`.
unsafe extern "C" fn length(f: *mut c_void) -> i64 {
    // SAFETY: as documented.
    let Some(f) = (unsafe { file(f) }) else {
        return -1;
    };
    guarded(-1, || {
        f.len()
            .ok()
            .and_then(|l| i64::try_from(l).ok())
            .unwrap_or(-1)
    })
}

/// # Safety
/// `f` from `open`; not used afterwards.
unsafe extern "C" fn close(f: *mut c_void) {
    if !f.is_null() {
        // SAFETY: as documented.
        drop(unsafe { Box::from_raw(f.cast::<VfsFile>()) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn collect(ctx: *mut c_void, name: *const u8, len: usize) {
        // SAFETY: the test passes a Vec<String>; `name` holds `len` bytes.
        unsafe {
            let names = &mut *ctx.cast::<Vec<String>>();
            names.push(String::from_utf8_lossy(std::slice::from_raw_parts(name, len)).into());
        }
    }

    #[test]
    fn the_table_mounts_lists_and_reads() {
        let dir = std::env::temp_dir().join(format!("susanoo-vfs-host-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        std::fs::write(dir.join("Data/a.rxdata"), b"hello world").unwrap();
        let path = std::ffi::CString::new(dir.to_str().unwrap()).unwrap();
        let t = &HOST_VFS;
        // SAFETY: valid C strings, callbacks and handles; closed once.
        unsafe {
            (t.reset)(0);
            assert_eq!((t.mount)(path.as_ptr(), std::ptr::null()), OK);
            assert_eq!((t.stat)(c"Data".as_ptr()), 2);
            assert_eq!((t.stat)(c"Data/a.rxdata".as_ptr()), 1);
            assert_eq!((t.stat)(c"../x".as_ptr()), ERR_BAD_FILENAME);

            let mut names: Vec<String> = Vec::new();
            let ctx = (&mut names as *mut Vec<String>).cast();
            assert_eq!((t.list)(c"Data".as_ptr(), ctx, collect), OK);
            assert_eq!(names, vec!["a.rxdata"]);

            let mut error = 99;
            let f = (t.open)(c"Data/a.rxdata".as_ptr(), &mut error);
            assert_eq!(error, OK);
            assert_eq!((t.length)(f), 11);
            assert_eq!((t.seek)(f, 6), 1);
            assert_eq!((t.seek)(f, 99), 0, "past the end");
            let mut buf = [0u8; 32];
            assert_eq!((t.read)(f, buf.as_mut_ptr(), 32), 5);
            assert_eq!(&buf[..5], b"world");
            assert_eq!((t.tell)(f), 11);
            (t.close)(f);

            let missing = (t.open)(c"Data/b.rxdata".as_ptr(), &mut error);
            assert!(missing.is_null());
            assert_eq!(error, ERR_NOT_FOUND);
            assert_eq!((t.unmount)(path.as_ptr()), OK);
            assert_eq!((t.stat)(c"Data".as_ptr()), 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
