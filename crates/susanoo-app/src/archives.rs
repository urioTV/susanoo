//! RGSS archives for the engine, read by Susanoo's `rgss` crate.
//!
//! The engine mounts `Game.rgssad`, `Game.rgss2a` and `Game.rgss3a` through
//! PhysFS. When it is built with `host_archive`, its archivers call these
//! functions instead of decrypting the archive themselves (see
//! `MkxpzHostArchive` in the old host ABI). Names are handed over as the bytes
//! stored in the archive, because the engine matches files by those bytes.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use rgss::{Archive, ArchiveKind};

/// An open archive, and the names the engine got from it (kept alive until
/// the archive is closed).
struct Handle {
    archive: Archive,
    names: Vec<CString>,
}

/// `MkxpzHostArchive` from the old host ABI.
#[repr(C)]
pub struct HostArchive {
    open: unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> *mut c_void,
    count: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    entry: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        c_int,
        *mut *const c_char,
        *mut u32,
    ) -> c_int,
    read: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, *mut u8, u32) -> c_int,
    close: unsafe extern "C" fn(*mut c_void, *mut c_void),
    user: *mut c_void,
}

/// The table handed to the engine.
pub const HOST_ARCHIVE: HostArchive = HostArchive {
    open,
    count,
    entry,
    read,
    close,
    user: ptr::null_mut(),
};

/// Opens the archive at `path` if it is an RGSS archive of the given header
/// version: 1 for RGSSAD and RGSS2A, 3 for RGSS3A.
///
/// # Safety
/// `path` must be a NUL-terminated string.
unsafe extern "C" fn open(_user: *mut c_void, path: *const c_char, version: c_int) -> *mut c_void {
    if path.is_null() {
        return ptr::null_mut();
    }
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the caller passes a NUL-terminated string (see above).
        let path = unsafe { CStr::from_ptr(path) }.to_bytes();
        open_archive(Path::new(std::ffi::OsStr::from_bytes(path)), version)
    }));
    match opened {
        Ok(Some(handle)) => Box::into_raw(Box::new(handle)).cast(),
        _ => ptr::null_mut(),
    }
}

fn open_archive(path: &Path, version: c_int) -> Option<Handle> {
    let opened = Archive::open(path);
    if let Err(err) = &opened {
        crate::host::log(&format!("archive: cannot read {}: {err}", path.display()));
    }
    let archive = opened.ok()?;
    // RGSSAD and RGSS2A carry header version 1; RGSS3A carries 3.
    let header = if archive.kind() == ArchiveKind::Rgss3 {
        3
    } else {
        1
    };
    if header != version {
        return None;
    }
    let names = archive
        .entries()
        .iter()
        .map(|entry| c_name(&entry.raw_name))
        .collect();
    Some(Handle { archive, names })
}

/// A name as C sees it: it ends at its first NUL byte, as a C string does.
fn c_name(raw: &[u8]) -> CString {
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    CString::new(&raw[..end]).unwrap_or_default()
}

/// Runs `action` on the archive behind `handle`, or returns `fallback` when
/// the handle is null.
///
/// # Safety
/// `handle` must be null or a pointer returned by [`open`] and not closed.
unsafe fn with_handle<R>(handle: *mut c_void, fallback: R, action: impl FnOnce(&Handle) -> R) -> R {
    if handle.is_null() {
        return fallback;
    }
    // SAFETY: the caller keeps the handle alive (see above).
    let handle = unsafe { &*handle.cast::<Handle>() };
    action(handle)
}

/// The number of entries, in the order they are stored.
///
/// # Safety
/// `handle` must be null or a live handle from [`open`].
unsafe extern "C" fn count(_user: *mut c_void, handle: *mut c_void) -> c_int {
    let counted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: forwarded from the caller.
        unsafe { with_handle(handle, 0, |handle| handle.archive.entries().len()) }
    }));
    counted
        .ok()
        .and_then(|count| c_int::try_from(count).ok())
        .unwrap_or(-1)
}

