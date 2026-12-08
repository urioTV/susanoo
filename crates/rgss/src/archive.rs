//! Reading an RGSS archive: header, entry table, data and extraction.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::kind::ArchiveKind;

/// Magic header prefix, shared by all three variants.
const MAGIC: &[u8; 6] = b"RGSSAD";

/// Header length: `RGSSAD` + zero byte + version byte.
const HEADER_LEN: usize = 8;

/// Starting key for RGSS1/RGSS2.
pub(crate) const RGSS1_KEY: u32 = 0xDEAD_CAFE;

/// Upper limit on entry name length — guards against allocating based on a
/// corrupted field.
const MAX_NAME_LEN: u32 = 4096;

/// Upper limit on the number of entries — guards against looping on a
/// corrupted archive.
const MAX_ENTRIES: usize = 1_000_000;

/// A single file inside the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Name inside the archive, always using `/` as the separator.
    pub name: String,
    /// The name's bytes as stored (`\` already replaced by `/`). The engine
    /// matches files by these bytes, so they are kept unchanged.
    pub raw_name: Vec<u8>,
    /// Offset of the data in the archive file.
    pub offset: u64,
    /// Size of the data in bytes.
    pub size: u32,
    /// Initial key for the entry data (the first 4-byte group).
    pub magic: u32,
}

/// An open RGSS archive.
///
/// `open` reads and decrypts the whole entry table, but **does not** load the
/// file data — that is read on demand by [`Archive::read`] or
/// [`Archive::extract_all`]. This makes opening an archive hundreds of
/// megabytes in size cheap.
#[derive(Debug)]
pub struct Archive {
    path: PathBuf,
    kind: ArchiveKind,
    file_len: u64,
    entries: Vec<Entry>,
}

/// Summary of an archive extraction.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExtractReport {
    /// Number of files written.
    pub written: usize,
    /// Total number of bytes written.
    pub bytes_written: u64,
    /// Entries skipped, together with the reason.
    pub skipped: Vec<SkippedEntry>,
}

/// An entry skipped during extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedEntry {
    /// Name of the entry in the archive.
    pub name: String,
    /// Why the entry was not written.
    pub reason: SkipReason,
}

/// Reason an entry was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The name could lead the write outside the target directory.
    UnsafeName,
    /// The entry data could not be read (corrupted archive).
    Unreadable(String),
}

impl Archive {
    /// Opens an archive and decrypts its entry table.
    ///
    /// The archive variant is determined first from the version byte in the
    /// header, and for version `1` additionally from the file extension
    /// (`.rgss2a` → RGSS2).
    ///
    /// # Errors
    ///
    /// Returns [`Error::TruncatedHeader`] for a file shorter than 8 bytes,
    /// [`Error::NotAnArchive`] when the `RGSSAD` header is missing,
    /// [`Error::UnsupportedVersion`] for an unknown version, and
    /// [`Error::TruncatedIndex`] / [`Error::InvalidNameLength`] for a corrupted
    /// entry table. None of these situations panics.
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();

        let mut header = [0u8; HEADER_LEN];
        let available = read_up_to(&mut file, &mut header)?;
        if available < HEADER_LEN {
            return Err(Error::TruncatedHeader { available });
        }
        if !header.starts_with(MAGIC) || header[6] != 0 {
            return Err(Error::NotAnArchive);
        }

        let version = header[7];
        let extension = path.extension().and_then(ArchiveKind::from_extension);
        let kind = ArchiveKind::from_header_version(version, extension)
            .ok_or(Error::UnsupportedVersion(version))?;

        let mut reader = IndexReader::at(BufReader::new(file), HEADER_LEN as u64);
        let entries = match kind {
            ArchiveKind::Rgss3 => read_rgss3_index(&mut reader)?,
            ArchiveKind::Rgss1 | ArchiveKind::Rgss2 => read_rgss1_index(&mut reader)?,
        };

