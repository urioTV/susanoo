//! The trusted WASI bundle every host embeds: this build's AOT image, the
//! pinned Ruby standard library, and the identity a save state is bound to.
//!
//! A WASI game is an immutable build artifact plus a game folder. Nothing in a
//! bundle may come from a frontend or from the game: the AOT image is native
//! code compiled at build time by our own pinned Wasmtime, so
//! [`Module::deserialize`] is only ever given bytes the host embedded in its
//! own library, never a file a player or a game can name. The Ruby archive is
//! unpacked into a directory only the host writes and mounted read-only in the
//! guest, so the module can read its standard library and cannot change it.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use wasmtime::{Module, Result};

use super::engine;

/// The file a cached extraction leaves behind, and the only thing reused from
/// it. It records which archive a directory came from; it is *not* a trust
/// root, so a host that cannot trust its own cache directory unpacks a fresh
/// tree instead ([`Artifact::unpack_stdlib`]).
const MARKER: &str = ".susanoo-stdlib";

/// One build's WASI bundle, loaded from the bytes the host embedded.
pub struct Artifact {
    module: Module,
    aot: &'static [u8],
    stdlib: &'static [u8],
}

impl Artifact {
    /// Whether two slices are a bundle at all: a core built without
    /// `SUSANOO_GUEST_AOT`/`SUSANOO_GUEST_STDLIB` embeds two empty files.
    pub const fn available(aot: &[u8], stdlib: &[u8]) -> bool {
        !aot.is_empty() && !stdlib.is_empty()
    }

    /// Deserializes the embedded AOT image. Both slices come from the host's
    /// own local artifacts (an `include_bytes!` of its build output), which is
    /// what makes the unsafe deserialization sound: a Wasmtime AOT image
    /// contains native code.
    pub fn load(aot: &'static [u8], stdlib: &'static [u8]) -> Result<Self> {
        if !Self::available(aot, stdlib) {
            return Err(wasmtime::Error::msg("no embedded WASI bundle"));
        }
        // SAFETY: `aot` is this build's own output of the pinned Wasmtime
        // compiler this binary links (the two build inputs are files in the
        // build script's `OUT_DIR`), and no frontend, player or game path
        // reaches a deserialization.
        let module = unsafe { Module::deserialize(&engine(None)?, aot)? };
        Ok(Self {
            module,
            aot,
            stdlib,
        })
    }

    /// The compiled guest. Instances share it through a reference count, so a
    /// reboot is one instantiation, not a second deserialization.
    pub fn module(&self) -> Module {
        self.module.clone()
    }

    /// The identity a state saved from this bundle and game carries: the
    /// build, the Ruby standard library, the trusted preload, the engine
    /// configuration and every file in the game's folder.
    pub fn identity(
        &self,
        game: &Path,
        config: &Path,
        preload: Option<&str>,
    ) -> io::Result<[u8; 32]> {
        identity(self.aot, self.stdlib, game, config, preload)
    }

    /// [`Artifact::identity`], remembered in `cache` (a file only the host
    /// writes) under a key made of the same inputs with every game file's
    /// name, size and modification time in place of its bytes. The identity
    /// itself is unchanged — states made before keep loading — but a large
    /// game's folder (Infinite Fusion: gigabytes of sprites on an SD card) is
    /// read in full once, not at every start. A folder whose files changed
    /// (a size or a time) misses the key and is hashed again.
    pub fn identity_cached(
        &self,
        game: &Path,
        config: &Path,
        preload: Option<&str>,
        cache: &Path,
    ) -> io::Result<[u8; 32]> {
        let key = hex(&shape_key(self.aot, self.stdlib, game, config, preload)?);
        if let Ok(text) = fs::read_to_string(cache) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(' ')
                    && k == key
                    && let Some(id) = unhex(v)
                {
                    return Ok(id);
                }
            }
        }
        let id = identity(self.aot, self.stdlib, game, config, preload)?;
        // One line per game folder this host has opened, the newest first,
        // at most a few: written beside, then moved over the old file.
        let mut lines = vec![format!("{key} {}", hex(&id))];
        if let Ok(text) = fs::read_to_string(cache) {
            lines.extend(
                text.lines()
                    .filter(|l| !l.starts_with(&key))
                    .take(7)
                    .map(str::to_owned),
            );
        }
        let tmp = cache.with_extension("tmp");
        if fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
            let _ = fs::rename(&tmp, cache);
        }
        Ok(id)
    }

    /// Unpacks the Ruby standard library into a fresh directory under
    /// `scratch`, deleted when the returned tree is dropped. `scratch` is the
    /// host's own data directory, never the game's folder.
    pub fn unpack_stdlib(&self, scratch: &Path) -> io::Result<Stdlib> {
        let dir = tempfile::Builder::new()
            .prefix("ruby-wasi-")
            .tempdir_in(scratch)?;
        unpack(self.stdlib, dir.path())?;
        Ok(Stdlib {
            dir: Directory::Temporary(dir),
        })
    }

    /// Unpacks the Ruby standard library once per archive into `cache`, named
    /// by the archive's own digest, and reuses it on later boots.
    ///
    /// The cache belongs to the host, must be a directory nothing else writes
    /// (the application's data root), and is never the game's folder. A
    /// directory without a completed extraction's marker is unpacked again, so
    /// an interrupted boot leaves no half tree behind the name.
    pub fn cached_stdlib(&self, cache: &Path) -> io::Result<Stdlib> {
        Ok(Stdlib {
            dir: Directory::Cached(cached(self.stdlib, cache)?),
        })
    }
}