/// The name and size of entry `index`. The name stays valid until the
/// archive is closed. Returns 0 on success.
///
/// # Safety
/// `handle` must be null or a live handle; `name` and `size` must be writable.
unsafe extern "C" fn entry(
    _user: *mut c_void,
    handle: *mut c_void,
    index: c_int,
    name: *mut *const c_char,
    size: *mut u32,
) -> c_int {
    if name.is_null() || size.is_null() {
        return -1;
    }
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let index = usize::try_from(index).ok()?;
        // SAFETY: forwarded from the caller.
        unsafe {
            with_handle(handle, None, |handle| {
                let entry = handle.archive.entries().get(index)?;
                Some((handle.names[index].as_ptr(), entry.size))
            })
        }
    }));
    match found {
        Ok(Some((text, entry_size))) => {
            // SAFETY: the out-parameters are writable (checked above).
            unsafe {
                *name = text;
                *size = entry_size;
            }
            0
        }
        _ => -1,
    }
}

/// Decrypts entry `index` into `buffer`, which must hold exactly the entry's
/// size. Returns 0 on success.
///
/// # Safety
/// `handle` must be null or a live handle; `buffer` must be writable for
/// `size` bytes (it may be null when `size` is 0).
unsafe extern "C" fn read(
    _user: *mut c_void,
    handle: *mut c_void,
    index: c_int,
    buffer: *mut u8,
    size: u32,
) -> c_int {
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let index = usize::try_from(index).ok()?;
        // SAFETY: forwarded from the caller.
        let data = unsafe { with_handle(handle, None, |handle| handle.archive.read(index).ok()) }?;
        if data.len() != size as usize {
            return None;
        }
        if !data.is_empty() {
            if buffer.is_null() {
                return None;
            }
            // SAFETY: the caller's buffer holds `size` bytes (see above).
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len()) };
        }
        Some(())
    }));
    match read {
        Ok(Some(())) => 0,
        _ => -1,
    }
}