        Ok(Self {
            path: path.to_path_buf(),
            kind,
            file_len,
            entries,
        })
    }

    /// Archive variant.
    pub fn kind(&self) -> ArchiveKind {
        self.kind
    }

    /// Path of the archive file.
    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    /// Archive entries in the order they are stored in the file.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Reads and decrypts the data of the entry at the given index.
    ///
    /// The archive file is reopened on every call, so the method does not need
    /// `&mut self`. For bulk reads, prefer [`Archive::extract_all`], which
    /// opens the file once.
    ///
    /// # Errors
    ///
    /// [`Error::EntryOutOfBounds`] for an index out of range, and
    /// [`Error::EntryOutOfRange`] when the entry data extends past the file.
    pub fn read(&self, index: usize) -> Result<Vec<u8>> {
        let entry = self.entries.get(index).ok_or(Error::EntryOutOfBounds {
            index,
            count: self.entries.len(),
        })?;
        let mut file = File::open(self.path.as_path())?;
        self.read_entry(&mut file, entry)
    }

    /// Unpacks the whole archive into `out_dir`.
    ///
    /// Names from the archive are untrusted data. Every name is normalised:
    /// `\` separators become `/`, empty components and `.` are dropped, and a
    /// `..` component, a Windows drive name (containing `:`) or a NUL byte
    /// causes the whole entry to be rejected. In addition, the file's parent
    /// directory is verified canonically and existing symlinks are not
    /// overwritten — no file can be created outside `out_dir`.
    ///
    /// Entries that cannot be written or read end up in
    /// [`ExtractReport::skipped`] instead of aborting the whole extraction.
    ///
    /// # Errors
    ///
    /// An error is returned only when `out_dir` cannot be created or the
    /// archive cannot be read as a whole.
    pub fn extract_all(&self, out_dir: &Path) -> Result<ExtractReport> {
        fs::create_dir_all(out_dir)?;
        let root = out_dir.canonicalize()?;
        let mut file = File::open(self.path.as_path())?;
        let mut report = ExtractReport::default();

        for entry in &self.entries {
            let Some(relative) = sanitize_name(&entry.name) else {
                report.skipped.push(SkippedEntry {
                    name: entry.name.clone(),
                    reason: SkipReason::UnsafeName,
                });
                continue;
            };

            let target = root.join(relative.as_path());
            let Some(parent) = target.parent() else {
                report.skipped.push(SkippedEntry {
                    name: entry.name.clone(),
                    reason: SkipReason::UnsafeName,
                });
                continue;
            };

            fs::create_dir_all(parent)?;
            if !parent.canonicalize()?.starts_with(&root) {
                report.skipped.push(SkippedEntry {
                    name: entry.name.clone(),
                    reason: SkipReason::UnsafeName,
                });
                continue;
            }
            if fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
                report.skipped.push(SkippedEntry {
                    name: entry.name.clone(),
                    reason: SkipReason::UnsafeName,
                });
                continue;
            }

            match self.read_entry(&mut file, entry) {
                Ok(data) => {
                    fs::write(&target, data.as_slice())?;
                    report.written += 1;
                    report.bytes_written += data.len() as u64;
                }
                Err(err) => report.skipped.push(SkippedEntry {
                    name: entry.name.clone(),
                    reason: SkipReason::Unreadable(err.to_string()),
                }),
            }
        }

        Ok(report)
    }

    /// Reads and decrypts the data of a single entry using an already open file.
    fn read_entry(&self, file: &mut File, entry: &Entry) -> Result<Vec<u8>> {
        let end = entry
            .offset
            .checked_add(u64::from(entry.size))
            .filter(|end| *end <= self.file_len)
            .ok_or_else(|| Error::EntryOutOfRange {
                name: entry.name.clone(),
                offset: entry.offset,
                size: entry.size,
                file_len: self.file_len,
            })?;
        debug_assert!(end <= self.file_len);

        file.seek(SeekFrom::Start(entry.offset))?;
        let mut data = vec![0u8; entry.size as usize];
        file.read_exact(&mut data)?;
        apply_keystream(&mut data, entry.magic);
        Ok(data)
    }
}

