//! The save state's container: the header the core writes around the game's
//! Ruby-level payload, and the fingerprint that keeps a state from another game
//! out.
//!
//! A frontend takes a state with `retro_serialize` and puts it back with
//! `retro_unserialize`; some frontends (PokeDaisy) write the whole buffer
//! `retro_serialize_size` reported to a file and load it in another run. The
//! format is therefore self-describing:
//!
//! ```text
//! offset  size  field
//!      0     8  magic, "SUSQSTAT"
//!      8     4  format version (little endian), 1 for this build
//!     12     4  flags, 0 (reserved; a reader refuses what it does not know)
//!     16    32  fingerprint of the game (SHA-256, `fingerprint`)
//!     48     8  payload length (little endian)
//!     56     8  reserved, 0
//!     64     n  the payload: `susanoo-app`'s quick save (a Marshal Hash)
//!   64+n  rest  zero, to the size `retro_serialize_size` reported
//! ```
//!
//! The payload is opaque here: the engine's Ruby writes and reads it
//! (`susanoo-app/src/quicksave.rb`). What the core checks is the framing and
//! the game: a state of another game, another format or a truncated file is
//! refused before the game sees a byte.
//!
//! `retro_serialize_size` must be one number for the whole session (a frontend
//! allocates it once), so it is [`CAPACITY`] — a maximum, not a prediction: a
//! smaller state is written and the rest of the buffer zeroed. A state larger
//! than [`PAYLOAD_MAX`] is refused, never truncated.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// The container's magic: "Susanoo quick state".
pub const MAGIC: [u8; 8] = *b"SUSQSTAT";

/// The format this build writes and reads.
pub const FORMAT: u32 = 1;

/// The header's size in bytes.
pub const HEADER: usize = 64;

/// The largest buffer `retro_serialize_size` reports, header included.
pub const CAPACITY: usize = 16 * 1024 * 1024;

/// The largest payload a state may hold.
pub const PAYLOAD_MAX: usize = CAPACITY - HEADER;

/// A game's identity, as the state header carries it.
pub type Fingerprint = [u8; 32];

/// Why a state was refused. Every variant is a log line, and every one of them
/// happens before the game is touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a state this core wrote (another format, garbage).
    NotAState,
    /// A format version this build does not read.
    Version(u32),
    /// Flags this build does not know.
    Flags(u32),
    /// The state belongs to another game (another path, another `Game.ini`,
    /// other scripts, or another engine version).
    OtherGame,
    /// The buffer ends before the payload the header names.
    Truncated { needed: usize, got: usize },
    /// The payload is over [`PAYLOAD_MAX`].
    TooLarge(usize),
    /// The caller's buffer is too small for the state.
    BufferTooSmall { needed: usize, got: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotAState => write!(out, "not a Susanoo save state"),
            Error::Version(version) => write!(
                out,
                "save state format {version}, this core writes {FORMAT}"
            ),
            Error::Flags(flags) => write!(out, "save state flags {flags} are not known"),
            Error::OtherGame => write!(out, "the save state belongs to another game"),
            Error::Truncated { needed, got } => {
                write!(
                    out,
                    "the save state needs {needed} bytes, the buffer has {got}"
                )
            }
            Error::TooLarge(len) => write!(
                out,
                "the save state is {len} bytes, the limit is {PAYLOAD_MAX}"
            ),
            Error::BufferTooSmall { needed, got } => write!(
                out,
                "the frontend's buffer is {got} bytes, the state needs {needed}"
            ),
        }
    }
}

