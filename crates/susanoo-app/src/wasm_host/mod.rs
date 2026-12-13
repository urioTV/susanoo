//! Native owner of a WASI game. A game can only access the directories it is
//! given, and the renderer is driven on the same thread that calls `step`.
//!
//! A host does not build a game out of these pieces itself: [`Artifact`] loads
//! its build's embedded bundle (the AOT image and the pinned Ruby standard
//! library), [`EngineConfig`] writes the engine settings, and [`Session`] owns
//! one booted guest together with every mount and the identity a state is
//! bound to. The libretro core boots games through exactly this layer, and the
//! Android application is meant to; [`Game`] stays public for a developer tool
//! that boots a module it names itself (`examples/run_guest.rs`).
//!
//! # Booting a game
//!
//! 1. [`Artifact::load`] once per process with the bytes the host embedded
//!    (`include_bytes!` of its build's AOT image and Ruby archive).
//! 2. [`EngineConfig::write`] for the settings file the engine's
//!    `--mkxpz-config=` names: a path inside a mount the guest reads.
//! 3. [`Artifact::unpack_stdlib`] (a fresh tree, as the core boots) or
//!    [`Artifact::cached_stdlib`] (one extraction per archive under the
//!    host's own data root) for the pinned Ruby tree.
//! 4. [`Session::boot`] with the mounts, the settings path and the engine's
//!    command line.
//! 5. Per frame: [`Game::step`], [`Game::key`], [`Game::event`], [`Game::mix`],
//!    [`Game::size`], [`Game::frame_rate`]; [`Game::reset`] for the game's own
//!    reset, and [`Game::save_state`]/[`Game::restore_state`] (or [`Session::reboot`])
//!    for states. The picture, the devices, the audio output and every
//!    platform service stay the host's.

mod artifact;
mod companion;
mod gpu;
mod session;
mod state;

pub use artifact::{Artifact, Stdlib};
// The settings writer is shared with the native runtime of a libretro core, so
// it lives outside this feature (`crate::engine_config`).
pub use crate::engine_config::EngineConfig;
// A standalone host's surface lifecycle: a host that steps the guest presents
// from inside the frame and asks these two when the platform surface changed
// (`engine_jni::wasm`).
pub use gpu::{repaint, surface_renewed};
pub use session::{Options, Session};

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use wasmtime::{
    Caller, Config, Engine, Instance, Linker, Memory, Module, Result, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};
use wasmtime_wasi::preview1::{self, WasiP1Ctx};
use wasmtime_wasi::{DirPerms, FilePerms, HostMonotonicClock, WasiCtxBuilder};

use crate::events::{Event, codec};

/// The guest's linear memory, and with it the largest save state: RPG Maker
/// games keep their bitmaps and caches in it, and a large Essentials game
/// (Infinite Fusion) passes 512 MiB before its first map. A wasm32 module
/// cannot address more than 4 GiB; this is what the states are bounded by.
const MEMORY_LIMIT: usize = 3 * 1024 * 1024 * 1024;
const AUDIO_FRAMES: usize = 8192;

struct Host {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

/// The guest's monotonic clock keeps its epoch across a restore, so the
/// Instant values already in the game never see a reboot or process restart.
#[derive(Clone)]
struct Clock(Arc<Mutex<(Instant, u64)>>);

impl Clock {
    fn set(&self, nanos: u64) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = (Instant::now(), nanos);
    }
}

impl HostMonotonicClock for Clock {
    fn resolution(&self) -> u64 {
        1
    }

    fn now(&self) -> u64 {
        let (origin, offset) = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        offset.saturating_add(origin.elapsed().as_nanos().try_into().unwrap_or(u64::MAX))
    }
}

/// The host paths exposed to the module. None of these paths are exposed under
/// their original names in the guest, and the game's folder is mounted
/// read-only: a game never writes into its own folder, and no host may ask for
/// a writable game mount.
pub struct Mounts<'a> {
    pub game: &'a Path,
    pub data: &'a Path,
    pub saves: Option<&'a Path>,
    /// The pinned Ruby distribution's `usr` tree (stdlib and encodings).
    pub ruby_usr: Option<&'a Path>,
}

