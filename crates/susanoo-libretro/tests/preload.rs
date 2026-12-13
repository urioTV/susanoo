//! The trusted, app-owned preload: named before `retro_load_game`, evaluated in
//! the game before its own scripts, and the companion channel it is for.
//!
//! The game's own script writes what it sees into the frontend's save
//! directory; the preload (a file the *application* ships, named through the
//! core's optional C entry point) sets a global. If the game sees it, the core
//! read the file, opted the VM into `susanoo-app`'s companion channel and ran
//! the script before the game's own.
//!
//! Like the lifecycle test it needs an offscreen GPU adapter (the engine's
//! renderer), so it is `#[ignore]`d and run with `--run-ignored all`:
//!
//! ```text
//! LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro --run-ignored
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use susanoo_libretro::abi::SystemAvInfo;
use susanoo_libretro::abi::{
    AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState, VideoRefresh,
    environment, pixel_format,
};
use susanoo_libretro::{
    retro_deinit, retro_get_system_av_info, retro_init, retro_load_game, retro_run,
    retro_set_audio_sample, retro_set_audio_sample_batch, retro_set_environment,
    retro_set_input_poll, retro_set_input_state, retro_set_video_refresh, retro_unload_game,
    susanoo_libretro_set_preload,
};

mod fixture;

static SYSTEM_DIR: OnceLock<CString> = OnceLock::new();
static SAVE_DIR: OnceLock<CString> = OnceLock::new();
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static FORMAT: AtomicU32 = AtomicU32::new(u32::MAX);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: `const char **`, per the command's contract.
            unsafe { *(data as *mut *const c_char) = SYSTEM_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: as above.
            unsafe { *(data as *mut *const c_char) = SAVE_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: `enum retro_pixel_format *`, per the command's contract.
            let format = unsafe { *(data as *const u32) };
            FORMAT.store(format, Ordering::SeqCst);
            format == pixel_format::XRGB8888
        }
        environment::SET_GEOMETRY => {
            // SAFETY: `struct retro_game_geometry *`, per the command's contract.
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

unsafe extern "C" fn video(_data: *const c_void, _w: u32, _h: u32, _pitch: usize) {}
unsafe extern "C" fn audio(_left: i16, _right: i16) {}
unsafe extern "C" fn audio_batch(_samples: *const i16, frames: usize) -> usize {
    frames
}
unsafe extern "C" fn poll() {}
unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

/// The game: report whether the preload ran before it, then quit.
const SCRIPT: &str = r#"
dir = System.data_directory
ran = defined?($libretro_preload) ? $libretro_preload : "missing"
File.open(File.join(dir, "libretro-status.txt"), "wb") { |f| f.write("preload=#{ran}") }
Graphics.update
exit
"#;

#[test]
#[ignore = "requires an offscreen GPU adapter (run it with --run-ignored all, see the module docs)"]
fn an_app_preload_named_by_the_host_runs_before_the_games_scripts() {
    let game = fixture::Game::build("preload", SCRIPT);
    SYSTEM_DIR
        .set(CString::new(game.system.to_string_lossy().as_ref()).unwrap())
        .ok();
    SAVE_DIR
        .set(CString::new(game.save.to_string_lossy().as_ref()).unwrap())
        .ok();
    let preload = game.root.join("app-preload.rb");
    std::fs::write(&preload, b"$libretro_preload = \"ran before the game\"\n").unwrap();

    // The host names its file before the game loads (the optional C entry
    // point; the environment variable `SUSANOO_LIBRETRO_PRELOAD` is the same
    // channel for a host that cannot resolve extra symbols).
    let path = CString::new(preload.to_string_lossy().as_ref()).unwrap();
    unsafe { susanoo_libretro_set_preload(path.as_ptr()) };

    // The companion channel is this library's too (`susanoo_companion_*` in
    // the C header); the preload is what installs it into the VM.
    assert_eq!(susanoo::companion::abi::susanoo_companion_protocol(), 1);

    // SAFETY: every callback is this test's, valid for the process.
    unsafe {
        retro_set_environment(env);
        retro_set_video_refresh(video as VideoRefresh);
        retro_set_audio_sample(audio as AudioSample);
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
    assert!(unsafe { retro_load_game(&info) }, "the game loads");
    assert_eq!(FORMAT.load(Ordering::SeqCst), pixel_format::XRGB8888);
    let mut av = SystemAvInfo::default();
    unsafe { retro_get_system_av_info(&mut av) };
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (640, 480)
    );

    let mut runs = 0;
    while runs < 200 && !SHUTDOWN.load(Ordering::SeqCst) {
        retro_run();
        runs += 1;
    }
    assert!(
        SHUTDOWN.load(Ordering::SeqCst),
        "the game quit ({runs} runs)"
    );

    let status = fixture::status(&game);
    assert_eq!(
        status, "preload=ran before the game",
        "the host's preload ran before the game's scripts"
    );
    // The game still wrote nothing into its own folder: the fixture's own four
    // files, no more (`Data/keybindings.mkxp1` is the file a game copies *out*
    // of its folder, the fixture's stand-in for Infinite Fusion's bindings).
    assert_eq!(game.files(), {
        let mut files = vec![
            std::path::PathBuf::from("Audio/BGM/tone.wav"),
            std::path::PathBuf::from("Data/Scripts.rxdata"),
            std::path::PathBuf::from("Data/keybindings.mkxp1"),
            std::path::PathBuf::from("Game.ini"),
        ];
        files.sort();
        files
    });

    retro_unload_game();
    retro_deinit();
}
