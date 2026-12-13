//! The native runtime: the engine, its CRuby and the renderer on a thread of
//! this process.
//!
//! This is the core's default game runtime and the same engine the Android
//! application links (`susanoo-app`: the Ruby VM, the RGSS classes, the
//! renderer, the mixer). `retro_load_game` starts it on its own thread — the
//! thread the engine already runs on when an application hosts it — and
//! `retro_run` takes one presented picture from it.
//!
//! The order below is the pre-cutover core's, recovered from `1af5be5^` (the
//! commit that made the WASI guest the only runtime), because getting it wrong
//! is where the lifecycle bugs live:
//!
//! 1. the frame sink and the gate are installed **before** the engine starts
//!    (a frame the engine presents would otherwise be drawn into nothing);
//! 2. the engine's thread installs one-time tables, sets the data root, opens
//!    the mixer for a pulling host and hands pacing to the frontend **before**
//!    `startup_host::run` reads any of it;
//! 3. the load waits for the engine's `Graphics` (the stage the start-up
//!    publishes), so `retro_get_system_av_info` has the game's screen;
//! 4. unload releases the gate first (a publisher parked in the sink must not
//!    keep the engine from ever reaching the quit), then asks the game to quit
//!    (`window::quit`, the Android host's own event) and joins the thread.
//!
//! Nothing here calls Ruby: the game thread does. A picture handed to the sink
//! is data, its pixels are copied under the gate's own lock, and the sink never
//! calls back into the engine (`susanoo-app/src/frame_sink.rs`).
//!
//! # One game per process
//!
//! CRuby runs once per process: `ruby_cleanup` is final and the engine's own
//! tables are made once (`engine::install`). A build with this runtime
//! therefore reports [`REUSABLE`] as false, and a frontend runs one game per
//! process (PokeDaisy's PC game screen already does).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::abi::log_level;

/// How the core names this runtime in its log and its refusals.
pub(crate) const NAME: &str = "the native engine (CRuby)";

/// The Ruby heap is not a memory image: this runtime has no save states.
pub(crate) const STATES: bool = false;

/// Another game cannot run after this one: the VM is single use.
pub(crate) const REUSABLE: bool = false;

/// The save directory stays the frontend's own: the engine writes the game's
/// saves there (`susanooDataPath`) and nothing else is mounted, so a save
/// directory that is a *parent* of the game cannot make the game writable.
pub(crate) const SAVE_IS_A_MOUNT: bool = false;

/// How long `retro_load_game` waits for the engine's `Graphics` before it
/// answers: long enough for the fonts, the file list and the SoundFont of a
/// real game, short enough for a frontend that shows a start-up screen.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long `retro_unload_game` waits for the engine's thread to finish. The
/// engine's own quit handshake gives up (and ends the process) after ten
/// seconds, so this is only a backstop for a thread that is stuck in Ruby.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether this build can start a game: the engine is linked in, so yes.
pub(crate) fn available() -> bool {
    true
}

/// Whether this build carries a WASM runtime (the state tests ask first).
pub(crate) fn wasm_available() -> bool {
    false
}

/// The largest blob `retro_unserialize` accepts: none, there are no states.
pub(crate) fn state_load_limit(_loaded: bool) -> usize {
    0
}

