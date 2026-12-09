//! The WASI guest: CRuby 3.4 for `wasm32-wasip1` with the **real** `Table` of
//! [`susanoo_ruby`] defined into it.
//!
//! This is not a second RGSS API. The Ruby class, its methods, its argument
//! rules and the `Table` object it wraps are the ones the native engine uses:
//! [`susanoo_ruby::table`], [`susanoo_ruby::binding`] and
//! [`susanoo_scene::Table`], compiled unchanged for the WASI target. What this
//! file adds is the two things a guest needs and the engine does not have:
//!
//! - [`GuestValues`], the guest's storage of the value objects. On the native
//!   side that is the host (`crates/susanoo-app/src/values_host.rs`, over
//!   `etc_host` and `susanoo_scene::Table`); a WASI guest has no host process
//!   with device objects, so it boxes the same `susanoo_scene::Table`. Only
//!   `Table` is stored: the probe defines `Table`'s methods and no other
//!   value class's.
//! - the CRuby bring-up and the small C ABI the host drives (below).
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

use magnus::Ruby;
use susanoo_ruby::engine::{self, EngineRuby, Kind};
use susanoo_ruby::values::{Handle, ValueObjects};
use susanoo_scene::Table;

// ---------------------------------------------------------------------------
// The classes
// ---------------------------------------------------------------------------

/// The engine's answer the value classes read while they define themselves:
/// this guest is RGSS3, as `docs/rust-engine.md`'s native engine can be.
unsafe extern "C" fn rgss_version() -> c_int {
    3
}

static ENGINE: EngineRuby = EngineRuby { rgss_version };

/// The guest's storage for `Color`, `Tone`, `Rect` and `Table`.
///
/// The native implementation is `susanoo-app`'s `values_host`; this one is the
/// same trait over the same production object (`susanoo_scene::Table`) and
/// nothing else, because the guest defines no `Color`, `Tone` or `Rect`
/// methods (`etc::define` is not called). Their entries answer what the
/// native host answers for a `Table` (no channels, no bytes), and `make`
/// answers `None` for them: the classes exist so `Table`'s identity is the
/// usual one, they hold no object and every method they lack raises
/// `NoMethodError`, which is the honest state of this step.
struct GuestValues;

static GUEST_VALUES: GuestValues = GuestValues;

/// The `Table` behind a handle, read-only.
///
/// # Safety
/// `object` is a live handle of the `Table` class (the `ValueObjects`
/// contract) and nothing writes to it meanwhile.
unsafe fn table_ref<'a>(object: Handle) -> &'a Table {
    debug_assert_eq!(object.kind(), Kind::Table, "a Table handle");
    // SAFETY: the caller's contract.
    unsafe { &*object.raw().cast::<Table>() }
}

/// The `Table` behind a handle, mutably.
///
/// # Safety
/// As [`table_ref`], and nothing else holds a reference to it.
unsafe fn table_mut<'a>(object: Handle) -> &'a mut Table {
    debug_assert_eq!(object.kind(), Kind::Table, "a Table handle");
    // SAFETY: the caller's contract.
    unsafe { &mut *object.raw().cast::<Table>() }
}

/// A new boxed table: the box the typed data of the Ruby object owns.
fn boxed(table: Table) -> *mut c_void {
    Box::into_raw(Box::new(table)).cast()
}

impl ValueObjects for GuestValues {
    fn channel(&self, _object: Handle, _index: i32) -> f64 {
        // A Table has no channels; the native host answers 0.0 for it too.
        0.0
    }

    fn set_channel(&self, _object: Handle, _index: i32, _value: f64) {}

    fn set_all(&self, _object: Handle, _values: [f64; 4]) {}

    fn assign(&self, object: Handle, other: Handle) {
        // SAFETY: two live Table handles. A table may be assigned to itself,
        // so `other` is cloned before `object` is written.
        let source = unsafe { table_ref(other) }.clone();
        unsafe { table_mut(object).assign(source) };
    }

    fn make(&self, kind: Kind, values: Option<[f64; 4]>) -> Option<Handle> {
        if kind != Kind::Table {
            return None;
        }
        let [x, y, z, _] = values.unwrap_or([0.0; 4]);
        let raw = boxed(Table::new(x as i32, y as i32, z as i32));
        // SAFETY: a fresh box, owned by the Ruby object that adopts it.
        unsafe { Handle::from_raw(Kind::Table, raw) }
    }

    fn copy(&self, other: Handle) -> Option<Handle> {
        if other.kind() != Kind::Table {
            return None;
        }
        // SAFETY: a live Table handle; the clone is a fresh box.
        let raw = boxed(unsafe { table_ref(other) }.clone());
        // SAFETY: as in `make`.
        unsafe { Handle::from_raw(Kind::Table, raw) }
    }

    fn equal(&self, one: Handle, other: Handle) -> bool {
        if one.kind() != Kind::Table || other.kind() != Kind::Table {
            return false;
        }
        // SAFETY: two live Table handles, both read.
        unsafe { table_ref(one) == table_ref(other) }
    }

    fn rect_empty(&self, _object: Handle) {}

    unsafe fn destroy(&self, object: Handle) {
        debug_assert_eq!(object.kind(), Kind::Table, "a Table handle");
        // SAFETY: the caller's contract: an owned box, released once.
        drop(unsafe { Box::from_raw(object.raw().cast::<Table>()) });
    }

    fn marshal_size(&self, _object: Handle) -> i32 {
        // The Marshal form of a Table is `susanoo_core::rgss_data`'s, and that
        // crate is not wasm-clean yet (`pathcache` uses `std::os::unix` and
        // threads). A size of 0 with a failing write is what makes `_dump`
        // raise the class's own `MKXPError` instead of writing a wrong form.
        0
    }

    fn marshal_write(&self, _object: Handle, _out: &mut [u8]) -> i32 {
        -1
    }

    fn marshal_read(&self, _kind: Kind, _data: &[u8]) -> Option<Handle> {
        None
    }

    fn table_get(&self, table: Handle, x: i32, y: i32, z: i32) -> i16 {
        // SAFETY: a live Table handle.
        unsafe { table_ref(table) }.get(x, y, z)
    }

    fn table_set(&self, table: Handle, value: i32, x: i32, y: i32, z: i32) {
        // SAFETY: a live Table handle; the class narrowed the value to i16
        // exactly as the C++ did (`NUM2INT` then the `i16` field).
        unsafe { table_mut(table) }.set(value as i16, x, y, z);
    }

    fn table_size(&self, table: Handle) -> [i32; 3] {
        // SAFETY: a live Table handle.
        unsafe { table_ref(table) }.size()
    }

    fn table_resize(&self, table: Handle, x: i32, y: i32, z: i32) {
        // SAFETY: a live Table handle.
        unsafe { table_mut(table) }.resize(x, y, z);
    }
}

/// Defines the classes, as `crate::define` does on the native side — the same
/// order, minus the classes whose objects a WASI guest does not have.
fn define_classes() -> Result<(), String> {
    susanoo_ruby::values::install(&GUEST_VALUES);
    engine::install(&ENGINE);
    // SAFETY: the VM is up and this is the thread that owns it.
    let ruby = unsafe { Ruby::get_unchecked() };
    susanoo_ruby::exceptions::define(&ruby, 3).map_err(|error| error.to_string())?;
    susanoo_ruby::typed::define_values(&ruby).map_err(|error| error.to_string())?;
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
