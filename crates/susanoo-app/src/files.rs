//! The engine's file system policy, kept by Susanoo.
//!
//! mkxp-z asks three questions it used to answer itself: the game folder's
//! entries for its path cache (`list`), which files a name can mean
//! (`candidates`) and which files are fonts (`fonts`). The folder is listed by
//! `susanoo_core::pathcache`, which keeps its cache under Susanoo's data
//! directory, never in the game folder; the rest is decided here, from that
//! listing and from the search path in `crate::vfs_host`.
//!
//! The engine used to keep the path cache in C++ (`FileSystemPrivate`): a map
//! from lower-case to mixed-case paths, and per-folder lists of lower-case
//! names, filled from the host's listing and, for what the listing does not
//! cover (patches, RTPs), from PhysFS's enumeration. [`Cache`] builds the same
//! two tables from the same inputs, in the same order, so a name still
//! resolves to the file it did: the extension-tolerant lookup (`openRead` and
//! `openReadEnumCB`) and the font folder scan (`initFontSets`) ask here now.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use susanoo_core::pathcache;
use susanoo_core::vfs::{Kind, Vfs, VfsError, VfsFile};

use crate::fs_host;
use crate::host::log;
use crate::vfs_host;

/// `MkxpzHostFiles` from the old host ABI.
#[repr(C)]
pub struct HostFiles {
    list: unsafe extern "C" fn(*mut c_void, *const c_char, *mut *mut u8, *mut usize) -> c_int,
    release: unsafe extern "C" fn(*mut c_void, *mut u8, usize),
    user: *mut c_void,
    candidates: unsafe extern "C" fn(*mut c_void, *const c_char, *mut *mut u8, *mut usize) -> c_int,
    fonts: unsafe extern "C" fn(*mut c_void, *mut *mut u8, *mut usize) -> c_int,
}

/// The table handed to the engine.
pub const HOST_FILES: HostFiles = HostFiles {
    list,
    release,
    user: std::ptr::null_mut(),
    candidates,
    fonts,
};

/// The engine's path cache, rebuilt whenever it asks for the folder's list
/// (createPathCache and reloadPathCache, i.e. after System.mount/unmount).
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

type PreparedListing = (PathBuf, Vec<Vec<u8>>, usize);
static PREPARED: Mutex<Option<PreparedListing>> = Mutex::new(None);

/// Validate/rebuild the file listing alongside independent initialization on
/// the same launch. No listing from an earlier launch or library frame is
/// trusted, and there is at most one speculative listing in memory.
#[cfg_attr(
    any(not(target_os = "android"), not(debug_assertions)),
    allow(dead_code)
)]
pub(crate) fn prepare_while(root: &Path, init: impl FnOnce()) {
    let mut prepared = PREPARED.lock().unwrap_or_else(|p| p.into_inner());
    *prepared = None;
    drop(prepared);
    if crate::render::setting("sequential_startup").as_deref() == Some("1") {
        init();
        return;
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("startup-path-index".into())
            .spawn_scoped(scope, || {
                let root = root.canonicalize().ok()?;
                let (entries, count) = list_folder(&root)?;
                Some((root, entries, count))
            });
        init();
        let wait = Instant::now();
        if worker.as_ref().is_ok_and(|worker| !worker.is_finished()) {
            crate::startup_progress::set(crate::startup_progress::Stage::Files);
        }
        if let Ok(worker) = worker
            && let Ok(Some(listing)) = worker.join()
        {
            log(&format!(
                "perf: startup-path-index join={}us",
                wait.elapsed().as_micros()
            ));
            *PREPARED.lock().unwrap_or_else(|p| p.into_inner()) = Some(listing);
        }
    });
}

fn take_prepared(root: &Path) -> Option<(Vec<Vec<u8>>, usize)> {
    let (expected, entries, count) = PREPARED.lock().unwrap_or_else(|p| p.into_inner()).take()?;
    (root.canonicalize().ok()? == expected).then_some((entries, count))
}

