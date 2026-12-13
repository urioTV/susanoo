//! The core's real callbacks and a real game: one `retro_run`, one frame.
//!
//! This is the native runtime's suite (the default build): the game runs in the
//! engine and its CRuby 3.1 on the core's own thread.
//!
//! This builds a tiny RGSS1 game (a `Game.ini`, a `Data/Scripts.rxdata` made
//! here, a short WAV to play) in a temporary folder, loads it through the same
//! exported entry points a frontend calls, and runs it:
//!
//! - every `retro_run` brings exactly one picture, XRGB8888, of the colour the
//!   game painted;
//! - the sound arrives as int16 stereo batches with the game's music in them;
//! - the pad becomes the PC key the game expects (A is Enter; the script waits
//!   for RGSS `Input::C`);
//! - the game's own save lands in the frontend's save directory and nothing is
//!   written into the game's folder;
//! - the game quits, the core says `SHUTDOWN`, and `retro_unload_game` joins the
//!   engine's thread before it returns;
//! - a second game in the same process is refused (CRuby runs once), save states
//!   and memory maps are absent.
//!
//! The engine draws with wgpu, so the test needs an offscreen GPU adapter (the
//! same rule as the engine's own `render_gpu_tests`): it is `#[ignore]`d and run
//! by hand with the host's Vulkan/GL loader:
//!
//! ```text
//! LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro --run-ignored all
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

mod fixture;

use fixture::{Game, status};

use susanoo_libretro::abi::{
    API_VERSION, AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState,
    SystemAvInfo, SystemInfo, VideoRefresh, environment, pixel_format,
};
use susanoo_libretro::{
    retro_api_version, retro_deinit, retro_get_memory_data, retro_get_memory_size,
    retro_get_region, retro_get_system_av_info, retro_get_system_info, retro_init, retro_load_game,
    retro_run, retro_serialize, retro_serialize_size, retro_set_audio_sample,
    retro_set_audio_sample_batch, retro_set_controller_port_device, retro_set_environment,
    retro_set_input_poll, retro_set_input_state, retro_set_video_refresh, retro_unload_game,
    retro_unserialize, susanoo_libretro_api_version, susanoo_libretro_set_data_dir,
    susanoo_libretro_state_load_limit, susanoo_libretro_wasm_available,
};

/* ---- what the frontend sees --------------------------------------------- */

static SYSTEM_DIR: OnceLock<CString> = OnceLock::new();
static SAVE_DIR: OnceLock<CString> = OnceLock::new();
static PIXEL_FORMAT: AtomicU32 = AtomicU32::new(u32::MAX);
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static GEOMETRY: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// The pad the frontend reports.
static PAD: AtomicU32 = AtomicU32::new(0);

/// The frames the video callback received (its size and the centre pixel).
static FRAMES: AtomicU64 = AtomicU64::new(0);
static LAST_FRAME: Mutex<Option<(u32, u32, Vec<u32>)>> = Mutex::new(None);
/// The frames of sound the audio callback received, and whether any was loud.
static AUDIO_FRAMES: AtomicU64 = AtomicU64::new(0);
static AUDIBLE: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: the command's contract is `const char **`.
            unsafe { *(data as *mut *const c_char) = SYSTEM_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: as above.
            unsafe { *(data as *mut *const c_char) = SAVE_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: the command's contract is `enum retro_pixel_format *`.
            let format = unsafe { *(data as *const u32) };
            PIXEL_FORMAT.store(format, Ordering::SeqCst);
            format == pixel_format::XRGB8888
        }
        environment::SET_GEOMETRY => {
            // SAFETY: the command's contract is `struct retro_game_geometry *`.
            let geometry = unsafe { *(data as *const GameGeometry) };
            *GEOMETRY.lock().unwrap() = Some((geometry.base_width, geometry.base_height));
            true
        }
        environment::SHUTDOWN => {
            SHUTDOWN.store(true, Ordering::SeqCst);
            true
        }
        // No log interface: `retro_log_printf_t` is a C variadic function, and
        // Rust cannot define one. The core falls back to stderr.
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    if data.is_null() || width == 0 || height == 0 {
        return;
    }
    // SAFETY: XRGB8888: `pitch` bytes a row, `width` pixels in each.
    let pixels = unsafe { std::slice::from_raw_parts(data as *const u8, pitch * height as usize) };
    let mut picture = Vec::with_capacity(width as usize * height as usize);
    for row in pixels.chunks_exact(pitch).take(height as usize) {
        for pixel in row[..width as usize * 4].as_chunks::<4>().0 {
            picture.push(u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]));
        }
    }
    FRAMES.fetch_add(1, Ordering::SeqCst);
    *LAST_FRAME.lock().unwrap() = Some((width, height, picture));
}

