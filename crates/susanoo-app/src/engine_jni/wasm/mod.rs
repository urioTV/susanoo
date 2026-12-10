//! The standalone Android engine as a WASI guest: an opt-in backend beside the
//! native one.
//!
//! The Kotlin ABI does not change. `EngineBridge.nativeCreate`, `nativeStart`,
//! `nativeSurface`, the `nativeKey`-family input calls, the stage/state/error
//! polls, `nativePause`/`nativeResume` and `nativeStop` keep their contract;
//! what changes is what runs behind them: `wasm_host::Session`, the shared WASI
//! host the libretro core boots through, instead of the native Ruby VM in this
//! process. The native engine stays the default and is untouched — this backend
//! is one more value in `start_session`'s choice of thread body, so a build
//! without the guest, or a process that did not ask for it, runs exactly what
//! it ran before.
//!
//! # Opting in
//!
//! `debug.susanoo.backend=wasm` on Android (`adb shell setprop
//! debug.susanoo.backend wasm`) or `SUSANOO_BACKEND=wasm` on the desktop, and
//! only for a build that embeds a guest ([`bundle`], which needs the
//! `wasm-host` feature and `build.rs`'s two artifacts). Everything else,
//! including a value nobody knows, keeps the native engine.
//!
//! # What this backend owns
//!
//! * the launch as the guest sees it — the read-only game mount, the writable
//!   run directory, the game's own saves directory and the engine settings
//!   file ([`launch`]);
//! * the start-up's stages (`crate::startup_progress`) and the frame loop at the
//!   game's own rate ([`pace`]);
//! * input ([`input`]): the native events the JNI calls already queue reach the
//!   guest through its versioned event ingress (`Game::event`, a key with its
//!   repeat flag and modifier mask), and stop, pause and resume park the loop
//!   where the app's lifecycle belongs — the host's, never the guest's;
//! * the guest's sound: the guest mixes it at a fixed 48 kHz on this thread and
//!   `crate::guest_audio::Output` plays it from the device's own callback
//!   through a bounded ring, so the realtime callback never waits for a frame.
//!   A sound card that cannot play 48 kHz is not opened — nothing here
//!   resamples — and the game then runs silently, as the native path does
//!   without a device;
//! * the picture: the guest presents from inside its own frame
//!   (`wasm_host::gpu` → `render::present_guest_frame`), and the loop puts the
//!   last picture back on a surface that came back ([`crate::wasm_host::repaint`]).
//!
//! Nothing here writes into a game's folder, and nothing here runs on the JNI
//! caller's thread: the Kotlin host only ever queues, polls and hands over the
//! surface, exactly as for the native engine.

use std::sync::Arc;
use std::time::Duration;

use susanoo_core::engine::GameLaunch;
use susanoo_core::settings::Settings;

use crate::events::Event;
use crate::guest_audio::Output;
use crate::startup_progress::{self, Stage};
use crate::wasm_host::{Game, Session, surface_renewed};
use crate::window;

use super::{Session as JniSession, panic_message};

mod bundle;
mod input;
mod launch;
mod pace;
mod stdio;

/// The game's rate when the guest cannot answer (`mkxp-z`'s own default).
const DEFAULT_FRAME_RATE: i32 = 40;

/// How long a parked guest sleeps between looks at the host's queue.
const PARKED_SLEEP: Duration = Duration::from_millis(8);

/// Whether this run should boot the game as a WASI guest.
///
/// The switch is the renderer's own setting helper, so it is one system
/// property on Android and one environment variable on the desktop
/// (`debug.susanoo.backend` / `SUSANOO_BACKEND`), like the render mode and the
/// GPU backend.
pub(super) fn requested() -> bool {
    let asked = crate::render::setting("backend")
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match asked.as_str() {
        "wasm" if bundle::available() => {
            crate::host::log(&format!(
                "wasm: the WASI backend was asked for; this build embeds {}",
                bundle::describe()
            ));
            true
        }
        "wasm" => {
            crate::host::log(
                "wasm: the WASI backend was asked for, but this build embeds no \
                 guest bundle; keeping the native engine",
            );
            false
        }
        "" | "native" => false,
        other => {
            crate::host::log(&format!(
                "wasm: unknown backend \"{other}\" (wasm, native); \
                 keeping the native engine"
            ));
            false
        }
    }
}