/// Creates a runtime with the same configuration for AOT and execution.
/// `target` is only set for cross-compiling the bundled artifact.
pub fn engine(target: Option<&str>) -> Result<Engine> {
    let mut config = Config::new();
    if let Some(target) = target {
        config.target(target)?;
    }
    Engine::new(&config)
}

/// A reactor instance, loaded once and kept between frames.
pub struct Game {
    store: Store<Host>,
    instance: Instance,
    memory: Memory,
    step: TypedFunc<(), i32>,
    key: TypedFunc<(i32, i32), ()>,
    /// `susanoo_guest_event_v1`. Optional: a module built before it was
    /// exported has no such export, and keeps working with [`Game::key`].
    event: Option<TypedFunc<(u32, u32), i32>>,
    alloc: TypedFunc<u32, u32>,
    free: TypedFunc<(u32, u32), ()>,
    audio: TypedFunc<(u32, u32), ()>,
    audio_ptr: u32,
    screen_ptr: u32,
    size: TypedFunc<u32, ()>,
    rate: TypedFunc<(), i32>,
    reset: TypedFunc<(), ()>,
    can_snapshot: TypedFunc<(), i32>,
    asyncify: TypedFunc<(), i32>,
    /// `susanoo_guest_fast`: a host-driven fast-forward (absent in a module built before it).
    fast: Option<TypedFunc<i32, ()>>,
    stack: wasmtime::Global,
    root_stack: i32,
    clock: Clock,
    started: bool,
}

impl Game {
    /// The guest's linear memory, in bytes: the number the guest's own `__memory_size` reports. Diagnostic only (the
    /// core logs it beside the pace when `debug.susanoo.pace` is on).
    pub fn memory_bytes(&self) -> usize {
        self.memory.data_size(&self.store)
    }

