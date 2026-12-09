//! The native host of the CRuby/WASI guest (see `../README.md`).
//!
//! The guest exports a small ABI of its own (`guest/src/lib.rs`): boot, write
//! source into a scratch buffer, eval it, read the result back through guest
//! memory. This binary is that host: `wasmi` (the interpreter the sibling
//! `../wasm-rust-host` probe chose for Android) plus WASI preview 1 from
//! `wasi-common`, with stdout/stderr captured the same way.
//!
//! Usage: `host <guest.wasm> <scripts-dir>`. Exits non-zero if a check fails.

use std::any::Any;
use std::io::IoSlice;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use wasmi::{Engine, Error, Instance, Linker, Memory, Module, Store};
use wasmi_wasi::wasi_common::Error as WasiError;
use wasmi_wasi::wasi_common::file::{FdFlags, FileType, WasiFile};
use wasmi_wasi::{WasiCtx, WasiCtxBuilder};

/// `TAG_RAISE` (`ruby.h`): what a protected eval answers for an exception.
const STATE_RAISE: i32 = 6;

/// Captured stdout/stderr. Both descriptors append here, so the host can print
/// what the guest's Ruby printed (the probe keeps that separate from the
/// return path, which travels through guest memory).
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[wiggle::async_trait]
impl WasiFile for Capture {
    fn as_any(&self) -> &dyn Any {
        self
    }

    async fn get_filetype(&self) -> Result<FileType, WasiError> {
        Ok(FileType::Pipe)
    }

    async fn get_fdflags(&self) -> Result<FdFlags, WasiError> {
        Ok(FdFlags::APPEND)
    }

    async fn write_vectored<'a>(&self, bufs: &[IoSlice<'a>]) -> Result<u64, WasiError> {
        let mut out = self.0.lock().unwrap();
        let mut written = 0u64;
        for buf in bufs {
            out.extend_from_slice(&buf[..]);
            written += buf.len() as u64;
        }
        Ok(written)
    }
}

struct State {
    wasi: WasiCtx,
}

struct Guest {
    store: Store<State>,
    instance: Instance,
    memory: Memory,
    capture: Capture,
}