/// Runs one game as a WASI guest: the start-up, the frame loop and the end,
/// with the same reporting the native `engine_thread` gives the Kotlin host.
///
/// Called on the session's own `engine-jni` thread.
pub(super) fn run(jni: Arc<JniSession>, launch: GameLaunch, settings: Settings) {
    let started = std::time::Instant::now();
    // The guest's own output is the engine's `Debug` and every script's `puts`;
    // an application has no terminal, so point those streams at logcat before
    // the WASI context inherits them (`stdio`).
    stdio::forward_to_logcat();
    // The surface's first attach opens the GPU device and proves which backend
    // can present on the window; the guest's device must come after it
    // (`main_surface`'s rule 1), which is what the native start-up waits for
    // too.
    super::wait_for_attach(Duration::from_secs(10));
    // A panic anywhere on this thread must still end the session, or the Kotlin
    // host would poll "starting" for ever.
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(&launch, &settings)));
    let (status, error) = match outcome {
        Ok(Ok(status)) => (status, None),
        Ok(Err(message)) => (1, Some(message)),
        Err(panic) => {
            let message = panic_message(&panic);
            crate::host::log(&format!("wasm: the guest panicked: {message}"));
            (1, Some(format!("The engine stopped: {message}")))
        }
    };
    // The reason first, then the state: the host polls both (`Session::finish`).
    jni.finish(status, error);
    crate::host::log(&format!(
        "wasm: the session ended with {status} after {} ms",
        started.elapsed().as_millis()
    ));
}

/// The whole run: the mounts and the settings, the guest's boot, the loop.
fn play(launch: &GameLaunch, settings: &Settings) -> Result<i32, String> {
    startup_progress::set(Stage::Files);
    let plan = launch::Plan::prepare(launch, settings)?;
    // The one trusted guest build: an `include_bytes!` of this build's own
    // artifacts, never a path from the application or the game.
    let artifact = bundle::load().map_err(|error| format!("no WASI guest to boot: {error:#}"))?;
    crate::host::log(&format!(
        "wasm: booting \"{}\" from {}, saves in {}, run directory {}",
        launch.title,
        plan.game().display(),
        plan.saves().display(),
        plan.data().display()
    ));
    startup_progress::set(Stage::Engine);
    // One extraction per archive, reused by later boots: a private tree per run
    // would unpack 33 MB of Ruby on every start (`Artifact::cached_stdlib`).
    let stdlib = artifact
        .cached_stdlib(plan.cache())
        .map_err(|error| format!("cannot unpack the Ruby runtime: {error}"))?;
    let mut session = Session::boot(&artifact, plan.options(stdlib))
        .map_err(|error| format!("the guest refused the game: {error:#}"))?;
    if !session.game().supports_event() {
        // A guest built before `susanoo_guest_event_v1` was exported: keys
        // still reach it (`Game::key`), nothing else can.
        crate::host::log(
            "wasm: this guest was built without the event ingress \
             (susanoo_guest_event_v1); only keys reach it",
        );
    }
    startup_progress::set(Stage::Running);
    crate::host::log("wasm: the game is running in the WASI guest");
    frame_loop(&mut session)
}

/// The guest's frame loop: the host's events, the guest's frame, the picture
/// and the sound, at the game's own rate.
///
/// The sound card belongs to the process and the audio to the session: it is
/// opened once here and closed when the game ends, whatever the reason.
fn frame_loop(session: &mut Session) -> Result<i32, String> {
    let mut sound = open_sound();
    let outcome = run_frames(session, &mut sound);
    if let Some(sound) = sound.as_mut() {
        sound.stop();
    }
    outcome
}

