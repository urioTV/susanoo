//! Host -> guest event delivery, end to end: a native host encodes events with
//! `Game::event` (version 1, `events/codec.rs`), the guest's
//! `susanoo_guest_event_v1` queues them, and the game's own script reports what
//! it saw. The observation is written by the guest into its data folder and
//! read back here, so it does not depend on the host's bookkeeping.
//!
//! Three checks, each a real boot of the built WASI module:
//!
//! - a key sent as an event reaches the game's `Input::C` in the frame after
//!   it was delivered, and a background transition is refused;
//! - the same key sent through `Game::key` (`susanoo_guest_key`) produces the
//!   same observation (no regression of the existing key path);
//! - a module without the event export (its export renamed in the binary, the
//!   same length) still runs with `Game::key`, and `Game::event` refuses with
//!   an error that names the export.
//!
//! CRuby runs once per process, so each test boots in its own process: run them
//! with nextest. They need a built guest and a GPU adapter (the engine draws
//! with wgpu), so they are `#[ignore]`d:
//!
//! ```text
//! SUSANOO_GUEST_WASM=target/wasm-guest/out/susanoo.wasm \
//! SUSANOO_GUEST_STDLIB=target/wasm-guest/out/stdlib.tar.gz \
//! LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-app \
//!   --release --features wasm-compiler --run-ignored all --test wasm_events
//! ```

#![cfg(all(not(target_os = "wasi"), feature = "wasm-compiler"))]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use susanoo::events::Event;
use susanoo::wasm_host::{Game, Mounts, engine};
use susanoo_input::scancode::RETURN;
use wasmtime::{Module, Result};

/// Frames the fixture's script runs for.
const FRAMES: usize = 8;

/// What the fixture reports, one entry per frame: `Input::C` held (1) or not
/// (0), read at the frame's `Input.update`. The script writes an entry after
/// each frame's `Graphics.update`, so `FRAMES` steps leave `FRAMES - 1`
/// entries. The key is pressed before the third step (frame 3) and released
/// before the sixth (frame 6).
const EXPECTED: &str = "0,0,1,1,1,0,0";

/// The game's script. It writes the observation after every frame, so the
/// host can read it whatever the last step did.
const SCRIPT: &str = r#"
seen = []
frames = 0
while frames < 8
  Input.update
  seen << (Input.press?(Input::C) ? 1 : 0)
  Graphics.update
  frames += 1
  File.open('/data/observed.txt', 'wb') { |f| f.write(seen.join(',')) }
end
exit
"#;

/// A game folder with an RGSS1 `Data/Scripts.rxdata` (the same Marshal layout
/// RPG Maker writes, as the libretro core's fixture does).
fn make_game(root: &Path) -> PathBuf {
    let game = root.join("game");
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(
        game.join("Game.ini"),
        b"[Game]\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\nTitle=Event Test\nRTP1=\n",
    )
    .unwrap();
    fs::write(game.join("Data/Scripts.rxdata"), scripts_rxdata(SCRIPT)).unwrap();
    game
}

/// `Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])`.
fn scripts_rxdata(code: &str) -> Vec<u8> {
    let mut deflated = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut deflated, flate2::Compression::default());
    encoder.write_all(code.as_bytes()).unwrap();
    encoder.finish().unwrap();

    let mut out = vec![0x04, 0x08, 0x5b, 0x06, 0x5b, 0x08, 0x69, 0x06, 0x49, 0x22];
    marshal_length(&mut out, 4);
    out.extend_from_slice(b"Main");
    out.extend_from_slice(&[0x06, 0x3a, 0x06, 0x45, 0x54, 0x22]);
    marshal_length(&mut out, deflated.len());
    out.extend_from_slice(&deflated);
    out
}

/// Marshal's length encoding (`w_long`): `len + 5` for 0..=122, otherwise a
/// count of the significant bytes and those bytes, little-endian.
fn marshal_length(out: &mut Vec<u8>, len: usize) {
    if len < 123 {
        out.push(len as u8 + 5);
        return;
    }
    let bytes = (len as u32).to_le_bytes();
    let significant = bytes
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(1, |i| i + 1);
    out.push(significant as u8);
    out.extend_from_slice(&bytes[..significant]);
}

/// The Ruby standard library tree the guest mounts at `/usr`, extracted from
/// the build's `stdlib.tar.gz` (its entries start with `local/`).
fn extract_stdlib(archive: &Path, into: &Path) -> Result<PathBuf> {
    fs::create_dir_all(into)?;
    let file = File::open(archive)?;
    tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(into)?;
    Ok(into.to_path_buf())
}

/// The built guest and its stdlib, named by the environment.
fn guest_inputs() -> (PathBuf, PathBuf) {
    let wasm = std::env::var_os("SUSANOO_GUEST_WASM")
        .expect("SUSANOO_GUEST_WASM must name a built susanoo.wasm (see the module docs)");
    let stdlib = std::env::var_os("SUSANOO_GUEST_STDLIB")
        .expect("SUSANOO_GUEST_STDLIB must name the build's stdlib.tar.gz");
    (PathBuf::from(wasm), PathBuf::from(stdlib))
}

