//! Susanoo as a libretro core: an RPG Maker XP / VX / VX Ace game behind a
//! frontend's `retro_*` calls.
//!
//! This crate is the whole host-facing core. It is a `cdylib`
//! (`libsusanoo_libretro.so`) that exports libretro API version 1's entry
//! points, and it embeds the same engine the Android application links
//! (`susanoo-app`: the Ruby VM, the RGSS classes, the renderer, the mixer).
//!
//! # What a frontend gives it
//!
//! `retro_game_info.path` is the game's `Game.ini` (or its folder); the folder
//! around it is the game. The frontend's save directory
//! (`RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY`) owns everything the game writes:
//! the engine's data directory and the game's own saves point there, never
//! into the game's folder. The system directory is read but nothing is
//! installed from it yet (see `preload` for the one trusted script a
//! frontend may name).
//!
//! The picture is software `XRGB8888`, one `retro_video_refresh_t` call per
//! `retro_run`, read back from the frame the engine composed (wgpu, Vulkan
//! first). The sound is int16 stereo, pulled from the engine's mixer once per
//! frame at 48 kHz. Hardware rendering is refused. The RetroPad becomes the PC
//! keyboard the games expect (`input.rs`).
//!
//! # One frame per `retro_run`
//!
//! The engine runs the game on its own thread, as it does on Android, and the
//! frame cycle (`susanoo-app`'s `frame_host`) hands every finished picture to
//! this crate's sink (`susanoo-app::frame_sink`) and then waits. `retro_run`
//! takes the picture the engine published, tells the sink to let the next frame
//! through, shows the picture and plays the sound for it. So the frontend owns
//! the pacing — the engine's own frame clock is switched off at load
//! (`graphics_host::set_frame_limit`) — and a slow frame is a slow `retro_run`,
//! exactly as a software core behaves.
//!
//! # One game per process
//!
//! CRuby (the engine's Ruby) runs once per process: `ruby_cleanup` is final, and
//! the engine's own tables are made once. `retro_load_game` therefore succeeds
//! once; a second game in the same process is refused, with the reason logged
//! (a frontend restarts its process for another game, as PokeDaisy does).
//! `retro_unload_game` asks the game to quit, releases the frame gate and waits
//! for the engine's thread to finish before it returns — the library must never
//! be unloaded under a running Rust or Ruby frame. If the thread does not stop
//! (a script that never reaches a frame and ignores the quit), the core says so
//! and leaves the thread alone rather than freeing anything under it.
//!
//! # The Ruby boundary
//!
//! Every entry point here is `extern "C"` and panic-safe (`catch_unwind`; a
//! panic is logged, never unwound into the frontend). Nothing here calls Ruby:
//! the game thread does, and a Ruby exception (`longjmp`) never crosses a frame
//! of this crate (`docs/rust-engine.md`, rules 1, 2 and 5).
//!
//! # Save states
//!
//! `retro_serialize` takes a state of the running game and `retro_unserialize`
//! puts one back: the game's Ruby-level state (its `$game_*` globals and the
//! known Essentials ones), taken and restored by the game's own thread at a
//! frame boundary (`susanoo-app`'s `quicksave`), wrapped in a versioned
//! container with the game's fingerprint (`state.rs`). `retro_serialize_size`
//! answers one size for the whole session. See `docs/libretro.md`.
//!
//! # Not supported, by design
//!
//! Cheats (a no-op), memory maps (none) and hardware rendering. The engine's own
//! saves are the game's normal saves, not states.

pub mod abi;
mod data_dir;
mod input;
mod preload;
mod state;

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use abi::{
    AudioSample, AudioSampleBatch, Environment, GameGeometry, GameInfo, InputPoll, InputState,
    LogCallback, LogPrintf, SystemAvInfo, SystemInfo, SystemTiming, VideoRefresh, log_level,
};

/* ---- the frontend's callbacks ------------------------------------------- */

static ENVIRONMENT: AtomicUsize = AtomicUsize::new(0);
static VIDEO: AtomicUsize = AtomicUsize::new(0);
static AUDIO_SAMPLE: AtomicUsize = AtomicUsize::new(0);
static AUDIO_BATCH: AtomicUsize = AtomicUsize::new(0);
static INPUT_POLL: AtomicUsize = AtomicUsize::new(0);
static INPUT_STATE: AtomicUsize = AtomicUsize::new(0);
static LOG: AtomicUsize = AtomicUsize::new(0);

/// A callback stored as a word, `0` for none.
macro_rules! callback {
    ($name:ident, $slot:ident, $type:ty) => {
        fn $name() -> Option<$type> {
            let value = $slot.load(Ordering::SeqCst);
            if value == 0 {
                None
            } else {
                // SAFETY: the slot is only written from a `$type` (`set_*`).
                Some(unsafe { std::mem::transmute::<usize, $type>(value) })
            }
        }
    };
}

callback!(environment, ENVIRONMENT, Environment);
callback!(video, VIDEO, VideoRefresh);
callback!(audio_sample, AUDIO_SAMPLE, AudioSample);
callback!(audio_batch, AUDIO_BATCH, AudioSampleBatch);
callback!(input_poll, INPUT_POLL, InputPoll);
callback!(input_state, INPUT_STATE, InputState);

fn log_fn() -> Option<LogPrintf> {
    let value = LOG.load(Ordering::SeqCst);
    if value == 0 {
        None
    } else {
        // SAFETY: the slot is only written from the frontend's `LogPrintf`.
        Some(unsafe { std::mem::transmute::<usize, LogPrintf>(value) })
    }
}

/// One log line: the frontend's log interface when it gave one, stderr
/// otherwise. A frontend may drop levels (PokeDaisy keeps warnings and errors).
fn log(level: u32, message: &str) {
    let Some(log) = log_fn() else {
        eprintln!("susanoo-libretro: {message}");
        return;
    };
    let text = message.replace('\0', " ");
    let Ok(text) = CString::new(text) else {
        return;
    };
    // SAFETY: the format string is a NUL-terminated "%s" and the argument a
    // NUL-terminated string, as the frontend's printf expects.
    unsafe { log(level, c"%s".as_ptr(), text.as_ptr()) };
}