unsafe extern "C" fn audio(_left: i16, _right: i16) {
    // The batch callback is the one a frontend that has it uses.
    AUDIO_FRAMES.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn audio_batch(samples: *const i16, frames: usize) -> usize {
    if !samples.is_null() && frames > 0 {
        // SAFETY: `frames` interleaved stereo frames.
        let data = unsafe { std::slice::from_raw_parts(samples, frames * 2) };
        if data.iter().any(|sample| sample.unsigned_abs() > 200) {
            AUDIBLE.store(true, Ordering::SeqCst);
        }
    }
    AUDIO_FRAMES.fetch_add(frames as u64, Ordering::SeqCst);
    frames
}

unsafe extern "C" fn poll() {}

unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, id: u32) -> i16 {
    let mask = PAD.load(Ordering::SeqCst);
    if id == 256 {
        // RETRO_DEVICE_ID_JOYPAD_MASK
        mask as i16
    } else {
        ((mask >> id) & 1) as i16
    }
}

#[test]
#[ignore = "requires an offscreen GPU adapter (run it as `rs-test-gpu`, see the module docs)"]
fn a_game_runs_one_frame_per_run_and_stops_cleanly() {
    let game = Game::build("run", fixture::LIFECYCLE_SCRIPT);
    SYSTEM_DIR
        .set(CString::new(game.system.to_string_lossy().as_ref()).unwrap())
        .ok();
    SAVE_DIR
        .set(CString::new(game.save.to_string_lossy().as_ref()).unwrap())
        .ok();
    let before = game.files();

    // The frontend's setup, in the order a frontend does it.
    unsafe { retro_set_environment(env) };
    unsafe { retro_set_video_refresh(video as VideoRefresh) };
    unsafe { retro_set_audio_sample(audio as AudioSample) };
    unsafe { retro_set_audio_sample_batch(audio_batch as AudioSampleBatch) };
    unsafe { retro_set_input_poll(poll as InputPoll) };
    unsafe { retro_set_input_state(input_state as InputState) };
    retro_init();
    retro_set_controller_port_device(0, 1);

    assert_eq!(retro_api_version(), API_VERSION);
    assert_eq!(retro_get_region(), 0);
    assert_eq!(retro_serialize_size(), 0);
    assert_eq!(susanoo_libretro_state_load_limit(), 0, "no game: no states");
    assert!(!unsafe { retro_unserialize(std::ptr::null(), 0) });
    assert!(unsafe { retro_get_memory_data(0) }.is_null());
    assert_eq!(retro_get_memory_size(0), 0);

    let mut info = SystemInfo {
        library_name: std::ptr::null(),
        library_version: std::ptr::null(),
        valid_extensions: std::ptr::null(),
        need_fullpath: false,
        block_extract: true,
    };
    unsafe { retro_get_system_info(&mut info) };
    assert!(info.need_fullpath);
    assert!(!info.block_extract);

    // The engine's own files go under the directory the host names, never
    // under the game's folder (the libretro path has no Context to set HOME or
    // XDG_DATA_HOME with).
    let engine_data = game.root.join("engine-data");
    let engine_data_path = CString::new(engine_data.to_string_lossy().as_ref()).unwrap();
    assert_eq!(susanoo_libretro_api_version(), 2);
    unsafe { susanoo_libretro_set_data_dir(engine_data_path.as_ptr()) };

    let game_info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    assert!(
        unsafe { retro_load_game(&game_info) },
        "the game first: {}",
        status(&game)
    );
    assert_eq!(
        PIXEL_FORMAT.load(Ordering::SeqCst),
        pixel_format::XRGB8888,
        "software pictures"
    );
    assert!(
        !unsafe { retro_load_game(&game_info) },
        "the Ruby VM is single use: a second game is refused"
    );
    // The native runtime has no save states at all: the frontend must never
    // take one, and a state blob is never accepted.
    if !susanoo_libretro_wasm_available() {
        assert_eq!(retro_serialize_size(), 0, "no states natively");
        assert_eq!(susanoo_libretro_state_load_limit(), 0);
        let mut blob = vec![0u8; 64];
        assert!(!unsafe { retro_serialize(blob.as_mut_ptr().cast(), blob.len()) });
        assert!(!unsafe { retro_unserialize(blob.as_ptr().cast(), blob.len()) });
    }
    assert!(
        game.save.join("susanoo-libretro.json").is_file(),
        "the engine's host configuration lives in the frontend's save directory"
    );

    let mut av = SystemAvInfo::default();
    unsafe { retro_get_system_av_info(&mut av) };
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (640, 480),
        "an RPG Maker XP game's screen"
    );
    assert_eq!(av.timing.fps, 40.0, "RPG Maker XP runs at 40 fps");
    assert_eq!(av.timing.sample_rate, 48_000.0);

    // Play it: the pad presses Enter (RetroPad A) from the fourth frame, and
    // the script stops once it sees RGSS `Input::C`.
    let mut runs = 0;
    let mut costs: Vec<std::time::Duration> = Vec::new();
    while runs < 400 && !SHUTDOWN.load(Ordering::SeqCst) {
        if FRAMES.load(Ordering::SeqCst) >= 4 {
            PAD.store(1 << 8, Ordering::SeqCst);
        }
        let at = std::time::Instant::now();
        retro_run();
        costs.push(at.elapsed());
        runs += 1;
    }
    assert!(
        SHUTDOWN.load(Ordering::SeqCst),
        "the game quit and the core said SHUTDOWN ({runs} runs, {} frames): {}",
        FRAMES.load(Ordering::SeqCst),
        status(&game)
    );

    let frames = FRAMES.load(Ordering::SeqCst);
    assert!(frames >= 6, "one picture per run, {frames} pictures");
    // The measurement the desktop can make: what one frame costs here, from
    // `retro_run` (the engine's Ruby step, its wgpu frame, the readback) to the
    // next. The Android number is the owner's device run.
    let first = costs.first().copied().unwrap_or_default().as_secs_f64() * 1e3;
    let steady: Vec<f64> = costs
        .iter()
        .skip(1)
        .map(|cost| cost.as_secs_f64() * 1e3)
        .collect();
    let average = steady.iter().sum::<f64>() / steady.len().max(1) as f64;
    eprintln!(
        "libretro: {frames} pictures in {runs} runs: first {first:.1} ms          (device and shaders), then {average:.1} ms a frame on average ({}..{:.1} ms)",
        steady.iter().fold(f64::INFINITY, |a, b| a.min(*b)),
        steady.iter().fold(0.0f64, |a, b| a.max(*b)),
    );
    let last = LAST_FRAME.lock().unwrap().take().expect("a picture");
    assert_eq!((last.0, last.1), (640, 480));
    // The game painted the whole screen Color(0, 128, 255): XRGB8888 0x0080FF.
    let centre = last.2[320 * 640 + 320];
    assert_eq!(
        centre, 0x00_00_80_FF,
        "the picture is the game's, XRGB8888 (got {centre:#010x})"
    );
    // The tone played: the mix reached the frontend's audio callback.
    assert!(
        AUDIO_FRAMES.load(Ordering::SeqCst) >= frames * 1000,
        "the sound for every frame ({} frames of audio for {frames} pictures)",
        AUDIO_FRAMES.load(Ordering::SeqCst)
    );
    assert!(
        AUDIBLE.load(Ordering::SeqCst),
        "the game's music is in the mix"
    );

    // The game's own save went to the frontend's directory, and its script saw
    // the pad: the status file says so.
    let status = status(&game);
    assert!(
        status.contains("c=true"),
        "the pad reached the game: {status}"
    );
    assert!(
        !status.contains("frames=0 "),
        "the game ran its frames: {status}"
    );
    // The data directory is the directory games concatenate a bare name onto
    // (Infinite Fusion's `System.data_directory + 'keybindings.mkxp1'`): the
    // copy must have landed in the frontend's save directory, read back
    // byte for byte, and not beside it (`/savekeybindings.mkxp1`).
    assert!(
        status.contains("keys=present"),
        "System.data_directory + 'name' is a path inside the save directory: {status}"
    );
    assert_eq!(
        std::fs::read(game.save.join("keybindings.mkxp1")).ok(),
        Some(b"libretro-keybindings\n".to_vec()),
        "the game's copy is in the save directory"
    );
    assert_eq!(
        game.files(),
        before,
        "nothing was written into the game's folder"
    );
    // The bug this covers: without a data root the path cache appeared in
    // `<game>/susanoo/cache/paths`. With the host's directory it is there.
    let cache = engine_data.join("cache").join("paths");
    let cached: Vec<_> = std::fs::read_dir(&cache)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    assert!(
        cached
            .iter()
            .any(|path| path.extension().is_some_and(|ext| ext == "paths")),
        "the path cache is under the host's data directory: {cached:?}"
    );
    assert!(
        !game.game.join("susanoo").exists(),
        "no Susanoo data in the game's folder"
    );

    // The picture kept its size, so no geometry change was announced for it.
    assert!(
        GEOMETRY
            .lock()
            .unwrap()
            .is_none_or(|size| size == (640, 480)),
        "only a size change is announced"
    );

    // The game is over; unloading joins the engine's thread and is safe to
    // repeat.
    retro_unload_game();
    retro_unload_game();
    retro_deinit();
}
