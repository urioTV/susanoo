#![cfg(feature = "wasm-runtime")]
//! Real save states through the libretro ABI: the WASM core snapshots a
//! running game and a second guest continues it in this same process.
//!
//! Save states are the WASM runtime's only: the native runtime's CRuby heap is
//! not a memory image, and `retro_serialize_size` answers 0 there
//! (`tests/lifecycle.rs` checks that). So this suite exists only in a
//! `wasm-runtime` build, and it asks `susanoo_libretro_wasm_available` before
//! it runs.
//!
//! The game paints a colour that changes every frame and records the frames it
//! ran, so a restored game's next pictures can be compared with the pictures
//! the running game drew. It is driven through the exported `retro_*` entry
//! points, exactly as PokeDaisy drives the core.
//!
//! The core draws with wgpu, so the test needs an offscreen GPU adapter (the
//! same rule as the engine's own `render_gpu_tests`): it is `#[ignore]`d and run
//! by hand with the host's Vulkan/GL loader:
//!
//! ```text
//! SUSANOO_GUEST_AOT=... SUSANOO_GUEST_STDLIB=... \
//! LD_LIBRARY_PATH=/run/opengl-driver/lib \
//!   cargo nextest run -p susanoo-libretro --features wasm-runtime --run-ignored all
//! ```

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

mod fixture;

use fixture::Game;

use susanoo_libretro::abi::{
    AudioSample, AudioSampleBatch, GameInfo, InputPoll, InputState, VideoRefresh, environment,
    pixel_format,
};
use susanoo_libretro::{
    retro_deinit, retro_init, retro_load_game, retro_run, retro_serialize, retro_serialize_size,
    retro_set_audio_sample, retro_set_audio_sample_batch, retro_set_environment,
    retro_set_input_poll, retro_set_input_state, retro_set_video_refresh, retro_unload_game,
    retro_unserialize, susanoo_libretro_set_data_dir, susanoo_libretro_state_load_limit,
    susanoo_libretro_wasm_available,
};

/// The game: a colour that changes every frame, and a frame counter in the
/// save directory. It never stops by itself, so the test decides when.
const SCRIPT: &str = r#"
dir = System.data_directory
color = Color.new(0, 0, 0)
bitmap = Bitmap.new(64, 48)
sprite = Sprite.new
sprite.bitmap = bitmap
n = 0
loop do
  n += 1
  shade = (n * 8) % 256
  bitmap.fill_rect(0, 0, 64, 48, Color.new(shade, 255 - shade, 128))
  Graphics.update
  File.open(File.join(dir, "frames.txt"), "wb") { |f| f.write(n.to_s) }
end
"#;

static SAVE_DIR: OnceLock<CString> = OnceLock::new();
static SYSTEM_DIR: OnceLock<CString> = OnceLock::new();
static PIXEL_FORMAT: AtomicU32 = AtomicU32::new(u32::MAX);
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static LAST_PIXEL: Mutex<Option<u32>> = Mutex::new(None);

unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
    match cmd {
        environment::GET_SAVE_DIRECTORY => {
            // SAFETY: the command's contract is `const char **`.
            unsafe { *(data as *mut *const c_char) = SAVE_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::GET_SYSTEM_DIRECTORY => {
            // SAFETY: as above.
            unsafe { *(data as *mut *const c_char) = SYSTEM_DIR.get().unwrap().as_ptr() };
            true
        }
        environment::SET_PIXEL_FORMAT => {
            // SAFETY: the command's contract is `enum retro_pixel_format *`.
            let format = unsafe { *(data as *const u32) };
            PIXEL_FORMAT.store(format, Ordering::SeqCst);
            format == pixel_format::XRGB8888
        }
        environment::SHUTDOWN => {
            SHUTDOWN.store(true, Ordering::SeqCst);
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    if data.is_null() || width == 0 || height == 0 {
        return;
    }
    // The game's sprite is at the top left; its centre carries the colour it
    // painted this frame.
    if width < 33 || height < 25 {
        return;
    }
    // SAFETY: XRGB8888, `pitch` bytes a row, at least `width` pixels in each.
    let rows = unsafe { std::slice::from_raw_parts(data as *const u8, pitch * height as usize) };
    let row = &rows[pitch * 24..];
    let pixel = &row[32 * 4..][..4];
    *LAST_PIXEL.lock().unwrap() = Some(u32::from_le_bytes(pixel.try_into().unwrap()));
}

unsafe extern "C" fn silence(_left: i16, _right: i16) {}

unsafe extern "C" fn audio_batch(_samples: *const i16, frames: usize) -> usize {
    frames
}

unsafe extern "C" fn poll() {}

unsafe extern "C" fn input_state(_port: u32, _device: u32, _index: u32, _id: u32) -> i16 {
    0
}

fn pixel() -> u32 {
    LAST_PIXEL.lock().unwrap().expect("a picture")
}

fn frames(game: &Game) -> u64 {
    std::fs::read_to_string(game.save.join("frames.txt"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0)
}

fn boot(game: &Game) {
    SAVE_DIR
        .set(CString::new(game.save.to_string_lossy().as_ref()).unwrap())
        .ok();
    SYSTEM_DIR
        .set(CString::new(game.system.to_string_lossy().as_ref()).unwrap())
        .ok();
    // SAFETY: the frontend's callbacks, installed before `retro_init`.
    unsafe { retro_set_environment(env) };
    unsafe { retro_set_video_refresh(video as VideoRefresh) };
    unsafe { retro_set_audio_sample_batch(audio_batch as AudioSampleBatch) };
    unsafe { retro_set_input_poll(poll as InputPoll) };
    unsafe { retro_set_input_state(input_state as InputState) };
    unsafe { retro_set_audio_sample(silence as AudioSample) };
    retro_init();
    let data = CString::new(game.root.join("engine-data").to_string_lossy().as_ref()).unwrap();
    // SAFETY: a NUL-terminated absolute path, read only for the call.
    unsafe { susanoo_libretro_set_data_dir(data.as_ptr()) };
    let game_info = GameInfo {
        path: game.ini.as_ptr(),
        data: std::ptr::null(),
        meta: std::ptr::null(),
        size: 0,
    };
    // SAFETY: a live `retro_game_info` whose path lives in `game`.
    assert!(unsafe { retro_load_game(&game_info) }, "the game loads");
    assert_eq!(PIXEL_FORMAT.load(Ordering::SeqCst), pixel_format::XRGB8888);
}

fn run(frame_count: u32) {
    for _ in 0..frame_count {
        retro_run();
    }
}

fn save_state() -> Vec<u8> {
    let size = retro_serialize_size();
    assert!(size > 0, "a saveable frame reports its size");
    let mut buffer = vec![0u8; size];
    // SAFETY: the buffer is `size` writable bytes.
    assert!(unsafe { retro_serialize(buffer.as_mut_ptr().cast(), size) });
    buffer
}

#[test]
#[ignore = "needs the WASM artifacts and an offscreen GPU adapter (see the module docs)"]
fn a_restored_state_continues_the_same_pictures() {
    assert!(
        susanoo_libretro_wasm_available(),
        "the WASM artifacts are bundled"
    );
    let game = Game::build("state", SCRIPT);
    boot(&game);
    assert_eq!(
        susanoo_libretro_state_load_limit(),
        1024 * 1024 * 1024,
        "the host's ceiling for a state blob"
    );

    run(4);
    let saved = save_state();
    // The script writes its counter after `Graphics.update` returns, so the
    // file lags the frame boundary the state was taken at by one frame.
    let restored_from = frames(&game);
    assert_eq!(
        restored_from, 3,
        "the state was taken after four boundaries"
    );

    // The running game goes on; its next pictures are the control.
    let mut control = Vec::new();
    for _ in 0..5 {
        retro_run();
        control.push(pixel());
    }
    let control_frame = frames(&game);
    assert_eq!(control_frame, 8);

    // A second guest starts from the saved frame and draws the same five.
    assert!(
        // SAFETY: the blob is the core's own, live for the call.
        unsafe { retro_unserialize(saved.as_ptr().cast(), saved.len()) },
        "the state loads"
    );
    let mut restored = Vec::new();
    for _ in 0..5 {
        retro_run();
        restored.push(pixel());
    }
    assert_eq!(
        restored, control,
        "the same five pictures after the restore"
    );
    assert_eq!(frames(&game), control_frame);

    // A truncated or extended blob is refused and the running game stays live.
    assert!(!unsafe { retro_unserialize(saved.as_ptr().cast(), saved.len() - 1) });
    assert!(!unsafe {
        let mut longer = saved.clone();
        longer.push(0);
        retro_unserialize(longer.as_ptr().cast(), longer.len())
    });
    assert_eq!(
        frames(&game),
        control_frame,
        "a refused state changed nothing"
    );
    let before = pixel();
    retro_run();
    assert_ne!(pixel(), before, "the game still runs after a refused state");

    assert!(!SHUTDOWN.load(Ordering::SeqCst));
    retro_unload_game();
    retro_deinit();
}
