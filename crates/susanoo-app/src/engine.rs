//! Starting a game, and the small pieces of host state the start-up reads.
//!
//! The engine is Rust now: the display classes, the Ruby VM, the script
//! runner, the event loop, the frame cycle and the host's tables are all in
//! this workspace. There is no `libmkxp-z.so` to load and no C ABI to install
//! the tables into — [`install`] hands the ones the Ruby classes need to
//! `susanoo-ruby` directly, and [`run`] calls the start-up
//! (`startup_host.rs`) in this process.
//!
//! The engine (and its Ruby VM) can start only once per process; the host
//! application starts a fresh process for another game.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use susanoo_core::engine::GameLaunch;

use crate::devices;
use crate::input;
use crate::window::{self, MkxpzEvent};

/// The run in progress, as the host keeps it: its synchronisation state and
/// its event loop's state. The start-up hands the two handles to the RGSS
/// thread, and the Ruby classes and the event loop read them back.
#[repr(C)]
pub struct EngineRun {
    pub sync: *mut c_void,
    pub event: *mut c_void,
}

static RUN_SYNC: AtomicUsize = AtomicUsize::new(0);
static RUN_EVENT: AtomicUsize = AtomicUsize::new(0);

/// Hands the host the run in progress (`MkxpzEngineRun`), or clears it.
pub(crate) fn set_engine_run(run: Option<&EngineRun>) {
    RUN_SYNC.store(run.map_or(0, |run| run.sync as usize), Ordering::SeqCst);
    RUN_EVENT.store(run.map_or(0, |run| run.event as usize), Ordering::SeqCst);
}

/// The run in progress as `(sync, event)`, or `None` before one starts.
pub(crate) fn current_run() -> Option<(*mut c_void, *mut c_void)> {
    let sync = RUN_SYNC.load(Ordering::SeqCst);
    if sync == 0 {
        return None;
    }
    Some((
        sync as *mut c_void,
        RUN_EVENT.load(Ordering::SeqCst) as *mut c_void,
    ))
}

/// The last multiplier [`set_speed`] was given, as `f32` bits.
static SPEED: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

/// Sets the engine's speed multiplier (1.0 is normal).
pub fn set_speed(multiplier: f32) {
    SPEED.store(multiplier.to_bits(), Ordering::SeqCst);
}

/// The multiplier [`set_speed`] last set: the frame cycle paces the game by it.
pub(crate) fn speed() -> f64 {
    f64::from(f32::from_bits(SPEED.load(Ordering::SeqCst)))
}

/// The display's size in device pixels.
pub(crate) fn display_size() -> (i32, i32) {
    window::display_pixels()
}

/// The engine's events as the host's hooks saw them, on the engine's loop
/// thread (`event_loop.rs`): the keyboard latch and the pad's state follow the
/// events the engine keeps. Returns whether the host consumed the event.
///
/// While the host's pause is up (`crate::pause`) the game takes nothing: no key
/// is latched and the input events are consumed here, so the engine's own loop
/// cannot act on a key, a pad button, a typed character or a finger that was
/// meant for the host's menu. Everything the app's lifecycle needs
/// (background, focus, resize, quit) is still handed on.
pub(crate) fn filter_event(raw: &MkxpzEvent) -> bool {
    let taken = match window::application_event(raw) {
        None => 0,
        Some(event) => match std::panic::catch_unwind(|| {
            let paused = crate::pause::paused();
            if !paused {
                input::observe(&event);
            }
            paused && crate::pause::blocks(&event)
        }) {
            Ok(taken) => c_int::from(taken),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                crate::host::log(&format!("input event panicked: {message}"));
                0
            }
        },
    };
    // The pad and the mouse follow the events the engine keeps, the same events
    // its own loop used to update them from.
    if taken == 0 {
        devices::observe(raw);
    }
    taken != 0
}

/// Hands `susanoo-ruby` every table its classes need: the Audio, Input and
/// Graphics modules, the engine's own Ruby tables, the Font registry, the
/// value objects and the display classes. Called once, before the VM starts.
///
/// These were the `mkxpz_set_host_*` calls `engine::run` made into the C
/// library; the state is this crate's, so the calls are ordinary Rust now.
pub fn install() {
    // The Audio, Input and Graphics tables and the engine's own Ruby modules.
    crate::ruby_tables::install();
    // The Font registry the Ruby Font methods use.
    susanoo_ruby::font::install_registry(&crate::font_host::RUBY_FONTS);
    // Color, Tone, Rect and Table: their objects are this crate's too.
    susanoo_ruby::values::install(&crate::values_host::HOST_VALUES);
    // The display classes. Their objects are records in scene_host.rs; the
    // Ruby methods reach them through the plans below.
    susanoo_ruby::plane::install(&crate::scene_host::HOST_PLANES);
    susanoo_ruby::sprite::install(&crate::scene_host::HOST_SPRITES);
    susanoo_ruby::window::install(&crate::scene_host::HOST_WINDOWS);
    // The screen's scene record and the hosted elements' disposal.
    susanoo_ruby::scene::install(&crate::scene_host::HOST_SCENES);
    susanoo_ruby::viewport::install(&crate::scene_host::HOST_VIEWPORTS);
    susanoo_ruby::tilemap::install(&crate::scene_host::HOST_TILEMAPS);
    // The bitmap store the Ruby Bitmap methods use.
    susanoo_ruby::bitmap::install(&crate::bitmap_host::RUBY_BITMAPS);
    // The frame sequencer draws only when the host renderer is requested
    // (`SUSANOO_RENDER` is not `off`).
    if crate::render::requested() {
        crate::render::install();
    }
}

/// Runs a game in `window` until it exits.
///
/// The working directory becomes the game folder, as the game expects:
/// `Game.ini`, `Data/` and `Graphics/` are all relative paths.
///
/// Runs the host's start-up on the calling thread until the game ends.
pub fn run(launch: &GameLaunch) -> Result<i32, String> {
    install();

    let game_dir = &launch.game_dir;
    std::env::set_current_dir(game_dir)
        .map_err(|err| format!("cannot enter {}: {err}", game_dir.display()))?;

    let mut arguments = vec!["susanoo".to_string()];
    arguments.extend(launch.engine_arguments());

    Ok(crate::startup_host::run(&arguments))
}
