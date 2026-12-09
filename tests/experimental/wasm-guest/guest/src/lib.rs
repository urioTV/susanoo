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

use std::ffi::c_int;
use std::panic::{AssertUnwindSafe, catch_unwind};

use magnus::Ruby;
use susanoo_ruby::engine::{self, EngineRuby};
use susanoo_ruby::value_records::HOST_VALUES;

// ---------------------------------------------------------------------------
// The classes
// ---------------------------------------------------------------------------

/// The engine's answer the value classes read while they define themselves:
/// this guest is RGSS3, as `docs/rust-engine.md`'s native engine can be.
unsafe extern "C" fn rgss_version() -> c_int {
    3
}

static ENGINE: EngineRuby = EngineRuby { rgss_version };

/// Defines the classes, as `crate::define` does on the native side — the same
/// order, minus the classes whose objects a WASI guest does not have.
fn define_classes() -> Result<(), String> {
    susanoo_ruby::values::install(&HOST_VALUES);
    engine::install(&ENGINE);
    // SAFETY: the VM is up and this is the thread that owns it.
    let ruby = unsafe { Ruby::get_unchecked() };
    susanoo_ruby::exceptions::define(&ruby, 3).map_err(|error| error.to_string())?;
    susanoo_ruby::define_values(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::etc::define(&ruby).map_err(|error| error.to_string())?;
    susanoo_ruby::table::define(&ruby).map_err(|error| error.to_string())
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