    /// Instantiates a compiled guest and boots its engine (not the game
    /// scripts, which start on the first step).
    pub fn boot(
        module: &Module,
        mounts: Mounts<'_>,
        arguments: &[String],
        preload: Option<&str>,
    ) -> Result<Self> {
        let game = mounts.game.canonicalize()?;
        let data = mounts.data.canonicalize()?;
        if data.starts_with(&game) || game.starts_with(&data) {
            return Err(wasmtime::Error::msg(
                "game and writable data mounts must not overlap",
            ));
        }
        let engine = module.engine();
        let clock = Clock(Arc::new(Mutex::new((Instant::now(), 0))));
        let mut builder = WasiCtxBuilder::new();
        builder
            .monotonic_clock(clock.clone())
            .inherit_stdout()
            .inherit_stderr()
            .env("HOME", "/data")
            .env("XDG_DATA_HOME", "/data")
            // Ruby's relocatable build cannot infer the install prefix from
            // our reactor's synthetic argv[0].
            .env("RUBYLIB", "/usr/local/lib/ruby/3.4.0")
            .preopened_dir(&game, "/game", DirPerms::READ, FilePerms::READ)?
            .preopened_dir(data, "/data", DirPerms::all(), FilePerms::all())?;
        if let Some(saves) = mounts.saves {
            let saves = saves.canonicalize()?;
            if saves.starts_with(&game) || game.starts_with(&saves) {
                return Err(wasmtime::Error::msg(
                    "game and save mounts must not overlap",
                ));
            }
            builder.preopened_dir(saves, "/save", DirPerms::all(), FilePerms::all())?;
        }
        if let Some(usr) = mounts.ruby_usr {
            // The Ruby tree is a build artifact, not the game's own: a tree
            // that is the game folder (or contains it) would expose the game
            // twice, and a parent of it would expose whatever else lives in
            // that directory to the module.
            let usr = usr.canonicalize()?;
            if usr.starts_with(&game) || game.starts_with(&usr) {
                return Err(wasmtime::Error::msg(
                    "the Ruby tree must be separate from the game folder",
                ));
            }
            builder.preopened_dir(usr, "/usr", DirPerms::READ, FilePerms::READ)?;
        }
        let host = Host {
            wasi: builder.build_p1(),
            limits: StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).build(),
        };
        let mut store = Store::new(engine, host);
        store.limiter(|host| &mut host.limits);
        let mut linker = Linker::new(engine);
        preview1::add_to_linker_sync(&mut linker, |host: &mut Host| &mut host.wasi)?;
        gpu::link(&mut linker)?;
        // `crates/susanoo-guest/scan_state.c` asks whether Binaryen Asyncify is mid-unwind or mid-rewind, so that the
        // collector never starts a stack spill on top of one. The state is the module's own `asyncify_get_state` export.
        linker.func_wrap("env", "asyncify_state", |mut caller: Caller<'_, Host>| {
            let state = caller
                .get_export("asyncify_get_state")
                .and_then(|export| export.into_func())
                .ok_or_else(|| {
                    wasmtime::Error::msg("the guest does not export asyncify_get_state")
                })?
                .typed::<(), i32>(&caller)?;
            state.call(&mut caller, ())
        })?;
        companion::link(&mut linker)?;
        let instance = linker.instantiate(&mut store, module)?;
        instance
            .get_typed_func::<(), ()>(&mut store, "_initialize")?
            .call(&mut store, ())?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| wasmtime::Error::msg("no guest memory"))?;
        let alloc = instance.get_typed_func::<u32, u32>(&mut store, "susanoo_guest_alloc")?;
        let free = instance.get_typed_func::<(u32, u32), ()>(&mut store, "susanoo_guest_free")?;
        let argument =
            instance.get_typed_func::<(u32, u32), ()>(&mut store, "susanoo_guest_argument")?;
        let audio_ptr = alloc.call(&mut store, (AUDIO_FRAMES * 8) as u32)?;
        let screen_ptr = alloc.call(&mut store, 8)?;
        if let Some(source) = preload.filter(|source| !source.is_empty()) {
            let len = source.len().try_into()?;
            let ptr = alloc.call(&mut store, len)?;
            memory.write(&mut store, ptr as usize, source.as_bytes())?;
            let preload =
                instance.get_typed_func::<(u32, u32), i32>(&mut store, "susanoo_guest_preload")?;
            if preload.call(&mut store, (ptr, len))? == 0 {
                return Err(wasmtime::Error::msg("guest rejected companion preload"));
            }
            free.call(&mut store, (ptr, len))?;
        }
        for arg in ["susanoo", "--mkxpz-game-folder=/game"]
            .into_iter()
            .chain(arguments.iter().map(String::as_str))
        {
            let len = arg.len().try_into()?;
            let ptr = alloc.call(&mut store, len)?;
            memory.write(&mut store, ptr as usize, arg.as_bytes())?;
            argument.call(&mut store, (ptr, len))?;
            free.call(&mut store, (ptr, len))?;
        }
        crate::render::install();
        let boot = instance.get_typed_func::<(), i32>(&mut store, "susanoo_guest_boot")?;
        let stack = instance
            .get_global(&mut store, "__stack_pointer")
            .ok_or_else(|| wasmtime::Error::msg("missing guest stack pointer"))?;
        let root_stack = stack.get(&mut store).unwrap_i32();
        let mut game = Self {
            step: instance.get_typed_func(&mut store, "susanoo_guest_step")?,
            key: instance.get_typed_func(&mut store, "susanoo_guest_key")?,
            event: match instance.get_func(&mut store, "susanoo_guest_event_v1") {
                Some(event) => Some(event.typed(&store)?),
                None => None,
            },
            alloc,
            free,
            audio: instance.get_typed_func(&mut store, "susanoo_guest_audio")?,
            size: instance.get_typed_func(&mut store, "susanoo_guest_screen_size")?,
            rate: instance.get_typed_func(&mut store, "susanoo_guest_frame_rate")?,
            reset: instance.get_typed_func(&mut store, "susanoo_guest_reset")?,
            can_snapshot: instance.get_typed_func(&mut store, "susanoo_guest_can_snapshot")?,
            asyncify: instance.get_typed_func(&mut store, "asyncify_get_state")?,
            fast: instance
                .get_typed_func(&mut store, "susanoo_guest_fast")
                .ok(),
            stack,
            root_stack,
            clock,
            started: false,
            store,
            instance,
            memory,
            audio_ptr,
            screen_ptr,
        };
        if boot.call(&mut game.store, ())? != 0 {
            return Err(wasmtime::Error::msg(format!(
                "guest boot: {}",
                game.status()?
            )));
        }
        Ok(game)
    }

    fn status(&mut self) -> Result<String> {
        let ptr = self
            .instance
            .get_typed_func::<(), u32>(&mut self.store, "susanoo_guest_status_ptr")?
            .call(&mut self.store, ())? as usize;
        let len = self
            .instance
            .get_typed_func::<(), u32>(&mut self.store, "susanoo_guest_status_len")?
            .call(&mut self.store, ())? as usize;
        let text = ptr
            .checked_add(len)
            .and_then(|end| self.memory.data(&self.store).get(ptr..end))
            .ok_or_else(|| wasmtime::Error::msg("invalid guest status"))?;
        Ok(String::from_utf8_lossy(text).into_owned())
    }

    /// Updates one input key before the next frame.
    pub fn key(&mut self, scancode: i32, pressed: bool) -> Result<()> {
        self.key
            .call(&mut self.store, (scancode, i32::from(pressed)))
    }

    /// Whether the module exports `susanoo_guest_event_v1`. A module without
    /// it still runs; [`Game::event`] refuses with an error for it.
    pub fn supports_event(&self) -> bool {
        self.event.is_some()
    }

    /// Delivers one native event for the game's next frame: the event is
    /// encoded as a version 1 message (`events/codec.rs`), copied into the
    /// module's memory and handed to `susanoo_guest_event_v1`. Call it between
    /// two [`Game::step`]s, as [`Game::key`].
    pub fn event(&mut self, event: &Event, modifiers: u32) -> Result<()> {
        let Some(deliver) = &self.event else {
            return Err(wasmtime::Error::msg(
                "guest module has no susanoo_guest_event_v1 export (built before event \
                 delivery existed): rebuild the guest to deliver this event",
            ));
        };
        let message = codec::encode(event, modifiers)
            .map_err(|error| wasmtime::Error::msg(format!("event not sent: {error}")))?;
        let len: u32 = message.len().try_into()?;
        let ptr = self.alloc.call(&mut self.store, len)?;
        self.memory.write(&mut self.store, ptr as usize, &message)?;
        let code = deliver.call(&mut self.store, (ptr, len));
        self.free.call(&mut self.store, (ptr, len))?;
        match code? {
            0 => Ok(()),
            code => Err(wasmtime::Error::msg(format!(
                "guest refused event: {}",
                refusal(code)
            ))),
        }
    }

    /// Runs one frame. `false` marks a clean exit, not a trap or script error.
    pub fn step(&mut self) -> Result<bool> {
        self.started = true;
        if self.step.call(&mut self.store, ())? != 0 {
            return Ok(true);
        }
        let status = self.status()?;
        if !status.is_empty() {
            return Err(wasmtime::Error::msg(format!("guest step: {status}")));
        }
        Ok(false)
    }

    /// Game's current target dimensions, in pixels.
    pub fn size(&mut self) -> Result<(u32, u32)> {
        self.size.call(&mut self.store, self.screen_ptr)?;
        let mut buf = [0; 8];
        self.memory
            .read(&self.store, self.screen_ptr as usize, &mut buf)?;
        let [w, h] = buf.as_chunks::<4>().0 else {
            unreachable!()
        };
        Ok((
            i32::from_le_bytes(*w).max(1) as u32,
            i32::from_le_bytes(*h).max(1) as u32,
        ))
    }

    /// Draws one step in [present_every], running the rest without a picture (0 or 1 = every step is drawn). The steps
    /// themselves still happen — the game's loop, its input and its clock — so nothing is skipped inside the game.
    pub fn fast_forward(&mut self, present_every: i32) -> Result<()> {
        let Some(fast) = &self.fast else {
            return Err(wasmtime::Error::msg(
                "this module has no susanoo_guest_fast (built before the host-driven fast-forward)",
            ));
        };
        fast.call(&mut self.store, present_every)
    }

    /// The frame rate the game asks the host to use.
    pub fn frame_rate(&mut self) -> Result<i32> {
        self.rate.call(&mut self.store, ())
    }

    /// Requests the game's normal F12-style reset.
    pub fn reset(&mut self) -> Result<()> {
        self.reset.call(&mut self.store, ())
    }

    fn idle_stack(&mut self) -> Result<bool> {
        Ok(self.asyncify.call(&mut self.store, ())? == 0
            && self.stack.get(&mut self.store).i32() == Some(self.root_stack))
    }

    /// Writes a bounded checkpoint at a completed frame. The identity must
    /// include the exact guest build and all relevant immutable game files.
    pub fn save_state(&mut self, identity: &[u8; 32], out: impl std::io::Write) -> Result<()> {
        if !self.started || !self.idle_stack()? || self.can_snapshot.call(&mut self.store, ())? == 0
        {
            return Err(wasmtime::Error::msg(
                "not a saveable WASM frame (active frame or open files)",
            ));
        }
        let clock = self.clock.now();
        let memory = self.memory.data(&self.store);
        let budget = MEMORY_LIMIT.saturating_sub(memory.len());
        let renderer = crate::render::wasm_state::capture(budget)
            .ok_or_else(|| wasmtime::Error::msg("cannot capture the WASM renderer"))?;
        state::write(
            out,
            identity,
            state::Snapshot {
                memory,
                clock,
                renderer,
            },
        )?;
        Ok(())
    }

    /// Loads a checkpoint into a fresh instance using the same game mounts.
    /// A failed in-place write makes this instance unusable; drop it on error.
    pub fn restore_state(&mut self, identity: &[u8; 32], bytes: &[u8]) -> Result<()> {
        if self.started || !self.idle_stack()? {
            return Err(wasmtime::Error::msg(
                "WASM state needs a fresh game instance",
            ));
        }
        let saved = state::read(bytes, identity)
            .ok_or_else(|| wasmtime::Error::msg("invalid or incompatible WASM state"))?;
        let page = self.memory.page_size(&self.store) as usize;
        let live = self.memory.data_size(&self.store);
        let extra = saved
            .memory
            .len()
            .checked_sub(live)
            .filter(|n| n.is_multiple_of(page))
            .ok_or_else(|| wasmtime::Error::msg("incompatible WASM memory size"))?;
        if extra != 0 {
            self.memory.grow(&mut self.store, (extra / page) as u64)?;
        }
        self.memory.write(&mut self.store, 0, saved.memory)?;
        self.started = true;
        if self.can_snapshot.call(&mut self.store, ())? == 0 {
            return Err(wasmtime::Error::msg(
                "WASM state does not contain a saveable frame",
            ));
        }
        if !crate::render::wasm_state::restore(saved.renderer) {
            return Err(wasmtime::Error::msg(
                "invalid or incompatible WASM renderer state",
            ));
        }
        self.clock.set(saved.clock);
        Ok(())
    }

    /// Pulls interleaved stereo samples at 48 kHz.
    pub fn mix(&mut self, out: &mut [f32]) -> Result<()> {
        if !out.len().is_multiple_of(2) || out.len() > AUDIO_FRAMES * 2 {
            return Err(wasmtime::Error::msg("invalid stereo output size"));
        }
        self.audio
            .call(&mut self.store, (self.audio_ptr, (out.len() / 2) as u32))?;
        let base = self.audio_ptr as usize;
        let buf = self
            .memory
            .data(&self.store)
            .get(base..base + out.len() * 4)
            .ok_or_else(|| wasmtime::Error::msg("invalid guest audio buffer"))?;
        for (sample, bytes) in out.iter_mut().zip(buf.as_chunks::<4>().0) {
            *sample = f32::from_le_bytes(*bytes);
        }
        Ok(())
    }
}

/// What a guest's refusal code means (`guest.rs`'s `EVENT_*` results, which
/// this host cannot import: that module is the WASI side only).
fn refusal(code: i32) -> &'static str {
    match code {
        -1 => "malformed event message",
        -2 => "unsupported event message version",
        -3 => "event cannot be delivered to a guest (background transition)",
        -4 => "no game is running",
        -5 => "the guest's event export panicked",
        _ => "unknown refusal code",
    }
}
