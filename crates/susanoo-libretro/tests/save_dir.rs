// The save directory's rules, through real loads: a directory inside the game
// is refused, and a directory *above* the game loads (with a warning), because
// the engine's and the game's writes are pinned to it.
//
// The parent case is the native runtime's own: the WASM runtime refuses it
// because that directory is the guest's writable mount (the unit test
// `check_save_directory` covers both, per runtime).
#![cfg(all(feature = "native-runtime", not(feature = "wasm-runtime")))]

//! `retro_load_game` with a save directory the frontend answers differently:
//!
//! 1. the game's own folder is **refused** — nothing may write into a game, and
//!    the settings file alone would already do it;
//! 2. a directory that is a **parent** of the game (the host's files root, with
//!    games under it) **loads**: the game's saves and the engine's settings land
//!    there, and the game's folder is left exactly as it was.
//!
//! 3. a **relative** answer is resolved against the frontend's working
//!    directory before the engine changes into the game, so it can never end up
//!    inside the game.
//!
//! A refused load never starts a runtime, so the first two attempts happen in
//! one process; the relative one needs a runtime of its own (one game per
//! process), so it is a second test. Each test runs in its own process under
//! nextest anyway.
//!
//! Like the other suites it needs an offscreen GPU adapter:
//!
//! ```text
//! LD_LIBRARY_PATH=/run/opengl-driver/lib \
//!   cargo nextest run -p susanoo-libretro --run-ignored all
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

mod fixture;

use fixture::Game;

use susanoo_libretro::abi::{
    AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState, VideoRefresh,
    environment, pixel_format,
};
use susanoo_libretro::{
    retro_deinit, retro_init, retro_load_game, retro_run, retro_set_audio_sample,
    retro_set_audio_sample_batch, retro_set_environment, retro_set_input_poll,
    retro_set_input_state, retro_set_video_refresh, retro_unload_game,
};

/// The game: one marker in `System.data_directory`, one short run, then quit.
const SCRIPT: &str = r#"
dir = System.data_directory
File.open(File.join(dir, "marker.txt"), "wb") { |f| f.write("ran") }
bitmap = Bitmap.new(64, 48)
bitmap.fill_rect(0, 0, 64, 48, Color.new(64, 32, 16))
sprite = Sprite.new
sprite.bitmap = bitmap
3.times { Graphics.update }
exit
"#;