/// The game's fingerprint: the engine's version, the game's canonical folder,
/// `Game.ini` and every script pack the RPG Maker engines have. Hashed once at
/// load; two different games (or one game in two folders) never share it.
pub fn fingerprint(game: &Path) -> Fingerprint {
    let mut hasher = Sha256::new();
    hasher.update(b"susanoo-libretro-state\0");
    hasher.update(FORMAT.to_le_bytes());
    hasher.update(susanoo::VERSION.as_bytes());
    hasher.update(b"\0");
    let folder = std::fs::canonicalize(game).unwrap_or_else(|_| game.to_path_buf());
    hasher.update(folder.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    for name in [
        "Game.ini",
        "Data/Scripts.rxdata",
        "Data/Scripts.rvdata",
        "Data/Scripts.rvdata2",
    ] {
        let path = game.join(name);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update(meta.len().to_le_bytes());
        // Streamed: a big game's script pack is tens of megabytes, and the
        // fingerprint is taken once, at load.
        if let Ok(mut file) = std::fs::File::open(&path) {
            let mut buffer = [0u8; 64 * 1024];
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => hasher.update(&buffer[..read]),
                    Err(_) => break,
                }
            }
        }
        hasher.update(b"\0");
    }
    hasher.finalize().into()
}

/// Writes `payload` with its header into `out` (the frontend's buffer, of
/// `retro_serialize_size` bytes), and zeroes the rest of the buffer. Answers
/// the state's own length, header included.
pub fn write(out: &mut [u8], payload: &[u8], fingerprint: &Fingerprint) -> Result<usize, Error> {
    if payload.len() > PAYLOAD_MAX {
        return Err(Error::TooLarge(payload.len()));
    }
    let needed = HEADER + payload.len();
    if out.len() < needed {
        return Err(Error::BufferTooSmall {
            needed,
            got: out.len(),
        });
    }
    out[..8].copy_from_slice(&MAGIC);
    out[8..12].copy_from_slice(&FORMAT.to_le_bytes());
    out[12..16].copy_from_slice(&0u32.to_le_bytes());
    out[16..48].copy_from_slice(fingerprint);
    out[48..56].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    out[56..64].fill(0);
    out[HEADER..needed].copy_from_slice(payload);
    // The buffer is the frontend's (and may be written to a file as it is): the
    // unused tail must not be an earlier frame or state of this process.
    out[needed..].fill(0);
    Ok(needed)
}