fn cache() -> MutexGuard<'static, Option<Cache>> {
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The files a name can mean, for the host's own lookups (audio resolves the
/// name it is given the same way the engine's `openRead` does), as the pairs
/// `candidates` hands the engine: path, extension. `None` when there is no
/// path cache, i.e. when the engine walks the folder itself.
pub(crate) fn candidates_for(name: &[u8]) -> Option<Vec<Vec<u8>>> {
    let guard = cache();
    guard.as_ref().map(|cache| cache.candidates(name))
}

/// A game file name as the engine normalises it before it looks anything up:
/// the host's normalisation of the path, or the name with '\' turned into '/'.
pub(crate) fn game_name(text: &str) -> String {
    fs_host::normalized(text, false).unwrap_or_else(|| text.replace('\\', "/"))
}

/// What a game file name turned out to be, as the engine's `openRead` with its
/// handler saw it.
pub(crate) enum Named<T> {
    /// The first candidate that opened and was not empty, loaded.
    Found(T),
    /// No file the name can mean opens: the engine's `NoFileError`.
    NoFile,
    /// Files were found, but none of them could be read (every one was empty or
    /// short): the engine's "Error loading image".
    Unreadable,
}

/// Loads the first file of `name`'s candidates that opens, as `openRead` does
/// the name: the candidates are tried in their order, a file that opens but is
/// empty is passed over (its handler answered false), and a load error stops the
/// search at once (the engine's handler threw).
///
/// The name is normalised first. When the path cache lists none of its files,
/// the name itself is tried last: a file the game made after the folder was
/// listed (a screenshot, `to_file`) is found by its name, as it always was.
pub(crate) fn load_named<T>(
    name: &str,
    load: impl FnMut(&[u8]) -> Result<T, String>,
) -> Result<Named<T>, String> {
    let name = game_name(name);
    search(candidates_for(name.as_bytes()), &name, read_candidate, load)
}

/// `load_named`'s search, with the path cache's answer (`None`: the engine walks
/// the folder itself) and the reading passed in.
pub(crate) fn search<T>(
    candidates: Option<Vec<Vec<u8>>>,
    name: &str,
    mut read: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, String>,
    mut load: impl FnMut(&[u8]) -> Result<T, String>,
) -> Result<Named<T>, String> {
    if let Some(candidates) = candidates {
        let found = load_candidates(&candidates, &mut read, &mut load)?;
        if !matches!(found, Named::NoFile) {
            return Ok(found);
        }
    }
    // The name itself: a path that does not open (or is a folder) is no file.
    let exact = [name.as_bytes().to_vec(), Vec::new()];
    load_candidates(&exact, |path| Ok(read(path).ok().flatten()), load)
}

/// `load_named` over the candidates (pairs of path and extension, as
/// `candidates` hands them), with the reading and the loading passed in.
/// `read` answers `None` for a file that does not open.
pub(crate) fn load_candidates<T>(
    candidates: &[Vec<u8>],
    mut read: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, String>,
    mut load: impl FnMut(&[u8]) -> Result<T, String>,
) -> Result<Named<T>, String> {
    let mut opened = 0usize;
    for pair in candidates.as_chunks::<2>().0 {
        let Some(bytes) = read(&pair[0])? else {
            continue;
        };
        opened += 1;
        if bytes.is_empty() {
            continue;
        }
        return load(&bytes).map(Named::Found);
    }
    Ok(if opened == 0 {
        Named::NoFile
    } else {
        Named::Unreadable
    })
}

/// One candidate, read whole through the search path. `None` when it is not on
/// the search path (or there is no search path); any other failure to open it is
/// the engine's PhysFS error.
fn read_candidate(path: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let Ok(path) = std::str::from_utf8(path) else {
        return Ok(None);
    };
    match vfs_host::with(|vfs| vfs.open(path)) {
        Some(Ok(file)) => Ok(Some(read_asset(path, file))),
        Some(Err(VfsError::NotFound)) | None => Ok(None),
        Some(Err(err)) => Err(format!(
            "PhysFS: {}",
            vfs_host::error_text(vfs_host::code(err))
        )),
    }
}