/// Writes the engine's host configuration into the frontend's save directory:
/// the data directory (where the game's own saves go) and the engine settings
/// a core needs. Answers its path.
///
/// The data path is the host's own directory, absolute: the engine changes the
/// process's working directory to the game folder at start-up, so a relative
/// one would land inside the game.
pub(crate) fn write_config(save: &Path) -> Result<PathBuf, String> {
    let path = save.join(crate::CONFIG_NAME);
    susanoo::engine_config::EngineConfig::libretro(save.to_string_lossy())
        .write(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path)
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
            crate::log(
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

/* ---- the runtime --------------------------------------------------------- */

/// One loaded game: the engine's thread and the gate between it and the
/// frontend.
pub(crate) struct Game {
    gate: Arc<Gate>,
    /// The engine's thread, until it is joined.
    thread: Option<std::thread::JoinHandle<()>>,
    /// The picture size and frame rate the game started with.
    base: (u32, u32),
    fps: f64,
}

impl Game {
    /// Starts the engine on the game in `game`, with the frontend's save
    /// directory as the game's data directory.
    pub(crate) fn boot(game: &Path, save: &Path) -> Result<Self, String> {
        // The engine's own files (the path cache, save identities, settings)
        // go under the directory the host named, never under the game's folder
        // (this path has no Context to set HOME/XDG_DATA_HOME with).
        let data = crate::data_dir::resolve(game, save);
        let config = save.join(crate::CONFIG_NAME);

        // The trusted, app-owned preload (the companion's channel user), named
        // by the host before this call. Read and handed over before any game
        // script runs; a bad file is a warning, not a failed load.
        if let Some(source) = crate::preload::source() {
            crate::opt_into_companion_channel(&source);
        }
        susanoo::startup_progress::clear();

        let gate = Arc::new(Gate::new());
        let sink = Arc::clone(&gate);
        susanoo::frame_sink::set(Some(Box::new(move |width, height, rgba| {
            sink.publish(width, height, rgba);
        })));

        let arguments = vec![
            "susanoo".to_string(),
            format!("--mkxpz-game-folder={}", game.display()),
            format!("--mkxpz-config={}", config.display()),
        ];
        let thread_gate = Arc::clone(&gate);
        let thread_game = game.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("susanoo-libretro-engine".to_string())
            .spawn(move || {
                // The whole start-up is caught: however it ends, the engine's
                // thread must tell the gate, or the frontend would wait for a
                // frame that can never come.
                let status = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    prepare_engine(&data);
                    susanoo::startup_host::run(&arguments)
                }))
                .unwrap_or_else(|panic| {
                    let message = panic
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_string())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown panic".to_string());
                    crate::log(
                        log_level::ERROR,
                        &format!("the engine's thread panicked: {message}"),
                    );
                    1
                });
                let failure = susanoo::startup_progress::take_failure();
                crate::log(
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
                // Nothing was started, so nothing may stay installed: the sink
                // would make the next start-up open an offscreen device
                // (`render::max_texture` reads `frame_sink::installed`), and
                // the gate would keep a publisher waiting.
                abandon(&gate);
                return Err(reason);
            }
        };
        // The VM is started for this process's lifetime now, even if the game
        // never reaches a frame: a second `retro_load_game` cannot try again.
        crate::claim_vm();

        // The engine starts the Graphics object before the game's own scripts
        // run; from there the frame rate and the screen size are the game's, and
        // the frontend's `retro_get_system_av_info` has an answer.
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if gate.finished() {
                let failure = gate
                    .failure()
                    .unwrap_or_else(|| "the game did not start".to_string());
                let _ = thread.join();
                abandon(&gate);
                return Err(failure);
            }
            if matches!(
                susanoo::startup_progress::stage(),
                susanoo::startup_progress::Stage::Engine
                    | susanoo::startup_progress::Stage::Running
            ) {
                break;
            }
            if Instant::now() >= deadline {
                crate::log(
                    log_level::WARN,
                    "retro_load_game: the game is still starting; its first frame will take the time it takes",
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let fps = f64::from(susanoo::graphics_host::frame_rate().max(1));
        let [width, height] = susanoo::graphics_host::screen_size();
        let base = (width.max(1) as u32, height.max(1) as u32);
        Ok(Self {
            gate,
            thread: Some(thread),
            base,
            fps,
        })
    }

    /// The picture size the game started with.
    pub(crate) fn base(&self) -> (u32, u32) {
        self.base
    }

    /// The frame rate the game started with.
    pub(crate) fn fps(&self) -> f64 {
        self.fps
    }

    /// The next picture the engine presents, converted into `front`; `None`
    /// once the game ended without one.
    pub(crate) fn step(&mut self, front: &mut Vec<u8>) -> Result<Option<(u32, u32)>, String> {
        Ok(self.gate.take(front))
    }

    /// One frame's worth of the engine's mix, straight from its mixer: the
    /// frontend pulls it and the host opens no device.
    pub(crate) fn mix(&mut self, out: &mut [f32]) {
        susanoo::audio::pull_stereo(out);
    }

    /// A key the pad stands for, as the engine's keyboard.
    pub(crate) fn key(&mut self, scancode: i32, pressed: bool) {
        if pressed {
            susanoo::input::press(scancode);
        } else {
            susanoo::input::release(scancode);
        }
    }

    /// The frame rate the audio is paced by.
    pub(crate) fn frame_rate(&mut self) -> f64 {
        f64::from(susanoo::graphics_host::frame_rate().max(1))
    }

    /// The game resets at its next frame boundary (F12's path, for a frontend
    /// with no keyboard).
    pub(crate) fn reset(&mut self) {
        susanoo::event_loop::request_reset();
    }

    /// Draws one engine step in `present_every`, running the rest without a
    /// picture: the game's own loop, input and clock still run every step.
    pub(crate) fn fast(&mut self, present_every: i32) -> Result<(), String> {
        susanoo::graphics_host::set_fast_forward(present_every);
        Ok(())
    }

    /// The engine's own memory footprint: the native runtime publishes none.
    pub(crate) fn memory_bytes(&self) -> usize {
        0
    }

    /// No save states: the Ruby heap is not a memory image.
    pub(crate) fn snapshot(&mut self, _audio_owed: f64, _pad: u32) -> Option<&[u8]> {
        None
    }

    /// Restoring is refused, and the running game is untouched.
    pub(crate) fn restore(&mut self, _envelope: &[u8]) -> Result<(f64, u32), String> {
        Err("the native runtime has no save states".to_string())
    }

    /// Stops the game and waits for the engine's thread. Answers whether the
    /// thread finished (and so whether the core may let the sink go).
    ///
    /// The gate is released **first**: the engine's render thread is parked in
    /// the sink until the frontend takes the picture, and a quit event cannot
    /// reach a loop that never gets its frame back.
    pub(crate) fn stop(&mut self) -> bool {
        self.gate.stop();
        susanoo::input::release_all();
        susanoo::window::quit();
        let Some(thread) = self.thread.take() else {
            return true;
        };
        if self.gate.wait_finished(STOP_TIMEOUT) {
            let _ = thread.join();
            true
        } else {
            crate::log(
                log_level::ERROR,
                "the game's thread did not stop: it is left running, the process must end",
            );
            std::mem::forget(thread);
            false
        }
    }
}

/// Lets go of everything a failed boot installed: the frame sink, the gate (a
/// publisher parked in the sink must not wait for a frontend that will never
/// call `retro_run`) and the engine's data root. The engine's thread is gone, or
/// never started, in both callers.
fn abandon(gate: &Gate) {
    gate.stop();
    // A sink call may be in flight (the leak's own case is a thread that never
    // started, so normally not): `frame_sink::set` waits for its slot's lock,
    // and the stopped gate makes a waiting publisher return.
    susanoo::frame_sink::set(None);
    crate::data_dir::release_engine();
}

/// The engine's process-wide setup and the globals a libretro host sets, before
/// the start-up reads any of them.
fn prepare_engine(data: &Path) {
    use std::sync::Once;
    static PREPARED: Once = Once::new();
    PREPARED.call_once(|| {
        susanoo::engine::install();
        // The host pulls the mix: no device, and the mixer is built at the rate
        // the frontend is told.
        susanoo::audio::enable_pull(crate::SAMPLE_RATE);
        // The SoundFont and the mixer: the start-up's one long cost.
        susanoo::audio::install(&susanoo_core::engine::LaunchSettings::default());
    });
    if let Err(err) = std::fs::create_dir_all(data) {
        crate::log(
            log_level::WARN,
            &format!("data: cannot use {} ({err})", data.display()),
        );
    }
    // The data root before anything reads it: the path cache, the save
    // identities and the settings file all go here.
    crate::data_dir::apply(Some(data.to_path_buf()));
    // The frontend paces `retro_run`, so the engine's own frame clock must not
    // sleep on top of it (and this survives the Graphics object's creation).
    susanoo::graphics_host::set_external_pacing(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's configuration is written where the frontend saves, and its
    /// `susanooDataPath` is that absolute directory: the engine changes the
    /// process's working directory to the game folder, so a relative one would
    /// land inside the game.
    #[test]
    fn the_engine_configuration_is_written_where_the_host_saves() {
        let save =
            std::env::temp_dir().join(format!("susanoo-libretro-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&save);
        std::fs::create_dir_all(&save).unwrap();
        let path = write_config(&save).unwrap();
        assert_eq!(path, save.join(crate::CONFIG_NAME));
        let text = std::fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            json["susanooDataPath"].as_str(),
            Some(save.to_string_lossy().as_ref())
        );
        assert_eq!(json["enableReset"], serde_json::Value::Bool(true));
        assert_eq!(json["vsync"], serde_json::Value::Bool(false));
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

    /// A boot that failed leaves nothing installed: no sink for the next
    /// start-up to read `frame_sink::installed` from (it would open an offscreen
    /// device for a frontend that is not there) and no waiting gate.
    #[test]
    fn abandoning_a_failed_boot_takes_the_sink_and_ends_the_gate() {
        let gate = Gate::new();
        susanoo::frame_sink::set(Some(Box::new(|_, _, _| {})));
        assert!(susanoo::frame_sink::installed());
        abandon(&gate);
        assert!(
            !susanoo::frame_sink::installed(),
            "the sink a failed boot installed is removed"
        );
        let mut front = Vec::new();
        assert_eq!(gate.take(&mut front), None, "the gate answers no frame");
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
}
