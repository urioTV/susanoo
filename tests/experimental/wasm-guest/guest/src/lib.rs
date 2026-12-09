//! The WASI guest: CRuby 3.4 for `wasm32-wasip1` with the **real** `Table` of
//! [`susanoo_ruby`] defined into it.
//!
//! This is not a second RGSS API. The Ruby class, its methods, its argument
//! rules and the `Table` object it wraps are the ones the native engine uses:
//! [`susanoo_ruby::table`], [`susanoo_ruby::binding`] and
//! [`susanoo_scene::Table`], compiled unchanged for the WASI target. What this
//! file adds is the two things a guest needs and the engine does not have:
//!
//! The guest and native engine share the same records and Marshal adapter.
//! `entry.c` supplies the small protected C ABI the host drives.
//!
//! # The ABI (read by `tests/experimental/wasm-guest/host`)
//!
//! | export | meaning |
//! | --- | --- |
//! | `susanoo_boot` / `susanoo_register` | initialize CRuby, then register classes; 0 = success |
//! | `susanoo_scratch_ptr` / `_capacity` | the guest buffer the host writes source into |
//! | `susanoo_eval(len)` | evaluate the first `len` bytes of the scratch buffer; Ruby's `TAG_*` state |
//! | `susanoo_result_ptr` / `_len` | the string returned by the last successful eval |
//! | `_initialize` | the reactor constructor (wasm-ld's reactor entry) |
//!
//! # Why every entry runs inside `rb_wasm_rt_start`
//!
//! CRuby's WASI port implements `setjmp`/`longjmp` with Binaryen's Asyncify
//! (`wasm/setjmp.c`): capturing a tag unwinds the wasm stack to the root and
//! rewinds it, and `wasm/runtime.c`'s `rb_wasm_rt_start` is the loop that
//! performs stop-unwind/re-wind. It must therefore be the frame the host's
//! call ends in — calling `ruby_init` or `rb_eval_string_protect` directly
//! from an export would let the unwind leave the module, where no host code
//! can rewind it. The entry points live in `entry.c`; the evaluator does not
//! keep a Rust payload or an outstanding Rust borrow across a Ruby unwind.

#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::{c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

use magnus::Ruby;
use susanoo_ruby::bitmap::{Reply, Request};
use susanoo_ruby::engine::{self, EngineRuby};
use susanoo_ruby::scene_records::{self as scene, SceneEnvironment};
mod tables;

use tables as devices;

use susanoo_ruby::value_records::HOST_VALUES;
use susanoo_scene::{scene::Scene, tilemap::AtlasOp};

// ---------------------------------------------------------------------------
// The classes
// ---------------------------------------------------------------------------

/// The engine's answer the value classes read while they define themselves:
/// this guest is RGSS3, as `docs/rust-engine.md`'s native engine can be.
unsafe extern "C" fn rgss_version() -> c_int {
    3
}

static ENGINE: EngineRuby = EngineRuby { rgss_version };
static SCREEN: AtomicPtr<Scene> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_TEXTURE: AtomicI32 = AtomicI32::new(1);
struct Headless;

impl SceneEnvironment for Headless {
    fn screen_record(&self) -> *mut c_void {
        SCREEN.load(Ordering::Relaxed).cast()
    }
    fn screen_size(&self) -> [i32; 2] {
        [640, 480]
    }
    fn new_texture(&self) -> i32 {
        NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed)
    }
    fn free_texture(&self, _id: i32) {}
    fn max_texture(&self) -> i32 {
        4096
    }
    fn atlas(&self, _ops: &[AtlasOp]) {}
    fn bitmap(&self, _id: i32, _packet: &Request) -> Result<Reply, String> {
        Err("bitmap device is not connected in this probe".into())
    }
    fn smooth_scaling(&self) -> [i32; 2] {
        [0, 0]
    }
    fn framebuffer_scaling(&self) -> f64 {
        1.0
    }
    fn log(&self, message: &str) {
        eprintln!("{message}");
    }
}

/// Defines the selected production classes, sharing their scene records with
/// the native engine. The device services above are intentionally headless.
fn define_classes() -> Result<(), String> {
    // SAFETY: this is a fresh guest VM; its screen record owns its lifetime.
    let screen = unsafe { (scene::HOST_SCENE.scene_create)(std::ptr::null_mut()) };
    if screen.is_null() {
        return Err("could not create the screen record".into());
    }
    SCREEN.store(screen, Ordering::Relaxed);
    unsafe { (scene::HOST_SCENE.scene_set_rect)(screen, 0, 0, 640, 480) };
    scene::install_environment(&Headless);
    susanoo_ruby::scene::install(&scene::HOST_SCENES);
    susanoo_ruby::sprite::install(&scene::HOST_SPRITES);
    susanoo_ruby::plane::install(&scene::HOST_PLANES);
    susanoo_ruby::viewport::install(&scene::HOST_VIEWPORTS);
    susanoo_ruby::window::install(&scene::HOST_WINDOWS);
    susanoo_ruby::tilemap::install(&scene::HOST_TILEMAPS);
    devices::install();
    susanoo_ruby::values::install(&HOST_VALUES);
    engine::install(&ENGINE);
    // SAFETY: the VM is up and this is the thread that owns it.
    let ruby = unsafe { Ruby::get_unchecked() };
    susanoo_ruby::exceptions::define(&ruby, 3).map_err(|error| error.to_string())?;
    susanoo_ruby::define_values(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::etc::define(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::table::define(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::scene::define(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::graphics::define(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::input::define(&ruby).map_err(|error| error.to_string())
}

/// The held buttons of the next frame (the probe drives `Input` per frame).
#[unsafe(no_mangle)]
pub extern "C" fn susanoo_set_buttons(bits: u32) {
    devices::set_buttons(bits);
}

#[unsafe(no_mangle)]
pub extern "C" fn susanoo_guest_define_classes() -> c_int {
    match catch_unwind(AssertUnwindSafe(define_classes)) {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            eprintln!("guest: defining the classes failed: {message}");
            1
        }
        Err(_) => {
            eprintln!("guest: defining the classes panicked");
            2
        }
    }
}
