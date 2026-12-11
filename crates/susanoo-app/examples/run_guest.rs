//! Developer-only offscreen driver for the full WASI engine.
//!
//! Three forms:
//! - `compile <module.wasm> <output.cwasm> [target]`: the AOT step
//!   (`crates/susanoo-guest/build-artifacts.sh` runs it).
//! - `run <module.cwasm> <stdlib.tar.gz> <game> <data> [max-frames]`: a
//!   production-style headless boot through the shared bundle and session
//!   (`wasm_host::{Artifact, EngineConfig, Session}`, the same path the libretro
//!   core takes), stepping until the game exits. Used by `tests/runner` and
//!   `tests/rbsurface`; it writes no picture.
//! - `<module> <game> <data> <ruby-usr> <steps> <capture.png>`: the developer
//!   boot of a module the caller names (the `wasm-wasmtime` checks).

use std::io::Write;
use std::path::Path;

use susanoo::wasm_host::{Artifact, EngineConfig, Game, Mounts, Options, Session, engine};
use wasmtime::{Module, Result};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, module, output, target @ ..] if command == "compile" && target.len() <= 1 => {
            let artifact = engine(target.first().map(String::as_str))?
                .precompile_module(&std::fs::read(module)?)?;
            std::fs::write(output, artifact)?;
        }
        [command, aot, stdlib, game, data, rest @ ..] if command == "run" && rest.len() <= 1 => {
            let frames = match rest.first() {
                Some(frames) => frames.parse::<usize>()?,
                None => 10_000_000,
            };
            return run_session(
                Path::new(aot),
                Path::new(stdlib),
                Path::new(game),
                Path::new(data),
                frames,
            );
        }
        [module, game, data, ruby_usr, frames, capture] => {
            let engine = engine(None)?;
            let module = if module.ends_with(".cwasm") {
                // SAFETY: this developer tool only takes a trusted artifact
                // produced by the `compile` command with the same engine.
                unsafe { Module::deserialize_file(&engine, module) }?
            } else {
                Module::from_file(&engine, module)?
            };
            // Opens the same offscreen renderer the native libretro core uses.
            susanoo::frame_sink::set(Some(Box::new(|_, _, _| {})));
            let mounts = Mounts {
                game: Path::new(game),
                data: Path::new(data),
                saves: None,
                ruby_usr: Some(Path::new(ruby_usr)),
            };
            let smoke = std::env::var_os("SUSANOO_GUEST_SMOKE").is_some();
            let pokedaisy = std::env::var_os("SUSANOO_GUEST_TIMELINE").as_deref()
                == Some(std::ffi::OsStr::new("pokedaisy"));
            let preload = std::env::var_os("SUSANOO_GUEST_PRELOAD")
                .and_then(|path| std::fs::read_to_string(path).ok());
            let preload = preload.as_deref().or(smoke.then_some("WASM_SMOKE = true"));
            let mut game = Game::boot(&module, mounts, &[], preload)?;
            // A host-driven fast-forward, as PokeDaisy's core export sets it: steps per host hand-back.
            if let Some(every) = std::env::var("SUSANOO_GUEST_FAST")
                .ok()
                .and_then(|v| v.parse::<i32>().ok())
            {
                game.fast_forward(every)?;
            }
            // Fixed identity for the same-build smoke fixture only; the
            // production frontend must bind to actual content fingerprints.
            let test_identity = [0x55; 32];
            if let Some(path) = std::env::var_os("SUSANOO_GUEST_LOAD_STATE") {
                game.restore_state(&test_identity, &std::fs::read(path)?)?;
            }
            let mut pixels = Vec::new();
            let mut audio = [0.0f32; 1600];
            let mut audio_dump = std::env::var_os("SUSANOO_GUEST_AUDIO_DUMP")
                .map(std::fs::File::create)
                .transpose()?
                .map(std::io::BufWriter::new);
            let mut count = 0;
            let mut request = None;
            let mut audible = false;
            // `SUSANOO_GUEST_PRESS=120:40,300:40` taps a key (scancode) at a frame.
            let presses: Vec<(usize, i32)> = std::env::var("SUSANOO_GUEST_PRESS")
                .unwrap_or_default()
                .split(',')
                .filter_map(|item| {
                    let (frame, key) = item.split_once(':')?;
                    Some((frame.parse().ok()?, key.parse().ok()?))
                })
                .collect();
            for step in 0..frames.parse::<usize>()? {
                if pokedaisy {
                    use susanoo_input::scancode::{A, DOWN, ESCAPE, LSHIFT, RETURN, RIGHT};
                    let keys = [
                        (RIGHT, (330..360).contains(&step)),
                        (A, step == 400),
                        (ESCAPE, step == 460),
                        (RETURN, matches!(step, 500 | 520 | 550)),
                        (DOWN, step == 540),
                        (LSHIFT, step == 700),
                    ];
                    for (key, held) in keys {
                        game.key(i32::from(key), held)?;
                    }
                }
                for &(frame, key) in &presses {
                    if step == frame || step == frame + 3 {
                        game.key(key, step == frame)?;
                    }
                }
                if smoke && step == 1 {
                    let mut channel = susanoo::companion::channel::shared();
                    if channel.latest().is_none() {
                        return Err(wasmtime::Error::msg("companion did not publish"));
                    }
                    request = Some(channel.request(4, 17, std::time::Instant::now()).map_err(
                        |error| {
                            wasmtime::Error::msg(format!("companion request refused: {error:?}"))
                        },
                    )?);
                }
                if smoke && (step == 1 || step == 3) {
                    game.key(i32::from(susanoo_input::scancode::RETURN), step == 1)?;
                }
                if !game.step()? {
                    break;
                }
                game.mix(&mut audio)?;
                audible |= audio.iter().any(|sample| sample.abs() > 0.001);
                if let Some(output) = &mut audio_dump {
                    for sample in audio {
                        output.write_all(&sample.to_le_bytes())?;
                    }
                }
                count += 1;
            }
            if pokedaisy && susanoo::companion::channel::shared().latest().is_none() {
                return Err(wasmtime::Error::msg("PokeDaisy companion did not publish"));
            }
            let (width, height) = susanoo::render::capture_screen_rgba(&mut pixels)
                .ok_or_else(|| wasmtime::Error::msg("game drew no picture"))?;
            if smoke {
                let request =
                    request.ok_or_else(|| wasmtime::Error::msg("no companion request"))?;
                if susanoo::companion::channel::shared()
                    .request_result(request, std::time::Instant::now())
                    != susanoo::companion::request::Status::Answered(0)
                {
                    return Err(wasmtime::Error::msg("companion request was not answered"));
                }
                if !audible {
                    return Err(wasmtime::Error::msg("smoke test audio was silent"));
                }
                let pixel = |x: usize, y: usize| {
                    let at = (y * width as usize + x) * 4;
                    &pixels[at..at + 4]
                };
                if count != 12
                    || width < 69
                    || height < 24
                    || pixel(44, 0) != [220, 20, 10, 255]
                    || pixel(67, 23) != [220, 20, 10, 255]
                    || pixel(68, 0)[..3] != [0, 0, 0]
                {
                    return Err(wasmtime::Error::msg("unexpected smoke test frame"));
                }
            }
            if let Some(path) = std::env::var_os("SUSANOO_GUEST_SAVE_STATE") {
                let mut output = std::io::BufWriter::new(std::fs::File::create(path)?);
                game.save_state(&test_identity, &mut output)?;
                output.flush()?;
            }
            image::save_buffer(capture, &pixels, width, height, image::ColorType::Rgba8)?;
            println!("Guest stepped {count} frames, captured {width}x{height}");
        }
        _ => {
            return Err(wasmtime::Error::msg(
                "usage: run_guest <module.wasm> <game> <data> <ruby-usr> <steps> <capture.png> | run <module.cwasm> <stdlib.tar.gz> <game> <data> [max-frames] | compile <module.wasm> <output.cwasm> [target]",
            ));
        }
    }
    Ok(())
}