/// Asks the frontend one environment command.
fn call_env(cmd: u32, data: *mut c_void) -> bool {
    let Some(env) = environment() else {
        return false;
    };
    // SAFETY: `data` follows the command's own contract (set by the caller).
    catch_unwind(AssertUnwindSafe(|| unsafe { env(cmd, data) })).unwrap_or(false)
}

/// The frontend's answer to a "directory" command, as a path.
fn env_directory(cmd: u32) -> Option<PathBuf> {
    let mut text: *const c_char = std::ptr::null();
    let ok = call_env(cmd, (&mut text as *mut *const c_char).cast());
    if !ok || text.is_null() {
        return None;
    }
    // SAFETY: a successful directory command points at a NUL-terminated string
    // the frontend keeps for the call.
    let path = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    (!path.is_empty()).then(|| PathBuf::from(path.as_ref()))
}

/* ---- one frame in flight ------------------------------------------------ */

/// A picture for the frontend: its size and XRGB8888 pixels (`0xXXRRGGBB`).
struct Frame {
    /// The engine thread fills this one.
    back: Vec<u8>,
    width: u32,
    height: u32,
    /// Frames published by the engine and taken by the frontend.
    published: u64,
    taken: u64,
    /// The game is over (or the core is closing): the gate stops waiting.
    ended: bool,
    /// The engine's thread returned (the Ruby VM was cleaned up).
    finished: bool,
    /// Why the engine stopped, when it failed.
    failure: Option<String>,
}

/// What the engine's frame thread and the frontend share.
struct Gate {
    frame: Mutex<Frame>,
    wake: Condvar,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Gate {
    fn new() -> Self {
        Self {
            frame: Mutex::new(Frame {
                back: Vec::new(),
                width: 0,
                height: 0,
                published: 0,
                taken: 0,
                ended: false,
                finished: false,
                failure: None,
            }),
            wake: Condvar::new(),
        }
    }

    /// The engine presented a picture: keep it, wake the frontend, and wait
    /// until the frontend has taken it (or the game is over). Called on the
    /// engine's render thread; this block *is* the frame pacing.
    fn publish(&self, width: u32, height: u32, rgba: &[u8]) {
        let pixels = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() < pixels * 4 {
            log(
                log_level::WARN,
                &format!(
                    "frame: a {width}x{height} picture of {} bytes is too small",
                    rgba.len()
                ),
            );
            return;
        }
        let mut frame = guard(&self.frame);
        if frame.ended {
            return;
        }
        frame.back.clear();
        frame.back.reserve(pixels * 4);
        // RGBA rows from the renderer into XRGB8888, the byte order of a
        // little-endian `uint32_t` (B, G, R, unused).
        for pixel in rgba[..pixels * 4].as_chunks::<4>().0 {
            frame
                .back
                .extend_from_slice(&[pixel[2], pixel[1], pixel[0], 0]);
        }
        frame.width = width;
        frame.height = height;
        frame.published += 1;
        self.wake.notify_all();
        while frame.taken < frame.published && !frame.ended {
            frame = self
                .wake
                .wait(frame)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }

    /// The frontend takes the next picture: `None` when the game ended without
    /// one. The previous front buffer is handed back for the engine to fill.
    fn take(&self, front: &mut Vec<u8>) -> Option<(u32, u32)> {
        let mut frame = guard(&self.frame);
        while frame.published == frame.taken && !frame.ended {
            frame = self
                .wake
                .wait(frame)
                .unwrap_or_else(|poison| poison.into_inner());
        }
        if frame.published == frame.taken {
            return None;
        }
        let (width, height) = (frame.width, frame.height);
        std::mem::swap(front, &mut frame.back);
        frame.taken = frame.published;
        self.wake.notify_all();
        Some((width, height))
    }

    /// The engine's thread returned. `failure` is the start-up's reason, when
    /// there was one.
    fn finish(&self, failure: Option<String>) {
        let mut frame = guard(&self.frame);
        frame.ended = true;
        frame.finished = true;
        frame.failure = failure;
        self.wake.notify_all();
    }

    /// Stops the gate (the core is closing) and releases a waiting engine.
    fn stop(&self) {
        let mut frame = guard(&self.frame);
        frame.ended = true;
        self.wake.notify_all();
    }

    /// Waits for the engine's thread to return; false on the timeout.
    fn wait_finished(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut frame = guard(&self.frame);
        while !frame.finished {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            frame = self
                .wake
                .wait_timeout(frame, deadline - now)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        true
    }

    fn finished(&self) -> bool {
        guard(&self.frame).finished
    }

    fn failure(&self) -> Option<String> {
        guard(&self.frame).failure.clone()
    }
}

/* ---- the core ------------------------------------------------------------ */

/// The rate the engine's mixer is built at and the frontend is told: what
/// Android's audio output likes, and cheap to resample anything to.
const SAMPLE_RATE: u32 = 48000;

/// How long `retro_load_game` waits for the engine's Graphics before it
/// answers: long enough for the fonts, the file list and the SoundFont of a
/// real game, short enough for a frontend that shows a start-up screen.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long `retro_unload_game` waits for the engine's thread to finish. The
/// engine's own quit handshake gives up (and ends the process) after ten
/// seconds, so this is only a backstop for a thread that is stuck in Ruby.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a save state waits for the game's next safe frame boundary. A game
/// stuck in Ruby (or one that never reaches `Graphics.update`, such as a script
/// in a blocking loop) is refused rather than hung on.
const STATE_TIMEOUT: Duration = Duration::from_secs(10);

/// The game's folder is the one around its `Game.ini`.
struct Core {
    gate: Arc<Gate>,
    /// The engine's thread, until it is joined.
    thread: Option<std::thread::JoinHandle<()>>,
    /// The engine stopped and this core may still own the sink.
    sink_installed: bool,
    /// The picture the frontend is showing (the engine's frame, taken).
    front: Vec<u8>,
    /// What `retro_get_system_av_info` answers, as the game started.
    base: (u32, u32),
    fps: f64,
    sample_rate: f64,
    /// Sound owed to the frontend: whole stereo frames, carried between calls
    /// so a frame rate that does not divide the sample rate does not drift.
    audio_owed: f64,
    mix: Vec<f32>,
    pcm: Vec<i16>,
    /// The RetroPad bits the last `retro_run` saw.
    pad: u32,
    /// The game's identity, for the save states (`state.rs`).
    fingerprint: state::Fingerprint,
    /// A frame a save state took out of the gate (the engine was waiting on
    /// it), which the next `retro_run` shows instead of taking a newer one.
    held: Option<(u32, u32)>,
    /// The thread that calls `retro_run`: a state is taken on it, never beside
    /// it.
    runner: Option<std::thread::ThreadId>,
    /// The frontend was told the game is over.
    shutdown_sent: bool,
    game: PathBuf,
}

/// The one core of this process: the Ruby VM is single use.
static CORE: Mutex<Option<Core>> = Mutex::new(None);

/// Whether the engine's Ruby VM has been started in this process. A second
/// game is refused, whatever became of the first.
static VM_USED: AtomicBool = AtomicBool::new(false);

fn core() -> MutexGuard<'static, Option<Core>> {
    guard(&CORE)
}

/// Runs one entry point with a panic turned into a log line: a panic must never
/// unwind into the frontend (or into Ruby, whose exception is a `longjmp`).
fn guarded<R>(fallback: R, name: &str, action: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(value) => value,
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            log(log_level::ERROR, &format!("{name} panicked: {message}"));
            fallback
        }
    }
}

