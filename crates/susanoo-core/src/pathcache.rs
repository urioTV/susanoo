//! The game's file list for the engine's path cache.
//!
//! mkxp-z keeps a map from lower-case to mixed-case paths of every file it can
//! open (`FileSystem::createPathCache`). It learns the names by enumerating the
//! game folder through PhysFS and stat-ing every entry. On Android the folder
//! sits on FUSE storage, where that stat per file dominates: 28 723 files took
//! about 20 s on the first launch.
//!
//! This module lists the folder with directory entries alone: `read_dir` and
//! the file type it reports, never per-file metadata. Listings are kept under
//! the data directory (never in the game folder), keyed by the folder's path,
//! and reused while a fingerprint of the directories still matches. Adding,
//! renaming or removing a file changes the modification time of its
//! directory, so the fingerprint needs one `stat` per directory and never reads
//! a directory's contents. On a Pixel's FUSE storage reading every directory
//! of a large game (1682 folders, 28 744 files) takes 13-17 s each time, while
//! a `stat` of each folder takes about 1 s; an entry count in the fingerprint
//! made the "cached" path as slow as a fresh walk.
//!
//! Symbolic links are left out. The engine resolves them through PhysFS, the
//! same way it resolves archive entries.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Cache file format; bump when the layout changes.
pub const FORMAT_VERSION: u32 = 3;

/// First line of a cache file, before the fingerprint.
const MAGIC: &str = "susanoo-paths";
const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// The result of [`list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Relative paths in byte order, exactly as they are on disk. A directory
    /// ends with `/`; the folder itself is not listed.
    pub entries: Vec<Vec<u8>>,
    /// `true` when the folder was walked, `false` when the cache was reused.
    pub fresh: bool,
}

impl Listing {
    /// Number of listed files (directories excluded).
    pub fn file_count(&self) -> usize {
        self.entries.iter().filter(|entry| !is_dir(entry)).count()
    }
}

/// Whether a listed entry is a directory.
pub fn is_dir(entry: &[u8]) -> bool {
    entry.last() == Some(&b'/')
}

/// Serialises entries as NUL-terminated strings, one after another: the form
/// the engine reads through the host ABI and the cache file stores.
pub fn encode(entries: &[Vec<u8>]) -> Vec<u8> {
    let total = entries.iter().map(|entry| entry.len() + 1).sum();
    let mut out = Vec::with_capacity(total);
    for entry in entries {
        out.extend_from_slice(entry);
        out.push(0);
    }
    out
}

/// Parses the form written by [`encode`]. `None` when the buffer is not
/// NUL-terminated or holds an empty entry.
pub fn decode(buffer: &[u8]) -> Option<Vec<Vec<u8>>> {
    if buffer.is_empty() {
        return Some(Vec::new());
    }
    let body = buffer.strip_suffix(&[0])?;
    body.split(|byte| *byte == 0)
        .map(|entry| (!entry.is_empty()).then(|| entry.to_vec()))
        .collect()
}

/// Lists everything under `root` with directory entries only, sorted by byte
/// order. Symbolic links and other special files are skipped.
pub fn walk(root: &Path) -> io::Result<Vec<Vec<u8>>> {
    walk_until_cancelled(root, &|| false)
}

fn walk_until_cancelled(root: &Path, cancelled: &impl Fn() -> bool) -> io::Result<Vec<Vec<u8>>> {
    let mut entries = Vec::new();
    let mut pending = vec![(Vec::new(), root.to_path_buf())];

    while let Some((prefix, dir)) = pending.pop() {
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "path index warmup cancelled",
            ));
        }
        for item in fs::read_dir(&dir)? {
            if cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "path index warmup cancelled",
                ));
            }
            let item = item?;
            let mut relative = prefix.clone();
            if !relative.is_empty() {
                relative.push(b'/');
            }
            relative.extend_from_slice(crate::os_path::bytes(&item.file_name()));

            let file_type = item.file_type()?;
            if file_type.is_dir() {
                let mut listed = relative.clone();
                listed.push(b'/');
                entries.push(listed);
                pending.push((relative, item.path()));
            } else if file_type.is_file() {
                entries.push(relative.clone());
                // An archive next to the game is mounted by the engine, but its
                // entries have to be in the listing as well: the engine seeds
                // the path cache from this list and then only fills in what it
                // enumerates, which does not reach inside a mounted archive.
                if let Some(archive) = archive_entries(&item.path()) {
                    entries.extend(archive);
                }
            }
        }
    }

    entries.sort();
    Ok(entries)
}