const ASSET_BUDGET: usize = 16 * 1024 * 1024;
const ASSET_MAX_ITEM: u64 = 4 * 1024 * 1024;
const ASSET_MAX_COUNT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileStamp {
    #[cfg(unix)]
    fn from_metadata(m: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            device: m.dev(),
            inode: m.ino(),
            length: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }

    /// WASI exposes no inode: the length and the modification time identify
    /// an unchanged asset (the game folder is read-only there).
    #[cfg(not(unix))]
    fn from_metadata(m: &std::fs::Metadata) -> Self {
        let modified = m
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or((0, 0), |since| {
                (since.as_secs() as i64, i64::from(since.subsec_nanos()))
            });
        Self {
            device: 0,
            inode: 0,
            length: m.len(),
            modified,
            changed: modified,
        }
    }

    fn of(file: &VfsFile) -> Option<Self> {
        let VfsFile::Disk(file) = file else {
            return None;
        };
        let m = file.metadata().ok()?;
        if !m.is_file() || m.len() > ASSET_MAX_ITEM {
            return None;
        }
        Some(Self::from_metadata(&m))
    }
}

#[derive(Default)]
struct AssetCache {
    entries: VecDeque<(FileStamp, Vec<u8>)>,
    used: usize,
}

impl AssetCache {
    fn get(&mut self, key: FileStamp) -> Option<Vec<u8>> {
        let index = self.entries.iter().position(|(stamp, _)| *stamp == key)?;
        let entry = self.entries.remove(index)?;
        let bytes = entry.1.clone();
        self.entries.push_back(entry);
        Some(bytes)
    }

    fn put(&mut self, key: FileStamp, bytes: &[u8]) {
        if self.entries.iter().any(|(stamp, _)| *stamp == key) {
            return;
        }
        while self.used + bytes.len() > ASSET_BUDGET || self.entries.len() >= ASSET_MAX_COUNT {
            let Some((_, dropped)) = self.entries.pop_front() else {
                return;
            };
            self.used -= dropped.len();
        }
        self.used += bytes.len();
        self.entries.push_back((key, bytes.to_vec()));
    }
}

static ASSETS: Mutex<AssetCache> = Mutex::new(AssetCache {
    entries: VecDeque::new(),
    used: 0,
});

/// Reuses immutable bytes only for selected asset formats. Resolve/open first
/// so the current VFS precedence and disk identity are checked on every load.
/// Archive opens already return bytes and are not cached here; save files and
/// arbitrary Ruby reads remain outside the cache.
pub(crate) fn read_asset(path: &str, file: VfsFile) -> Vec<u8> {
    read_asset_inner(path, file).unwrap_or_else(|(partial, _)| partial)
}

pub(crate) fn read_asset_strict(path: &str, file: VfsFile) -> std::io::Result<Vec<u8>> {
    read_asset_inner(path, file).map_err(|(_, error)| error)
}

fn read_asset_inner(path: &str, mut file: VfsFile) -> Result<Vec<u8>, (Vec<u8>, std::io::Error)> {
    let eligible = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            [
                "png", "jpg", "jpeg", "bmp", "gif", "webp", "ogg", "mp3", "wav", "mid", "midi",
            ]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
        });
    static DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let disabled = *DISABLED
        .get_or_init(|| crate::render::setting("disable_asset_cache").as_deref() == Some("1"));
    static PROFILE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let started = (eligible
        && *PROFILE
            .get_or_init(|| crate::render::setting("profile_asset_cache").as_deref() == Some("1")))
    .then(Instant::now);
    let key = (eligible && !disabled)
        .then(|| FileStamp::of(&file))
        .flatten();
    if let Some(key) = key
        && let Some(data) = ASSETS.lock().unwrap_or_else(|p| p.into_inner()).get(key)
    {
        profile_asset(started, "hit", data.len());
        return Ok(data);
    }
    let mut data = Vec::new();
    if let Err(error) = file.read_to_end(&mut data) {
        return Err((data, error));
    }
    if let Some(key) = key
        && key.length == data.len() as u64
        && FileStamp::of(&file) == Some(key)
    {
        ASSETS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .put(key, &data);
        profile_asset(started, "fill", data.len());
    } else {
        profile_asset(started, "bypass", data.len());
    }
    Ok(data)
}