impl Core {
    /// Whether this is the thread that runs the game from the frontend's side.
    /// The first call claims it; `retro_serialize` and `retro_unserialize` are
    /// refused anywhere else, because taking the frame the engine waits on from
    /// another thread would race `retro_run` for it.
    fn claims_runner(&mut self) -> bool {
        let current = std::thread::current().id();
        match self.runner {
            Some(runner) => runner == current,
            None => {
                self.runner = Some(current);
                true
            }
        }
    }

    /// Takes the frame the engine has published and is waiting on, so the game
    /// can reach its next frame boundary; the next `retro_run` shows it. Answers
    /// false when the game ended and has no frame to hand over.
    fn hold_frame(&mut self) -> bool {
        if self.held.is_some() {
            return true;
        }
        match self.gate.take(&mut self.front) {
            Some(size) => {
                self.held = Some(size);
                true
            }
            None => false,
        }
    }

    /// One frame of the pad: poll the frontend, read its buttons and hand the
    /// changed ones to the engine as the keys they are.
    fn read_pad(&mut self) {
        let (Some(poll), Some(state)) = (input_poll(), input_state()) else {
            return;
        };
        // SAFETY: the frontend's own callbacks; `poll` takes nothing and
        // `state` answers a joypad query with a `int16_t`.
        let mask = catch_unwind(AssertUnwindSafe(|| unsafe {
            poll();
            state(0, abi::DEVICE_JOYPAD, 0, abi::DEVICE_ID_JOYPAD_MASK) as u32 & 0xFFFF
        }))
        .unwrap_or(0);
        let (pressed, released) = input::changes(self.pad, mask);
        for scancode in pressed {
            susanoo::window::post_event(&susanoo::events::Event::Key {
                scancode,
                pressed: true,
                repeat: false,
            });
        }
        for scancode in released {
            susanoo::window::post_event(&susanoo::events::Event::Key {
                scancode,
                pressed: false,
                repeat: false,
            });
        }
        self.pad = mask;
    }

    /// The next picture, or `None` once the game ended without one.
    fn next_frame(&mut self) -> Option<(u32, u32)> {
        self.gate.take(&mut self.front)
    }

    fn send_video(&self, (width, height): (u32, u32)) {
        let Some(video) = video() else {
            return;
        };
        let pitch = width as usize * 4;
        // SAFETY: `front` holds exactly `width * height * 4` XRGB8888 bytes
        // (the gate converted the engine's picture); the frontend's callback
        // reads it for the call only.
        unsafe { video(self.front.as_ptr().cast(), width, height, pitch) };
    }

