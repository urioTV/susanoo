//! The core's real callbacks and a real game: one `retro_run`, one frame.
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
//! LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-libretro --run-ignored
//! ```

use std::ffi::{CString, c_char, c_void};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use susanoo_libretro::abi::{
    API_VERSION, AudioSample, AudioSampleBatch, GameGeometry, GameInfo, InputPoll, InputState,
    SystemAvInfo, SystemInfo, VideoRefresh, environment, pixel_format,
};
use susanoo_libretro::{
    retro_api_version, retro_deinit, retro_get_memory_data, retro_get_memory_size,
    retro_get_region, retro_get_system_av_info, retro_get_system_info, retro_init,
    retro_load_game, retro_run, retro_serialize_size, retro_set_audio_sample,
    retro_set_audio_sample_batch, retro_set_controller_port_device, retro_set_environment,
    retro_set_input_poll, retro_set_input_state, retro_set_video_refresh, retro_unload_game,
    retro_unserialize,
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

/* ---- the test game ------------------------------------------------------- */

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
        .map_or(1, |index| index + 1);
    out.push(significant as u8);
    out.extend_from_slice(&bytes[..significant]);
}

/// `Data/Scripts.rxdata`: `Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])`,
/// byte for byte what RPG Maker writes (a Marshal 4.8 array of a fixnum, an
/// UTF-8 string and a binary string).
fn scripts_rxdata(code: &str) -> Vec<u8> {
    let mut deflated = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut deflated, flate2::Compression::default());
    encoder.write_all(code.as_bytes()).unwrap();
    encoder.finish().unwrap();

    let name = b"Main";
    let mut out = vec![
        0x04, 0x08, // Marshal 4.8
        0x5b, 0x06, // array of 1
        0x5b, 0x08, // array of 3
        0x69, 0x06, // 1, the section's id
        0x49, // a string with instance variables
        0x22, // a string
    ];
    marshal_length(&mut out, name.len());
    out.extend_from_slice(name);
    out.extend_from_slice(&[0x06, 0x3a, 0x06, 0x45, 0x54]); // 1 ivar, :E => true (UTF-8)
    out.push(0x22);
    marshal_length(&mut out, deflated.len());
    out.extend_from_slice(&deflated);
    out
}

/// A short stereo 16-bit WAV: a 440 Hz tone, so the mix has something to play.
fn tone_wav() -> Vec<u8> {
    let rate = 44_100u32;
    let frames = rate / 2;
    let mut pcm = Vec::with_capacity(frames as usize * 4);
    for frame in 0..frames {
        let value = (f64::sin(std::f64::consts::TAU * 440.0 * f64::from(frame) / f64::from(rate))
            * 12_000.0) as i16;
        pcm.extend_from_slice(&value.to_le_bytes());
        pcm.extend_from_slice(&value.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes()); // byte rate
    out.extend_from_slice(&4u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

/// The game's script: a blue screen, music, a save in `System.data_directory`
/// and a loop of frames that stops once the pad pressed Enter (`Input::C`).
const SCRIPT: &str = r#"
bitmap = Bitmap.new(640, 480)
bitmap.fill_rect(0, 0, 640, 480, Color.new(0, 128, 255))
sprite = Sprite.new
sprite.bitmap = bitmap
begin
  Audio.bgm_play("Audio/BGM/tone", 100, 100)
rescue Exception
end
dir = System.data_directory
status = lambda do |n, c|
  File.open(File.join(dir, "libretro-status.txt"), "wb") { |f| f.write("frames=#{n} c=#{c}") }
end
status.call(0, false)
n = 0
seen = false
while n < 120
  Graphics.update
  Input.update
  n += 1
  seen = true if Input.press?(Input::C)
  status.call(n, seen)
  break if n >= 6 && seen
end
Graphics.update
status.call(n, seen)
exit
"#;

struct Game {
    root: PathBuf,
    game: PathBuf,
    save: PathBuf,
    system: PathBuf,
    ini: CString,
}

impl Game {
    fn build(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "susanoo-libretro-lifecycle-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("game");
        let save = root.join("save");
        let system = root.join("system");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        std::fs::create_dir_all(game.join("Audio/BGM")).unwrap();
        std::fs::create_dir_all(&save).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(
            game.join("Game.ini"),
            b"[Game]\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\nTitle=Libretro Test\nRTP1=\n",
        )
        .unwrap();
        std::fs::write(game.join("Data/Scripts.rxdata"), scripts_rxdata(SCRIPT)).unwrap();
        std::fs::write(game.join("Audio/BGM/tone.wav"), tone_wav()).unwrap();
        let ini = CString::new(game.join("Game.ini").to_string_lossy().as_ref()).unwrap();
        Self {
            root,
            game,
            save,
            system,
            ini,
        }
    }

    /// Every file of the game's folder, so a write into it can be seen.
    fn files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![self.game.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path.strip_prefix(&self.game).unwrap().to_path_buf());
                }
            }
        }
        out.sort();
        out
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn status(game: &Game) -> String {
    std::fs::read_to_string(game.save.join("libretro-status.txt")).unwrap_or_default()
}

#[test]
#[ignore = "requires an offscreen GPU adapter (run it as `rs-test-gpu`, see the module docs)"]
fn a_game_runs_one_frame_per_run_and_stops_cleanly() {
    let game = Game::build("run");
    SYSTEM_DIR.set(CString::new(game.system.to_string_lossy().as_ref()).unwrap()).ok();
    SAVE_DIR.set(CString::new(game.save.to_string_lossy().as_ref()).unwrap()).ok();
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
    let mut slowest = std::time::Duration::ZERO;
    let started = std::time::Instant::now();
    while runs < 400 && !SHUTDOWN.load(Ordering::SeqCst) {
        if FRAMES.load(Ordering::SeqCst) >= 4 {
            PAD.store(1 << 8, Ordering::SeqCst);
        }
        let at = std::time::Instant::now();
        retro_run();
        slowest = slowest.max(at.elapsed());
        runs += 1;
    }
    let played = started.elapsed();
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
    eprintln!(
        "libretro: {frames} pictures in {runs} runs: {:.2} ms per frame on average, {:.2} ms the slowest",
        played.as_secs_f64() * 1e3 / runs.max(1) as f64,
        slowest.as_secs_f64() * 1e3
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
    assert!(status.contains("c=true"), "the pad reached the game: {status}");
    assert!(
        !status.contains("frames=0 "),
        "the game ran its frames: {status}"
    );
    assert_eq!(
        game.files(),
        before,
        "nothing was written into the game's folder"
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
