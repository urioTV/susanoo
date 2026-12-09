//! The native host of the pinned Ruby/WASI reactor.
//!
//! This is the Rust stand-in for `@ruby/wasm-wasi`'s JavaScript glue: it
//! instantiates the same `ruby+stdlib.wasm` in an in-process interpreter
//! (`wasmi`), supplies WASI preview 1 from `wasi-common` (no hand-written
//! shim), and drives the guest through the same canonical-ABI exports the JS
//! binding uses:
//!
//! * `ruby-init: func(args: list<string>) -> ()` — boot CRuby;
//! * `rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>`
//!   — one host step = one frame;
//! * `cabi_realloc` for the argument buffers.
//!
//! The guest also imports the `js` extension (`rb-js-abi-host`) and the
//! `canonical_abi` resource helpers for `rb-abi-value`. Those are linked as
//! stubs that trap and record the call: the fixture never uses the JS bridge,
//! and a trap names exactly which import a future slice would have to
//! implement.

use std::any::Any;
use std::io::IoSlice;
use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wasmi::{Caller, Engine, Error, Instance, Linker, Memory, Module, Store, TypedFunc};
use wasmi_wasi::wasi_common::Error as WasiError;
use wasmi_wasi::wasi_common::file::{FdFlags, FileType, WasiFile};
use wasmi_wasi::{WasiCtx, WasiCtxBuilder};

use crate::manifest::Resource;

/// The canonical-ABI eval export. The guest returns a pointer to
/// `{handle, status}` (two little-endian i32s).
pub const EVAL: &str =
    "rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>";

const RUBY_INIT: &str = "ruby-init: func(args: list<string>) -> ()";
const DROP_RB_VALUE: &str = "canonical_abi_drop_rb-abi-value";

/// Captured stdout/stderr bytes. `fd_write` on fd 1 and fd 2 both append here;
/// the probe reads the whole buffer as the guest's program output, exactly like
/// the JavaScript probe's `ConsoleStdout`.
#[derive(Clone, Default)]
pub struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    pub fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes()).into_owned()
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// Everything written since `mark` (used to attribute output to one call).
    pub fn since(&self, mark: usize) -> String {
        let buf = self.0.lock().unwrap();
        let from = mark.min(buf.len());
        String::from_utf8_lossy(&buf[from..]).into_owned()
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

/// The store data: WASI's context plus the little that a native host keeps.
pub struct State {
    wasi: WasiCtx,
    /// Host side of `canonical_abi::resource_*rb-abi-value`: ids the guest's
    /// resource slab refers to. The fixture passes no handles to the guest, so
    /// this stays empty; it exists so the imports can be linked faithfully.
    rb_values: Vec<u32>,
    /// Every `rb-js-abi-host` import the guest actually called, in order.
    js_calls: Vec<&'static str>,
}

/// One guest instance: the store, the memory, the ABI handles.
pub struct Guest {
    store: Store<State>,
    instance: Instance,
    memory: Memory,
    capture: Capture,
    wasm: String,
    wasm_sha256: String,
    module_imports: usize,
    module_exports: usize,
}

/// What the host pins a snapshot to (besides the raw memory image).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    pub name: String,
    pub format_version: u32,
    pub wasm: String,
    pub wasm_sha256: String,
    pub module_imports: usize,
    pub module_exports: usize,
    pub mem_pages: u64,
    pub mem_bytes: usize,
    pub mem_sha256: String,
    pub asyncify_state: i32,
    pub ruby_version: String,
    pub step: u32,
    pub suspend: String,
    pub resources: Vec<Resource>,
    pub resource_ids_held_by_guest: Vec<u32>,
}

impl SnapshotMeta {
    /// Everything that is not known before the guest runs.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            format_version: 1,
            wasm: String::new(),
            wasm_sha256: String::new(),
            module_imports: 0,
            module_exports: 0,
            mem_pages: 0,
            mem_bytes: 0,
            mem_sha256: String::new(),
            asyncify_state: 0,
            ruby_version: String::new(),
            step: 0,
            suspend: String::new(),
            resources: Vec::new(),
            resource_ids_held_by_guest: Vec::new(),
        }
    }
}