impl Guest {
    fn new(path: &Path) -> Result<Self, Error> {
        let bytes = std::fs::read(path)
            .map_err(|error| Error::new(format!("reading {}: {error}", path.display())))?;
        let capture = Capture::default();
        let mut builder = WasiCtxBuilder::new();
        builder.stdout(Box::new(capture.clone()));
        builder.stderr(Box::new(capture.clone()));
        let wasi = builder.build();

        // CRuby's WASI build runs deep (the Asyncify stop-unwind/re-wind loop
        // re-enters `main`, and a conservative GC walks the shadow stack);
        // wasmi's defaults (1000 frames, 1 MB of values) are too small for it.
        let mut config = wasmi::Config::default();
        config.set_max_recursion_depth(64 * 1024);
        config.set_max_stack_height(8 * 1024 * 1024);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, &bytes[..])?;
        let mut linker = Linker::new(&engine);
        wasmi_wasi::add_to_linker(&mut linker, |state: &mut State| &mut state.wasi)
            .map_err(|error| Error::new(format!("linking WASI: {error}")))?;
        let mut store = Store::new(&engine, State { wasi });
        let instance = linker.instantiate_and_start(&mut store, &module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| Error::new("the module exports no memory"))?;
        let mut guest = Self {
            store,
            instance,
            memory,
            capture,
        };
        // A reactor runs its constructors here, before any Ruby exists.
        guest.call0("_initialize")?;
        Ok(guest)
    }

    fn call0(&mut self, name: &str) -> Result<(), Error> {
        let function = self
            .instance
            .get_typed_func::<(), ()>(&self.store, name)
            .map_err(|error| Error::new(format!("export {name:?}: {error}")))?;
        function.call(&mut self.store, ())
    }

    fn i32_call(&mut self, name: &str) -> Result<i32, Error> {
        let function = self
            .instance
            .get_typed_func::<(), i32>(&self.store, name)
            .map_err(|error| Error::new(format!("export {name:?}: {error}")))?;
        function.call(&mut self.store, ())
    }

    fn usize_call(&mut self, name: &str) -> Result<u32, Error> {
        // wasm32-unknown-wasi: `usize` is an i32 on the wire.
        let value = self.i32_call(name)?;
        Ok(value as u32)
    }

    fn i32_arg_call(&mut self, name: &str, argument: i32) -> Result<i32, Error> {
        let function = self
            .instance
            .get_typed_func::<i32, i32>(&self.store, name)
            .map_err(|error| Error::new(format!("export {name:?}: {error}")))?;
        function.call(&mut self.store, argument)
    }

    /// Boots CRuby and defines the classes.
    fn boot(&mut self) -> Result<i32, Error> {
        match self.i32_call("susanoo_boot")? {
            0 => self.i32_call("susanoo_register"),
            status => Ok(status),
        }
    }

    /// One host step: copy `source` into the guest's scratch buffer and eval.
    fn eval(&mut self, source: &str) -> Result<i32, Error> {
        let capacity = self.usize_call("susanoo_scratch_capacity")?;
        let source = source.as_bytes();
        if source.len() > capacity as usize {
            return Err(Error::new(format!(
                "source is {} bytes, the guest buffer holds {capacity}",
                source.len()
            )));
        }
        let scratch = self.usize_call("susanoo_scratch_ptr")?;
        self.memory
            .write(&mut self.store, scratch as usize, source)
            .map_err(|error| Error::new(format!("writing the source: {error}")))?;
        self.i32_arg_call("susanoo_eval", source.len() as i32)
    }

    fn u32_arg_call(&mut self, name: &str, argument: u32) -> Result<(), Error> {
        let function = self
            .instance
            .get_typed_func::<u32, ()>(&self.store, name)
            .map_err(|error| Error::new(format!("export {name:?}: {error}")))?;
        function.call(&mut self.store, argument)
    }

    /// One frame: the host's buttons, then the guest's own step.
    fn frame(&mut self, buttons: u32) -> Result<String, Error> {
        self.u32_arg_call("susanoo_set_buttons", buttons)?;
        let state = self.eval("Susanoo::Frame.step")?;
        if state != 0 {
            return Err(Error::new(format!("step failed: state {state}")));
        }
        self.result()
    }

    /// The whole linear memory (a save state of the guest).
    fn snapshot(&mut self) -> Vec<u8> {
        self.memory.data(&self.store).to_vec()
    }

    /// Loads a memory image into this (fresh) instance, growing it if needed.
    fn restore(&mut self, image: &[u8]) -> Result<(), Error> {
        let page = 65536usize;
        let needed = image.len().div_ceil(page) as u64;
        let have = self.memory.size(&self.store);
        if needed > have {
            self.memory
                .grow(&mut self.store, needed - have)
                .map_err(|error| Error::new(format!("growing memory: {error}")))?;
        }
        self.memory
            .write(&mut self.store, 0, image)
            .map_err(|error| Error::new(format!("restoring memory: {error}")))?;
        Ok(())
    }

    /// The Asyncify state the guest's instrumentation reports (0 = normal).
    fn asyncify_state(&mut self) -> i32 {
        self.i32_call("asyncify_get_state").unwrap_or(-99)
    }

    /// The string result of the last eval, read over guest memory.
    fn result(&mut self) -> Result<String, Error> {
        let pointer = self.usize_call("susanoo_result_ptr")?;
        let length = self.usize_call("susanoo_result_len")?;
        let data = self.memory.data(&self.store);
        let start = pointer as usize;
        let end = start + length as usize;
        let bytes = data
            .get(start..end)
            .ok_or_else(|| Error::new("the result is outside the guest's memory"))?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    /// Everything the guest printed to stdout/stderr so far.
    fn printed(&self) -> String {
        self.capture.text()
    }
}

fn script(dir: &Path, name: &str) -> Result<String, Error> {
    let path: PathBuf = dir.join(name);
    std::fs::read_to_string(&path)
        .map_err(|error| Error::new(format!("reading {}: {error}", path.display())))
}

/// One check line: `FAIL` keeps going so the report names every failure.
struct Report {
    failures: usize,
}

impl Report {
    fn check(&mut self, what: &str, ok: bool, detail: &str) {
        if ok {
            println!("ok    {what}: {detail}");
        } else {
            self.failures += 1;
            println!("FAIL  {what}: {detail}");
        }
    }
}

/// The buttons of each frame of the frame probe: RIGHT (6) twice, then UP (8).
fn frame_buttons(frame: u32) -> u32 {
    match frame {
        2 | 3 => 1 << 6,
        7 => 1 << 8,
        _ => 0,
    }
}