/// The entries of an RGSS archive, named relative to the game folder.
///
/// `None` when the file is not an archive or cannot be read; a broken archive
/// must not stop the rest of the listing.
fn archive_entries(path: &Path) -> Option<Vec<Vec<u8>>> {
    if !is_archive_name(path.file_name()?) {
        return None;
    }
    let archive = rgss::Archive::open(path).ok()?;
    let mut listed = Vec::with_capacity(archive.entries().len() * 2);
    for entry in archive.entries() {
        // The engine mounts an archive at the game folder's root, so its
        // entries are named without the archive's own name.
        let full = entry.raw_name.clone();
        let mut prefix: Vec<u8> = Vec::new();
        for part in entry.name.split('/') {
            if part.is_empty() {
                continue;
            }
            if !prefix.is_empty() {
                prefix.push(b'/');
            }
            prefix.extend_from_slice(crate::os_path::bytes(part.as_ref()));
            if prefix != full {
                let mut dir = prefix.clone();
                dir.push(b'/');
                listed.push(dir);
            }
        }
        if !full.is_empty() {
            listed.push(full);
        }
    }
    Some(listed)
}

/// A fingerprint of the folder: the root path and, for every directory
/// (the root included), its name and modification time.
///
/// One `stat` per directory; no directory is read and no file is touched.
pub fn fingerprint(root: &Path, entries: &[Vec<u8>]) -> io::Result<u64> {
    let workers = if cfg!(target_os = "android") { 4 } else { 1 };
    fingerprint_with_workers(root, entries, workers)
}

fn directory_stamp(root: &Path, relative: &[u8]) -> io::Result<Option<u128>> {
    let metadata = match fs::metadata(root.join(crate::os_path::from_bytes(relative))) {
        Ok(metadata) => metadata,
        // Directories contributed by an archive do not exist on disk.
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !metadata.is_dir() {
        return Ok(None);
    }
    Ok(Some(
        metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos()),
    ))
}

fn fingerprint_with_workers(root: &Path, entries: &[Vec<u8>], workers: usize) -> io::Result<u64> {
    let mut hash = hash_bytes(FNV_OFFSET, crate::os_path::path_bytes(root));

    let root_dir: &[u8] = b"";
    let subdirectories = entries
        .iter()
        .filter(|entry| is_dir(entry))
        .map(|entry| &entry[..entry.len() - 1]);

    let mut seen = HashSet::new();
    // Archive listings repeat a directory for every descendant.
    let dirs: Vec<_> = std::iter::once(root_dir)
        .chain(subdirectories)
        .filter(|relative| seen.insert(*relative))
        .collect();
    let fold = |hash: &mut u64, relative: &[u8], modified: Option<u128>| {
        if let Some(modified) = modified {
            *hash = hash_bytes(*hash, relative);
            *hash = hash_bytes(*hash, &[0]);
            *hash = hash_bytes(*hash, &modified.to_le_bytes());
        }
    };
    if workers > 1 && dirs.len() >= 128 {
        // Android shared storage may block independently on each metadata
        // call. Keep a small, fixed number in flight; fold in listing order
        // so sequential/parallel validation produce the same fingerprint.
        std::thread::scope(|scope| -> io::Result<()> {
            let mut handles = Vec::new();
            for chunk in dirs.chunks(dirs.len().div_ceil(workers)) {
                let handle = std::thread::Builder::new()
                    .name("path-index-stat".into())
                    .spawn_scoped(scope, move || {
                        chunk
                            .iter()
                            .map(|p| directory_stamp(root, p))
                            .collect::<io::Result<Vec<_>>>()
                    });
                handles.push((chunk, handle));
            }
            for (chunk, handle) in handles {
                match handle {
                    Ok(handle) => {
                        let stamps = handle
                            .join()
                            .map_err(|_| io::Error::other("path index validator panicked"))??;
                        for (relative, stamp) in chunk.iter().zip(stamps) {
                            fold(&mut hash, relative, stamp);
                        }
                    }
                    Err(_) => {
                        for relative in chunk {
                            fold(&mut hash, relative, directory_stamp(root, relative)?);
                        }
                    }
                }
            }
            Ok(())
        })?;
    } else {
        for relative in dirs {
            fold(&mut hash, relative, directory_stamp(root, relative)?);
        }
    }

    // A repacked archive leaves the folders untouched, so its own size and
    // modification time decide whether the listing is still current.
    for entry in entries.iter().filter(|entry| !is_dir(entry)) {
        let relative = crate::os_path::from_bytes(entry);
        if !is_archive_name(&relative) {
            continue;
        }
        let path = root.join(relative);
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos());
        hash = hash_bytes(hash, entry);
        hash = hash_bytes(hash, &[0]);
        hash = hash_bytes(hash, &metadata.len().to_le_bytes());
        hash = hash_bytes(hash, &modified.to_le_bytes());
    }

    Ok(hash)
}