fn profile_asset(started: Option<Instant>, action: &str, bytes: usize) {
    if let Some(started) = started {
        log(&format!(
            "perf: asset-cache {action} bytes={bytes} elapsed={}us",
            started.elapsed().as_micros()
        ));
    }
}

/// The engine's path cache: lower-case names to the names the search path
/// knows, and per-folder lists of lower-case file names.
///
/// The tables are the engine's own (`FileSystemPrivate::pathCache` and
/// `fileLists`); the order of a folder's list is the order the files arrived
/// in, which is what decides between two files a name can mean (x.ogg and
/// x.mid, x.png and x.jpg).
#[derive(Default)]
struct Cache {
    /// Lower-case folder path ("" for the root) to the lower-case names
    /// directly inside it, in listing order.
    lists: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    /// Lower-case full path to the mixed-case path that opens it.
    paths: HashMap<Vec<u8>, Vec<u8>>,
}

impl Cache {
    /// Builds the cache from the host's listing of the game folder and, when
    /// the search path reaches outside that folder, from the search path
    /// itself: the two steps of `FileSystem::createPathCache`.
    fn build(listing: &[Vec<u8>], vfs: Option<&Vfs>) -> Self {
        let mut cache = Self::default();
        // The root's list exists before the listing is read, as in the engine.
        cache.lists.entry(Vec::new()).or_default();

        // addHostEntries: the listing's names, in the order it gives them.
        let mut listed: HashMap<Vec<u8>, bool> = HashMap::new();
        for entry in listing {
            let (name, is_dir) = match entry.last() {
                Some(b'/') => (&entry[..entry.len() - 1], true),
                _ => (&entry[..], false),
            };
            if name.is_empty() {
                continue;
            }
            listed.insert(name.to_vec(), is_dir);

            let lower = lowercase(name);
            if is_dir {
                cache.lists.entry(lower).or_default();
                continue;
            }
            let (dir, file) = split(&lower);
            cache
                .lists
                .entry(dir.to_vec())
                .or_default()
                .push(file.to_vec());
            // Repetitions overwrite, as the engine's hash did: the last name a
            // folder mounts wins.
            cache.paths.insert(lower, name.to_vec());
        }

        match vfs {
            Some(vfs) if !covers(vfs) => cache.enumerate(vfs, "", &listed),
            Some(_) => log("fs: path cache taken from the host's list"),
            None => {}
        }

        cache
    }

    /// The engine's `cacheEnumCB`, from the virtual root: what the host's
    /// listing does not cover, i.e. patches and RTPs mounted outside the game
    /// folder. Names the listing already had are not added twice.
    fn enumerate(&mut self, vfs: &Vfs, dir: &str, listed: &HashMap<Vec<u8>, bool>) {
        let Ok(names) = vfs.list(dir) else {
            return;
        };
        for name in names {
            let full = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };

            let is_dir = match listed.get(full.as_bytes()) {
                Some(&is_dir) => {
                    // Files from the listing are in the cache already; folders
                    // are walked again, as the engine walked them.
                    if !is_dir {
                        continue;
                    }
                    true
                }
                None => matches!(vfs.stat(&full), Ok(Some(Kind::Directory))),
            };

            if is_dir {
                self.lists.entry(lowercase(full.as_bytes())).or_default();
                self.enumerate(vfs, &full, listed);
            } else {
                self.lists
                    .entry(lowercase(dir.as_bytes()))
                    .or_default()
                    .push(lowercase(name.as_bytes()));
                self.paths
                    .insert(lowercase(full.as_bytes()), full.into_bytes());
            }
        }
    }

    /// The files `name` can mean, as the pairs `openReadEnumCB` accepted them:
    /// a candidate matches when its lower-case name starts with the asked name
    /// and the next byte is '.' (the rest is its extension) or the name ends
    /// there. Returned as pairs of path and extension, in tried order.
    fn candidates(&self, name: &[u8]) -> Vec<Vec<u8>> {
        let lower = lowercase(name);
        let (dir, file) = split(&lower);

        let Some(list) = self.lists.get(dir) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for entry in list {
            if !entry.starts_with(file) {
                continue;
            }
            if entry.len() > file.len() && entry[file.len()] != b'.' {
                continue;
            }

            let mut full = dir.to_vec();
            if !full.is_empty() {
                full.push(b'/');
            }
            full.extend_from_slice(entry);

            out.push(self.paths.get(&full).cloned().unwrap_or(full));
            out.push(extension(entry));
        }
        out
    }
}

