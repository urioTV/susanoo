//! Runs one game through the engine's start-up, on the host and headless.
//!
//! This is how the engine is checked on the desktop: [`susanoo::engine::install`]
//! hands `susanoo-ruby` every table its classes need, exactly as
//! [`susanoo::engine::run`] does, then the game runs until it exits. There is
//! no window and no display server: the engine's window operations are values
//! (`susanoo::window::Op`), and presenting has no target, so
//! `SUSANOO_RENDER=shadow` is what draws each frame with susanoo-render
//! (render.rs) — that device is also what a `Bitmap`'s pixels need.
//!
//! ```text
//! cargo run -p susanoo-app --example run_engine -- <game folder>
//! ```
//!
//! Run it under `timeout` to stop a game that keeps running. Set
//! `XDG_DATA_HOME` to keep the path cache out of `~/.local/share`.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(game) = args.next() else {
        eprintln!("usage: run_engine <game folder>");
        return ExitCode::FAILURE;
    };
    let game = match PathBuf::from(game).canonicalize() {
        Ok(game) => game,
        Err(err) => {
            eprintln!("game folder: {err}");
            return ExitCode::FAILURE;
        }
    };

    susanoo::engine::install();
    susanoo::audio::install(&susanoo_core::engine::LaunchSettings::default());

    if let Err(err) = std::env::set_current_dir(&game) {
        eprintln!("cannot enter {}: {err}", game.display());
        return ExitCode::FAILURE;
    }

    // RUN_ENGINE_DEBUG=1 starts the engine in debug mode, which prints its own
    // log (the engine reads "debug" as its first argument).
    let mut arguments = vec!["susanoo".to_string()];
    if std::env::var_os("RUN_ENGINE_DEBUG").is_some() {
        arguments.push("debug".to_string());
    }
    arguments.push(format!("--mkxpz-game-folder={}", game.display()));

    let status = susanoo::startup_host::run(&arguments);

    eprintln!("engine exited with status {status}");
    ExitCode::SUCCESS
}
