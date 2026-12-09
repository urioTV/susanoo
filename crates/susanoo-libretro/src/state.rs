//! Bounded libretro snapshot envelope. All serialized state is portable
//! guest data and pixels, never a native Wasmtime image or host pointers.
use std::io::{self, Read, Write};
use std::path::Path;

use flate2::{Compression, bufread::ZlibDecoder, write::ZlibEncoder};
use sha2::{Digest, Sha256};

pub(crate) const MAX_BYTES: usize = 1024 * 1024 * 1024;
const MAGIC: &[u8; 8] = b"SUSRET01";
const HEADER: usize = 8 + 8 + 4 + 32;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Susanoo state envelope")
}

pub(crate) fn identity(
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
        &std::fs::read(config)?,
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
            let mut file = std::fs::File::open(entry.path())?;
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
                return Err(invalid());
            }
        }
    }
    Ok(hash.finalize().into())
}

pub(crate) fn save(
    game: &mut susanoo::wasm_host::Game,
    identity: &[u8; 32],
    audio_owed: f64,
    pad: u32,
) -> wasmtime::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&audio_owed.to_le_bytes());
    bytes.extend_from_slice(&pad.to_le_bytes());
    bytes.resize(HEADER, 0);
    let mut zip = ZlibEncoder::new(bytes, Compression::fast());
    game.save_state(identity, &mut zip)?;
    zip.flush()?;
    let mut bytes = zip.finish()?;
    if bytes.len() > MAX_BYTES {
        return Err(invalid().into());
    }
    let digest: [u8; 32] = Sha256::digest(&bytes[HEADER..]).into();
    bytes[HEADER - 32..HEADER].copy_from_slice(&digest);
    Ok(bytes)
}

pub(crate) struct State {
    pub(crate) audio_owed: f64,
    pub(crate) pad: u32,
    pub(crate) bytes: Vec<u8>,
}

pub(crate) fn load(state: &[u8]) -> io::Result<State> {
    if !(HEADER..=MAX_BYTES).contains(&state.len()) || &state[..8] != MAGIC {
        return Err(invalid());
    }
    let audio_owed = f64::from_le_bytes(state[8..16].try_into().map_err(|_| invalid())?);
    let pad = u32::from_le_bytes(state[16..20].try_into().map_err(|_| invalid())?);
    let digest: [u8; 32] = Sha256::digest(&state[HEADER..]).into();
    if !(0.0..1.0).contains(&audio_owed) || pad > 0xffff || state[20..HEADER] != digest {
        return Err(invalid());
    }
    let mut zip = ZlibDecoder::new(&state[HEADER..]);
    let mut bytes = Vec::new();
    (&mut zip)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES || !zip.get_ref().is_empty() {
        return Err(invalid());
    }
    Ok(State {
        audio_owed,
        pad,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("susanoo-state-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in files {
            std::fs::write(dir.join(name), body).unwrap();
        }
        dir
    }

    #[test]
    fn identity_changes_with_the_build_and_with_the_game_content() {
        let game = folder("identity", &[("Game.ini", b"[Game]"), ("a.txt", b"one")]);
        let config = folder("identity-config", &[("susanoo-libretro.json", b"{}")]);
        let config = config.join("susanoo-libretro.json");
        let identity = |build: &[u8], stdlib: &[u8], game: &Path, preload: Option<&str>| {
            identity(build, stdlib, game, &config, preload).unwrap()
        };
        let base = identity(b"build", b"stdlib", &game, None);
        assert_eq!(base, identity(b"build", b"stdlib", &game, None));
        assert_ne!(base, identity(b"build2", b"stdlib", &game, None));
        assert_ne!(base, identity(b"build", b"stdlib2", &game, None));
        assert_ne!(base, identity(b"build", b"stdlib", &game, Some("preload")));
        std::fs::write(game.join("a.txt"), b"two").unwrap();
        assert_ne!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "changed file"
        );
        std::fs::write(game.join("a.txt"), b"one").unwrap();
        assert_eq!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "same content"
        );
        std::fs::write(game.join("b.txt"), b"").unwrap();
        assert_ne!(
            base,
            identity(b"build", b"stdlib", &game, None),
            "added file"
        );
        let _ = std::fs::remove_dir_all(&game);
    }

    #[test]
    fn the_envelope_refuses_tampering_and_absurd_sizes() {
        let body = b"guest memory";
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&0.25f64.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.resize(HEADER, 0);
        let mut zip = ZlibEncoder::new(bytes, Compression::fast());
        zip.write_all(body).unwrap();
        let mut bytes = zip.finish().unwrap();
        let digest: [u8; 32] = Sha256::digest(&bytes[HEADER..]).into();
        bytes[HEADER - 32..HEADER].copy_from_slice(&digest);
        let state = load(&bytes).expect("a whole envelope");
        assert_eq!(state.pad, 3);
        assert_eq!(state.audio_owed, 0.25);
        assert_eq!(state.bytes, body.to_vec());
        let mut tampered = bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xff;
        assert!(load(&tampered).is_err());
        assert!(load(&bytes[..HEADER - 1]).is_err());
        assert!(load(&vec![0u8; MAX_BYTES + 1]).is_err());
    }
}
