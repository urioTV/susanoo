//! Developer-only offscreen driver for the full WASI engine.

use std::path::Path;

use susanoo::wasm_host::{Game, Mounts, engine};
use wasmtime::{Module, Result};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, module, output] if command == "compile" => {
            let artifact = engine(None)?.precompile_module(&std::fs::read(module)?)?;
            std::fs::write(output, artifact)?;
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
                ruby_usr: Some(Path::new(ruby_usr)),
            };
            let mut game = Game::boot(&module, mounts, &[])?;
            let mut pixels = Vec::new();
            let mut audio = [0.0; 1600];
            let mut count = 0;
            let smoke = std::env::var_os("SUSANOO_GUEST_SMOKE").is_some();
            let mut audible = false;
            for step in 0..frames.parse::<usize>()? {
                if smoke && (step == 1 || step == 3) {
                    game.key(i32::from(susanoo_input::scancode::RETURN), step == 1)?;
                }
                if !game.step()? {
                    break;
                }
                game.mix(&mut audio)?;
                audible |= audio.iter().any(|sample| sample.abs() > 0.001);
                count += 1;
            }
            let (width, height) = susanoo::render::capture_screen_rgba(&mut pixels)
                .ok_or_else(|| wasmtime::Error::msg("game drew no picture"))?;
            if smoke {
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
            image::save_buffer(capture, &pixels, width, height, image::ColorType::Rgba8)?;
            println!("Guest stepped {count} frames, captured {width}x{height}");
        }
        _ => {
            return Err(wasmtime::Error::msg(
                "usage: run_guest <module.wasm> <game> <data> <ruby-usr> <steps> <capture.png> or compile <module.wasm> <output.cwasm>",
            ));
        }
    }
    Ok(())
}