/// What the frontend answers `GET_SAVE_DIRECTORY` with, per attempt.
static SAVE_DIR: Mutex<Option<CString>> = Mutex::new(None);
static SYSTEM_DIR: Mutex<Option<CString>> = Mutex::new(None);
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static FORMAT: AtomicU32 = AtomicU32::new(u32::MAX);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: the command's contract is `const char **`.
            let slot = SAVE_DIR.lock().unwrap();
            match slot.as_ref() {
                Some(path) => {
                    unsafe { *(data as *mut *const c_char) = path.as_ptr() };
                    true
                }
                None => false,
            }
        }
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: as above.
            let slot = SYSTEM_DIR.lock().unwrap();
            match slot.as_ref() {
                Some(path) => {
                    unsafe { *(data as *mut *const c_char) = path.as_ptr() };
                    true
                }
                None => false,
            }
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: the command's contract is `enum retro_pixel_format *`.
            let format = unsafe { *(data as *const u32) };
            FORMAT.store(format, Ordering::SeqCst);
            format == pixel_format::XRGB8888
        }
        environment::SET_GEOMETRY => {
            // SAFETY: the command's contract is `struct retro_game_geometry *`.
            let _ = unsafe { *(data as *const GameGeometry) };
            true
        }
        environment::SHUTDOWN => {
            SHUTDOWN.store(true, Ordering::SeqCst);
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn video(_data: *const c_void, _w: u32, _h: u32, _pitch: usize) {
    FRAMES.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn silence(_left: i16, _right: i16) {}

unsafe extern "C" fn audio_batch(_samples: *const i16, frames: usize) -> usize {
    frames
}

unsafe extern "C" fn poll() {}

unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

fn answer(save: &std::path::Path) {
    *SAVE_DIR.lock().unwrap() = Some(CString::new(save.to_string_lossy().as_ref()).unwrap());
}

#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn a_save_directory_above_the_game_loads_and_one_inside_it_does_not() {
    let game = Game::build("save-dir", SCRIPT);
    *SYSTEM_DIR.lock().unwrap() =
        Some(CString::new(game.system.to_string_lossy().as_ref()).unwrap());
    // SAFETY: the frontend's callbacks, installed before `retro_init`.
    unsafe {
        retro_set_environment(env);
        retro_set_video_refresh(video as VideoRefresh);
        retro_set_audio_sample(silence as AudioSample);
        retro_set_audio_sample_batch(audio_batch as AudioSampleBatch);
        retro_set_input_poll(poll as InputPoll);
        retro_set_input_state(input_state as InputState);
    }
    retro_init();
    let info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    let before = game.files();

    // 1. The game's own folder: refused before the engine starts, so nothing —
    //    not even the settings file — appears there.
    answer(&game.game);
    // SAFETY: a live `retro_game_info` whose path lives in `game`.
    assert!(
        !unsafe { retro_load_game(&info) },
        "a save directory inside the game is refused"
    );
    assert_eq!(game.files(), before, "the refused load wrote nothing");
    assert!(
        !game.game.join("susanoo-libretro.json").exists(),
        "the engine's settings were not written into the game"
    );

    // 2. A parent of the game (the host's files root): loaded. The game's own
    //    saves and the engine's settings land there, and the game's folder is
    //    untouched.
    answer(&game.root);
    assert!(
        unsafe { retro_load_game(&info) },
        "a save directory above the game loads"
    );
    assert_eq!(FORMAT.load(Ordering::SeqCst), pixel_format::XRGB8888);
    let mut runs = 0;
    while runs < 200 && !SHUTDOWN.load(Ordering::SeqCst) {
        retro_run();
        runs += 1;
    }
    assert!(
        SHUTDOWN.load(Ordering::SeqCst),
        "the game ran and quit ({runs} runs, {} pictures)",
        FRAMES.load(Ordering::SeqCst)
    );
    assert!(
        FRAMES.load(Ordering::SeqCst) >= 3,
        "the game's own frames reached the frontend"
    );
    assert_eq!(
        std::fs::read_to_string(game.root.join("marker.txt")).ok(),
        Some("ran".to_string()),
        "System.data_directory is the frontend's save directory"
    );
    assert!(
        game.root.join("susanoo-libretro.json").is_file(),
        "the engine's settings live in the frontend's save directory"
    );
    assert_eq!(
        game.files(),
        before,
        "nothing was written into the game's folder"
    );
    retro_unload_game();
    retro_unload_game();
    retro_deinit();
}

/// A relative save directory is made absolute before the engine enters the game
/// folder: the game's saves and the settings file land where the frontend's
/// working directory pointed, never inside the game.
#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn a_relative_save_directory_is_resolved_before_the_engine_enters_the_game() {
    let game = Game::build("save-relative", SCRIPT);
    *SYSTEM_DIR.lock().unwrap() =
        Some(CString::new(game.system.to_string_lossy().as_ref()).unwrap());
    // The frontend's working directory is what a relative answer means.
    std::env::set_current_dir(&game.root).unwrap();
    answer(std::path::Path::new("save-relative"));

    // SAFETY: the frontend's callbacks, installed before `retro_init`.
    unsafe {
        retro_set_environment(env);
        retro_set_video_refresh(video as VideoRefresh);
        retro_set_audio_sample(silence as AudioSample);
        retro_set_audio_sample_batch(audio_batch as AudioSampleBatch);
        retro_set_input_poll(poll as InputPoll);
        retro_set_input_state(input_state as InputState);
    }
    retro_init();
    let info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    let before = game.files();
    // SAFETY: a live `retro_game_info` whose path lives in `game`.
    assert!(
        unsafe { retro_load_game(&info) },
        "a relative save directory is resolved, not refused"
    );
    let mut runs = 0;
    while runs < 200 && !SHUTDOWN.load(Ordering::SeqCst) {
        retro_run();
        runs += 1;
    }
    assert!(SHUTDOWN.load(Ordering::SeqCst), "the game ran and quit");

    let resolved = game.root.join("save-relative");
    assert!(
        resolved.join("susanoo-libretro.json").is_file(),
        "the engine's settings landed where the frontend's working directory pointed"
    );
    assert_eq!(
        std::fs::read_to_string(resolved.join("marker.txt")).ok(),
        Some("ran".to_string()),
        "the game's System.data_directory is that same directory"
    );
    assert!(
        !game.game.join("save-relative").exists(),
        "nothing was resolved into the game's folder"
    );
    assert_eq!(
        game.files(),
        before,
        "nothing was written into the game's folder"
    );

    retro_unload_game();
    retro_deinit();
}