    /// The sound for one frame at the game's own frame rate.
    fn send_audio(&mut self) {
        let Some(batch) = audio_batch() else {
            let Some(one) = audio_sample() else {
                return;
            };
            self.send_audio_one(one);
            return;
        };
        let frame_rate = f64::from(susanoo::graphics_host::frame_rate().max(1));
        self.audio_owed += self.sample_rate / frame_rate;
        let frames = self.audio_owed.floor().min(self.sample_rate) as usize;
        if frames == 0 {
            return;
        }
        self.audio_owed -= frames as f64;
        self.mix.resize(frames * 2, 0.0);
        susanoo::audio::pull_stereo(&mut self.mix);
        self.pcm.clear();
        self.pcm.extend(
            self.mix
                .iter()
                .map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16),
        );
        // SAFETY: the frontend's own callback; `pcm` is `frames` interleaved
        // stereo frames and lives for the call.
        unsafe { batch(self.pcm.as_ptr(), frames) };
    }

    fn send_audio_one(&mut self, one: AudioSample) {
        let frame_rate = f64::from(susanoo::graphics_host::frame_rate().max(1));
        self.audio_owed += self.sample_rate / frame_rate;
        let frames = self.audio_owed.floor().min(self.sample_rate) as usize;
        if frames == 0 {
            return;
        }
        self.audio_owed -= frames as f64;
        self.mix.resize(frames * 2, 0.0);
        susanoo::audio::pull_stereo(&mut self.mix);
        for pair in self.mix.as_chunks::<2>().0 {
            let left = (pair[0].clamp(-1.0, 1.0) * 32767.0).round() as i16;
            let right = (pair[1].clamp(-1.0, 1.0) * 32767.0).round() as i16;
            // SAFETY: the frontend's own callback; two samples, no pointers.
            unsafe { one(left, right) };
        }
    }

    /// A picture size the frontend has not been told yet.
    fn send_geometry(&self, (width, height): (u32, u32)) {
        let geometry = GameGeometry {
            base_width: width,
            base_height: height,
            max_width: width,
            max_height: height,
            aspect_ratio: width as f32 / height.max(1) as f32,
        };
        call_env(
            abi::environment::SET_GEOMETRY,
            (&geometry as *const GameGeometry).cast_mut().cast(),
        );
    }

    fn send_shutdown(&mut self) {
        if self.shutdown_sent {
            return;
        }
        self.shutdown_sent = true;
        log(
            log_level::WARN,
            &format!("the game ended ({})", self.game.display()),
        );
        call_env(abi::environment::SHUTDOWN, std::ptr::null_mut());
    }

    /// Stops the game and waits for the engine's thread. Answers whether the
    /// thread finished (and so whether the core may be let go of).
    fn stop(&mut self) -> bool {
        self.gate.stop();
        // Nothing the pad held may stay held in the next process's game, and
        // the game is asked to end at its next frame boundary.
        susanoo::input::release_all();
        susanoo::window::post_event(&susanoo::events::Event::Quit);
        let Some(thread) = self.thread.take() else {
            return true;
        };
        if self.gate.wait_finished(STOP_TIMEOUT) {
            let _ = thread.join();
            true
        } else {
            log(
                log_level::ERROR,
                "the game's thread did not stop: it is left running, the process must end",
            );
            std::mem::forget(thread);
            false
        }
    }
}

/* ---- starting a game ------------------------------------------------------ */

/// The folder a game's path names: the path itself when it is a folder, the
/// one around `Game.ini` otherwise.
fn game_dir(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    let dir = std::path::absolute(&dir).ok()?;
    dir.is_dir().then_some(dir)
}

/// Writes the engine's host configuration into the frontend's save directory:
/// the data directory (where the game's own saves go) and the engine settings
/// a core needs. Answers its path.
fn host_config(save: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(save).map_err(|err| format!("{}: {err}", save.display()))?;
    let path = save.join("susanoo-libretro.json");
    let config = serde_json::json!({
        // System.data_directory and the lights-out data: the game's saves.
        "susanooDataPath": save.to_string_lossy(),
        "vsync": false,
        "syncToRefreshrate": false,
        "fixedAspectRatio": true,
        // F12 reset (retro_reset's path).
        "enableReset": true,
    });
    let text = serde_json::to_vec_pretty(&config).map_err(|err| err.to_string())?;
    std::fs::write(&path, text).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path)
}

/// Hands the app's preload to the engine, before the game starts.
fn opt_into_companion_channel(source: &str) {
    #[cfg(feature = "pokedaisy-companion")]
    {
        keep_companion_abi();
        susanoo::companion::enable_pokedaisy_preload(source.to_owned());
        log(
            log_level::WARN,
            "preload: the app's preload and the companion channel are installed for this game",
        );
    }
    #[cfg(not(feature = "pokedaisy-companion"))]
    {
        let _ = source;
        log(
            log_level::WARN,
            "preload: a preload is configured but this build has no companion channel (feature pokedaisy-companion)",
        );
    }
}

/// The companion channel's C ABI (`susanoo-app`'s `companion::abi`) belongs to
/// this library's exports: a frontend reads snapshots and submits picks from
/// the same `.so` it loads as the core. A reference from this crate makes the
/// linker keep the definitions even with LTO and `--gc-sections` — a `cdylib`
/// does not otherwise guarantee that a dependency's `#[no_mangle]` symbols
/// survive. Only referenced, never defined here: no duplicate exports.
#[cfg(feature = "pokedaisy-companion")]
fn keep_companion_abi() {
    // Function pointers, not a call: the three names must be resolved by the
    // linker (and so exported), and taking their addresses is enough.
    let _: [*const c_void; 3] = [
        susanoo::companion::abi::susanoo_companion_protocol as *const c_void,
        susanoo::companion::abi::susanoo_companion_read as *const c_void,
        susanoo::companion::abi::susanoo_companion_submit as *const c_void,
    ];
}

/// Whether the engine's own one-time setup is done (it is process-wide).
static ENGINE_READY: AtomicBool = AtomicBool::new(false);

fn prepare_engine() {
    if ENGINE_READY.swap(true, Ordering::SeqCst) {
        return;
    }
    susanoo::engine::install();
    susanoo::audio::enable_pull(SAMPLE_RATE);
    susanoo::audio::install(&susanoo_core::engine::LaunchSettings::default());
}