/// Reads as many bytes as possible and returns how many.
fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(Error::Io(err)),
        }
    }
    Ok(filled)
}

/// Entry table reader that tracks its position.
struct IndexReader<R> {
    inner: R,
    pos: u64,
}

impl<R: Read + Seek> IndexReader<R> {
    fn at(inner: R, pos: u64) -> Self {
        Self { inner, pos }
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        self.inner.read_exact(buf).map_err(Error::Io)?;
        self.pos += buf.len() as u64;
        Ok(())
    }

    /// Reads a `u32`; `None` means a clean EOF (zero bytes read).
    fn read_u32_opt(&mut self) -> Result<Option<u32>> {
        let mut buf = [0u8; 4];
        let mut filled = 0;
        while filled < buf.len() {
            match self.inner.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(Error::Io(err)),
            }
        }
        if filled == 0 {
            return Ok(None);
        }
        if filled < buf.len() {
            return Err(Error::TruncatedIndex { position: self.pos });
        }
        self.pos += 4;
        Ok(Some(u32::from_le_bytes(buf)))
    }

    fn read_u32(&mut self) -> Result<u32> {
        self.read_u32_opt()?
            .ok_or(Error::TruncatedIndex { position: self.pos })
    }

    fn skip(&mut self, len: u64) -> Result<()> {
        let delta = i64::try_from(len).map_err(|_| Error::TruncatedIndex { position: self.pos })?;
        self.inner
            .seek(SeekFrom::Current(delta))
            .map_err(Error::Io)?;
        self.pos = self.pos.saturating_add(len);
        Ok(())
    }
}

/// Reads the RGSS3 (`.rgss3a`) entry table.
fn read_rgss3_index<R: Read + Seek>(reader: &mut IndexReader<R>) -> Result<Vec<Entry>> {
    let seed = reader.read_u32()?;
    let key = seed.wrapping_mul(9).wrapping_add(3);
    let mut entries = Vec::new();

    loop {
        let offset = reader.read_u32()? ^ key;
        if offset == 0 {
            break;
        }
        let size = reader.read_u32()? ^ key;
        let magic = reader.read_u32()? ^ key;
        let name_len = reader.read_u32()? ^ key;
        if name_len > MAX_NAME_LEN {
            return Err(Error::InvalidNameLength { length: name_len });
        }

        let mut raw = vec![0u8; name_len as usize];
        reader.read_exact(&mut raw)?;
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte ^= ((key >> ((i % 4) * 8)) & 0xFF) as u8;
        }

        entries.push(Entry {
            name: decode_name(&raw),
            raw_name: raw_name(&raw),
            offset: u64::from(offset),
            size,
            magic,
        });
        if entries.len() > MAX_ENTRIES {
            return Err(Error::TooManyEntries { limit: MAX_ENTRIES });
        }
    }

    Ok(entries)
}

/// Reads the RGSS1/RGSS2 (`.rgssad`, `.rgss2a`) entry table.
///
/// Entries are laid out sequentially and end at EOF: `[name length][name]
/// [size][data]`. The key advances by `* 7 + 3` after every `u32` read **and
/// after every name byte** — that is the difference from RGSS3, where the name
/// is XORed with a constant key in 4-byte groups.
fn read_rgss1_index<R: Read + Seek>(reader: &mut IndexReader<R>) -> Result<Vec<Entry>> {
    let mut key = RGSS1_KEY;
    let mut entries = Vec::new();

    while let Some(raw_len) = reader.read_u32_opt()? {
        let name_len = raw_len ^ key;
        key = key.wrapping_mul(7).wrapping_add(3);
        if name_len > MAX_NAME_LEN {
            return Err(Error::InvalidNameLength { length: name_len });
        }

        let mut raw = vec![0u8; name_len as usize];
        reader.read_exact(&mut raw)?;
        for byte in &mut raw {
            *byte ^= (key & 0xFF) as u8;
            key = key.wrapping_mul(7).wrapping_add(3);
        }

        let size = reader.read_u32()? ^ key;
        key = key.wrapping_mul(7).wrapping_add(3);

        entries.push(Entry {
            name: decode_name(&raw),
            raw_name: raw_name(&raw),
            offset: reader.pos,
            size,
            magic: key,
        });
        if entries.len() > MAX_ENTRIES {
            return Err(Error::TooManyEntries { limit: MAX_ENTRIES });
        }

        reader.skip(u64::from(size))?;
    }

    Ok(entries)
}