/// Lower-case bytes, as the engine's `tolower` on each byte: only ASCII
/// letters change, everything else passes through.
fn lowercase(bytes: &[u8]) -> Vec<u8> {
    bytes.to_ascii_lowercase()
}

/// A path's folder and file part, split at its last '/', as the engine splits
/// a name before looking up its folder's list.
fn split(name: &[u8]) -> (&[u8], &[u8]) {
    match name.iter().rposition(|byte| *byte == b'/') {
        Some(slash) => (&name[..slash], &name[slash + 1..]),
        None => (&name[..0], name),
    }
}

/// The extension a file name carries, without the dot, as the engine's
/// `findExt` read it: the last '.' of a name, but never the first byte (the
/// engine's loop stops before it). Empty when there is none.
fn extension(name: &[u8]) -> Vec<u8> {
    match name.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_vec(),
        _ => Vec::new(),
    }
}

/// Whether the host's listing already names everything on the search path: the
/// game folder itself and the RGSS archives directly inside it (the listing
/// holds their entries too). Patches, RTPs or anything mounted elsewhere are
/// not covered and are enumerated as well.
fn covers(vfs: &Vfs) -> bool {
    let mut covered = true;
    for path in vfs.search_path() {
        if path == "." || path == "./" {
            continue;
        }

        let lower = path.to_ascii_lowercase();
        let archive = [".rgssad", ".rgss2a", ".rgss3a"]
            .iter()
            .any(|ext| lower.len() > ext.len() && lower.ends_with(ext));
        let in_game_folder = !path.contains('/') || path.starts_with("./");
        if archive && in_game_folder {
            continue;
        }

        log(&format!("fs: path cache also enumerating {path}"));
        covered = false;
    }
    covered
}

/// The font files under any case-insensitive "Fonts" folder at the root of the
/// search path, in the order the search path lists them: what the engine's
/// `findFontsFolderCB` and `fontSetEnumCB` walked.
fn font_files(vfs: &Vfs) -> Vec<Vec<u8>> {
    let Ok(root) = vfs.list("") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for name in root {
        if lowercase(name.as_bytes()) != b"fonts" {
            continue;
        }
        let Ok(entries) = vfs.list(&name) else {
            continue;
        };
        for entry in entries {
            let ext = lowercase(&extension(entry.as_bytes()));
            if ext != b"ttf" && ext != b"otf" {
                continue;
            }
            let mut path = name.clone().into_bytes();
            path.push(b'/');
            path.extend_from_slice(entry.as_bytes());
            out.push(path);
        }
    }
    out
}

/// Serialises NUL-terminated strings as the ABI's buffers carry them: one
/// after another, the whole of exactly that many bytes.
fn encode(entries: &[Vec<u8>]) -> Box<[u8]> {
    let total = entries.iter().map(|entry| entry.len() + 1).sum();
    let mut out = Vec::with_capacity(total);
    for entry in entries {
        out.extend_from_slice(entry);
        out.push(0);
    }
    out.into_boxed_slice()
}