fn json_escape(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

impl Guest {
    /// Compile and instantiate the module, run the reactor's `_initialize`, and
    /// (unless this is a restore) boot CRuby with `ruby-init`.
    pub fn boot(wasm: &Path, init_ruby: bool) -> Result<Self, Error> {
        let bytes = std::fs::read(wasm)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", wasm.display())))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let wasm_sha256 = format!("{:x}", hasher.finalize());

        let capture = Capture::default();
        let mut builder = WasiCtxBuilder::new();
        builder.stdout(Box::new(capture.clone()));
        builder.stderr(Box::new(capture.clone()));
        let wasi = builder.build();

        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..])?;
        let module_imports = module.imports().count();
        let module_exports = module.exports().count();

        let mut linker = Linker::new(&engine);
        wasmi_wasi::add_to_linker(&mut linker, |state: &mut State| &mut state.wasi)
            .map_err(|e| Error::new(format!("linking WASI: {e}")))?;
        link_stubs(&mut linker)?;

        let state = State {
            wasi,
            rb_values: Vec::new(),
            js_calls: Vec::new(),
        };
        let mut store = Store::new(&engine, state);
        let instance = linker.instantiate_and_start(&mut store, &module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| Error::new("the module exports no memory"))?;

        let mut guest = Self {
            store,
            instance,
            memory,
            capture,
            wasm: wasm.display().to_string(),
            wasm_sha256,
            module_imports,
            module_exports,
        };
        // A reactor runs its constructor here, before any Ruby exists.
        guest.call0("_initialize")?;
        if init_ruby {
            guest.ruby_init(&["ruby.wasm", "-EUTF-8", "-e_=0"])?;
        }
        Ok(guest)
    }

    fn typed<Params, Results>(&self, name: &str) -> Result<TypedFunc<Params, Results>, Error>
    where
        Params: wasmi::WasmParams,
        Results: wasmi::WasmResults,
    {
        self.instance
            .get_typed_func::<Params, Results>(&self.store, name)
            .map_err(|e| Error::new(format!("export {name:?}: {e}")))
    }

    fn call0(&mut self, name: &str) -> Result<(), Error> {
        let func = self.typed::<(), ()>(name)?;
        func.call(&mut self.store, ())?;
        Ok(())
    }

    /// `cabi_realloc(0, 0, align, len)`: ask the guest for `len` bytes.
    fn alloc(&mut self, len: usize, align: usize) -> Result<u32, Error> {
        let realloc = self.typed::<(i32, i32, i32, i32), i32>("cabi_realloc")?;
        let ptr = realloc.call(&mut self.store, (0, 0, align as i32, len as i32))?;
        if ptr == 0 {
            return Err(Error::new("cabi_realloc returned 0"));
        }
        Ok(ptr as u32)
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        self.memory
            .write(&mut self.store, offset as usize, bytes)
            .map_err(|e| Error::new(format!("guest memory write: {e}")))
    }

    fn write_i32(&mut self, offset: u32, value: i32) -> Result<(), Error> {
        self.write(offset, &value.to_le_bytes())
    }

    fn read_i32(&self, offset: u32) -> i32 {
        let data = self.memory.data(&self.store);
        let at = offset as usize;
        i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
    }

    /// Copy a UTF-8 string into guest memory; returns `(ptr, len)`.
    fn copy_str(&mut self, text: &str) -> Result<(i32, i32), Error> {
        let ptr = self.alloc(text.len(), 1)?;
        self.write(ptr, text.as_bytes())?;
        Ok((ptr as i32, text.len() as i32))
    }

    /// `ruby-init`: the guest reads a `list<string>` as `(ptr, len)` pairs and
    /// builds a C `argv` from them, so each entry must be NUL-terminated —
    /// `@ruby/wasm-wasi` appends the `\0` in its glue and so does this host.
    /// Without it the argument and the encoding name it selects are read past
    /// their end (`unknown encoding name - UTF-8`).
    pub fn ruby_init(&mut self, args: &[&str]) -> Result<(), Error> {
        let args: Vec<String> = args.iter().map(|arg| format!("{arg}\0")).collect();
        let vec = self.alloc(args.len() * 8, 4)?;
        for (i, arg) in args.iter().enumerate() {
            let (ptr, len) = self.copy_str(arg)?;
            let base = vec + (i as u32) * 8;
            self.write_i32(base, ptr)?;
            self.write_i32(base + 4, len)?;
        }
        let func = self.typed::<(i32, i32), ()>(RUBY_INIT)?;
        func.call(&mut self.store, (vec as i32, args.len() as i32))?;
        Ok(())
    }

    /// The frame step: one fresh program, through `rb-eval-string-protect`.
    ///
    /// Ruby's own exceptions are reported through the returned status word and
    /// printed with their backtrace by the wrapper below; a wasm trap is an
    /// `Error` from the call.
    pub fn eval(&mut self, source: &str, file: &str, line: u32) -> Result<(), Error> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(source);
        // `#{}` in the game's source must not interpolate in the wrapper, hence
        // the base64 round-trip: the wrapper decodes, then evaluates.
        // `STDOUT.sync` is only set by the guest's own boot file, so the
        // wrapper flushes explicitly: a Ruby exception must not lose the lines
        // that explain it.
        let wrapped = format!(
            "begin\n  TOPLEVEL_BINDING.eval({b64:?}.unpack1(\"m0\"), {}, {line})\n\
             rescue Exception => e\n  \
             puts \"RUBY-ERROR: #{{e.class}}: #{{e.message}}\"\n  \
             puts e.backtrace.first(12).map {{ |l| \"  at #{{l}}\" }}.join(\"\\n\")\n  \
             STDOUT.flush\n  \
             raise\nensure\n  STDOUT.flush\nend",
            json_escape(file),
        );
        let mark = self.capture.len();
        let (ptr, len) = self.copy_str(&wrapped)?;
        let func = self.typed::<(i32, i32), i32>(EVAL)?;
        let ret = func.call(&mut self.store, (ptr, len))?;
        let handle = self.read_i32(ret as u32);
        let status = self.read_i32(ret as u32 + 4);
        // Release the guest-side resource the return value holds.
        let drop = self.typed::<i32, ()>(DROP_RB_VALUE)?;
        drop.call(&mut self.store, handle)?;
        if status != 0 {
            return Err(Error::new(format!(
                "guest raised in {file}:{line} (status={status}); output since the call:\n{}",
                self.capture.since(mark)
            )));
        }
        Ok(())
    }

    /// Eval and read the value back as a Ruby string **through the canonical
    /// ABI** (`rstring-ptr` + `cabi_post_rstring-ptr`), not through stdout.
    ///
    /// This is the frame-result path the JavaScript probe could not test: it
    /// printed the record instead, because its low-level ABI layer cannot read
    /// the returned `rb-abi-value` without more glue. Here the host owns that
    /// glue, so a step can hand its record straight to Rust.
    pub fn eval_string(&mut self, source: &str, file: &str, line: u32) -> Result<String, Error> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(source);
        let wrapped = format!(
            "TOPLEVEL_BINDING.eval({b64:?}.unpack1(\"m0\"), {}, {line})",
            json_escape(file),
        );
        let mark = self.capture.len();
        let (ptr, len) = self.copy_str(&wrapped)?;
        let func = self.typed::<(i32, i32), i32>(EVAL)?;
        let ret = func.call(&mut self.store, (ptr, len))?;
        let handle = self.read_i32(ret as u32);
        let status = self.read_i32(ret as u32 + 4);
        if status != 0 {
            let drop = self.typed::<i32, ()>(DROP_RB_VALUE)?;
            drop.call(&mut self.store, handle)?;
            return Err(Error::new(format!(
                "guest raised in {file}:{line} (status={status}); output since the call:\n{}",
                self.capture.since(mark)
            )));
        }
        let string_ptr =
            self.typed::<i32, i32>("rstring-ptr: func(value: handle<rb-abi-value>) -> string")?;
        let ret = string_ptr.call(&mut self.store, handle)?;
        let text = {
            let data = self.memory.data(&self.store);
            let at = ret as usize;
            let ptr = i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
            let len = i32::from_le_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]);
            let start = ptr as usize;
            let end = start + len as usize;
            String::from_utf8_lossy(&data[start..end]).into_owned()
        };
        let post = self.typed::<i32, ()>("cabi_post_rstring-ptr")?;
        post.call(&mut self.store, ret)?;
        let drop = self.typed::<i32, ()>(DROP_RB_VALUE)?;
        drop.call(&mut self.store, handle)?;
        Ok(text)
    }

    pub fn eval_file(&mut self, path: &Path, label: &str) -> Result<(), Error> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", path.display())))?;
        self.eval(&source, label, 1)
    }

    pub fn memory_bytes(&self) -> Vec<u8> {
        self.memory.data(&self.store).to_vec()
    }

    pub fn memory_pages(&self) -> u64 {
        self.memory.data_size(&self.store) as u64 / 65536
    }

    pub fn asyncify_state(&mut self) -> i32 {
        let Ok(func) = self.typed::<(), i32>("asyncify_get_state") else {
            return -1;
        };
        func.call(&mut self.store, ()).unwrap_or(-1)
    }

    /// Restore guest linear memory into this (already instantiated, Ruby not
    /// initialised) instance. The stack pointer and the asyncify globals are
    /// reproduced because a frame boundary leaves them at their entry values:
    /// the wasm stack is empty and the asyncify state is 0.
    pub fn restore_memory(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let pages = bytes.len() as u64 / 65536;
        let current = self.memory_pages();
        if pages > current {
            self.memory
                .grow(&mut self.store, pages - current)
                .map_err(|e| Error::new(format!("guest memory grow: {e}")))?;
        }
        self.memory
            .write(&mut self.store, 0, bytes)
            .map_err(|e| Error::new(format!("guest memory restore: {e}")))
    }

    pub fn ruby_version(&self) -> String {
        for line in self.capture.text().lines() {
            if let Some(rest) = line.strip_prefix("BOOT ruby=") {
                return rest.split(' ').next().unwrap_or_default().to_owned();
            }
        }
        "unknown".to_owned()
    }

    /// Any `rb-js-abi-host` import the guest called. Empty is what the fixture
    /// must show: the JS bridge is linked but unused.
    pub fn js_calls(&self) -> &[&'static str] {
        &self.store.data().js_calls
    }

    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    pub fn wasm_sha256(&self) -> &str {
        &self.wasm_sha256
    }

    pub fn module_shape(&self) -> (usize, usize) {
        (self.module_imports, self.module_exports)
    }

    pub fn snapshot(&mut self, dir: &Path, meta: SnapshotMeta) -> Result<(), Error> {
        let bytes = self.memory_bytes();
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let (imports, exports) = self.module_shape();
        let meta = SnapshotMeta {
            wasm: self.wasm.clone(),
            wasm_sha256: self.wasm_sha256.clone(),
            module_imports: imports,
            module_exports: exports,
            mem_pages: self.memory_pages(),
            mem_bytes: bytes.len(),
            mem_sha256: format!("{:x}", hasher.finalize()),
            asyncify_state: self.asyncify_state(),
            ..meta
        };
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::new(format!("cannot create {}: {e}", dir.display())))?;
        std::fs::write(dir.join(format!("{}.mem", meta.name)), &bytes)
            .map_err(|e| Error::new(format!("cannot write snapshot memory: {e}")))?;
        let json = serde_json::to_string_pretty(&meta)
            .map_err(|e| Error::new(format!("cannot serialise the snapshot metadata: {e}")))?;
        std::fs::write(dir.join(format!("{}.json", meta.name)), json)
            .map_err(|e| Error::new(format!("cannot write snapshot metadata: {e}")))?;
        eprintln!(
            "[host] snapshot {}: {} bytes sha256={}",
            meta.name, meta.mem_bytes, meta.mem_sha256
        );
        Ok(())
    }

    /// Load a snapshot's metadata and its raw memory image, refusing one that
    /// was taken from a different module or with a different size.
    pub fn read_snapshot(&self, dir: &Path, name: &str) -> Result<(SnapshotMeta, Vec<u8>), Error> {
        let meta_path = dir.join(format!("{name}.json"));
        let text = std::fs::read_to_string(&meta_path)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", meta_path.display())))?;
        let meta: SnapshotMeta = serde_json::from_str(&text)
            .map_err(|e| Error::new(format!("cannot parse {}: {e}", meta_path.display())))?;
        if meta.wasm_sha256 != self.wasm_sha256 {
            return Err(Error::new(format!(
                "{name}: wasm binary does not match the snapshot"
            )));
        }
        let mem_path = dir.join(format!("{name}.mem"));
        let bytes = std::fs::read(&mem_path)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", mem_path.display())))?;
        if bytes.len() != meta.mem_bytes {
            return Err(Error::new(format!("{name}: snapshot size mismatch")));
        }
        Ok((meta, bytes))
    }
}