fn load(info: *const GameInfo) -> bool {
    if info.is_null() {
        log(log_level::ERROR, "retro_load_game: no game info");
        return false;
    }
    // SAFETY: a non-null `retro_game_info` is the frontend's, valid for the
    // call; its `path` is NUL-terminated (need_fullpath).
    let info = unsafe { &*info };
    if info.path.is_null() {
        log(log_level::ERROR, "retro_load_game: no game path");
        return false;
    }
    // SAFETY: checked non-null above.
    let path = unsafe { CStr::from_ptr(info.path) };
    let path = PathBuf::from(path.to_string_lossy().into_owned());
    let Some(game) = game_dir(&path) else {
        log(
            log_level::ERROR,
            &format!("retro_load_game: no game folder around {}", path.display()),
        );
        return false;
    };
    if !game.join("Game.ini").is_file() && !game.join("Game.exe").is_file() {
        log(
            log_level::WARN,
            &format!(
                "retro_load_game: {} has no Game.ini or Game.exe; the engine will use its defaults",
                game.display()
            ),
        );
    }
    if VM_USED.load(Ordering::SeqCst) {
        log(
            log_level::ERROR,
            "retro_load_game: a game already ran in this process (the Ruby VM is single use); \
             the frontend must start a new process",
        );
        return false;
    }

    // Software pictures only. A frontend that will not take XRGB8888 cannot be
    // given the picture, so the game is not started.
    let format = abi::pixel_format::XRGB8888;
    if !call_env(
        abi::environment::SET_PIXEL_FORMAT,
        (&format as *const u32).cast_mut().cast(),
    ) {
        log(
            log_level::ERROR,
            "retro_load_game: the frontend refused XRGB8888",
        );
        return false;
    }

    let save = env_directory(abi::environment::GET_SAVE_DIRECTORY);
    let Some(save) = save else {
        log(
            log_level::ERROR,
            "retro_load_game: the frontend named no save directory",
        );
        return false;
    };
    let system = env_directory(abi::environment::GET_SYSTEM_DIRECTORY);
    let Ok(host_conf) = host_config(&save) else {
        log(
            log_level::ERROR,
            &format!(
                "retro_load_game: cannot write the engine's configuration in {}",
                save.display()
            ),
        );
        return false;
    };

    // The engine's own files (the path cache, save identities, settings) go
    // under the directory the host named, never under the game's folder (the
    // libretro path has no Context to set HOME/XDG_DATA_HOME with).
    data_dir::apply();

    // The trusted, app-owned preload (the companion's channel user), named by
    // the host before this call. Read and handed over before any game script
    // runs; a bad file is a warning, not a failed load.
    if let Some(source) = preload::source() {
        opt_into_companion_channel(&source);
    }

    // The game's identity for its save states: hashed before the engine changes
    // the working directory (the fingerprint names the folder's own files).
    let fingerprint = state::fingerprint(&game);

    // A save state needs the game's own thread to serve it (`quicksave.rs`).
    susanoo::quicksave::enable();

    prepare_engine();
    susanoo::startup_progress::clear();

    let gate = Arc::new(Gate::new());
    let sink = Arc::clone(&gate);
    susanoo::frame_sink::set(Some(Box::new(move |width, height, rgba| {
        sink.publish(width, height, rgba);
    })));

    let arguments = vec![
        "susanoo".to_string(),
        format!("--mkxpz-game-folder={}", game.display()),
        format!("--mkxpz-config={}", host_conf.display()),
    ];
    let thread_gate = Arc::clone(&gate);
    let thread_game = game.clone();
    let thread = std::thread::Builder::new()
        .name("susanoo-libretro-engine".to_string())
        .spawn(move || {
            let status = susanoo::startup_host::run(&arguments);
            let failure = susanoo::startup_progress::take_failure();
            log(
                log_level::WARN,
                &format!(
                    "the engine stopped (status {status}) in {}",
                    thread_game.display()
                ),
            );
            thread_gate.finish(failure);
        })
        .map_err(|err| format!("the engine's thread: {err}"));
    let thread = match thread {
        Ok(thread) => thread,
        Err(reason) => {
            log(log_level::ERROR, &format!("retro_load_game: {reason}"));
            gate.stop();
            susanoo::frame_sink::set(None);
            data_dir::clear();
            return false;
        }
    };
    VM_USED.store(true, Ordering::SeqCst);

    // The engine starts the Graphics object before the game's own scripts run;
    // from there the frame rate and the screen size are the game's, and the
    // frontend's `retro_get_system_av_info` has an answer.
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if gate.finished() {
            let failure = gate
                .failure()
                .unwrap_or_else(|| "the game did not start".to_string());
            log(log_level::ERROR, &format!("retro_load_game: {failure}"));
            let _ = thread.join();
            susanoo::frame_sink::set(None);
            data_dir::clear();
            return false;
        }
        if matches!(
            susanoo::startup_progress::stage(),
            susanoo::startup_progress::Stage::Engine | susanoo::startup_progress::Stage::Running
        ) {
            break;
        }
        if Instant::now() >= deadline {
            log(
                log_level::WARN,
                "retro_load_game: the game is still starting; its first frame will take the time it takes",
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // The frontend paces the frames (`retro_run`), so the engine's own frame
    // clock must not sleep on top of it.
    susanoo::graphics_host::set_frame_limit(true);

    let fps = f64::from(susanoo::graphics_host::frame_rate().max(1));
    let [width, height] = susanoo::graphics_host::screen_size();
    let base = (width.max(1) as u32, height.max(1) as u32);

    log(
        log_level::WARN,
        &format!(
            "loaded {}: {}x{} at {fps} fps, {SAMPLE_RATE} Hz; saves in {}, system in {}",
            game.display(),
            base.0,
            base.1,
            save.display(),
            system
                .as_ref()
                .map_or_else(|| "(none)".to_string(), |path| path.display().to_string())
        ),
    );

    *core() = Some(Core {
        gate,
        thread: Some(thread),
        sink_installed: true,
        front: Vec::new(),
        base,
        fps,
        sample_rate: f64::from(SAMPLE_RATE),
        audio_owed: 0.0,
        mix: Vec::new(),
        pcm: Vec::new(),
        pad: 0,
        fingerprint,
        held: None,
        runner: None,
        shutdown_sent: false,
        game,
    });
    true
}

fn unload() {
    let Some(mut core) = core().take() else {
        return;
    };
    if core.stop() && core.sink_installed {
        susanoo::frame_sink::set(None);
    }
    // Nothing a state took may outlive the game it belonged to.
    susanoo::quicksave::clear();
    // One game per process, but a failed load must not leave its data root
    // behind for the next caller's diagnostics.
    data_dir::clear();
}

/* ---- libretro's entry points --------------------------------------------- */

/// `retro_api_version`: this core speaks libretro API version 1.
#[unsafe(no_mangle)]
pub extern "C" fn retro_api_version() -> u32 {
    abi::API_VERSION
}

/// `retro_get_system_info`.
///
/// # Safety
/// `info` is a writable `struct retro_system_info`, or null (then nothing is
/// written).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_info(info: *mut SystemInfo) {
    guarded((), "retro_get_system_info", || {
        if info.is_null() {
            return;
        }
        let version = version_text();
        // SAFETY: the frontend passes a writable struct for the call.
        unsafe {
            *info = SystemInfo {
                library_name: c"Susanoo".as_ptr(),
                library_version: version.as_ptr(),
                valid_extensions: c"ini|rxproj".as_ptr(),
                need_fullpath: true,
                block_extract: false,
            };
        }
    });
}

/// The core's version, as the frontend's `retro_system_info` wants it: a static
/// string that lives as long as the library.
fn version_text() -> &'static CStr {
    static VERSION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        let text = format!("{} (libretro)", susanoo::VERSION);
        CString::new(text).unwrap_or_default()
    })
}