/// Whether a name is an RGSS archive, by extension.
fn is_archive_name(name: &OsStr) -> bool {
    match Path::new(name).extension() {
        Some(ext) => {
            let ext = crate::os_path::bytes(ext);
            [b"rgssad", b"rgss2a", b"rgss3a"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(*suffix))
        }
        None => false,
    }
}

/// Lists the game folder, reusing the cache in `cache_dir` when its
/// fingerprint still matches. A missing or unreadable cache is rebuilt; a cache
/// that cannot be written is not an error.
pub fn list(root: &Path, cache_dir: &Path) -> io::Result<Listing> {
    list_profiled(root, cache_dir, &mut ListTimings::default())
}

/// Separate timings for disk reads, parsing, validation and rebuilding.
#[derive(Debug, Default)]
pub struct ListTimings {
    pub resolve: Duration,
    pub read: Duration,
    pub decode: Duration,
    pub validate: Duration,
    pub walk: Duration,
    pub fingerprint_after_walk: Duration,
    pub write: Duration,
}

/// The same listing operation with timings for the launch diagnostics.
pub fn list_profiled(
    root: &Path,
    cache_dir: &Path,
    timings: &mut ListTimings,
) -> io::Result<Listing> {
    *timings = ListTimings::default();
    let started = Instant::now();
    let root = root.canonicalize()?;
    timings.resolve = started.elapsed();
    let cache = cache_dir.join(cache_name(&root));

    if let Some(entries) = read_cache(&cache, &root, timings) {
        return Ok(Listing {
            entries,
            fresh: false,
        });
    }

    let started = Instant::now();
    let entries = walk(&root)?;
    timings.walk = started.elapsed();
    let started = Instant::now();
    let print = fingerprint(&root, &entries)?;
    timings.fingerprint_after_walk = started.elapsed();
    // A game folder always holds a file (its Game.ini at least). A walk with no
    // file is a folder the process may not list yet — Android's shared storage
    // shows the folders but none of their files before the app holds its
    // storage permission — so it is not cached: such a cache would hide every
    // file until a folder changed.
    if entries.iter().any(|entry| !is_dir(entry)) {
        let started = Instant::now();
        let _ = write_cache(&cache, print, &entries);
        timings.write = started.elapsed();
    }

    Ok(Listing {
        entries,
        fresh: true,
    })
}

/// Build a missing cache opportunistically. A ready cache is not opened or
/// trusted here; launch still validates it against the filesystem.
pub fn warm_missing(
    root: &Path,
    cache_dir: &Path,
    cancelled: impl Fn() -> bool,
) -> io::Result<bool> {
    let root = root.canonicalize()?;
    let cache = cache_dir.join(cache_name(&root));
    if cache.exists() || cancelled() {
        return Ok(false);
    }
    let entries = walk_until_cancelled(&root, &cancelled)?;
    if cancelled() {
        return Ok(false);
    }
    let stamp = fingerprint(&root, &entries)?;
    if cancelled() || cache.exists() {
        return Ok(false);
    }
    write_cache(&cache, stamp, &entries)?;
    Ok(true)
}

/// Where Susanoo keeps the listings: `<data dir>/cache/paths`.
pub fn default_cache_dir() -> PathBuf {
    crate::settings::data_dir().join("cache").join("paths")
}