/// Boots one game through the shared bundle and session, as the libretro core
/// does, and steps it until the game exits. `game` and `data` are host paths
/// (mounted at `/game` and `/data`); the settings file goes into `data`, as the
/// core writes its own. The game folder is never written.
fn run_session(aot: &Path, stdlib: &Path, game: &Path, data: &Path, frames: usize) -> Result<()> {
    // The bundle is read once and kept for the life of the process: the module
    // deserialized from it borrows nothing, but `Artifact::load` takes
    // `'static` bytes, as an embedded `include_bytes!` would give them.
    let aot: &'static [u8] = Box::leak(std::fs::read(aot)?.into_boxed_slice());
    let stdlib: &'static [u8] = Box::leak(std::fs::read(stdlib)?.into_boxed_slice());
    let artifact = Artifact::load(aot, stdlib)?;
    std::fs::create_dir_all(data)?;
    // The Ruby tree is extracted to a private directory, removed on exit.
    let stdlib = artifact.unpack_stdlib(&std::env::temp_dir())?;
    let config = data.join("susanoo.json");
    EngineConfig {
        data_path: "/data".to_string(),
        ..EngineConfig::default()
    }
    .write(&config)?;
    // Opens the same offscreen renderer the native libretro core uses.
    susanoo::frame_sink::set(Some(Box::new(|_, _, _| {})));
    let mut session = Session::boot(
        &artifact,
        Options {
            game,
            data,
            saves: None,
            stdlib,
            config: &config,
            preload: None,
            arguments: vec!["--mkxpz-config=/data/susanoo.json".to_string()],
        },
    )?;
    let mut count = 0;
    let game = session.game();
    while count < frames {
        if !game.step()? {
            println!("guest stepped {count} frames");
            println!("guest exited with status 0");
            return Ok(());
        }
        count += 1;
    }
    Err(wasmtime::Error::msg(format!(
        "the game did not exit within {frames} frames"
    )))
}