/// Hands a buffer to the engine; it comes back through `release`.
///
/// # Safety
/// `data` and `size` must be writable.
unsafe fn hand_out(buffer: Box<[u8]>, data: *mut *mut u8, size: *mut usize) {
    // SAFETY: the caller checked the out-parameters.
    unsafe {
        *size = buffer.len();
        *data = Box::into_raw(buffer).cast::<u8>();
    }
}

/// The engine's `list` entry point: lists `root` (the engine's game folder,
/// relative to its working directory) and returns the number of files, or -1
/// when Susanoo cannot list it. The engine then walks the folder itself.
///
/// The listing also rebuilds the path cache the lookups below answer from, as
/// the engine rebuilds its own when it asks for the folder.
///
/// # Safety
/// `root` must be a NUL-terminated string; `data` and `size` must be writable.
unsafe extern "C" fn list(
    _user: *mut c_void,
    root: *const c_char,
    data: *mut *mut u8,
    size: *mut usize,
) -> c_int {
    if root.is_null() || data.is_null() || size.is_null() {
        return -1;
    }
    // SAFETY: the caller passes a NUL-terminated string (see above).
    let root = unsafe { CStr::from_ptr(root) }.to_bytes().to_vec();

    let listed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| list_root(&root)));
    let Ok(Some((entries, files))) = listed else {
        // SAFETY: the out-parameters are writable (checked above).
        unsafe {
            *data = std::ptr::null_mut();
            *size = 0;
        }
        return -1;
    };

    let buffer = pathcache::encode(&entries).into_boxed_slice();
    // SAFETY: the out-parameters are writable (checked above). The buffer is
    // handed to the engine and comes back through `release` with its length.
    unsafe { hand_out(buffer, data, size) };
    files as c_int
}

/// Lists `root` and rebuilds the path cache the lookups answer from, as the
/// engine's `createPathCache` did. Returns the entries and the file count, or
/// `None` when the folder cannot be listed.
pub(crate) fn list_root(root: &[u8]) -> Option<(Vec<Vec<u8>>, usize)> {
    let root = &susanoo_core::os_path::path(root);
    let (entries, files) = take_prepared(root).or_else(|| list_folder(root))?;
    let built = vfs_host::with(|vfs| Cache::build(&entries, Some(vfs)))
        .unwrap_or_else(|| Cache::build(&entries, None));
    *cache() = Some(built);
    Some((entries, files))
}

/// The font files under a case-insensitive "Fonts" folder, in the order they
/// are added, or `None` when Susanoo cannot answer.
pub(crate) fn font_files_now() -> Option<Vec<Vec<u8>>> {
    vfs_host::with(font_files)
}

/// Lists the folder and logs what happened. Returns the entries and the file
/// count, or `None` when the folder cannot be listed.
fn list_folder(root: &Path) -> Option<(Vec<Vec<u8>>, usize)> {
    let started = Instant::now();
    let mut timings = pathcache::ListTimings::default();
    match pathcache::list_profiled(root, &pathcache::default_cache_dir(), &mut timings) {
        Ok(listing) => {
            let files = listing.file_count();
            log(&format!(
                "fs: path cache {files} entries in {} ms ({})",
                started.elapsed().as_millis(),
                if listing.fresh { "fresh" } else { "cached" },
            ));
            log(&format!(
                "perf: path-index resolve={}us read={}us decode={}us validate={}us walk={}us revalidate={}us write={}us",
                timings.resolve.as_micros(),
                timings.read.as_micros(),
                timings.decode.as_micros(),
                timings.validate.as_micros(),
                timings.walk.as_micros(),
                timings.fingerprint_after_walk.as_micros(),
                timings.write.as_micros(),
            ));
            Some((listing.entries, files))
        }
        Err(err) => {
            log(&format!("fs: path cache not listed by Susanoo ({err})"));
            None
        }
    }
}