/// The pinned Ruby distribution's tree, mounted read-only at `/usr`.
pub struct Stdlib {
    dir: Directory,
}

enum Directory {
    /// A private extraction, deleted with the tree.
    Temporary(tempfile::TempDir),
    /// A content-addressed extraction under a host cache, left for the next
    /// boot.
    Cached(PathBuf),
}

impl Stdlib {
    /// The host path the guest mounts at `/usr`.
    pub fn path(&self) -> &Path {
        match &self.dir {
            Directory::Temporary(dir) => dir.path(),
            Directory::Cached(path) => path,
        }
    }
}

/// The identity of a state: the build's AOT image and Ruby archive, the
/// trusted preload, the engine configuration, and the game folder's content
/// and shape. Only regular files and directories are accepted, so a game
/// folder with a link or a device has no identity (and so no states).
fn identity(
    build: &[u8],
    stdlib: &[u8],
    game: &Path,
    config: &Path,
    preload: Option<&str>,
) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    for input in [
        build,
        stdlib,
        preload.unwrap_or_default().as_bytes(),
        &fs::read(config)?,
    ] {
        hash.update((input.len() as u64).to_le_bytes());
        hash.update(input);
    }
    let mut buffer = vec![0; 128 * 1024];
    for entry in walkdir::WalkDir::new(game).sort_by_file_name().min_depth(1) {
        let entry = entry.map_err(io::Error::other)?;
        let kind = entry.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "untracked link or device in game folder",
            ));
        }
        let relative = entry.path().strip_prefix(game).map_err(io::Error::other)?;
        let name = relative.as_os_str().as_encoded_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name);
        hash.update([u8::from(kind.is_file())]);
        if kind.is_file() {
            let mut file = fs::File::open(entry.path())?;
            let size = file.metadata()?.len();
            hash.update(size.to_le_bytes());
            let mut read = 0;
            loop {
                let size = file.read(&mut buffer)?;
                if size == 0 {
                    break;
                }
                hash.update(&buffer[..size]);
                read += size as u64;
            }
            if read != size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a game file changed while it was hashed",
                ));
            }
        }
    }
    Ok(hash.finalize().into())
}

/// The key [`Artifact::identity_cached`] remembers an identity under: the
/// same inputs as [`identity`], with each game file's size and modification
/// time instead of its content. Links and devices are refused as there.
fn shape_key(
    build: &[u8],
    stdlib: &[u8],
    game: &Path,
    config: &Path,
    preload: Option<&str>,
) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"susanoo-identity-shape-1");
    for input in [
        build,
        stdlib,
        preload.unwrap_or_default().as_bytes(),
        &fs::read(config)?,
    ] {
        hash.update((input.len() as u64).to_le_bytes());
        hash.update(input);
    }
    let game = game.canonicalize()?;
    let name = game.as_os_str().as_encoded_bytes();
    hash.update((name.len() as u64).to_le_bytes());
    hash.update(name);
    for entry in walkdir::WalkDir::new(&game)
        .sort_by_file_name()
        .min_depth(1)
    {
        let entry = entry.map_err(io::Error::other)?;
        let kind = entry.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "untracked link or device in game folder",
            ));
        }
        let relative = entry.path().strip_prefix(&game).map_err(io::Error::other)?;
        let name = relative.as_os_str().as_encoded_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name);
        hash.update([u8::from(kind.is_file())]);
        if kind.is_file() {
            let meta = entry.metadata().map_err(io::Error::other)?;
            hash.update(meta.len().to_le_bytes());
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            hash.update(modified.to_le_bytes());
        }
    }
    Ok(hash.finalize().into())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Writes the pinned Ruby tree from `archive` into `destination`. The archive