fn cache_name(root: &Path) -> String {
    format!(
        "{:016x}.paths",
        hash_bytes(FNV_OFFSET, crate::os_path::path_bytes(root))
    )
}

fn header(print: u64) -> String {
    format!("{MAGIC} {FORMAT_VERSION} {print:016x}\n")
}

fn read_cache(cache: &Path, root: &Path, timings: &mut ListTimings) -> Option<Vec<Vec<u8>>> {
    let started = Instant::now();
    let body = fs::File::open(cache).and_then(|file| {
        let mut body = Vec::new();
        file.take((MAX_CACHE_BYTES + 1) as u64)
            .read_to_end(&mut body)?;
        Ok(body)
    });
    timings.read = started.elapsed();
    let started = Instant::now();
    let parsed = parse_cache(&body.ok()?);
    timings.decode = started.elapsed();
    let (stored, entries) = parsed?;
    // A listing without files is never kept (see `list_profiled`); one written
    // by an older build is not trusted either.
    if !entries.iter().any(|entry| !is_dir(entry)) {
        return None;
    }
    let started = Instant::now();
    let current = fingerprint(root, &entries);
    timings.validate = started.elapsed();
    (current.ok()? == stored).then_some(entries)
}

fn parse_cache(body: &[u8]) -> Option<(u64, Vec<Vec<u8>>)> {
    if body.len() > MAX_CACHE_BYTES {
        return None;
    }
    let newline = body.iter().position(|byte| *byte == b'\n')?;
    let line = std::str::from_utf8(&body[..newline]).ok()?;

    let mut words = line.split(' ');
    if words.next()? != MAGIC || words.next()? != FORMAT_VERSION.to_string() {
        return None;
    }
    let stored = u64::from_str_radix(words.next()?, 16).ok()?;
    if words.next().is_some() {
        return None;
    }

    let entries = decode(&body[newline + 1..])?;
    // Never pass malformed records from a damaged cache to filesystem calls.
    if entries.iter().any(|entry| {
        let name = entry.strip_suffix(b"/").unwrap_or(entry);
        name.split(|byte| *byte == b'/')
            .any(|part| part.is_empty() || part == b"." || part == b"..")
    }) {
        return None;
    }
    Some((stored, entries))
}