/// The payload of a state written by [`write`] for the game whose fingerprint
/// is `fingerprint`. Nothing is checked but the framing and the game; the
/// payload itself is the engine's.
pub fn read<'a>(data: &'a [u8], fingerprint: &Fingerprint) -> Result<&'a [u8], Error> {
    if data.len() < HEADER || data[..8] != MAGIC {
        return Err(Error::NotAState);
    }
    let version = u32::from_le_bytes(data[8..12].try_into().unwrap_or([0; 4]));
    if version != FORMAT {
        return Err(Error::Version(version));
    }
    let flags = u32::from_le_bytes(data[12..16].try_into().unwrap_or([0; 4]));
    if flags != 0 {
        return Err(Error::Flags(flags));
    }
    if data[16..48] != *fingerprint {
        return Err(Error::OtherGame);
    }
    let len = u64::from_le_bytes(data[48..56].try_into().unwrap_or([0; 8]));
    let Ok(len) = usize::try_from(len) else {
        return Err(Error::TooLarge(usize::MAX));
    };
    if len > PAYLOAD_MAX {
        return Err(Error::TooLarge(len));
    }
    let needed = HEADER + len;
    if data.len() < needed {
        return Err(Error::Truncated {
            needed,
            got: data.len(),
        });
    }
    Ok(&data[HEADER..needed])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game folder with a `Game.ini` and one script pack.
    fn game(name: &str, ini: &[u8], scripts: &[u8]) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("susanoo-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Data")).unwrap();
        std::fs::write(root.join("Game.ini"), ini).unwrap();
        std::fs::write(root.join("Data/Scripts.rxdata"), scripts).unwrap();
        root
    }

    #[test]
    fn a_state_round_trips_through_its_container() {
        let print = [7u8; 32];
        let mut buffer = vec![0xAAu8; CAPACITY];
        let written = write(&mut buffer, b"payload", &print).expect("written");
        assert_eq!(written, HEADER + 7);
        assert_eq!(&buffer[..8], &MAGIC);
        assert!(buffer[written..].iter().all(|byte| *byte == 0), "zero tail");
        assert_eq!(read(&buffer, &print), Ok(&b"payload"[..]));
        // The reserved words are zero and the header's own fields are read back.
        assert_eq!(u32::from_le_bytes(buffer[12..16].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(buffer[56..64].try_into().unwrap()), 0);
    }

    #[test]
    fn another_game_another_format_or_a_truncated_state_is_refused() {
        let print = [7u8; 32];
        let mut buffer = vec![0u8; CAPACITY];
        let written = write(&mut buffer, b"payload", &print).unwrap();
        let mut other = print;
        other[0] ^= 0xFF;
        assert_eq!(read(&buffer, &other), Err(Error::OtherGame));

        let mut version = buffer.clone();
        version[8..12].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(read(&version, &print), Err(Error::Version(99)));

        let mut flags = buffer.clone();
        flags[12..16].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(read(&flags, &print), Err(Error::Flags(1)));

        let mut magic = buffer.clone();
        magic[0] = b'X';
        assert_eq!(read(&magic, &print), Err(Error::NotAState));
        assert_eq!(read(&buffer[..HEADER - 1], &print), Err(Error::NotAState));

        assert_eq!(
            read(&buffer[..written - 1], &print),
            Err(Error::Truncated {
                needed: written,
                got: written - 1
            })
        );
        // A header-only state of length 0 is a state with an empty payload: the
        // framing is whole (the engine then refuses the empty payload itself).
        let mut empty = vec![0u8; CAPACITY];
        write(&mut empty, b"", &print).unwrap();
        assert_eq!(read(&empty, &print), Ok(&b""[..]));
    }

    #[test]
    fn a_state_over_the_limit_or_a_buffer_too_small_is_refused() {
        let print = [0u8; 32];
        let mut small = [0u8; HEADER + 3];
        assert_eq!(
            write(&mut small, b"four", &print),
            Err(Error::BufferTooSmall {
                needed: HEADER + 4,
                got: HEADER + 3
            })
        );
        let big = vec![0u8; PAYLOAD_MAX + 1];
        assert_eq!(
            write(&mut vec![0u8; CAPACITY], &big, &print),
            Err(Error::TooLarge(PAYLOAD_MAX + 1))
        );
        // A header that names more than the limit is refused before it is read.
        let mut header = [0u8; HEADER];
        header[..8].copy_from_slice(&MAGIC);
        header[8..12].copy_from_slice(&FORMAT.to_le_bytes());
        header[16..48].copy_from_slice(&print);
        header[48..56].copy_from_slice(&((PAYLOAD_MAX as u64) + 1).to_le_bytes());
        assert_eq!(read(&header, &print), Err(Error::TooLarge(PAYLOAD_MAX + 1)));
    }

    #[test]
    fn the_fingerprint_is_the_game_and_nothing_else() {
        let first = game("first", b"[Game]\nTitle=A\n", b"scripts");
        let second = game("second", b"[Game]\nTitle=A\n", b"scripts");
        let same = game("same", b"[Game]\nTitle=A\n", b"scripts");
        let other_ini = game("ini", b"[Game]\nTitle=B\n", b"scripts");
        let other_scripts = game("scripts", b"[Game]\nTitle=A\n", b"other");
        let print = fingerprint(&first);
        assert_eq!(print, fingerprint(&first), "stable within a folder");
        assert_ne!(print, fingerprint(&second), "another folder, another game");
        assert_ne!(print, fingerprint(&other_ini), "another Game.ini");
        assert_ne!(print, fingerprint(&other_scripts), "other scripts");
        // The path is part of the identity, so two copies of one game differ.
        assert_ne!(print, fingerprint(&same));
        for folder in [first, second, same, other_ini, other_scripts] {
            std::fs::remove_dir_all(&folder).ok();
        }
    }
}
