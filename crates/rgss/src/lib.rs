//! RGSS archives: `*.rgssad` (RPG Maker XP), `*.rgss2a` (VX) and `*.rgss3a` (VX Ace).
//!
//! The crate **only** reads archives — it neither creates nor modifies them (the
//! [`testing`] module writes archives for tests in other crates). All
//! the "cryptography" is XOR obfuscation with a linear congruential generator
//! (`key = key * 7 + 3`), so decryption is reversible byte by byte and needs no
//! dependencies beyond `std`.
//!
//! # Format variants
//!
//! All three extensions share an 8-byte header: `RGSSAD`, a zero byte and a
//! version byte. Version `1` means RGSS1/RGSS2 (`.rgssad` / `.rgss2a`), version
//! `3` means RGSS3 (`.rgss3a`). The header does not distinguish XP from VX,
//! which is why [`Archive::open`] also relies on the file extension.
//!
//! * **RGSS1 / RGSS2** — entries are laid out sequentially, with no offset
//!   table: `[name length][name][size][data]`, until the end of the file. The
//!   starting key is `0xDEADCAFE` and after every `u32` read (and after every
//!   name byte) it becomes `key * 7 + 3`.
//! * **RGSS3** — the header is followed by a `u32` seed, from which a constant
//!   key `seed * 9 + 3` is derived. Then comes the entry table `[offset][size]
//!   [magic][name length][name]`, terminated by an entry with offset `0`.
//!
//! Entry data is always encrypted with the same scheme: successive 4-byte groups
//! are XORed with `magic`, and after each group `magic = magic * 7 + 3`.
//!
//! # Example
//!
//! ```no_run
//! use std::path::Path;
//! use rgss::Archive;
//!
//! # fn main() -> Result<(), rgss::Error> {
//! let archive = Archive::open(Path::new("Data/Game.rgss3a"))?;
//! for entry in archive.entries() {
//!     println!("{} ({} B)", entry.name, entry.size);
//! }
//! let first = archive.read(0)?;
//! # let _ = first;
//! # Ok(())
//! # }
//! ```
//!
//! # Extraction safety
//!
//! [`Archive::extract_all`] treats names from the archive as untrusted data: it
//! rejects `..` components, Windows drive names and NUL bytes, and always
//! verifies the result canonically so that no file is created outside the
//! target directory.

#![warn(missing_docs)]

mod archive;
mod error;
mod kind;
pub mod testing;

pub use archive::{Archive, Entry, ExtractReport, SkipReason, SkippedEntry};
pub use error::{Error, Result};
pub use kind::{ArchiveKind, detect_kind};