/// `retro_init`: nothing to create before a game (the Ruby VM is the game's).
#[unsafe(no_mangle)]
pub extern "C" fn retro_init() {}

/// `retro_deinit`: ends a game the frontend did not unload, then forgets the
/// core. A second call does nothing.
#[unsafe(no_mangle)]
pub extern "C" fn retro_deinit() {
    guarded((), "retro_deinit", unload);
}

/// `retro_set_environment`.
///
/// # Safety
/// `env` is the frontend's environment callback, valid for the process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_environment(env: Environment) {
    guarded((), "retro_set_environment", || {
        ENVIRONMENT.store(env as usize, Ordering::SeqCst);
        let mut callback = LogCallback { log: None };
        let ok = call_env(
            abi::environment::GET_LOG_INTERFACE,
            (&mut callback as *mut LogCallback).cast(),
        );
        if ok && let Some(log) = callback.log {
            LOG.store(log as usize, Ordering::SeqCst);
        }
    });
}

/// `retro_set_video_refresh`.
///
/// # Safety
/// `refresh` is the frontend's video callback, valid until it is replaced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_video_refresh(refresh: VideoRefresh) {
    VIDEO.store(refresh as usize, Ordering::SeqCst);
}

/// `retro_set_audio_sample`.
///
/// # Safety
/// `sample` is the frontend's per-sample audio callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_audio_sample(sample: AudioSample) {
    AUDIO_SAMPLE.store(sample as usize, Ordering::SeqCst);
}

/// `retro_set_audio_sample_batch`.
///
/// # Safety
/// `batch` is the frontend's batched audio callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_audio_sample_batch(batch: AudioSampleBatch) {
    AUDIO_BATCH.store(batch as usize, Ordering::SeqCst);
}

/// `retro_set_input_poll`.
///
/// # Safety
/// `poll` is the frontend's input callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_input_poll(poll: InputPoll) {
    INPUT_POLL.store(poll as usize, Ordering::SeqCst);
}

/// `retro_set_input_state`.
///
/// # Safety
/// `state` is the frontend's input callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_set_input_state(state: InputState) {
    INPUT_STATE.store(state as usize, Ordering::SeqCst);
}

/// `retro_load_game`: starts the game at `info.path`'s folder.
///
/// # Safety
/// `info` is a readable `struct retro_game_info` (with a NUL-terminated
/// `path`), or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_load_game(info: *const GameInfo) -> bool {
    guarded(false, "retro_load_game", || load(info))
}

/// `retro_unload_game`: stops the game and waits for the engine's thread to
/// finish. Safe with no game.
#[unsafe(no_mangle)]
pub extern "C" fn retro_unload_game() {
    guarded((), "retro_unload_game", unload);
}

/// `retro_run`: one frame — the pad, then the picture and the sound for it.
#[unsafe(no_mangle)]
pub extern "C" fn retro_run() {
    guarded((), "retro_run", || {
        let mut slot = core();
        let Some(core) = slot.as_mut() else {
            return;
        };
        // The pad first: what it changed applies to the frame the engine is
        // about to compose.
        core.read_pad();
        // A save state took the frame the engine was waiting on (`hold_frame`):
        // the engine has already composed the next one, so this call shows the
        // one it took and the next call takes the newer frame.
        let Some(size) = core.held.take().or_else(|| core.next_frame()) else {
            core.send_shutdown();
            return;
        };
        // A picture that changed its size is announced before it is shown.
        if size != core.base {
            core.base = size;
            core.send_geometry(size);
        }
        core.send_video(size);
        core.send_audio();
    });
}

/// `retro_reset`: the game resets at its next frame boundary (F12's path).
#[unsafe(no_mangle)]
pub extern "C" fn retro_reset() {
    guarded((), "retro_reset", || {
        if core().is_some() {
            susanoo::event_loop::request_reset();
        }
    });
}

/// `retro_get_system_av_info`: the picture's size and aspect, the frame rate
/// and the sound's rate. The game's own, once a game is loaded.
///
/// # Safety
/// `info` is a writable `struct retro_system_av_info`, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_av_info(info: *mut SystemAvInfo) {
    guarded((), "retro_get_system_av_info", || {
        if info.is_null() {
            return;
        }
        let slot = core();
        let (width, height, fps, sample_rate) = match slot.as_ref() {
            Some(core) => (core.base.0, core.base.1, core.fps, core.sample_rate),
            // Before a game: the engine's defaults (640x480 at 40 fps, as an
            // RPG Maker XP game starts).
            None => (640, 480, 40.0, f64::from(SAMPLE_RATE)),
        };
        // SAFETY: the frontend passes a writable struct for the call.
        unsafe {
            *info = SystemAvInfo {
                geometry: GameGeometry {
                    base_width: width,
                    base_height: height,
                    max_width: width,
                    max_height: height,
                    aspect_ratio: width as f32 / height.max(1) as f32,
                },
                timing: SystemTiming { fps, sample_rate },
            };
        }
    });
}

