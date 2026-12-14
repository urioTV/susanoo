//! Susanoo as a libretro core: an RPG Maker XP / VX / VX Ace game behind a
//! frontend's `retro_*` calls.
//!
//! This crate is the whole host-facing core. It is a `cdylib`
//! (`libsusanoo_libretro.so`) that exports libretro API version 1's entry
//! points, and it embeds the same engine the Android application links
//! (`susanoo-app`: the Ruby VM, the RGSS classes, the renderer, the mixer).
//!
//! # Runtimes: native by default, WASM optional
//!
//! The default build (`native-runtime`, `RUNTIME=native` in
//! `build-android.sh`) runs the game in the **native engine**: this process's
//! CRuby 3.1 and the Rust engine and renderer, on the engine's own thread
//! (`native_runtime.rs`). That is the supported runtime and the one PokeDaisy
//! loads.
//!
//! `wasm-runtime` (`RUNTIME=wasm`) is the alternative guest engine
//! (`crates/susanoo-guest`, a Wasmtime AOT module with its own Ruby). It is
//! kept buildable and is the only runtime with save states, and it is
//! **unsupported**: the guest is not what a release of this core ships.
//!
//! Both are alternatives behind one [`Core`] and one small seam
//! (`Game::boot`, `step`, `mix`, `key`, `reset`, `fast`, `stop`, the config
//! writer): the same entry points, the same frame gate and pacing, the same
//! callbacks, the same save-directory rules. Only the game's own execution
//! differs. A build with both features selects the WASM runtime (so
//! `--all-features` compiles); a build with neither does not compile.
//!
//! # What a frontend gives it
//!
//! `retro_game_info.path` is the game's `Game.ini` (or its folder); the folder
//! around it is the game. The frontend's save directory
//! (`RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY`) owns everything the game writes:
//! the engine's data directory and the game's own saves point there, never
//! into the game's folder. The system directory is read but nothing is
//! installed from it yet (see `preload` for the one trusted script a frontend
//! may name).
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
//! (`graphics_host::set_external_pacing`) — and a slow frame is a slow
//! `retro_run`, exactly as a software core behaves.
//!
//! # One game per process, natively
//!
//! CRuby (the engine's Ruby) runs once per process: `ruby_cleanup` is final, and
//! the engine's own tables are made once. For the native runtime
//! `retro_load_game` therefore succeeds once; a second game in the same process
//! is refused, with the reason logged (a frontend restarts its process for
//! another game, as PokeDaisy does).
//!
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
//! Save states are the WASM runtime's only (`retro_serialize_size` is 0 in the
//! native one, which reports none), cheats are a no-op, memory maps are absent
//! and there is no hardware rendering. The engine's own saves are the game's
//! normal saves, not states.

pub mod abi;
mod data_dir;
mod input;
mod preload;

// Only the selected runtime is compiled: with both features on the WASM one
// wins, and an unused native runtime would be dead code (and warnings).
#[cfg(all(feature = "native-runtime", not(feature = "wasm-runtime")))]
mod native_runtime;
#[cfg(feature = "wasm-runtime")]
mod state;
#[cfg(feature = "wasm-runtime")]
mod wasm_runtime;

// One runtime per build. Both on (`--all-features`) selects the WASM one: it is
// the feature nobody enables by accident, and the native runtime is what the
// default feature set gives.
#[cfg(all(not(feature = "wasm-runtime"), feature = "native-runtime"))]
use native_runtime as runtime;
#[cfg(feature = "wasm-runtime")]
use wasm_runtime as runtime;

#[cfg(not(any(feature = "native-runtime", feature = "wasm-runtime")))]
compile_error!(
    "susanoo-libretro needs a game runtime: enable `native-runtime` (the default) or `wasm-runtime`"
);

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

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

/* ---- the core ------------------------------------------------------------ */

/// The rate the engine's mixer is built at and the frontend is told: what
/// Android's audio output likes, and cheap to resample anything to.
const SAMPLE_RATE: u32 = 48000;

/// The engine settings file the core writes into the frontend's save
/// directory, passed as `--mkxpz-config=`.
const CONFIG_NAME: &str = "susanoo-libretro.json";

