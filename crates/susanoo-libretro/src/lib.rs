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
//! # Not supported, by design
//!
//! Save states are the WASM build's only (`retro_serialize_size` is 0 in the
//! native one), cheats are a no-op, memory maps are absent and there is no
//! hardware rendering. The engine's own saves are the game's normal saves, not
//! states.

pub mod abi;
mod data_dir;
mod input;
mod preload;
#[cfg(feature = "wasm-runtime")]
mod state;
#[cfg(feature = "wasm-runtime")]
mod wasm_runtime;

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

/// The game's folder is the one around its `Game.ini`.
struct Core {
    #[cfg(feature = "wasm-runtime")]
    guest: Option<Box<wasm_runtime::Guest>>,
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
        for (scancode, pressed) in pressed
            .into_iter()
            .map(|k| (k, true))
            .chain(released.into_iter().map(|k| (k, false)))
        {
            #[cfg(feature = "wasm-runtime")]
            if let Some(guest) = &mut self.guest {
                if let Err(error) = guest.game.key(scancode, pressed) {
                    log(log_level::ERROR, &format!("WASM input: {error:#}"));
                }
                continue;
            }
            susanoo::window::post_event(&susanoo::events::Event::Key {
                scancode,
                pressed,
                repeat: false,
            });
        }
        self.pad = mask;
    }

    /// The next picture, or `None` once the game ended without one.
    fn next_frame(&mut self) -> Option<(u32, u32)> {
        #[cfg(feature = "wasm-runtime")]
        if let Some(guest) = &mut self.guest {
            if self.shutdown_sent {
                return None;
            }
            guest.snapshot = None;
            match guest.game.step() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    log(log_level::ERROR, &format!("WASM step: {error:#}"));
                    return None;
                }
            }
            // A frame the renderer could not read back (no target yet) is not
            // the end of the game: the frontend keeps the last picture.
            let Some(size) = susanoo::render::capture_screen_rgba(&mut guest.rgba) else {
                return Some(self.base);
            };
            self.front.clear();
            self.front.reserve(guest.rgba.len());
            for [r, g, b, _] in guest.rgba.as_chunks::<4>().0 {
                self.front.extend_from_slice(&[*b, *g, *r, 0]);
            }
            return Some(size);
        }
        self.gate.take(&mut self.front)
    }

    #[cfg(feature = "wasm-runtime")]
    fn snapshot(&mut self) -> Option<&[u8]> {
        let guest = self.guest.as_mut()?;
        if self.shutdown_sent {
            return None;
        }
        if guest.snapshot.is_none() {
            let identity = guest.identity;
            guest.snapshot =
                match state::save(&mut guest.game, &identity, self.audio_owed, self.pad) {
                    Ok(snapshot) => Some(snapshot),
                    Err(error) => {
                        log(log_level::WARN, &format!("WASM save state: {error:#}"));
                        None
                    }
                };
        }
        guest.snapshot.as_deref()
    }

    fn frame_rate(&mut self) -> f64 {
        #[cfg(feature = "wasm-runtime")]
        if let Some(guest) = &mut self.guest {
            return f64::from(guest.game.frame_rate().unwrap_or(self.fps as i32).max(1));
        }
        f64::from(susanoo::graphics_host::frame_rate().max(1))
    }

    fn mix_audio(&mut self) {
        #[cfg(feature = "wasm-runtime")]
        if let Some(guest) = &mut self.guest {
            for chunk in self.mix.chunks_mut(8192 * 2) {
                if let Err(error) = guest.game.mix(chunk) {
                    log(log_level::ERROR, &format!("WASM audio: {error:#}"));
                    chunk.fill(0.0);
                }
            }
            return;
        }
        susanoo::audio::pull_stereo(&mut self.mix);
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
        let frame_rate = self.frame_rate();
        self.audio_owed += self.sample_rate / frame_rate;
        let frames = self.audio_owed.floor().min(self.sample_rate) as usize;
        if frames == 0 {
            return;
        }
        self.audio_owed -= frames as f64;
        self.mix.resize(frames * 2, 0.0);
        self.mix_audio();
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
        let frame_rate = self.frame_rate();
        self.audio_owed += self.sample_rate / frame_rate;
        let frames = self.audio_owed.floor().min(self.sample_rate) as usize;
        if frames == 0 {
            return;
        }
        self.audio_owed -= frames as f64;
        self.mix.resize(frames * 2, 0.0);
        self.mix_audio();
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
        #[cfg(feature = "wasm-runtime")]
        if self.guest.take().is_some() {
            susanoo::companion::clear();
            return true;
        }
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
fn host_config(save: &Path, guest: bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(save).map_err(|err| format!("{}: {err}", save.display()))?;
    let path = save.join("susanoo-libretro.json");
    let config = serde_json::json!({
        // System.data_directory and the lights-out data: the game's saves.
        "susanooDataPath": if guest { "/save".into() } else { save.to_string_lossy() },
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
/// this library's exports: a frontend reads snapshots, submits picks and asks the
/// game to save itself from the same `.so` it loads as the core. A reference from
/// this crate makes the linker keep the definitions even with LTO and
/// `--gc-sections` — a `cdylib` does not otherwise guarantee that a dependency's
/// `#[no_mangle]` symbols survive. Only referenced, never defined here: no
/// duplicate exports.
#[cfg(feature = "pokedaisy-companion")]
fn keep_companion_abi() {
    // Function pointers, not a call: the five names must be resolved by the
    // linker (and so exported), and taking their addresses is enough.
    let _: [*const c_void; 5] = [
        susanoo::companion::abi::susanoo_companion_protocol as *const c_void,
        susanoo::companion::abi::susanoo_companion_read as *const c_void,
        susanoo::companion::abi::susanoo_companion_submit as *const c_void,
        susanoo::companion::abi::susanoo_companion_request as *const c_void,
        susanoo::companion::abi::susanoo_companion_request_result as *const c_void,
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
    #[cfg(feature = "wasm-runtime")]
    let use_guest = wasm_runtime::available();
    #[cfg(not(feature = "wasm-runtime"))]
    let use_guest = false;
    // Validate the writable capability before writing even the configuration.
    if use_guest
        && !matches!((game.canonicalize(), save.canonicalize()),
        (Ok(game), Ok(save)) if !save.starts_with(&game) && !game.starts_with(&save))
    {
        log(
            log_level::ERROR,
            "retro_load_game: WASM needs an existing save directory separate from the game",
        );
        return false;
    }
    let Ok(host_conf) = host_config(&save, use_guest) else {
        log(
            log_level::ERROR,
            &format!(
                "retro_load_game: cannot write the engine's configuration in {}",
                save.display()
            ),
        );
        return false;
    };

    #[cfg(feature = "wasm-runtime")]
    if use_guest {
        return load_guest(game, &save);
    }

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
        #[cfg(feature = "wasm-runtime")]
        guest: None,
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
        shutdown_sent: false,
        game,
    });
    true
}

#[cfg(feature = "wasm-runtime")]
fn load_guest(path: PathBuf, save: &Path) -> bool {
    fn boot(path: &Path, save: &Path) -> wasmtime::Result<(wasm_runtime::Guest, (u32, u32), f64)> {
        let data = data_dir::configured().unwrap_or_else(|| save.join(".susanoo"));
        let game = path.canonicalize()?;
        let ancestor = data.ancestors().find_map(|p| p.canonicalize().ok());
        if ancestor.is_none_or(|ancestor| ancestor.starts_with(&game)) {
            return Err(wasmtime::Error::msg(
                "WASM data directory must be outside the game",
            ));
        }
        std::fs::create_dir_all(&data)?;
        let preload = if cfg!(feature = "pokedaisy-companion") {
            preload::source()
        } else {
            None
        };
        let mut guest = wasm_runtime::Guest::boot(path, save, &data, preload.as_deref())?;
        let base = guest.game.size()?;
        let fps = f64::from(guest.game.frame_rate()?.max(1));
        Ok((guest, base, fps))
    }

    susanoo::companion::clear();
    susanoo::frame_sink::set(Some(Box::new(|_, _, _| {})));
    let (guest, base, fps) = match boot(&path, save) {
        Ok(guest) => guest,
        Err(error) => {
            log(
                log_level::ERROR,
                &format!("retro_load_game: WASM boot: {error:#}"),
            );
            susanoo::frame_sink::set(None);
            return false;
        }
    };
    VM_USED.store(true, Ordering::SeqCst);
    log(
        log_level::WARN,
        &format!(
            "loaded {} via WASM: {}x{} at {fps} fps",
            path.display(),
            base.0,
            base.1
        ),
    );
    *core() = Some(Core {
        guest: Some(Box::new(guest)),
        gate: Arc::new(Gate::new()),
        thread: None,
        sink_installed: true,
        front: Vec::new(),
        base,
        fps,
        sample_rate: f64::from(SAMPLE_RATE),
        audio_owed: 0.0,
        mix: Vec::new(),
        pcm: Vec::new(),
        pad: 0,
        shutdown_sent: false,
        game: path,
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
        let Some(size) = core.next_frame() else {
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
        #[cfg(feature = "wasm-runtime")]
        if let Some(guest) = core().as_mut().and_then(|state| state.guest.as_mut()) {
            guest.snapshot = None;
            if let Err(error) = guest.game.reset() {
                log(log_level::ERROR, &format!("WASM reset: {error:#}"));
            }
            return;
        }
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

/// Exact size of an available WASM snapshot, zero in the native build or
/// when the guest is not at a saveable frame boundary. Cached until the guest
/// steps again.
#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    #[cfg(feature = "wasm-runtime")]
    return guarded(0, "retro_serialize_size", || {
        core()
            .as_mut()
            .and_then(Core::snapshot)
            .map_or(0, <[u8]>::len)
    });
    #[cfg(not(feature = "wasm-runtime"))]
    0
}

/// Optional extension, not libretro: whether this core has a WASM runtime
/// (the save-state tests ask before they run, instead of failing obscurely).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_wasm_available() -> bool {
    #[cfg(feature = "wasm-runtime")]
    return wasm_runtime::available();
    #[cfg(not(feature = "wasm-runtime"))]
    false
}

/// Optional extension, not libretro: the largest blob `retro_unserialize`
/// accepts, independent of the current frame's compressed size. Zero in the
/// native build, which has no states.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_state_load_limit() -> usize {
    #[cfg(feature = "wasm-runtime")]
    if core().as_ref().is_some_and(|core| core.guest.is_some()) {
        return state::MAX_BYTES;
    }
    0
}

/// Writes the exact frame snapshot.
///
/// # Safety
/// `data` is null, or a writable frontend buffer of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    #[cfg(feature = "wasm-runtime")]
    return guarded(false, "retro_serialize", || {
        let mut slot = core();
        let Some(snapshot) = slot.as_mut().and_then(Core::snapshot) else {
            return false;
        };
        if data.is_null() || size != snapshot.len() {
            return false;
        }
        // SAFETY: the frontend's live buffer, disjoint from our own storage.
        unsafe { std::ptr::copy_nonoverlapping(snapshot.as_ptr(), data.cast::<u8>(), size) };
        true
    });
    #[cfg(not(feature = "wasm-runtime"))]
    {
        let _ = (data, size);
        false
    }
}

/// Restores a state into a fresh guest, without running the game's scripts
/// from the beginning. A refused state leaves the running game untouched.
///
/// # Safety
/// `data` is null, or a readable frontend buffer of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    #[cfg(feature = "wasm-runtime")]
    return guarded(false, "retro_unserialize", || {
        if data.is_null() || size == 0 || size > state::MAX_BYTES {
            return false;
        }
        let mut slot = core();
        let Some(core) = slot.as_mut().filter(|core| !core.shutdown_sent) else {
            return false;
        };
        let Some(guest) = core.guest.as_mut() else {
            return false;
        };
        // SAFETY: the frontend's read-only buffer, valid for this call.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
        match guest.restore(bytes) {
            Ok((owed, pad)) => {
                core.audio_owed = owed;
                core.pad = pad;
                // A restored game's observation is a new incarnation: no pick
                // or request may answer the run that saved it.
                susanoo::companion::clear();
                true
            }
            Err(error) => {
                log(log_level::WARN, &format!("WASM load state: {error:#}"));
                false
            }
        }
    });
    #[cfg(not(feature = "wasm-runtime"))]
    {
        let _ = (data, size);
        false
    }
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
        let path = host_config(&save, false).unwrap();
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