/// The frame probe: `control` runs 12 frames in one process, `save` writes a
/// memory image after frame 5, `resume` loads it in this fresh process.
fn frames(module: &Path, scripts: &Path, mode: &str, image: &Path) -> Result<(), Error> {
    let source = script(scripts, "frame.rb")?;
    let mut guest = Guest::new(module)?;
    if mode != "resume" {
        let status = guest.boot()?;
        if status != 0 {
            return Err(Error::new(format!("boot failed: {status}")));
        }
        if guest.eval(&format!("{source}\n\"ok\""))? != 0 {
            return Err(Error::new("the frame preload failed"));
        }
        // `start` builds the game's fiber; the loop runs only on `step`.
        if guest.eval("Susanoo::Frame.start; \"ok\"")? != 0 {
            return Err(Error::new("the game fiber failed to start"));
        }
    } else {
        let data = std::fs::read(image)
            .map_err(|error| Error::new(format!("reading {}: {error}", image.display())))?;
        guest.restore(&data)?;
    }
    let first = if mode == "resume" { 6 } else { 1 };
    let last = if mode == "save" { 5 } else { 12 };
    for frame in first..=last {
        let record = guest.frame(frame_buttons(frame))?;
        println!("{frame}:{record}");
    }
    if mode == "save" {
        std::fs::write(image, guest.snapshot())
            .map_err(|error| Error::new(format!("writing {}: {error}", image.display())))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() == 5 {
        let mode = arguments[3].as_str();
        let image = PathBuf::from(&arguments[4]);
        return match frames(
            Path::new(&arguments[1]),
            Path::new(&arguments[2]),
            mode,
            &image,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("frames {mode}: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.len() != 3 {
        eprintln!("usage: {} <guest.wasm> <scripts-dir>", arguments[0]);
        return ExitCode::FAILURE;
    }
    let module = Path::new(&arguments[1]);
    let scripts = Path::new(&arguments[2]);

    let table_script = match script(scripts, "table.rb") {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let raise_script = match script(scripts, "raise.rb") {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let after_raise_script = match script(scripts, "after_raise.rb") {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };

    let mut guest = match Guest::new(module) {
        Ok(guest) => guest,
        Err(error) => {
            eprintln!("instantiating {}: {error}", module.display());
            return ExitCode::FAILURE;
        }
    };
    let mut report = Report { failures: 0 };

    match guest.boot() {
        Ok(state) => report.check(
            "boot",
            state == 0 && guest.printed().is_empty(),
            &format!(
                "state={state} printed={:?} ({})",
                guest.printed(),
                module.display()
            ),
        ),
        Err(error) => {
            eprintln!("boot failed: {error}");
            return ExitCode::FAILURE;
        }
    }

    match guest.eval("GC.start; 'collected'") {
        Ok(0) => report.check(
            "GC",
            guest.result().as_deref().ok() == Some("collected") && guest.asyncify_state() == 0,
            "explicit collection returns to the host",
        ),
        other => report.check("GC", false, &format!("{other:?}")),
    }

    // The class itself: the real `Table` of susanoo-ruby, not a fixture.
    let expected = EXPECTED_TABLE;
    match guest.eval(&table_script) {
        Ok(state) => match guest.result() {
            Ok(result) => report.check(
                "table.rb",
                state == 0 && result == expected,
                &format!("state={state} result={result:?} expected={expected:?}"),
            ),
            Err(error) => report.check("table.rb", false, &format!("result: {error}")),
        },
        Err(error) => report.check("table.rb", false, &format!("eval: {error}")),
    }

    // An unrescued Ruby exception: the class raises through the guest's
    // Asyncify setjmp/longjmp, and the host sees `TAG_RAISE`.
    match guest.eval(&raise_script) {
        Ok(state) => report.check(
            "raise.rb",
            state == STATE_RAISE,
            &format!("state={state} (expected {STATE_RAISE}, TAG_RAISE)"),
        ),
        Err(error) => report.check("raise.rb", false, &format!("eval: {error}")),
    }

    // ... and the VM is still usable afterwards: the rewind half of the same
    // machinery. This is the check a stubbed setjmp would fail.
    match guest.eval(&after_raise_script) {
        Ok(state) => match guest.result() {
            Ok(result) => report.check(
                "after_raise.rb",
                state == 0 && result == EXPECTED_AFTER_RAISE,
                &format!("state={state} result={result:?}"),
            ),
            Err(error) => report.check("after_raise.rb", false, &format!("result: {error}")),
        },
        Err(error) => report.check("after_raise.rb", false, &format!("eval: {error}")),
    }

    let printed = guest.printed();
    if !printed.is_empty() {
        println!("--- guest stdout/stderr ---\n{printed}--- end ---");
    }

    if report.failures == 0 {
        println!("guest probe: every check passed");
        ExitCode::SUCCESS
    } else {
        println!("guest probe: {} check(s) failed", report.failures);
        ExitCode::FAILURE
    }
}

/// What `scripts/table.rb` must answer, byte for byte: Ruby's version and
/// platform (the pinned upstream `wasm32-wasi` build), that the method comes
/// from the linked Rust class and has no Ruby source, and the `Table`
/// behaviour the class's own tests pin (`x` fastest, clamping to 0, `nil`
/// outside, `resize` keeping what still fits, `[]=` returning its value).
const EXPECTED_TABLE: &str = "3.4.1|wasm32-wasi|true|2,3,1|7|nil|nil|nil|9|9|0";

/// What `scripts/after_raise.rb` must answer: a fresh table after the raise.
const EXPECTED_AFTER_RAISE: &str = "alive|1,1,1|5|sprite";
