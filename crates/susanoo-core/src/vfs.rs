//! The engine's virtual file system: the game folder and its archives.
//!
//! mkxp-z reads every game file through PhysFS: a search path of folders and
//! archives, each mounted at a point in one virtual tree, searched in order.
//! This is the same model in Rust, for the engine's `filesystem.cpp` behind
//! the host ABI (`MkxpzHostVfs`).
//!
//! What PhysFS does and this keeps:
//! - Paths use `/`, are relative to the virtual root, and may not contain
//!   `..` (a bad file name, not an error further down). Empty components and
//!   `.` are ignored.
//! - Names are case-sensitive; the engine's path cache handles case.
//! - Mounts are searched in the order they were added; mounting a path twice
//!   is a no-op; unmounting takes the name used to mount.
//! - Symbolic links in folders are invisible unless permitted.
//! - Listing a folder merges every mount, each name once, mount order first.
//!
//! Folders and RGSS archives (`.rgssad`, `.rgss2a`, `.rgss3a`) can be
//! mounted; PhysFS's ZIP and other archivers are not provided.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rgss::Archive;

/// Why a call failed; the engine turns these into PhysFS-like messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VfsError {
    /// No mount has the path, or the mount name is unknown.
    NotFound,
    /// The path contains `..` or is otherwise unusable.
    BadFilename,
    /// The path to mount is neither a folder nor a readable archive.
    Unsupported,
    /// The operating system refused (permissions, a broken file).
    Io,
    /// The path is a folder where a file was expected.
    NotAFile,
}

/// What a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
}

/// Splits a virtual path into components, as PhysFS sanitises it.
pub fn components(path: &str) -> Result<Vec<&str>, VfsError> {
    let mut out = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(VfsError::BadFilename),
            part if part.contains('\\') || part.contains(':') => {
                return Err(VfsError::BadFilename);
            }
            part => out.push(part),
        }
    }
    Ok(out)
}

/// An archive's contents as a tree.
struct ArchiveTree {
    archive: Archive,
    /// Full path ("Data/Map001.rxdata") to entry index.
    files: HashMap<String, usize>,
    /// Folder path ("" for the root) to the names directly inside it.
    dirs: BTreeMap<String, BTreeSet<String>>,
}

impl ArchiveTree {
    fn new(archive: Archive) -> Self {
        let mut files = HashMap::new();
        let mut dirs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        dirs.entry(String::new()).or_default();
        for (index, entry) in archive.entries().iter().enumerate() {
            let parts: Vec<&str> = entry.name.split('/').filter(|p| !p.is_empty()).collect();
            if parts.is_empty() {
                continue;
            }
            let mut parent = String::new();
            for (depth, part) in parts.iter().enumerate() {
                dirs.entry(parent.clone())
                    .or_default()
                    .insert((*part).to_string());
                let path = if parent.is_empty() {
                    (*part).to_string()
                } else {
                    format!("{parent}/{part}")
                };
                if depth + 1 < parts.len() {
                    dirs.entry(path.clone()).or_default();
                }
                parent = path;
            }
            // The first entry of a name wins, as the archive lists it.
            files.entry(parent).or_insert(index);
        }
        Self {
            archive,
            files,
            dirs,
        }
    }
}

enum Source {
    Folder(PathBuf),
    Archive(Arc<ArchiveTree>),
}

struct Mount {
    /// The name it was mounted with (the search path reports this).
    name: String,
    /// Where it sits in the virtual tree.
    point: Vec<String>,
    source: Source,
}

/// An open file: a folder's file is read from disk, an archive entry is
/// decrypted into memory on open.
pub enum VfsFile {
    Disk(File),
    Memory(Cursor<Vec<u8>>),
}

impl VfsFile {
    /// Length in bytes.
    pub fn len(&self) -> io::Result<u64> {
        match self {
            Self::Disk(file) => Ok(file.metadata()?.len()),
            Self::Memory(cursor) => Ok(cursor.get_ref().len() as u64),
        }
    }

    /// Whether the file is empty.
    pub fn is_empty(&self) -> io::Result<bool> {
        Ok(self.len()? == 0)
    }
}

impl Read for VfsFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Disk(file) => file.read(buf),
            Self::Memory(cursor) => cursor.read(buf),
        }
    }
}