/// A fresh folder for one test: the game, its data folder and the Ruby tree.
struct Fixture {
    root: PathBuf,
    game: PathBuf,
    data: PathBuf,
    usr: PathBuf,
}

impl Fixture {
    fn new(name: &str, stdlib: &Path) -> Result<Self> {
        let root =
            std::env::temp_dir().join(format!("susanoo-wasm-events-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let game = make_game(&root);
        let data = root.join("data");
        fs::create_dir_all(&data)?;
        let usr = extract_stdlib(stdlib, &root.join("usr"))?;
        Ok(Self {
            root,
            game,
            data,
            usr,
        })
    }

    fn boot(&self, module: &Module) -> Result<Game> {
        Game::boot(
            module,
            Mounts {
                game: &self.game,
                data: &self.data,
                saves: None,
                ruby_usr: Some(&self.usr),
            },
            &[],
            None,
        )
    }

    /// What the game wrote, one entry per frame.
    fn observed(&self) -> String {
        fs::read_to_string(self.data.join("observed.txt")).unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn key(pressed: bool) -> Event {
    Event::Key {
        scancode: i32::from(RETURN),
        pressed,
        repeat: false,
    }
}

/// Steps the game until its script exits or `FRAMES` steps ran. `before` runs
/// ahead of each step and may deliver input for it.
fn drive(game: &mut Game, mut before: impl FnMut(&mut Game, usize) -> Result<()>) -> Result<()> {
    for step in 0..FRAMES {
        before(game, step)?;
        if !game.step()? {
            break;
        }
    }
    Ok(())
}

/// Compiles the built bytes for this host (once per test process).
fn compile(wasm: &[u8]) -> Module {
    Module::new(&engine(None).unwrap(), wasm).unwrap()
}

#[test]
#[ignore = "needs SUSANOO_GUEST_WASM, SUSANOO_GUEST_STDLIB and a GPU"]
fn key_event_v1_reaches_the_game_frame() {
    let (wasm, stdlib) = guest_inputs();
    let module = compile(&fs::read(wasm).unwrap());
    assert!(
        module
            .exports()
            .any(|e| e.name() == "susanoo_guest_event_v1"),
        "the guest does not export susanoo_guest_event_v1: rebuild it"
    );
    let fixture = Fixture::new("event", &stdlib).unwrap();
    let mut game = fixture.boot(&module).unwrap();
    assert!(game.supports_event());

    drive(&mut game, |game, step| match step {
        0 => {
            // A background transition is refused, not queued.
            let error = game.event(&Event::Background(true), 0).unwrap_err();
            assert!(error.to_string().contains("background"), "{error}");
            Ok(())
        }
        2 => game.event(&key(true), 0),
        5 => game.event(&key(false), 0),
        _ => Ok(()),
    })
    .unwrap();
    assert_eq!(fixture.observed(), EXPECTED);
}

#[test]
#[ignore = "needs SUSANOO_GUEST_WASM, SUSANOO_GUEST_STDLIB and a GPU"]
fn key_path_is_unchanged() {
    let (wasm, stdlib) = guest_inputs();
    let module = compile(&fs::read(wasm).unwrap());
    let fixture = Fixture::new("key", &stdlib).unwrap();
    let mut game = fixture.boot(&module).unwrap();

    drive(&mut game, |game, step| {
        match step {
            2 => game.key(i32::from(RETURN), true)?,
            5 => game.key(i32::from(RETURN), false)?,
            _ => {}
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(fixture.observed(), EXPECTED);
}

#[test]
#[ignore = "needs SUSANOO_GUEST_WASM, SUSANOO_GUEST_STDLIB and a GPU"]
fn module_without_event_export_keeps_key_and_refuses_events() {
    let (wasm, stdlib) = guest_inputs();
    // The same module with its event export renamed (same length, so the
    // binary keeps its layout): a guest built before `susanoo_guest_event_v1`.
    let original = fs::read(wasm).unwrap();
    let mut old = original;
    let name = b"susanoo_guest_event_v1";
    let renamed = b"susanoo_guest_event_v0";
    while let Some(at) = old.windows(name.len()).position(|window| window == name) {
        old[at..at + name.len()].copy_from_slice(renamed);
    }
    let module = compile(&old);
    assert!(
        !module
            .exports()
            .any(|e| e.name() == "susanoo_guest_event_v1"),
        "the renamed module still exports the event"
    );
    let fixture = Fixture::new("old", &stdlib).unwrap();
    let mut game = fixture.boot(&module).unwrap();
    assert!(!game.supports_event());

    drive(&mut game, |game, step| {
        match step {
            0 => {
                let error = game.event(&key(true), 0).unwrap_err();
                assert!(
                    error.to_string().contains("susanoo_guest_event_v1"),
                    "{error}"
                );
            }
            2 => game.key(i32::from(RETURN), true)?,
            5 => game.key(i32::from(RETURN), false)?,
            _ => {}
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(fixture.observed(), EXPECTED);
}