/// The name's bytes with `\` separators replaced by `/`.
fn raw_name(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|&byte| if byte == b'\\' { b'/' } else { byte })
        .collect()
}

/// Decodes a name: UTF-8, falling back to ISO-8859-1 (byte = character).
///
/// `\` separators are normalised to `/`.
fn decode_name(bytes: &[u8]) -> String {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
    };
    text.replace('\\', "/")
}

/// XORs the data with a key derived from `magic`.
///
/// The operation is reversible, so it serves both for encryption (tests) and
/// decryption. Successive 4-byte groups use `magic`, `magic * 7 + 3`,
/// `(magic * 7 + 3) * 7 + 3` and so on, in little-endian byte order.
pub(crate) fn apply_keystream(data: &mut [u8], magic: u32) {
    let mut key = magic;
    for chunk in data.chunks_mut(4) {
        let stream = key.to_le_bytes();
        for (byte, mask) in chunk.iter_mut().zip(stream) {
            *byte ^= mask;
        }
        key = key.wrapping_mul(7).wrapping_add(3);
    }
}

/// Turns an archive name into a safe relative path.
///
/// Returns `None` when the name could lead the write outside the target
/// directory or cannot be written to disk.
fn sanitize_name(name: &str) -> Option<PathBuf> {
    let mut relative = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.contains('\0') {
            return None;
        }
        relative.push(part);
    }
    if relative.as_os_str().is_empty() {
        None
    } else {
        Some(relative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rgss-{}-{tag}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temporary directory");
        dir
    }

    /// The archives of the reader tests, built by [`crate::testing`].
    fn build_rgss3(files: &[(&str, &[u8])], seed: u32) -> Vec<u8> {
        let files = as_bytes(files);
        crate::testing::rgss3(&files, seed)
    }

    /// Builds an RGSSAD/RGSS2A archive in memory.
    fn build_rgss1(files: &[(&str, &[u8])], version: u8) -> Vec<u8> {
        let files = as_bytes(files);
        crate::testing::rgss1(&files, version)
    }

    fn as_bytes<'a>(files: &[(&'a str, &'a [u8])]) -> Vec<(&'a [u8], &'a [u8])> {
        files
            .iter()
            .map(|(name, data)| (name.as_bytes(), *data))
            .collect()
    }

    #[test]
    fn rgss3_roundtrip() {
        let dir = temp_dir("rgss3");
        let path = dir.join("Game.rgss3a");
        let system: &[u8] = b"pierwszy plik\x00\x01\x02";
        let tiles: Vec<u8> = (0..=255u8).collect();
        let bytes = build_rgss3(
            &[
                ("Data/System.rvdata", system),
                ("Graphics\\Tilesets\\t.png", tiles.as_slice()),
            ],
            0xDEAD_BEEF,
        );
        fs::write(&path, &bytes).unwrap();

        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.kind(), ArchiveKind::Rgss3);
        assert_eq!(archive.entries().len(), 2);
        assert_eq!(archive.entries()[0].name, "Data/System.rvdata");
        assert_eq!(archive.entries()[0].size, system.len() as u32);
        assert_eq!(archive.entries()[1].name, "Graphics/Tilesets/t.png");
        assert_eq!(archive.read(0).unwrap(), system);
        assert_eq!(archive.read(1).unwrap(), tiles);
        assert!(matches!(
            archive.read(2),
            Err(Error::EntryOutOfBounds { index: 2, count: 2 })
        ));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rgssad_roundtrip() {
        let dir = temp_dir("rgssad");
        let path = dir.join("Game.rgssad");
        let script: &[u8] = b"# skrypt RGSS1\n";
        let audio: Vec<u8> = (0..=255u8).rev().collect();
        let bytes = build_rgss1(
            &[
                ("Data/Scripts.rxdata", script),
                ("Audio\\BGM\\theme.ogg", audio.as_slice()),
            ],
            1,
        );
        fs::write(&path, &bytes).unwrap();

        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.kind(), ArchiveKind::Rgss1);
        assert_eq!(archive.entries().len(), 2);
        assert_eq!(archive.entries()[0].name, "Data/Scripts.rxdata");
        assert_eq!(archive.entries()[1].name, "Audio/BGM/theme.ogg");
        assert_eq!(archive.read(0).unwrap(), script);
        assert_eq!(archive.read(1).unwrap(), audio);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rgss2a_is_recognised_by_extension() {
        let dir = temp_dir("rgss2a");
        let path = dir.join("Game.rgss2a");
        let bytes = build_rgss1(&[("Data/System.rvdata", b"vx")], 1);
        fs::write(&path, &bytes).unwrap();

        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.kind(), ArchiveKind::Rgss2);
        assert_eq!(archive.read(0).unwrap(), b"vx");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn extraction_writes_files_and_directories() {
        let dir = temp_dir("ekstrakcja");
        let path = dir.join("Game.rgss3a");
        let bytes = build_rgss3(
            &[
                ("Data/System.rvdata", b"system"),
                ("Graphics\\Pictures\\a.png", b"png"),
            ],
            0x0102_0304,
        );
        fs::write(&path, &bytes).unwrap();

        let archive = Archive::open(&path).unwrap();
        let out = dir.join("out");
        let report = archive.extract_all(&out).unwrap();

        assert_eq!(report.written, 2);
        assert_eq!(report.bytes_written, 9);
        assert!(report.skipped.is_empty());
        assert_eq!(fs::read(out.join("Data/System.rvdata")).unwrap(), b"system");
        assert_eq!(
            fs::read(out.join("Graphics/Pictures/a.png")).unwrap(),
            b"png"
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn extraction_does_not_escape_the_directory() {
        let dir = temp_dir("sanityzacja");
        let path = dir.join("Game.rgss3a");
        let bytes = build_rgss3(
            &[
                ("..\\..\\evil.txt", b"zlo"),
                ("a/../../evil2.txt", b"zlo2"),
                ("C:\\Windows\\evil3.txt", b"zlo3"),
                ("/etc/evil4.txt", b"zlo4"),
                ("bezpieczny/plik.txt", b"ok"),
            ],
            0x1234_5678,
        );
        fs::write(&path, &bytes).unwrap();

        let archive = Archive::open(&path).unwrap();
        let out = dir.join("out");
        let report = archive.extract_all(&out).unwrap();

        // `..` and the drive name are rejected; an absolute path loses its
        // leading separator and lands inside the target directory.
        assert_eq!(report.written, 2);
        assert_eq!(report.skipped.len(), 3);
        for skipped in &report.skipped {
            assert_eq!(skipped.reason, SkipReason::UnsafeName);
        }
        assert_eq!(fs::read(out.join("bezpieczny/plik.txt")).unwrap(), b"ok");
        assert_eq!(fs::read(out.join("etc/evil4.txt")).unwrap(), b"zlo4");

        // Nothing was created outside `out`.
        assert!(!dir.join("evil.txt").exists());
        assert!(!dir.join("evil2.txt").exists());
        assert!(!dir.join("evil3.txt").exists());
        assert!(!dir.join("out/evil.txt").exists());
        assert!(!dir.join("out/evil2.txt").exists());
        assert!(!dir.join("out/evil3.txt").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_file_gives_a_clear_error() {
        let dir = temp_dir("pusty");
        let path = dir.join("Game.rgss3a");
        fs::write(&path, b"").unwrap();

        let err = Archive::open(&path).unwrap_err();
        assert!(matches!(err, Error::TruncatedHeader { available: 0 }));
        assert!(err.to_string().contains("header"));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn truncated_header_gives_a_clear_error() {
        let dir = temp_dir("ucietynaglowek");
        let path = dir.join("Game.rgssad");
        fs::write(&path, b"RGSS").unwrap();

        let err = Archive::open(&path).unwrap_err();
        assert!(matches!(err, Error::TruncatedHeader { available: 4 }));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn truncated_entry_table_gives_a_clear_error() {
        let dir = temp_dir("ucietyindeks");
        let path = dir.join("Game.rgss3a");
        let bytes = build_rgss3(&[("Data/System.rvdata", b"system")], 0x0BAD_F00D);
        // Header + 2 of the 4 seed bytes.
        fs::write(&path, &bytes[..HEADER_LEN + 2]).unwrap();

        let err = Archive::open(&path).unwrap_err();
        assert!(matches!(err, Error::TruncatedIndex { .. }));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_magic_is_not_an_archive() {
        let dir = temp_dir("zlymagic");
        let path = dir.join("Game.rgss3a");
        fs::write(&path, b"PK\x03\x04\x00\x00\x00\x00").unwrap();

        assert!(matches!(
            Archive::open(&path).unwrap_err(),
            Error::NotAnArchive
        ));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_version_is_rejected() {
        let dir = temp_dir("wersja");
        let path = dir.join("Game.rgss3a");
        fs::write(&path, b"RGSSAD\0\x07").unwrap();

        assert!(matches!(
            Archive::open(&path).unwrap_err(),
            Error::UnsupportedVersion(7)
        ));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn data_past_the_file_gives_an_error() {
        let dir = temp_dir("obciete");
        let path = dir.join("Game.rgss3a");
        let bytes = build_rgss3(&[("Data/System.rvdata", b"system")], 0x0BAD_F00D);
        // Truncate the last 3 bytes of the entry data.
        fs::write(&path, &bytes[..bytes.len() - 3]).unwrap();

        let archive = Archive::open(&path).unwrap();
        assert!(matches!(
            archive.read(0),
            Err(Error::EntryOutOfRange { .. })
        ));

        let report = archive.extract_all(&dir.join("out")).unwrap();
        assert_eq!(report.written, 0);
        assert_eq!(report.skipped.len(), 1);
        assert!(matches!(
            report.skipped[0].reason,
            SkipReason::Unreadable(_)
        ));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn non_utf8_names_decode_as_latin1() {
        assert_eq!(decode_name(b"Data/System.rvdata"), "Data/System.rvdata");
        assert_eq!(
            decode_name(b"Grafika\\\xffcie\xbfka.png"),
            "Grafika/ÿcie¿ka.png"
        );
    }

    #[test]
    fn name_sanitisation() {
        assert_eq!(
            sanitize_name("Data/System.rvdata"),
            Some(PathBuf::from("Data/System.rvdata"))
        );
        assert_eq!(
            sanitize_name("Data\\System.rvdata"),
            Some(PathBuf::from("Data/System.rvdata"))
        );
        assert_eq!(sanitize_name(".."), None);
        assert_eq!(sanitize_name("../evil"), None);
        assert_eq!(sanitize_name("a/../../evil"), None);
        assert_eq!(sanitize_name("C:/evil"), None);
        assert_eq!(sanitize_name(""), None);
        assert_eq!(sanitize_name("/"), None);
        assert_eq!(sanitize_name("./a/./b"), Some(PathBuf::from("a/b")));
    }
}