/// `retro_get_region`: these games are not a video standard; NTSC is what a
/// frontend's 60 Hz default expects.
#[unsafe(no_mangle)]
pub extern "C" fn retro_get_region() -> u32 {
    abi::region::NTSC
}

/// `retro_set_controller_port_device`: one joypad, nothing to configure.
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_controller_port_device(_port: u32, _device: u32) {}

/// `retro_serialize_size`: the buffer a state is written into, one size for the
/// whole session ([`state::CAPACITY`], 16 MiB), or 0 with no game. A smaller
/// state is written into it and the rest is zeroed; a state larger than
/// [`state::PAYLOAD_MAX`] is refused, never truncated.
#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    guarded(0, "retro_serialize_size", || {
        if core().is_some() && susanoo::quicksave::enabled() {
            state::CAPACITY
        } else {
            0
        }
    })
}

/// `retro_serialize`: takes a state of the running game into `data`.
///
/// It is taken between two frames, on the thread that calls `retro_run`: the
/// frame the engine is waiting on is shown by the next `retro_run`, and the
/// game's own thread serves the request at its next frame boundary (the game's
/// Ruby state, [`state`]). Answers false — with the reason logged — when the
/// game is not on the field (a battle, a message, a menu, an event, a
/// transition), when it has no RGSS state to save, when the capture fails, when
/// the state is larger than the buffer, or when the game does not reach a frame
/// in [`STATE_TIMEOUT`]. A false is final: nothing was written to the game.
///
/// # Safety
/// `data` is the frontend's buffer of `size` writable bytes (the size
/// `retro_serialize_size` answered), or null (refused).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    guarded(false, "retro_serialize", || {
        let mut slot = core();
        let Some(core) = slot.as_mut() else {
            log(log_level::WARN, "retro_serialize: no game is loaded");
            return false;
        };
        if !core.claims_runner() {
            log(
                log_level::ERROR,
                "retro_serialize: called from another thread than retro_run; save states are taken on the thread that runs the game",
            );
            return false;
        }
        if data.is_null() || size < state::HEADER {
            log(
                log_level::ERROR,
                &format!("retro_serialize: the frontend gave no buffer ({size} bytes)"),
            );
            return false;
        }
        if !core.hold_frame() {
            log(
                log_level::WARN,
                "retro_serialize: the game has ended and has no frame to hand over",
            );
            return false;
        }
        let captured = match susanoo::quicksave::capture(STATE_TIMEOUT) {
            Ok(captured) => captured,
            Err(failure) => {
                log(
                    log_level::WARN,
                    &format!(
                        "retro_serialize refused ({}): {}",
                        failure.code, failure.message
                    ),
                );
                return false;
            }
        };
        // SAFETY: `data` is the frontend's buffer of `size` writable bytes (the
        // caller's guarantee) and the header write below stays inside it.
        let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>(), size) };
        match state::write(out, &captured.payload, &core.fingerprint) {
            Ok(written) => {
                log(
                    log_level::WARN,
                    &format!(
                        "retro_serialize: a state of {written} bytes was taken{}",
                        if captured.skipped.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " (left out: {})",
                                captured
                                    .skipped
                                    .iter()
                                    .map(String::as_str)
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            )
                        }
                    ),
                );
                true
            }
            Err(error) => {
                log(
                    log_level::WARN,
                    &format!("retro_serialize refused: {error}"),
                );
                false
            }
        }
    })
}

/// `retro_unserialize`: puts a state back into the running game.
///
/// The container is checked first (its magic, format, the game's fingerprint,
/// its length); then the state is handed to the game's own thread, which applies
/// it at its next safe frame boundary and rebuilds the scene. Answers false with
/// the reason logged when the state is not this game's, when the game is not on
/// the field, or when it does not reach a frame in [`STATE_TIMEOUT`]. A refused
/// state changes nothing.
///
/// # Safety
/// `data` is the frontend's buffer of `size` readable bytes, or null (refused).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    guarded(false, "retro_unserialize", || {
        let mut slot = core();
        let Some(core) = slot.as_mut() else {
            log(log_level::WARN, "retro_unserialize: no game is loaded");
            return false;
        };
        if data.is_null() || size == 0 {
            log(
                log_level::ERROR,
                "retro_unserialize: the frontend passed no state",
            );
            return false;
        }
        if !core.claims_runner() {
            log(
                log_level::ERROR,
                "retro_unserialize: called from another thread than retro_run; save states are loaded on the thread that runs the game",
            );
            return false;
        }
        // SAFETY: `data` is the frontend's buffer of `size` readable bytes (the
        // caller's guarantee); the state's payload is copied out of it.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
        let payload = match state::read(bytes, &core.fingerprint) {
            Ok(payload) => payload.to_vec(),
            Err(error) => {
                log(
                    log_level::WARN,
                    &format!("retro_unserialize refused: {error}"),
                );
                return false;
            }
        };
        if !core.hold_frame() {
            log(
                log_level::WARN,
                "retro_unserialize: the game has ended and has no frame to hand over",
            );
            return false;
        }
        match susanoo::quicksave::restore(&payload, STATE_TIMEOUT) {
            Ok(()) => {
                log(
                    log_level::WARN,
                    &format!(
                        "retro_unserialize: a state of {} bytes was loaded",
                        payload.len()
                    ),
                );
                true
            }
            Err(failure) => {
                log(
                    log_level::WARN,
                    &format!(
                        "retro_unserialize refused ({}): {}",
                        failure.code, failure.message
                    ),
                );
                false
            }
        }
    })
}

/// `retro_cheat_set`: no cheats. A later companion may use this as the game's
/// own command channel; until then nothing runs and nothing is remembered.
///
/// # Safety
/// `_code` is the frontend's string, or null; it is not read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_cheat_set(_index: u32, _enabled: bool, _code: *const c_char) {}

/// `retro_cheat_reset`: nothing to forget.
#[unsafe(no_mangle)]
pub extern "C" fn retro_cheat_reset() {}