/// is this build's own (our pinned distribution), and even so only plain files
/// and directories are taken: an entry that would leave `destination` or that
/// is a link or a device is refused rather than followed.
fn unpack(archive: &[u8], destination: &Path) -> io::Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(archive));
    archive.set_preserve_mtime(false);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if (!kind.is_file() && !kind.is_dir()) || !entry.unpack_in(destination)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid embedded Ruby standard library entry",
            ));
        }
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// Whether `dir` is this archive's completed extraction: a real directory
/// (not a link to one) carrying the archive's marker.
fn complete(dir: &Path, name: &str) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.is_dir())
        && fs::read_to_string(dir.join(MARKER)).is_ok_and(|marker| marker.trim() == name)
}

fn cached(archive: &[u8], cache: &Path) -> io::Result<PathBuf> {
    let name = digest(archive);
    let target = cache.join(&name);
    if complete(&target, &name) {
        return Ok(target);
    }
    fs::create_dir_all(cache)?;
    // A partial extraction is never visible under the archive's name: another
    // boot, or a torn one, publishes it with one rename.
    let scratch = tempfile::Builder::new()
        .prefix(".stdlib-")
        .tempdir_in(cache)?;
    unpack(archive, scratch.path())?;
    fs::write(scratch.path().join(MARKER), &name)?;
    publish(scratch.path(), &target, cache, &name)?;
    Ok(target)
}