fn write_cache(cache: &Path, print: u64, entries: &[Vec<u8>]) -> io::Result<()> {
    if let Some(parent) = cache.parent() {
        fs::create_dir_all(parent)?;
    }
    let header = header(print);
    let total = entries.iter().try_fold(header.len(), |total, entry| {
        total
            .checked_add(entry.len())?
            .checked_add(1)
            .filter(|n| *n <= MAX_CACHE_BYTES)
    });
    if total.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "path index exceeds cache budget",
        ));
    }
    let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    #[cfg(not(target_os = "wasi"))]
    let temporary = cache.with_extension(format!("{}.{}.tmp", std::process::id(), n));
    // Each guest has a private data mount and WASI has no process IDs.
    #[cfg(target_os = "wasi")]
    let temporary = cache.with_extension(format!("guest.{n}.tmp"));
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        let mut file = file;
        file.write_all(header.as_bytes())?;
        file.write_all(&encode(entries))?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, cache)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A fresh directory under the system temporary directory.
    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "susanoo-pathcache-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temporary directory");
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn repeated_archive_directory_records_do_not_change_fingerprint() {
        let root = temp_dir("repeated-dirs");
        fs::create_dir(root.join("Data")).unwrap();
        let unique = vec![b"Data/".to_vec(), b"Virtual/".to_vec()];
        let repeated = [unique.as_slice(), unique.as_slice()].concat();
        assert_eq!(
            fingerprint(&root, &unique).unwrap(),
            fingerprint(&root, &repeated).unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn warmup_is_cancellable_and_launch_revalidates_warmed_index() {
        let root = sample_game("warmup");
        let dir = temp_dir("warmup-cache");
        let calls = std::cell::Cell::new(0);
        let result = warm_missing(&root, &dir, || {
            calls.set(calls.get() + 1);
            calls.get() > 3
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert!(warm_missing(&root, &dir, || false).unwrap());
        assert!(!warm_missing(&root, &dir, || false).unwrap());
        assert!(!list(&root, &dir).unwrap().fresh);
        fs::write(root.join("Data/New.rxdata"), b"new").unwrap();
        let updated = list(&root, &dir).unwrap();
        assert!(updated.fresh);
        assert!(updated.entries.contains(&b"Data/New.rxdata".to_vec()));
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disk_cache_rejects_absolute_and_traversing_records() {
        for name in [b"/bad/".as_slice(), b"ok/../bad/", b"ok//bad", b"./asset"] {
            let mut data = header(0).into_bytes();
            data.extend(encode(&[name.to_vec()]));
            assert!(parse_cache(&data).is_none());
        }
    }

    #[test]
    fn parallel_validation_matches_sequential_before_and_after_edit() {
        let root = temp_dir("parallel");
        for index in 0..256 {
            fs::create_dir(root.join(format!("dir{index}"))).unwrap();
        }
        let entries = walk(&root).unwrap();
        let before = fingerprint_with_workers(&root, &entries, 1).unwrap();
        assert_eq!(
            before,
            fingerprint_with_workers(&root, &entries, 4).unwrap()
        );
        fs::remove_dir(root.join("dir129")).unwrap();
        let after = fingerprint_with_workers(&root, &entries, 4).unwrap();
        assert_ne!(before, after);
        assert_eq!(after, fingerprint_with_workers(&root, &entries, 1).unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_cache_writes_publish_a_complete_index() {
        let root = sample_game("concurrent");
        let dir = temp_dir("concurrent-cache");
        let cache = dir.join("shared.paths");
        let entries = walk(&root).unwrap();
        let stamp = fingerprint(&root, &entries).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| write_cache(&cache, stamp, &entries).unwrap());
            }
        });
        assert_eq!(
            read_cache(&cache, &root, &mut ListTimings::default()),
            Some(entries)
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// A small game with the usual RPG Maker layout and mixed-case names.
    fn sample_game(tag: &str) -> PathBuf {
        let game = temp_dir(tag);
        write(&game.join("Game.ini"), b"[Game]\n");
        write(&game.join("Data/Map001.RXDATA"), b"map");
        write(&game.join("Data/sub/Tileset.rxdata"), b"tiles");
        write(&game.join("Graphics/Pictures/Title.PNG"), b"png");
        fs::create_dir_all(game.join("Empty")).unwrap();
        game
    }

    fn bytes(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    #[test]
    fn walk_lists_files_and_directories_in_order() {
        let game = sample_game("walk");
        let entries = walk(&game).unwrap();

        let expected: Vec<Vec<u8>> = [
            "Data/",
            "Data/Map001.RXDATA",
            "Data/sub/",
            "Data/sub/Tileset.rxdata",
            "Empty/",
            "Game.ini",
            "Graphics/",
            "Graphics/Pictures/",
            "Graphics/Pictures/Title.PNG",
        ]
        .iter()
        .map(|text| bytes(text))
        .collect();
        assert_eq!(entries, expected);

        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn fresh_and_cached_listings_are_equal() {
        let game = sample_game("cached");
        let cache = temp_dir("cached-cache");

        let fresh = list(&game, &cache).unwrap();
        assert!(fresh.fresh);
        assert_eq!(fresh.file_count(), 4);

        let cached = list(&game, &cache).unwrap();
        assert!(!cached.fresh, "the second listing reuses the cache");
        assert_eq!(cached.entries, fresh.entries);
        assert_eq!(cached.entries, walk(&game.canonicalize().unwrap()).unwrap());

        fs::remove_dir_all(&game).unwrap();
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn adding_renaming_or_removing_a_file_changes_the_fingerprint() {
        let game = sample_game("print");
        let root = game.canonicalize().unwrap();
        let before = fingerprint(&root, &walk(&root).unwrap()).unwrap();

        // Directory times have coarse granularity on some file systems.
        std::thread::sleep(Duration::from_millis(20));
        write(&game.join("Data/Map002.rxdata"), b"map");
        let added = fingerprint(&root, &walk(&root).unwrap()).unwrap();
        assert_ne!(added, before, "an added file changes the fingerprint");

        std::thread::sleep(Duration::from_millis(20));
        fs::rename(
            game.join("Data/Map002.rxdata"),
            game.join("Data/Map003.rxdata"),
        )
        .unwrap();
        let renamed = fingerprint(&root, &walk(&root).unwrap()).unwrap();
        assert_ne!(renamed, added, "a renamed file changes the fingerprint");

        std::thread::sleep(Duration::from_millis(20));
        fs::remove_file(game.join("Data/Map003.rxdata")).unwrap();
        let removed = fingerprint(&root, &walk(&root).unwrap()).unwrap();
        assert_ne!(removed, renamed, "a removed file changes the fingerprint");

        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn a_change_rebuilds_the_listing() {
        let game = sample_game("rebuild");
        let cache = temp_dir("rebuild-cache");
        list(&game, &cache).unwrap();

        std::thread::sleep(Duration::from_millis(20));
        write(&game.join("Graphics/Pictures/New.png"), b"png");
        let listing = list(&game, &cache).unwrap();
        assert!(listing.fresh, "the stale cache is not reused");
        assert!(
            listing
                .entries
                .contains(&bytes("Graphics/Pictures/New.png"))
        );

        fs::remove_dir_all(&game).unwrap();
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn mixed_case_names_are_kept_exactly() {
        let game = sample_game("case");
        let entries = walk(&game).unwrap();

        assert!(entries.contains(&bytes("Data/Map001.RXDATA")));
        assert!(entries.contains(&bytes("Graphics/Pictures/Title.PNG")));
        assert!(!entries.contains(&bytes("data/map001.rxdata")));

        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn names_that_are_not_utf8_are_kept_byte_for_byte() {
        let game = sample_game("bytes");
        let cache = temp_dir("bytes-cache");
        let odd = crate::os_path::from_bytes(b"Data/caf\xe9\xff.rxdata");
        write(&game.join(odd), b"odd");

        let fresh = list(&game, &cache).unwrap();
        let wanted = b"Data/caf\xe9\xff.rxdata".to_vec();
        assert!(fresh.entries.contains(&wanted));

        let cached = list(&game, &cache).unwrap();
        assert!(cached.entries.contains(&wanted));
        assert_eq!(cached.entries, fresh.entries);

        let buffer = encode(&fresh.entries);
        assert_eq!(decode(&buffer), Some(fresh.entries));

        fs::remove_dir_all(&game).unwrap();
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn symbolic_links_are_left_to_the_engine() {
        let game = sample_game("links");
        std::os::unix::fs::symlink(game.join("Game.ini"), game.join("Link.ini")).unwrap();
        std::os::unix::fs::symlink(game.join("Data"), game.join("LinkedData")).unwrap();

        let entries = walk(&game).unwrap();
        assert!(!entries.contains(&bytes("Link.ini")));
        assert!(!entries.contains(&bytes("LinkedData/")));
        assert!(entries.contains(&bytes("Game.ini")));

        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn an_archive_beside_the_game_is_listed_with_its_entries() {
        let dir = temp_dir("archive");
        std::fs::write(dir.join("Game.ini"), b"[Game]\nTitle=x\n").unwrap();
        std::fs::write(
            dir.join("Game.rgssad"),
            rgss::testing::rgss1(
                &[
                    (b"Data/Scripts.rxdata", b"one"),
                    (b"Data/System.rxdata", b"two"),
                ],
                1,
            ),
        )
        .unwrap();

        let entries = walk(&dir).unwrap();
        let as_text: Vec<String> = entries
            .iter()
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect();

        assert!(as_text.contains(&"Game.ini".to_string()));
        assert!(as_text.contains(&"Game.rgssad".to_string()));
        assert!(as_text.contains(&"Data/".to_string()));
        assert!(as_text.contains(&"Data/Scripts.rxdata".to_string()));
        assert!(as_text.contains(&"Data/System.rxdata".to_string()));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn encode_and_decode_round_trip() {
        let entries = vec![bytes("Data/"), bytes("Data/Map001.RXDATA")];
        let buffer = encode(&entries);
        assert_eq!(buffer, b"Data/\0Data/Map001.RXDATA\0");
        assert_eq!(decode(&buffer), Some(entries));
        assert_eq!(decode(b""), Some(Vec::new()));
    }

    #[test]
    fn decode_rejects_damaged_buffers() {
        assert_eq!(decode(b"Data/Map001.RXDATA"), None, "not terminated");
        assert_eq!(decode(b"a\0\0b\0"), None, "empty entry");
    }

    #[test]
    fn a_damaged_cache_is_rebuilt() {
        let game = sample_game("damaged");
        let cache = temp_dir("damaged-cache");
        let fresh = list(&game, &cache).unwrap();

        let file = fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(&file, b"garbage without a header").unwrap();

        let rebuilt = list(&game, &cache).unwrap();
        assert!(rebuilt.fresh);
        assert_eq!(rebuilt.entries, fresh.entries);

        fs::remove_dir_all(&game).unwrap();
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn a_listing_without_files_is_never_cached_nor_trusted() {
        // A folder the process cannot list yet (Android's shared storage before
        // the storage permission) walks as empty; caching that would hide every
        // file once the folder becomes readable.
        let game = temp_dir("empty-game");
        let cache = temp_dir("empty-cache");
        fs::create_dir(game.join("Data")).unwrap();
        let first = list(&game, &cache).unwrap();
        assert!(first.fresh);
        assert_eq!(first.entries, vec![b"Data/".to_vec()]);
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);

        // A cache of nothing written by an older build is rebuilt.
        let root = game.canonicalize().unwrap();
        let folders = vec![b"Data/".to_vec()];
        let print = fingerprint(&root, &folders).unwrap();
        write_cache(&cache.join(cache_name(&root)), print, &folders).unwrap();
        let trusted = list(&game, &cache).unwrap();
        assert!(trusted.fresh, "a cached empty listing is walked again");
        fs::write(game.join("Game.ini"), b"[Game]\n").unwrap();
        let listed = list(&game, &cache).unwrap();
        assert!(listed.fresh);
        assert_eq!(
            listed.entries,
            vec![b"Data/".to_vec(), b"Game.ini".to_vec()]
        );

        fs::remove_dir_all(&game).unwrap();
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let cache = temp_dir("missing-cache");
        let missing = cache.join("no-such-game");
        assert!(list(&missing, &cache).is_err());
        fs::remove_dir_all(&cache).unwrap();
    }

    /// What mkxp-z did before: every entry stat-ed, as PhysFS does it.
    fn walk_with_stat(root: &Path) -> usize {
        let mut files = 0;
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for item in fs::read_dir(&dir).unwrap() {
                let path = item.unwrap().path();
                let metadata = fs::metadata(&path).unwrap();
                if metadata.is_dir() {
                    pending.push(path);
                } else {
                    files += 1;
                }
            }
        }
        files
    }

    /// Benchmark on a real game folder (never written to: the listings go to
    /// a temporary cache). Run with:
    /// `SUSANOO_BENCH_GAME=~/Games/InfiniteFusion cargo test -p susanoo-core \
    ///     --release -- --ignored --nocapture bench_game_folder`
    #[test]
    #[ignore = "benchmark: set SUSANOO_BENCH_GAME to a game folder"]
    fn bench_game_folder() {
        use std::time::Instant;

        let game = PathBuf::from(
            std::env::var_os("SUSANOO_BENCH_GAME").expect("SUSANOO_BENCH_GAME is not set"),
        );
        let root = game.canonicalize().unwrap();
        let cache = temp_dir("bench-cache");

        for round in 1..=2 {
            let started = Instant::now();
            let stat_files = walk_with_stat(&root);
            let stat_ms = started.elapsed().as_millis();

            let started = Instant::now();
            let fresh = walk(&root).unwrap();
            let fresh_ms = started.elapsed().as_millis();

            let _ = fs::remove_dir_all(&cache);
            let started = Instant::now();
            let built = list(&root, &cache).unwrap();
            let built_ms = started.elapsed().as_millis();
            assert!(built.fresh);

            let started = Instant::now();
            let mut timings = ListTimings::default();
            let cached = list_profiled(&root, &cache, &mut timings).unwrap();
            let cached_ms = started.elapsed().as_millis();
            assert!(!cached.fresh);
            assert_eq!(cached.entries, fresh);

            println!(
                "round {round}: stat walk {stat_files} files in {stat_ms} ms; \
                 fresh listing {} files in {fresh_ms} ms; \
                 list with empty cache {built_ms} ms; cached list {cached_ms} ms",
                built.file_count(),
            );
            println!("cached stages: {timings:?}");
        }

        fs::remove_dir_all(&cache).unwrap();
    }
}