/// `retro_get_memory_data`: no memory map is published (the Ruby heap is not
/// one). A later companion reads its snapshot through the channel's own ABI.
///
/// # Safety
/// Nothing is read or written; the answer is always null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_memory_data(_id: u32) -> *mut c_void {
    std::ptr::null_mut()
}

/// `retro_get_memory_size`: no memory map, so no size.
#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_size(_id: u32) -> usize {
    0
}

/// Optional, not libretro: the path of a trusted, app-owned Ruby preload to
/// evaluate in the game before its scripts (the companion's channel user). An
/// embedding host resolves it with `dlsym` and calls it before
/// `retro_load_game`; the `SUSANOO_LIBRETRO_PRELOAD` environment variable names
/// the same file for a host that cannot.
///
/// # Safety
/// `path` is a NUL-terminated string, or null (which clears the choice). Only
/// the path is copied; the file is read at `retro_load_game`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_libretro_set_preload(path: *const c_char) {
    guarded((), "susanoo_libretro_set_preload", || {
        if path.is_null() {
            preload::set(None);
            return;
        }
        // SAFETY: the caller passes a NUL-terminated string.
        let text = unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned();
        preload::set(Some(PathBuf::from(text)));
    });
}

/// Optional, not libretro: the directory the engine keeps its own files in (the
/// path cache, save identities, the settings file), named by the host before
/// `retro_load_game`. It must be absolute; null or an empty path clears the
/// choice, and the engine keeps its environment's root (the desktop default).
/// A game's own saves are separate, in the frontend's save directory. The
/// `SUSANOO_LIBRETRO_DATA_DIR` environment variable names the same directory
/// for a host that cannot resolve extra symbols; the C entry point wins.
///
/// # Safety
/// `path` is a NUL-terminated string, or null (which clears the choice). Only
/// the path is copied; the directory is made at `retro_load_game`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn susanoo_libretro_set_data_dir(path: *const c_char) {
    guarded((), "susanoo_libretro_set_data_dir", || {
        if path.is_null() {
            data_dir::set(None);
            return;
        }
        // SAFETY: the caller passes a NUL-terminated string.
        let text = unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned();
        data_dir::set(Some(PathBuf::from(text)));
    });
}

/// The core's own API version, for a host that wants to check the extension
/// without guessing. 2: the preload setter and the data directory setter
/// (`1` was the preload setter alone).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_api_version() -> u32 {
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_folder_is_found_around_its_ini() {
        let dir =
            std::env::temp_dir().join(format!("susanoo-libretro-game-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Pokemon Test/Data")).unwrap();
        std::fs::write(dir.join("Pokemon Test/Game.ini"), b"[Game]\n").unwrap();

        let ini = dir.join("Pokemon Test/Game.ini");
        assert_eq!(game_dir(&ini), Some(dir.join("Pokemon Test")));
        assert_eq!(
            game_dir(&dir.join("Pokemon Test")),
            Some(dir.join("Pokemon Test")),
            "a folder is a game"
        );
        assert_eq!(game_dir(&dir.join("missing/Game.ini")), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_engine_configuration_is_written_where_the_host_saves() {
        let save =
            std::env::temp_dir().join(format!("susanoo-libretro-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&save);
        let path = host_config(&save).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            json["susanooDataPath"].as_str(),
            Some(save.to_string_lossy().as_ref())
        );
        assert_eq!(json["enableReset"], serde_json::Value::Bool(true));
        std::fs::remove_dir_all(&save).ok();
    }

    /// The picture conversion is the pixel format's contract: a frontend reads
    /// `0x00RRGGBB` from the bytes.
    #[test]
    fn a_frame_is_xrgb8888() {
        let gate = Gate::new();
        let rgba = [10u8, 20, 30, 255, 200, 100, 50, 0];
        // Publish blocks until the frame is taken, so take it on this thread
        // first: a second thread would deadlock the one-thread test.
        let mut front = Vec::new();
        let (taken, published) = std::thread::scope(|scope| {
            let publisher = scope.spawn(|| gate.publish(2, 1, &rgba));
            let size = gate.take(&mut front);
            let _ = publisher.join();
            (size, front)
        });
        assert_eq!(taken, Some((2, 1)));
        let words: Vec<u32> = published
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
            .collect();
        assert_eq!(
            words,
            vec![0x000A_141E, 0x00C8_6432],
            "0x00RRGGBB from RGBA rows"
        );
    }

    /// A gate that ends without a frame answers `None` (the game quit before
    /// drawing), and a stopped gate releases a publisher.
    #[test]
    fn the_gate_ends_without_a_frame() {
        let gate = Gate::new();
        gate.finish(Some("no script".to_string()));
        let mut front = Vec::new();
        assert_eq!(gate.take(&mut front), None);
        assert!(gate.finished());
        assert_eq!(gate.failure().as_deref(), Some("no script"));
        // A publish after the end returns at once.
        gate.publish(1, 1, &[1, 2, 3, 4]);
    }

    #[test]
    fn the_system_info_is_libretros() {
        let mut info = SystemInfo {
            library_name: std::ptr::null(),
            library_version: std::ptr::null(),
            valid_extensions: std::ptr::null(),
            need_fullpath: false,
            block_extract: true,
        };
        // SAFETY: the struct is this process's and writable.
        unsafe { retro_get_system_info(&mut info) };
        assert!(info.need_fullpath, "a game is loaded from its folder");
        assert!(!info.block_extract);
        // SAFETY: the strings are the core's own statics.
        unsafe {
            assert_eq!(
                CStr::from_ptr(info.library_name).to_str().unwrap(),
                "Susanoo"
            );
            assert!(
                CStr::from_ptr(info.library_version)
                    .to_str()
                    .unwrap()
                    .contains(susanoo::VERSION)
            );
            assert!(
                CStr::from_ptr(info.valid_extensions)
                    .to_str()
                    .unwrap()
                    .contains("ini")
            );
        }
    }
}