impl Seek for VfsFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Disk(file) => file.seek(pos),
            Self::Memory(cursor) => cursor.seek(pos),
        }
    }
}

/// The search path.
#[derive(Default)]
pub struct Vfs {
    mounts: Vec<Mount>,
    allow_symlinks: bool,
}

/// Where a virtual path lands in a mount.
enum Hit<'a> {
    /// Inside the mount, at these components.
    Inside(&'a Mount, Vec<&'a str>),
    /// Above the mount: the path is a folder leading to its mount point,
    /// whose next component is this.
    Above(&'a str),
}

fn hit<'a>(mount: &'a Mount, path: &[&'a str]) -> Option<Hit<'a>> {
    let point = &mount.point;
    if path.len() >= point.len() {
        if path.iter().zip(point).all(|(a, b)| a == b) {
            return Some(Hit::Inside(mount, path[point.len()..].to_vec()));
        }
        return None;
    }
    if path.iter().zip(point).all(|(a, b)| a == b) {
        return Some(Hit::Above(point[path.len()].as_str()));
    }
    None
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    /// PhysFS's `permitSymbolicLinks`.
    pub fn permit_symlinks(&mut self, allow: bool) {
        self.allow_symlinks = allow;
    }

    /// Adds `path` (a folder or an RGSS archive) at the end of the search
    /// path, at `point` in the virtual tree. A relative path is taken from
    /// the current directory now. Mounting a name twice does nothing.
    pub fn mount(&mut self, path: &str, point: &str) -> Result<(), VfsError> {
        if self.mounts.iter().any(|m| m.name == path) {
            return Ok(());
        }
        let point = components(point)?.into_iter().map(str::to_owned).collect();
        let real = std::path::absolute(Path::new(path)).map_err(|_| VfsError::NotFound)?;
        let metadata = fs::metadata(&real).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => VfsError::NotFound,
            _ => VfsError::Io,
        })?;
        let source = if metadata.is_dir() {
            Source::Folder(real)
        } else {
            let archive = Archive::open(&real).map_err(|_| VfsError::Unsupported)?;
            Source::Archive(Arc::new(ArchiveTree::new(archive)))
        };
        self.mounts.push(Mount {
            name: path.to_owned(),
            point,
            source,
        });
        Ok(())
    }

    /// Removes the mount added as `path`.
    pub fn unmount(&mut self, path: &str) -> Result<(), VfsError> {
        let before = self.mounts.len();
        self.mounts.retain(|m| m.name != path);
        if self.mounts.len() == before {
            return Err(VfsError::NotFound);
        }
        Ok(())
    }

    /// The mounts' names, in search order.
    pub fn search_path(&self) -> Vec<String> {
        self.mounts.iter().map(|m| m.name.clone()).collect()
    }

    /// Kind of a folder entry on disk, honouring the symlink rule.
    fn disk_kind(&self, path: &Path) -> Option<Kind> {
        let metadata = fs::symlink_metadata(path).ok()?;
        let metadata = if metadata.file_type().is_symlink() {
            if !self.allow_symlinks {
                return None;
            }
            fs::metadata(path).ok()?
        } else {
            metadata
        };
        if metadata.is_dir() {
            Some(Kind::Directory)
        } else if metadata.is_file() {
            Some(Kind::File)
        } else {
            None
        }
    }

    fn kind_in(&self, mount: &Mount, inner: &[&str]) -> Option<Kind> {
        match &mount.source {
            Source::Folder(root) => {
                let mut path = root.clone();
                path.extend(inner);
                self.disk_kind(&path)
            }
            Source::Archive(tree) => {
                let key = inner.join("/");
                if tree.dirs.contains_key(&key) {
                    Some(Kind::Directory)
                } else if tree.files.contains_key(&key) {
                    Some(Kind::File)
                } else {
                    None
                }
            }
        }
    }

    /// What `path` is in the first mount that has it.
    pub fn stat(&self, path: &str) -> Result<Option<Kind>, VfsError> {
        let parts = components(path)?;
        if parts.is_empty() {
            return Ok(Some(Kind::Directory));
        }
        for mount in &self.mounts {
            match hit(mount, &parts) {
                Some(Hit::Inside(mount, inner)) => {
                    if let Some(kind) = self.kind_in(mount, &inner) {
                        return Ok(Some(kind));
                    }
                }
                Some(Hit::Above(_)) => return Ok(Some(Kind::Directory)),
                None => {}
            }
        }
        Ok(None)
    }

    /// The names directly inside folder `dir`, every mount merged, each name
    /// once: mount order first, then by name within a mount.
    pub fn list(&self, dir: &str) -> Result<Vec<String>, VfsError> {
        let parts = components(dir)?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut add = |name: String, out: &mut Vec<String>| {
            if seen.insert(name.clone()) {
                out.push(name);
            }
        };
        for mount in &self.mounts {
            match hit(mount, &parts) {
                Some(Hit::Above(next)) => add(next.to_owned(), &mut out),
                Some(Hit::Inside(mount, inner)) => {
                    let mut names: Vec<String> = match &mount.source {
                        Source::Folder(root) => {
                            let mut path = root.clone();
                            path.extend(&inner);
                            match fs::read_dir(&path) {
                                Ok(entries) => entries
                                    .filter_map(Result::ok)
                                    .filter(|entry| self.disk_kind(&entry.path()).is_some())
                                    .filter_map(|entry| entry.file_name().into_string().ok())
                                    .collect(),
                                Err(_) => Vec::new(),
                            }
                        }
                        Source::Archive(tree) => tree
                            .dirs
                            .get(&inner.join("/"))
                            .map(|names| names.iter().cloned().collect())
                            .unwrap_or_default(),
                    };
                    names.sort();
                    for name in names {
                        add(name, &mut out);
                    }
                }
                None => {}
            }
        }
        Ok(out)
    }

    /// Opens the file at `path` from the first mount that has it.
    pub fn open(&self, path: &str) -> Result<VfsFile, VfsError> {
        let parts = components(path)?;
        for mount in &self.mounts {
            let Some(Hit::Inside(mount, inner)) = hit(mount, &parts) else {
                continue;
            };
            match self.kind_in(mount, &inner) {
                Some(Kind::File) => {}
                Some(Kind::Directory) => return Err(VfsError::NotAFile),
                None => continue,
            }
            return match &mount.source {
                Source::Folder(root) => {
                    let mut real = root.clone();
                    real.extend(&inner);
                    File::open(real)
                        .map(VfsFile::Disk)
                        .map_err(|_| VfsError::Io)
                }
                Source::Archive(tree) => {
                    let index = tree.files[&inner.join("/")];
                    tree.archive
                        .read(index)
                        .map(|data| VfsFile::Memory(Cursor::new(data)))
                        .map_err(|_| VfsError::Io)
                }
            };
        }
        Err(VfsError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("susanoo-vfs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn read_all(vfs: &Vfs, path: &str) -> Vec<u8> {
        let mut out = Vec::new();
        vfs.open(path).unwrap().read_to_end(&mut out).unwrap();
        out
    }

    fn mount(vfs: &mut Vfs, path: &Path, point: &str) {
        vfs.mount(path.to_str().unwrap(), point).unwrap();
    }

    #[test]
    fn a_folder_reads_lists_and_stats_like_physfs() {
        let game = temp_dir("folder");
        write(&game.join("Data/Map001.rxdata"), b"map");
        write(&game.join("Game.ini"), b"[Game]");
        let mut vfs = Vfs::new();
        mount(&mut vfs, &game, "");

        assert_eq!(read_all(&vfs, "Data/Map001.rxdata"), b"map");
        assert_eq!(read_all(&vfs, "./Data//Map001.rxdata"), b"map", "sanitised");
        assert_eq!(vfs.stat("Data").unwrap(), Some(Kind::Directory));
        assert_eq!(vfs.stat("").unwrap(), Some(Kind::Directory));
        assert_eq!(
            vfs.stat("data/map001.rxdata").unwrap(),
            None,
            "case-sensitive"
        );
        assert_eq!(vfs.list("").unwrap(), vec!["Data", "Game.ini"]);
        assert_eq!(vfs.open("Data").err(), Some(VfsError::NotAFile));
        assert_eq!(vfs.open("Nope").err(), Some(VfsError::NotFound));
        assert_eq!(vfs.open("../etc/passwd").err(), Some(VfsError::BadFilename));
        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn earlier_mounts_win_and_listings_merge() {
        let patch = temp_dir("patch");
        let game = temp_dir("game");
        write(&patch.join("Data/Map001.rxdata"), b"patched");
        write(&game.join("Data/Map001.rxdata"), b"original");
        write(&game.join("Data/Map002.rxdata"), b"two");
        let mut vfs = Vfs::new();
        mount(&mut vfs, &patch, "");
        mount(&mut vfs, &game, "");
        mount(&mut vfs, &patch, ""); // twice: no-op

        assert_eq!(vfs.search_path().len(), 2);
        assert_eq!(read_all(&vfs, "Data/Map001.rxdata"), b"patched");
        assert_eq!(read_all(&vfs, "Data/Map002.rxdata"), b"two");
        assert_eq!(
            vfs.list("Data").unwrap(),
            vec!["Map001.rxdata", "Map002.rxdata"]
        );

        vfs.unmount(patch.to_str().unwrap()).unwrap();
        assert_eq!(read_all(&vfs, "Data/Map001.rxdata"), b"original");
        assert_eq!(vfs.unmount("never-mounted"), Err(VfsError::NotFound));
        fs::remove_dir_all(&patch).unwrap();
        fs::remove_dir_all(&game).unwrap();
    }

    #[test]
    fn an_archive_is_a_folder_tree() {
        let dir = temp_dir("archive");
        let bytes = rgss::testing::rgss1(
            &[
                (b"Data\\Scripts.rxdata", b"scripts"),
                (b"Graphics\\Pictures\\a.png", b"png"),
            ],
            1,
        );
        let path = dir.join("Game.rgssad");
        fs::write(&path, bytes).unwrap();
        let mut vfs = Vfs::new();
        mount(&mut vfs, &path, "");

        assert_eq!(read_all(&vfs, "Data/Scripts.rxdata"), b"scripts");
        assert_eq!(
            vfs.stat("Graphics/Pictures").unwrap(),
            Some(Kind::Directory)
        );
        assert_eq!(vfs.list("").unwrap(), vec!["Data", "Graphics"]);
        assert_eq!(vfs.list("Graphics/Pictures").unwrap(), vec!["a.png"]);
        let mut file = vfs.open("Graphics/Pictures/a.png").unwrap();
        assert_eq!(file.len().unwrap(), 3);
        file.seek(SeekFrom::Start(1)).unwrap();
        let mut rest = String::new();
        file.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "ng");

        let junk = dir.join("junk.bin");
        fs::write(&junk, b"not an archive").unwrap();
        assert_eq!(
            vfs.mount(junk.to_str().unwrap(), ""),
            Err(VfsError::Unsupported)
        );
        assert_eq!(vfs.mount("/no/such/path", ""), Err(VfsError::NotFound));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mount_point_appears_as_folders_above_it() {
        let rtp = temp_dir("rtp");
        write(&rtp.join("Audio/SE/beep.wav"), b"wav");
        let mut vfs = Vfs::new();
        mount(&mut vfs, &rtp, "RTP/Standard");

        assert_eq!(vfs.list("").unwrap(), vec!["RTP"]);
        assert_eq!(vfs.list("RTP").unwrap(), vec!["Standard"]);
        assert_eq!(vfs.stat("RTP").unwrap(), Some(Kind::Directory));
        assert_eq!(read_all(&vfs, "RTP/Standard/Audio/SE/beep.wav"), b"wav");
        assert_eq!(
            vfs.open("Audio/SE/beep.wav").err(),
            Some(VfsError::NotFound)
        );
        fs::remove_dir_all(&rtp).unwrap();
    }

    #[test]
    fn symbolic_links_are_hidden_unless_permitted() {
        let game = temp_dir("links");
        write(&game.join("real.txt"), b"real");
        std::os::unix::fs::symlink(game.join("real.txt"), game.join("link.txt")).unwrap();
        let mut vfs = Vfs::new();
        mount(&mut vfs, &game, "");

        assert_eq!(vfs.list("").unwrap(), vec!["real.txt"]);
        assert_eq!(vfs.open("link.txt").err(), Some(VfsError::NotFound));
        vfs.permit_symlinks(true);
        assert_eq!(read_all(&vfs, "link.txt"), b"real");
        fs::remove_dir_all(&game).unwrap();
    }
}