/// The engine's `candidates` entry point: the files `name` can mean, in the
/// order `openRead` must try them, as pairs of NUL-terminated path and
/// extension. The count, or -1 when the folder has not been listed (the engine
/// enumerates it itself then).
///
/// # Safety
/// `name` must be a NUL-terminated string; `data` and `size` must be writable.
unsafe extern "C" fn candidates(
    _user: *mut c_void,
    name: *const c_char,
    data: *mut *mut u8,
    size: *mut usize,
) -> c_int {
    if name.is_null() || data.is_null() || size.is_null() {
        return -1;
    }
    // SAFETY: the caller passes a NUL-terminated string (see above).
    let name = unsafe { CStr::from_ptr(name) }.to_bytes().to_vec();

    let listed = panic::catch_unwind(AssertUnwindSafe(|| {
        let cache = cache();
        Some(cache.as_ref()?.candidates(&name))
    }));

    let Ok(Some(pairs)) = listed else {
        // SAFETY: the out-parameters are writable (checked above).
        unsafe {
            *data = std::ptr::null_mut();
            *size = 0;
        }
        return -1;
    };

    let count = pairs.len() / 2;
    // SAFETY: the out-parameters are writable (checked above).
    unsafe { hand_out(encode(&pairs), data, size) };
    count as c_int
}

/// The engine's `fonts` entry point: the font files under a case-insensitive
/// "Fonts" folder, as NUL-terminated paths, or -1 when Susanoo cannot answer.
///
/// # Safety
/// `data` and `size` must be writable.
unsafe extern "C" fn fonts(_user: *mut c_void, data: *mut *mut u8, size: *mut usize) -> c_int {
    if data.is_null() || size.is_null() {
        return -1;
    }

    let listed = panic::catch_unwind(AssertUnwindSafe(font_files_now));

    let Ok(Some(files)) = listed else {
        // SAFETY: the out-parameters are writable (checked above).
        unsafe {
            *data = std::ptr::null_mut();
            *size = 0;
        }
        return -1;
    };

    let count = files.len();
    // SAFETY: the out-parameters are writable (checked above).
    unsafe { hand_out(encode(&files), data, size) };
    count as c_int
}

/// The engine's `release` entry point: frees a buffer returned by `list`,
/// `candidates` or `fonts`.
///
/// # Safety
/// `data` and `size` must come from one successful call, and the buffer must
/// not be used afterwards.
unsafe extern "C" fn release(_user: *mut c_void, data: *mut u8, size: usize) {
    if data.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the call leaked a boxed slice of exactly `size` bytes.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, size)) });
    }));
}

#[cfg(test)]
mod asset_cache_tests {
    use super::*;

    #[test]
    fn lru_preserves_recent_entry_and_byte_budget() {
        let mut cache = AssetCache::default();
        let stamp = |inode| FileStamp {
            device: 0,
            inode,
            length: ASSET_MAX_ITEM,
            modified: (0, 0),
            changed: (0, 0),
        };
        let bytes = vec![1; ASSET_MAX_ITEM as usize];
        for i in 0..4 {
            cache.put(stamp(i), &bytes);
        }
        let mut copy = cache.get(stamp(0)).unwrap();
        copy[0] = 2;
        cache.put(stamp(4), &bytes);
        assert_eq!(cache.used, ASSET_BUDGET);
        assert_eq!(cache.get(stamp(0)).unwrap()[0], 1);
        assert!(cache.get(stamp(1)).is_none());
        assert!(cache.get(stamp(4)).is_some());
    }

    #[test]
    fn replacement_with_same_name_uses_current_disk_file() {
        let dir =
            std::env::temp_dir().join(format!("susanoo-asset-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("asset.png");
        let other = dir.join("new.png");
        let read = || {
            read_asset(
                "asset.png",
                VfsFile::Disk(std::fs::File::open(&path).unwrap()),
            )
        };
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(read(), b"abc");
        assert_eq!(read(), b"abc");
        std::fs::write(&other, b"xyz").unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_eq!(read(), b"xyz");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