fn run_frames(session: &mut Session, sound: &mut Option<Output>) -> Result<i32, String> {
    let mut pacer = pace::Pacer::new(frame_rate(session));
    let mut mix_failure = None;
    let mut parked = false;
    loop {
        // Everything the host queued since the last frame: the JNI calls post
        // the same events the native loop reads (`window.rs`'s queue), so stop,
        // pause and resume need no JNI change at all.
        while let Some(event) = window::wait_event(0) {
            match input::action(&event) {
                input::Action::Nothing => {}
                input::Action::Quit => return Ok(0),
                input::Action::Halt(into) => {
                    if parked != into {
                        crate::host::log(if into {
                            "wasm: the app went to the background; the guest is parked"
                        } else {
                            "wasm: the app came back; the guest continues"
                        });
                    }
                    parked = into;
                    // Parked time is not the game's: the frame clock starts
                    // again instead of running a burst of catch-up frames.
                    pacer.restart();
                }
                input::Action::Deliver(event, modifiers) => {
                    deliver(session.game(), &event, modifiers)?;
                }
            }
        }
        // The host's own pause (a Compose menu over the game) and the app's
        // lifecycle park the same way; a parked guest runs no script. Nothing
        // is mixed either: `Output::step` is the only producer, so the queued
        // sound plays out and the silence after it is the pause.
        if parked || crate::pause::paused() {
            std::thread::sleep(PARKED_SLEEP);
            continue;
        }

        if !session
            .game()
            .step()
            .map_err(|error| format!("the guest stopped: {error:#}"))?
        {
            return Ok(0);
        }
        // The guest presented from inside its frame; a surface that came back
        // or changed size shows the last picture again without a step.
        if surface_renewed() && crate::wasm_host::repaint() {
            crate::host::log("wasm: the last picture is back on the new surface");
        }
        let rate = frame_rate(session);
        pacer.set_frame_rate(rate);
        if let Some(sound) = sound.as_mut() {
            sound.set_frame_rate(f64::from(rate));
            // The mix is the guest's own (`Game::mix`), called from this
            // thread with no lock held; a failure leaves that step's frames
            // silent and is reported once, as the libretro core does.
            let mixed = mix_into(session, sound);
            if let Err(error) = mixed
                && mix_failure.is_none()
            {
                crate::host::log(&format!("wasm: the guest's sound stopped: {error:#}"));
                mix_failure = Some(error);
            }
        }
        pacer.wait(crate::engine::speed());
    }
}

/// The guest's sound card, with the session's own frame rate and a queue that
/// starts empty.
///
/// The guest mixes at a fixed 48 kHz and `Output` does not resample, so a
/// device that cannot play that rate gets no stream at all (the reason is
/// logged) and the game runs silently — the same thing the native path does
/// without a sound card, never a stream at the wrong pitch.
fn open_sound() -> Option<Output> {
    let mut sound = Output::open();
    if let Some(sound) = sound.as_mut() {
        // A fresh game never plays the tail of the last one's sound.
        sound.new_session();
    }
    sound
}

/// Hands one game frame's worth of the guest's mix to the sound card.
fn mix_into(session: &mut Session, sound: &mut Output) -> wasmtime::Result<()> {
    let mut failure = None;
    sound.step(|out| {
        if let Err(error) = session.game().mix(out) {
            failure = Some(error);
        }
    });
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The rate the game asks the host for, bounded to something a phone can run.
fn frame_rate(session: &mut Session) -> i32 {
    session
        .game()
        .frame_rate()
        .map(|rate| rate.clamp(1, 240))
        .unwrap_or(DEFAULT_FRAME_RATE)
}

/// One native event to the guest: through the versioned event ingress when the
/// module has it, and through the key-only one (`Game::key`) when it was built
/// before that export.
fn deliver(game: &mut Game, event: &Event, modifiers: u32) -> Result<(), String> {
    if game.supports_event() {
        return game
            .event(event, modifiers)
            .map_err(|error| format!("the guest refused an event: {error:#}"));
    }
    match event {
        Event::Key {
            scancode, pressed, ..
        } => game
            .key(*scancode, *pressed)
            .map_err(|error| format!("the guest refused a key: {error:#}")),
        _ => Ok(()),
    }
}