/// The game's folder is the one around its `Game.ini`.
struct Core {
    /// The game, run by whichever runtime this build has. It is the only way a
    /// game runs here.
    runtime: Box<runtime::Game>,
    /// The picture the frontend is showing (the runtime's frame, taken).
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

/// The one core of this process.
static CORE: Mutex<Option<Core>> = Mutex::new(None);

/// Whether the engine's Ruby VM has been started in this process. A second VM
/// is impossible (CRuby's cleanup is final), whatever became of the first game,
/// so a runtime that cannot reuse its process refuses every later load.
static VM_USED: AtomicBool = AtomicBool::new(false);
/// Frames the core has produced, for the periodic memory line.
static FRAME_COUNT: AtomicUsize = AtomicUsize::new(0);

fn core() -> MutexGuard<'static, Option<Core>> {
    CORE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The engine's Ruby VM has started in this process (the native runtime calls
/// this as soon as its thread is up).
fn claim_vm() {
    VM_USED.store(true, Ordering::SeqCst);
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
    /// changed ones to the runtime as the keys they are.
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
            self.runtime.key(scancode, pressed);
        }
        self.pad = mask;
    }

    /// The next picture, or `None` once the game ended without one.
    fn next_frame(&mut self) -> Option<(u32, u32)> {
        if self.shutdown_sent {
            return None;
        }
        match self.runtime.step(&mut self.front) {
            Ok(size) => size,
            Err(error) => {
                log(log_level::ERROR, &format!("step: {error}"));
                None
            }
        }
    }

    fn snapshot(&mut self) -> Option<&[u8]> {
        if self.shutdown_sent {
            return None;
        }
        self.runtime.snapshot(self.audio_owed, self.pad)
    }

    fn frame_rate(&mut self) -> f64 {
        self.runtime.frame_rate()
    }

    fn mix_audio(&mut self) {
        self.runtime.mix(&mut self.mix);
    }

    fn send_video(&self, (width, height): (u32, u32)) {
        let Some(video) = video() else {
            return;
        };
        let pitch = width as usize * 4;
        // SAFETY: `front` holds exactly `width * height * 4` XRGB8888 bytes
        // (the runtime converted the engine's picture); the frontend's callback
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

    /// Stops the game. Answers whether the runtime is gone (and so whether the
    /// core may let the frame sink go): a thread that never stopped must not
    /// have its sink replaced under it.
    fn stop(&mut self) -> bool {
        let stopped = self.runtime.stop();
        susanoo::companion::clear();
        susanoo::input::release_all();
        stopped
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

/// A game's own save home: the folder a player keeps its saves in, inside the game's folder, so they travel with the game.
/// The frontend names `<game>/susanoo/saves` and the native runtime accepts it (nothing else inside a game).
pub const IN_GAME_HOME: &str = "susanoo/saves";

/// Whether [save] is exactly the game's own [`IN_GAME_HOME`]: allowed in the native runtime, refused where the save directory
/// is a writable mount in the guest (the WASM runtime), which would hand the game's files to the guest.
fn is_in_game_home(game: &Path, save: &Path) -> bool {
    !runtime::SAVE_IS_A_MOUNT && save == game.join(IN_GAME_HOME)
}

/// Whether the frontend's save directory may be used for this game.
///
/// Two different rules, for two different reasons:
///
/// - the save directory is where the core writes the engine's settings
///   (`susanoo-libretro.json`) and where the game's own saves go
///   (`susanooDataPath`), so it may be neither the game's folder nor anything
///   inside it — that is a plain write into a game, in both runtimes — with one
///   exception: the game's own [`IN_GAME_HOME`] (`susanoo/saves`), where a
///   player keeps a game's saves with it, is allowed in the native runtime;
/// - a save directory that is a *parent* of the game is harmless in the native
///   runtime: the engine's writes are pinned to it and to the data root, and
///   nothing else is mounted, so it gets a warning. In the WASM runtime that
///   directory **is** the guest's writable `/save` mount, so a parent of the
///   game would let the guest write the game's own files: there it is refused.
///   For the same reason the in-game home is refused there: its mount is a
///   writable path inside the game.
///
/// `Ok(Some(warning))` is a load that goes on; `Err(reason)` is a refusal. Both
/// paths must exist (the caller makes the save directory first).
fn check_save_directory(game: &Path, save: &Path) -> Result<Option<String>, String> {
    let (Ok(game), Ok(save)) = (game.canonicalize(), save.canonicalize()) else {
        return Err(format!(
            "the save directory {} and the game {} must both exist",
            save.display(),
            game.display()
        ));
    };
    if save.starts_with(&game) && !is_in_game_home(&game, &save) {
        return Err(format!(
            "the save directory {} is the game's folder or inside it",
            save.display()
        ));
    }
    if game.starts_with(&save) {
        let warning = format!(
            "the save directory {} is a parent of the game {}; the game's saves go there and \
             the engine's own files stay in their data directory",
            save.display(),
            game.display()
        );
        if runtime::SAVE_IS_A_MOUNT {
            return Err(format!(
                "the save directory {} must be separate from the game {}: it is the guest's \
                 writable mount",
                save.display(),
                game.display()
            ));
        }
        return Ok(Some(warning));
    }
    Ok(None)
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

/// Hands the app's preload to the engine, before the game starts (the native
/// runtime's path; the WASI guest's is `Options.preload`).
#[cfg(all(feature = "native-runtime", not(feature = "wasm-runtime")))]
fn opt_into_companion_channel(source: &str) {
    #[cfg(feature = "pokedaisy-companion")]
    {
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
    // One game at a time: the core owns one game and the companion channel is
    // process-wide, so a second load while one runs is refused.
    if core().is_some() {
        log(
            log_level::ERROR,
            "retro_load_game: a game is already loaded; the frontend must start a new process",
        );
        return false;
    }
    // A runtime whose VM cannot be started again refuses every later game,
    // whatever became of the first one.
    if !runtime::REUSABLE && VM_USED.load(Ordering::SeqCst) {
        log(
            log_level::ERROR,
            "retro_load_game: a game already ran in this process (the Ruby VM is single use); \
             the frontend must start a new process",
        );
        return false;
    }
    if !runtime::available() {
        log(
            log_level::ERROR,
            &format!(
                "retro_load_game: this core has no {} runtime",
                runtime::NAME
            ),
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
    // The save directory must exist before anything writes into it. It is made
    // absolute (and canonical where it can be) **here**, before the engine
    // changes the process's working directory to the game's folder: a relative
    // path would otherwise be resolved against the game and put the game's own
    // saves — and the engine's settings file — inside the game.
    let save = match std::path::absolute(&save) {
        Ok(save) => save,
        Err(err) => {
            log(
                log_level::ERROR,
                &format!(
                    "retro_load_game: cannot resolve the save directory {} ({err})",
                    save.display()
                ),
            );
            return false;
        }
    };
    if let Err(err) = std::fs::create_dir_all(&save) {
        log(
            log_level::ERROR,
            &format!(
                "retro_load_game: cannot use the save directory {} ({err})",
                save.display()
            ),
        );
        return false;
    }
    let save = save.canonicalize().unwrap_or(save);
    match check_save_directory(&game, &save) {
        Ok(Some(warning)) => log(log_level::WARN, &format!("retro_load_game: {warning}")),
        Ok(None) => {}
        Err(reason) => {
            log(log_level::ERROR, &format!("retro_load_game: {reason}"));
            return false;
        }
    }
    if let Err(err) = runtime::write_config(&save) {
        log(
            log_level::ERROR,
            &format!("retro_load_game: the engine's configuration: {err}"),
        );
        return false;
    }

    // The companion ABI must stay in this library's exports (a frontend calls
    // it through the same `.so`), whichever runtime runs the game.
    #[cfg(feature = "pokedaisy-companion")]
    keep_companion_abi();

    let runtime = match runtime::Game::boot(&game, &save) {
        Ok(runtime) => runtime,
        Err(reason) => {
            log(log_level::ERROR, &format!("retro_load_game: {reason}"));
            return false;
        }
    };
    claim_vm();
    let base = runtime.base();
    let fps = runtime.fps();
    log(
        log_level::WARN,
        &format!(
            "loaded {} in {}: {}x{} at {fps} fps, {SAMPLE_RATE} Hz; saves in {}, system in {}",
            game.display(),
            runtime::NAME,
            base.0,
            base.1,
            save.display(),
            system
                .as_ref()
                .map_or_else(|| "(none)".to_string(), |path| path.display().to_string())
        ),
    );
    *core() = Some(Core {
        runtime: Box::new(runtime),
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

fn unload() {
    let Some(mut core) = core().take() else {
        return;
    };
    // A thread that could not be stopped is still alive, and it may still read
    // the engine's data root (its path cache, a save identity). Taking the root
    // away from under it would send its next write to the working directory —
    // the game's folder. So the root goes only when the thread is really gone.
    if core.stop() {
        susanoo::frame_sink::set(None);
        data_dir::release_engine();
    }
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

/// A host-driven fast-forward: draw one step in `present_every`, running the rest without a picture (0 turns it off).
/// PokeDaisy's Susanoo backend paces its own steps and asks for this (its `pk_susanoo.c` resolves it like the state file
/// functions); a frontend that paces `retro_run` itself leaves it at 0.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_fast(present_every: i32) -> i32 {
    guarded(0, "susanoo_fast", || {
        let mut slot = core();
        let Some(core) = slot.as_mut() else {
            return -1;
        };
        match core.runtime.fast(present_every) {
            Ok(()) => 0,
            Err(error) => {
                log(log_level::WARN, &format!("fast: {error}"));
                -2
            }
        }
    })
}

/// More sound than the frames gave: `frames` stereo frames mixed now and sent through the frontend's batch callback, as
/// `retro_run` sends a frame's own. A frontend whose steps fell behind the clock (a heavy fast-forward step, a wide
/// picture) tops the sound up to the time that passed, so the music plays on instead of stuttering; the game's mixer
/// streams by samples, so this only moves the sound on. At most a quarter second at once. Returns the frames sent, or
/// -1 without a game.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_audio_more(frames: u32) -> i32 {
    guarded(-1, "susanoo_audio_more", || {
        let mut slot = core();
        let Some(core) = slot.as_mut() else {
            return -1;
        };
        let Some(batch) = audio_batch() else {
            return 0;
        };
        let frames = (frames as usize).min((core.sample_rate / 4.0) as usize);
        if frames == 0 {
            return 0;
        }
        core.mix.resize(frames * 2, 0.0);
        core.mix_audio();
        core.pcm.clear();
        core.pcm.extend(
            core.mix
                .iter()
                .map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16),
        );
        // SAFETY: the frontend's own callback; `pcm` is `frames` interleaved stereo frames and lives for the call.
        unsafe { batch(core.pcm.as_ptr(), frames) };
        frames as i32
    })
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
        // A diagnostic for a runtime's own heap (the WASI guest's
        // `__memory_size`): one line every ~15 seconds. The native runtime
        // publishes none.
        let bytes = core.runtime.memory_bytes();
        if bytes > 0 {
            let frames = FRAME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
            if frames.is_multiple_of(600) {
                log(
                    2,
                    &format!(
                        "guest memory: {} MiB ({} bytes)",
                        bytes / (1024 * 1024),
                        bytes
                    ),
                );
            }
        }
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
        if let Some(core) = core().as_mut() {
            core.runtime.reset();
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

/// Exact size of an available save state, zero in the native build (which has
/// none) or when the guest is not at a saveable frame boundary. Cached until
/// the guest steps again.
#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    if !runtime::STATES {
        return 0;
    }
    guarded(0, "retro_serialize_size", || {
        core()
            .as_mut()
            .and_then(Core::snapshot)
            .map_or(0, <[u8]>::len)
    })
}

/// Optional extension, not libretro: whether this core has a WASM runtime
/// (the save-state tests ask before they run, instead of failing obscurely).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_wasm_available() -> bool {
    runtime::wasm_available()
}

/// Optional extension, not libretro: the largest blob `retro_unserialize`
/// accepts, independent of the current frame's compressed size. Zero in the
/// native build, which has no states.
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_libretro_state_load_limit() -> usize {
    runtime::state_load_limit(core().as_ref().is_some())
}

/// Writes the exact frame snapshot.
///
/// # Safety
/// `data` is null, or a writable frontend buffer of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    if !runtime::STATES {
        return false;
    }
    guarded(false, "retro_serialize", || {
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
    })
}

/// Restores a state into a fresh guest, without running the game's scripts
/// from the beginning. A refused state leaves the running game untouched. The
/// native runtime has no states, so it always refuses.
///
/// # Safety
/// `data` is null, or a readable frontend buffer of `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    if !runtime::STATES {
        return false;
    }
    guarded(false, "retro_unserialize", || {
        if data.is_null() || size == 0 {
            return false;
        }
        let mut slot = core();
        let Some(core) = slot.as_mut().filter(|core| !core.shutdown_sent) else {
            return false;
        };
        // SAFETY: the frontend's read-only buffer, valid for this call.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
        match core.runtime.restore(bytes) {
            Ok((owed, pad)) => {
                core.audio_owed = owed;
                core.pad = pad;
                // A restored game's observation is a new incarnation: no pick
                // or request may answer the run that saved it.
                susanoo::companion::clear();
                true
            }
            Err(error) => {
                log(log_level::WARN, &format!("load state: {error}"));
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

    /// The save directory is where the core writes the engine's settings and
    /// the game's own saves: it may be neither the game's folder nor inside it,
    /// except the game's own `susanoo/saves` (where a player keeps a game's saves
    /// with it) in the native runtime.
    #[test]
    fn a_save_directory_inside_the_game_is_refused_except_the_games_own_home() {
        let root =
            std::env::temp_dir().join(format!("susanoo-libretro-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("game");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        std::fs::write(game.join("Game.ini"), b"[Game]\n").unwrap();
        let inside = game.join("saves");
        std::fs::create_dir_all(&inside).unwrap();

        for save in [game.clone(), inside] {
            let reason = check_save_directory(&game, &save)
                .expect_err("the game's folder and a folder inside it are refused");
            assert!(
                reason.contains("is the game's folder or inside it"),
                "{reason}"
            );
        }
        // The game's own save home is the one folder inside a game that is allowed - natively, where it is the game's
        // saves and its config and nothing else; never in the WASM runtime, whose save directory is a writable mount.
        let home = game.join(IN_GAME_HOME);
        std::fs::create_dir_all(&home).unwrap();
        let outcome = check_save_directory(&game, &home);
        if runtime::SAVE_IS_A_MOUNT {
            assert!(
                outcome
                    .expect_err("a writable mount inside the game is refused")
                    .contains("is the game's folder or inside it")
            );
        } else {
            assert_eq!(outcome, Ok(None), "the game's own save home loads");
        }
        // A folder beside it is still inside the game, and still refused.
        let neighbour = game.join("susanoo/other");
        std::fs::create_dir_all(&neighbour).unwrap();
        assert!(check_save_directory(&game, &neighbour).is_err());
        // A sibling is the ordinary case: the game's saves go there.
        let sibling = root.join("save");
        std::fs::create_dir_all(&sibling).unwrap();
        assert_eq!(check_save_directory(&game, &sibling), Ok(None));

        // Both must exist: the caller makes the save directory first.
        assert!(
            check_save_directory(&game, &root.join("missing"))
                .expect_err("a save directory that is not there is refused")
                .contains("must both exist")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// A save directory that is a **parent** of the game is a warning natively
    /// (the engine's writes are pinned to it and to the data root, so the game
    /// stays untouched) and a refusal in the WASM runtime, where that directory
    /// is the guest's writable `/save` mount.
    #[test]
    fn a_save_directory_above_the_game_is_a_warning_or_a_refusal() {
        let root =
            std::env::temp_dir().join(format!("susanoo-libretro-parent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("pc/games/title");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("Game.ini"), b"[Game]\n").unwrap();

        let outcome = check_save_directory(&game, &root);
        if runtime::SAVE_IS_A_MOUNT {
            let reason = outcome.expect_err("the guest's writable mount must not hold the game");
            assert!(
                reason.contains("must be separate from the game"),
                "{reason}"
            );
        } else {
            let warning = outcome
                .expect("the native runtime loads a game under the host's save root")
                .expect("with a warning");
            assert!(warning.contains("is a parent of the game"), "{warning}");
        }
        std::fs::remove_dir_all(&root).ok();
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