/// Link the imports a native host can honour and stub the ones it cannot.
fn link_stubs(linker: &mut Linker<State>) -> Result<(), Error> {
    // `canonical_abi` resources for `rb-abi-value`: the guest calls these when
    // the host hands it a value. This probe never does, so the table only has
    // to exist and be consistent.
    linker
        .func_wrap(
            "canonical_abi",
            "resource_new_rb-abi-value",
            |mut caller: Caller<'_, State>, raw: i32| -> i32 {
                let table = &mut caller.data_mut().rb_values;
                table.push(raw as u32);
                (table.len() - 1) as i32
            },
        )
        .map_err(|e| Error::new(format!("linking canonical_abi: {e}")))?;
    linker
        .func_wrap(
            "canonical_abi",
            "resource_get_rb-abi-value",
            |caller: Caller<'_, State>, handle: i32| -> i32 {
                caller
                    .data()
                    .rb_values
                    .get(handle as usize)
                    .copied()
                    .unwrap_or_default() as i32
            },
        )
        .map_err(|e| Error::new(format!("linking canonical_abi: {e}")))?;
    linker
        .func_wrap(
            "canonical_abi",
            "resource_drop_js-abi-value",
            |_: Caller<'_, State>, _handle: i32| {},
        )
        .map_err(|e| Error::new(format!("linking canonical_abi: {e}")))?;

    // The `js` extension. Every one of these is a host call into a JavaScript
    // engine that a native runtime does not have. They are linked (the module
    // imports them unconditionally) but they trap, and the trap names the
    // import: if the fixture ever reached one, the failure says which one.
    for (name, sig) in JS_IMPORTS {
        let name: &'static str = name;
        let module = "rb-js-abi-host";
        let linked = match sig {
            JsSig::None1 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>, _a: i32| -> Result<(), Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::None2 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>, _a: i32, _b: i32| -> Result<(), Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::None3 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>,
                      _a: i32,
                      _b: i32,
                      _c: i32|
                      -> Result<(), Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::None4 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>,
                      _a: i32,
                      _b: i32,
                      _c: i32,
                      _d: i32|
                      -> Result<(), Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::None5 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>,
                      _a: i32,
                      _b: i32,
                      _c: i32,
                      _d: i32,
                      _e: i32|
                      -> Result<(), Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::I32Out => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>| -> Result<i32, Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::HandleIn => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>, _a: i32| -> Result<i32, Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::HandleIn2 => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>, _a: i32, _b: i32| -> Result<i32, Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
            JsSig::F64In => linker.func_wrap(
                module,
                name,
                move |mut caller: Caller<'_, State>, _a: f64| -> Result<i32, Error> {
                    caller.data_mut().js_calls.push(name);
                    Err(unsupported(name))
                },
            ),
        };
        linked.map_err(|e| Error::new(format!("linking {module}::{name}: {e}")))?;
    }
    Ok(())
}