/// Closes an archive opened by [`open`], and every name it handed out.
///
/// # Safety
/// `handle` must be null or a live handle from [`open`]; it is not used again.
unsafe extern "C" fn close(_user: *mut c_void, handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `open` leaked a Box<Handle> with this address.
        drop(unsafe { Box::from_raw(handle.cast::<Handle>()) });
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgss::testing;
    use std::ffi::CStr;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("susanoo-archives-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temporary directory");
        dir
    }

    /// Calls the table the way the engine does, and returns every entry as
    /// (name bytes, data), read through the host functions.
    fn read_all(path: &Path, version: c_int) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let table = &HOST_ARCHIVE;
        // SAFETY: the table holds this module's functions; the arguments are
        // valid for each call.
        unsafe {
            let handle = (table.open)(table.user, c_path.as_ptr(), version);
            if handle.is_null() {
                return None;
            }
            let count = (table.count)(table.user, handle);
            let mut out = Vec::new();
            for index in 0..count {
                let mut name: *const c_char = ptr::null();
                let mut size = 0u32;
                assert_eq!(
                    (table.entry)(table.user, handle, index, &mut name, &mut size),
                    0
                );
                let name = CStr::from_ptr(name).to_bytes().to_vec();
                let mut data = vec![0xAAu8; size as usize];
                let buffer = if data.is_empty() {
                    ptr::null_mut()
                } else {
                    data.as_mut_ptr()
                };
                assert_eq!((table.read)(table.user, handle, index, buffer, size), 0);
                out.push((name, data));
            }
            (table.close)(table.user, handle);
            Some(out)
        }
    }

    /// Files covering the awkward sizes: empty, unaligned, several 4-byte
    /// groups, and bytes that are not text.
    fn sample_files() -> Vec<(Vec<u8>, Vec<u8>)> {
        let noise: Vec<u8> = (0..5000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        vec![
            (b"Game.ini".to_vec(), b"[Game]\r\nTitle=Test\r\n".to_vec()),
            (b"Data/Empty.rxdata".to_vec(), Vec::new()),
            (b"Data/Map001.RXDATA".to_vec(), b"abc".to_vec()),
            (b"Data/Map002.rxdata".to_vec(), b"abcd".to_vec()),
            (b"Graphics/Pictures/Noise.png".to_vec(), noise),
            // Not UTF-8: the engine must see these bytes unchanged.
            (b"Audio/BGM/caf\xe9\xff.ogg".to_vec(), b"ogg".to_vec()),
        ]
    }

    fn as_refs(files: &[(Vec<u8>, Vec<u8>)]) -> Vec<(&[u8], &[u8])> {
        files
            .iter()
            .map(|(name, data)| (name.as_slice(), data.as_slice()))
            .collect()
    }

    #[test]
    fn rgss3a_entries_match_byte_for_byte() {
        let dir = temp_dir("v3");
        let path = dir.join("Game.rgss3a");
        let files = sample_files();
        std::fs::write(&path, testing::rgss3(&as_refs(&files), 0x1234_5678)).unwrap();

        let read = read_all(&path, 3).expect("RGSS3A opens as version 3");
        assert_eq!(read, files);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rgssad_and_rgss2a_entries_match_byte_for_byte() {
        let dir = temp_dir("v1");
        let files = sample_files();
        for name in ["Game.rgssad", "Game.rgss2a"] {
            let path = dir.join(name);
            std::fs::write(&path, testing::rgss1(&as_refs(&files), 1)).unwrap();

            let read = read_all(&path, 1).expect("RGSSAD opens as version 1");
            assert_eq!(read, files, "{name}");
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_version_must_match_the_archive() {
        let dir = temp_dir("version");
        let v1 = dir.join("v1.rgssad");
        let v3 = dir.join("v3.rgss3a");
        let files = sample_files();
        std::fs::write(&v1, testing::rgss1(&as_refs(&files), 1)).unwrap();
        std::fs::write(&v3, testing::rgss3(&as_refs(&files), 7)).unwrap();

        assert!(read_all(&v1, 3).is_none(), "v1 is not RGSS3A");
        assert!(read_all(&v3, 1).is_none(), "RGSS3A is not version 1");
        assert!(read_all(&dir.join("missing.rgss3a"), 3).is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_is_not_an_archive_is_refused() {
        let dir = temp_dir("plain");
        let path = dir.join("Game.rgss3a");
        std::fs::write(&path, b"this is not an archive at all").unwrap();

        assert!(read_all(&path, 3).is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_null_handle_is_refused_by_every_function() {
        let table = &HOST_ARCHIVE;
        let mut name: *const c_char = ptr::null();
        let mut size = 0u32;
        let mut byte = 0u8;
        // SAFETY: null handles and valid out-parameters are the documented
        // inputs for a refused call.
        unsafe {
            assert_eq!((table.count)(table.user, ptr::null_mut()), 0);
            assert_eq!(
                (table.entry)(table.user, ptr::null_mut(), 0, &mut name, &mut size),
                -1
            );
            assert_eq!(
                (table.read)(table.user, ptr::null_mut(), 0, &mut byte, 1),
                -1
            );
            (table.close)(table.user, ptr::null_mut());
        }
    }

    #[test]
    fn an_out_of_range_index_is_refused() {
        let dir = temp_dir("range");
        let path = dir.join("Game.rgss3a");
        let files = sample_files();
        std::fs::write(&path, testing::rgss3(&as_refs(&files), 3)).unwrap();
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();

        let table = &HOST_ARCHIVE;
        // SAFETY: the handle is live until the close call below.
        unsafe {
            let handle = (table.open)(table.user, c_path.as_ptr(), 3);
            let past = c_int::try_from(files.len()).unwrap();
            let mut name: *const c_char = ptr::null();
            let mut size = 0u32;
            assert_eq!(
                (table.entry)(table.user, handle, past, &mut name, &mut size),
                -1
            );
            assert_eq!(
                (table.entry)(table.user, handle, -1, &mut name, &mut size),
                -1
            );
            assert_eq!(
                (table.read)(table.user, handle, past, ptr::null_mut(), 0),
                -1
            );
            (table.close)(table.user, handle);
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wrong_buffer_size_is_refused() {
        let dir = temp_dir("size");
        let path = dir.join("Game.rgss3a");
        let files = sample_files();
        std::fs::write(&path, testing::rgss3(&as_refs(&files), 3)).unwrap();
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();

        let table = &HOST_ARCHIVE;
        // SAFETY: the handle is live until the close call below; the buffer
        // is large enough for the size passed.
        unsafe {
            let handle = (table.open)(table.user, c_path.as_ptr(), 3);
            let mut buffer = vec![0u8; 64];
            let size = u32::try_from(files[0].1.len()).unwrap() + 1;
            assert_eq!(
                (table.read)(table.user, handle, 0, buffer.as_mut_ptr(), size),
                -1
            );
            (table.close)(table.user, handle);
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_end_at_the_first_nul_byte() {
        assert_eq!(c_name(b"Data/A\0hidden").as_bytes(), b"Data/A");
        assert_eq!(c_name(b"plain").as_bytes(), b"plain");
    }
}