/// Publishes a completed extraction under its archive's name with one rename.
/// A complete extraction already there is used (a concurrent boot won); a
/// tree that is not one — an interrupted or foreign extraction — is set aside
/// and never unpacked into or trusted.
fn publish(scratch: &Path, target: &Path, cache: &Path, name: &str) -> io::Result<()> {
    match fs::rename(scratch, target) {
        Ok(()) => Ok(()),
        Err(_) if complete(target, name) => Ok(()),
        Err(first) => {
            let stale = cache.join(format!(".stale-{name}"));
            let _ = fs::remove_dir_all(&stale);
            fs::rename(target, &stale).map_err(|_| first)?;
            let _ = fs::remove_dir_all(&stale);
            // Another boot may have published a good tree while this one set
            // the broken one aside.
            fs::rename(scratch, target).or_else(|error| {
                if complete(target, name) {
                    Ok(())
                } else {
                    Err(error)
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn folder(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("susanoo-artifact-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A tar.gz of `entries` (name, body), as this build's stdlib archive is.
    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, body) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, *body).unwrap();
        }
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&tar.into_inner().unwrap()).unwrap();
        zip.finish().unwrap()
    }

    #[test]
    fn identity_changes_with_the_build_and_with_the_game_content() {
        let game = folder("identity-game");
        fs::write(game.join("Game.ini"), b"[Game]").unwrap();
        fs::write(game.join("a.txt"), b"one").unwrap();
        let config = folder("identity-config").join("susanoo.json");
        fs::write(&config, b"{}").unwrap();
        let identity = |build: &[u8], stdlib: &[u8], game: &Path, preload: Option<&str>| {
            identity(build, stdlib, game, &config, preload).unwrap()
        };
        let base = identity(b"build", b"stdlib", &game, None);
        assert_eq!(base, identity(b"build", b"stdlib", &game, None));
        assert_ne!(base, identity(b"build2", b"stdlib", &game, None));
        assert_ne!(base, identity(b"build", b"stdlib2", &game, None));
        assert_ne!(base, identity(b"build", b"stdlib", &game, Some("preload")));
        fs::write(game.join("a.txt"), b"two").unwrap();
        assert_ne!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "changed file"
        );
        fs::write(game.join("a.txt"), b"one").unwrap();
        assert_eq!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "same content"
        );
        fs::write(game.join("b.txt"), b"").unwrap();
        assert_ne!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "added file"
        );
        let _ = fs::remove_dir_all(&game);
    }

    #[test]
    fn a_remembered_identity_is_the_full_one_and_follows_a_changed_file() {
        let game = folder("cached-game");
        fs::write(game.join("Game.ini"), b"[Game]").unwrap();
        fs::write(game.join("a.txt"), b"one").unwrap();
        let config = folder("cached-config").join("susanoo.json");
        fs::write(&config, b"{}").unwrap();
        let cache = folder("cached-cache").join(".susanoo-identity");
        let full = identity(b"build", b"stdlib", &game, &config, None).unwrap();
        let cached = |game: &Path| {
            let key = shape_key(b"build", b"stdlib", game, &config, None).unwrap();
            // The cached path, through the same file the session uses.
            let text = fs::read_to_string(&cache).unwrap_or_default();
            let hit = text.lines().any(|l| l.starts_with(&hex(&key)));
            (hit, key)
        };
        let artifact_identity = |game: &Path| -> [u8; 32] {
            // `Artifact::identity_cached` without a deserialized module: the same steps.
            let key = hex(&shape_key(b"build", b"stdlib", game, &config, None).unwrap());
            if let Ok(text) = fs::read_to_string(&cache) {
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once(' ')
                        && k == key
                    {
                        return unhex(v).unwrap();
                    }
                }
            }
            let id = identity(b"build", b"stdlib", game, &config, None).unwrap();
            fs::write(&cache, format!("{key} {}\n", hex(&id))).unwrap();
            id
        };
        assert_eq!(
            full,
            artifact_identity(&game),
            "first start: the full identity"
        );
        assert!(cached(&game).0, "remembered");
        assert_eq!(
            full,
            artifact_identity(&game),
            "second start: the same identity"
        );
        // A changed file (its size) misses the key: the identity is hashed again.
        fs::write(game.join("a.txt"), b"three").unwrap();
        assert!(!cached(&game).0, "a changed size is a new key");
        let changed = artifact_identity(&game);
        assert_ne!(full, changed);
        assert_eq!(
            changed,
            identity(b"build", b"stdlib", &game, &config, None).unwrap()
        );
        let _ = fs::remove_dir_all(&game);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_game_folder_has_no_identity() {
        let game = folder("identity-link");
        fs::write(game.join("Game.ini"), b"[Game]").unwrap();
        std::os::unix::fs::symlink("/etc/hostname", game.join("link")).unwrap();
        let config = folder("identity-link-config").join("susanoo.json");
        fs::write(&config, b"{}").unwrap();
        assert!(identity(b"build", b"stdlib", &game, &config, None).is_err());
        let _ = fs::remove_dir_all(&game);
    }

    #[test]
    fn the_archive_is_unpacked_and_a_hostile_entry_refused() {
        let root = folder("unpack");
        let good = archive(&[("usr/lib/ruby/3.4.0/x.rb", b"X = 1")]);
        unpack(&good, &root).unwrap();
        assert_eq!(
            fs::read(root.join("usr/lib/ruby/3.4.0/x.rb")).unwrap(),
            b"X = 1"
        );
        // tar's own writer refuses a `..` name, so the entry is built raw: an
        // archive is just bytes, and a reader must refuse them.
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(2);
        header.set_mode(0o644);
        header.as_gnu_mut().unwrap().name[..9].copy_from_slice(b"../escape");
        header.set_cksum();
        let mut tar = tar::Builder::new(Vec::new());
        tar.append(&header, &b"no"[..]).unwrap();
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&tar.into_inner().unwrap()).unwrap();
        assert!(unpack(&zip.finish().unwrap(), &root).is_err());
        assert!(!root.parent().unwrap().join("escape").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn the_archive_takes_no_links() {
        let root = folder("unpack-link");
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("/etc/passwd").unwrap();
        header.set_cksum();
        tar.append_data(&mut header, "usr/passwd", io::empty())
            .unwrap();
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&tar.into_inner().unwrap()).unwrap();
        assert!(unpack(&zip.finish().unwrap(), &root).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cached_tree_is_reused_and_an_incomplete_one_is_rebuilt() {
        let cache = folder("cache");
        let archive = archive(&[("usr/lib/ruby/3.4.0/x.rb", b"X = 1")]);
        let first = cached(&archive, &cache).unwrap();
        assert_eq!(first.file_name().unwrap(), digest(&archive).as_str());
        assert!(first.join("usr/lib/ruby/3.4.0/x.rb").is_file());
        // A second boot reuses the tree instead of unpacking it again.
        fs::write(first.join("usr/lib/ruby/3.4.0/x.rb"), b"X = 2").unwrap();
        assert_eq!(cached(&archive, &cache).unwrap(), first);
        assert_eq!(
            fs::read(first.join("usr/lib/ruby/3.4.0/x.rb")).unwrap(),
            b"X = 2"
        );
        // A tree without its completed marker is not trusted: it is rebuilt.
        fs::remove_file(first.join(MARKER)).unwrap();
        assert_eq!(cached(&archive, &cache).unwrap(), first);
        assert_eq!(
            fs::read(first.join("usr/lib/ruby/3.4.0/x.rb")).unwrap(),
            b"X = 1"
        );
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn an_empty_bundle_is_available_as_nothing() {
        assert!(!Artifact::available(b"", b""));
        assert!(!Artifact::available(b"aot", b""));
        assert!(!Artifact::available(b"", b"stdlib"));
        assert!(Artifact::available(b"aot", b"stdlib"));
        assert!(Artifact::load(b"", b"").is_err());
    }
}