fn unsupported(name: &str) -> Error {
    Error::new(format!(
        "rb-js-abi-host::{name} is not implemented by the native host \
         (the JS extension needs a JavaScript engine)"
    ))
}

/// The core signature of each `rb-js-abi-host` import, from the module's import
/// section (`wasm-tools print`).
#[derive(Clone, Copy)]
enum JsSig {
    None1,
    None2,
    None3,
    None4,
    None5,
    I32Out,
    HandleIn,
    HandleIn2,
    F64In,
}

const JS_IMPORTS: &[(&str, JsSig)] = &[
    ("rb_wasm_throw_prohibit_rewind_exception", JsSig::None2),
    (
        "eval-js: func(code: string) -> variant { success(handle<js-abi-value>), failure(handle<js-abi-value>) }",
        JsSig::None3,
    ),
    (
        "is-js: func(value: handle<js-abi-value>) -> bool",
        JsSig::HandleIn,
    ),
    (
        "instance-of: func(value: handle<js-abi-value>, klass: handle<js-abi-value>) -> bool",
        JsSig::HandleIn2,
    ),
    ("global-this: func() -> handle<js-abi-value>", JsSig::I32Out),
    (
        "int-to-js-number: func(value: s32) -> handle<js-abi-value>",
        JsSig::HandleIn,
    ),
    (
        "float-to-js-number: func(value: float64) -> handle<js-abi-value>",
        JsSig::F64In,
    ),
    (
        "string-to-js-string: func(value: string) -> handle<js-abi-value>",
        JsSig::HandleIn2,
    ),
    (
        "bool-to-js-bool: func(value: bool) -> handle<js-abi-value>",
        JsSig::HandleIn,
    ),
    (
        "proc-to-js-function: func(value: u32) -> handle<js-abi-value>",
        JsSig::HandleIn,
    ),
    (
        "rb-object-to-js-rb-value: func(raw-rb-abi-value: u32) -> handle<js-abi-value>",
        JsSig::HandleIn,
    ),
    (
        "js-value-to-string: func(value: handle<js-abi-value>) -> string",
        JsSig::None2,
    ),
    (
        "js-value-to-integer: func(value: handle<js-abi-value>) -> variant { as-float(float64), bignum(string) }",
        JsSig::None2,
    ),
    (
        "export-js-value-to-host: func(value: handle<js-abi-value>) -> ()",
        JsSig::None1,
    ),
    (
        "import-js-value-from-host: func() -> handle<js-abi-value>",
        JsSig::I32Out,
    ),
    (
        "js-value-typeof: func(value: handle<js-abi-value>) -> string",
        JsSig::None2,
    ),
    (
        "js-value-equal: func(lhs: handle<js-abi-value>, rhs: handle<js-abi-value>) -> bool",
        JsSig::HandleIn2,
    ),
    (
        "js-value-strictly-equal: func(lhs: handle<js-abi-value>, rhs: handle<js-abi-value>) -> bool",
        JsSig::HandleIn2,
    ),
    (
        "reflect-apply: func(target: handle<js-abi-value>, this-argument: handle<js-abi-value>, arguments: list<handle<js-abi-value>>) -> variant { success(handle<js-abi-value>), failure(handle<js-abi-value>) }",
        JsSig::None5,
    ),
    (
        "reflect-get: func(target: handle<js-abi-value>, property-key: string) -> variant { success(handle<js-abi-value>), failure(handle<js-abi-value>) }",
        JsSig::None4,
    ),
    (
        "reflect-set: func(target: handle<js-abi-value>, property-key: string, value: handle<js-abi-value>) -> variant { success(handle<js-abi-value>), failure(handle<js-abi-value>) }",
        JsSig::None5,
    ),
];
