//! The Ruby VM's lifecycle: the bring-up on the engine's game thread, the
//! command line the JIT options make, the default encodings, `ARGV`, `$:` and
//! the teardown.
//!
//! This was `runtime/mkxp-z/binding/ruby-bootstrap.cpp`'s `mriBindingExecute`
//! (the block around `ruby_sysinit`, `ruby_init`, `ruby_options`, the
//! encodings, `rb_get_argv`, `rb_gv_get(":")` and `ruby_cleanup`). The class
//! definitions and the script runner that ran between the bring-up and the
//! teardown are the host's too — `crates/susanoo-app/src/ruby_host.rs`
//! (`runVm`) calls this module for the VM half and defines the classes and
//! runs the scripts in between.
//!
//! # Why not `magnus::embed::init`
//!
//! `magnus` 0.9's `embed::init` would have been the shorter way, and it is
//! wrong here for two reasons:
//!
//! - it passes its own options (`-e ""`) and cannot carry the JIT flags the
//!   engine's `Config` asks for, so `--mjit`/`--yjit` would silently stop
//!   working;
//! - it takes the stack marker in `embed::setup`'s frame and ties
//!   `ruby_cleanup` to a `Cleanup` guard's lifetime. The engine cleans the VM
//!   up itself, once, after the script runner returns.
//!
//! So this module calls `rb-sys` directly, in the C++ bootstrap's order. The
//! one thing that necessarily differs is where the first stack marker lives:
//! the C++ macro took the address of a local in `mriBindingExecute`;
//! [`Vm::start`] is called from that same C++ function, so its marker is one
//! Rust frame deeper. Ruby 3.1 takes the marker again inside `ruby_options` and
//! `ruby_exec_node` (its own locals), so the bound the game runs with is
//! Ruby's — the same one the C++ ended with — and it stays a plain upper bound
//! for the thread: `ruby_cleanup` runs on the same thread after all scripts.
//!
//! # JIT
//!
//! The flags are the C++ bootstrap's, in the same order: `--mjit` (Ruby 3.1
//! renamed the old `--jit`) with `--mjit-verbose=`, `--mjit-max-cache=` and
//! `--mjit-min-calls=`, or `--yjit`. A build against a Ruby older than 3.1
//! keeps the old spelling through `rb_sys::RUBY_API_VERSION_CODE`; this
//! repository's engine is always 3.1. JIT and YJIT stay the *engine's*
//! decision (`Config::jit`/`Config::yjit`): this module only turns it into
//! arguments, and a rejected set of options brings up the same message box and
//! cleanup the C++ did.
//!
//! # Teardown
//!
//! [`Vm`] owns the VM from `ruby_init` to `ruby_cleanup`. `Vm::finish` runs
//! `ruby_cleanup(0)`; dropping the guard earlier (an error while defining
//! classes, a panic caught by the host) does the same, so there is exactly one
//! cleanup on every path. After cleanup no Ruby value may be touched: the
//! host calls `RGSSThreadData::rqTermAck` only after the guard is gone.
//!
//! Every Ruby call here goes through `magnus` or `magnus::rb_sys::protect`, so
//! a raise becomes a Rust error instead of a `longjmp` through this frame. No
//! `longjmp` may pass through Rust, and nothing here throws a C++ exception.

use std::ffi::{c_char, c_int, c_long};
use std::ptr;

use magnus::prelude::*;
use magnus::rb_sys::{AsRawValue, FromRawValue, protect};
use magnus::{Error, RArray, RString, Ruby, Value};
use rb_sys::VALUE;

use crate::engine_module;

/// `Config::jit` (`config.h`): the MJIT the engine asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Jit {
    pub enabled: bool,
    pub verbose_level: i32,
    pub max_cache: i32,
    pub min_calls: i32,
}

/// Everything `mriBindingExecute` read from `Config` for the VM itself. The
/// script runner and the class definitions are the host's (`runVm`); this is
/// only the bring-up half.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub jit: Jit,
    /// `Config::yjit.enabled`.
    pub yjit: bool,
    /// `Config::launchArgs`, appended to `ARGV` and then de-duplicated.
    pub launch_args: Vec<Vec<u8>>,
    /// `Config::rubyLoadpaths`; when non-empty it replaces `$:` entirely.
    pub load_paths: Vec<Vec<u8>>,
    /// The directory a build without `WORKDIR_CURRENT` pushes when
    /// `load_paths` is empty (`mkxp_fs::getCurrentDirectory()`). The engine's
    /// builds define `WORKDIR_CURRENT`, so this is `None` there.
    pub current_directory: Option<Vec<u8>>,
}

/// The VM, from `ruby_init` to `ruby_cleanup`.
pub struct Vm {
    ruby: Ruby,
    cleaned: bool,
}

impl Vm {
    /// Brings the VM up on the calling thread, in the C++ bootstrap's order:
    /// `ruby_sysinit`, the stack marker, `ruby_init`, `ruby_options` with the
    /// JIT flags, `ruby_executable_node`/`ruby_exec_node`, the UTF-8 default
    /// encodings, `ARGV` and `$:`.
    ///
    /// A VM that fails `ruby_options` is cleaned up here (with the state
    /// `ruby_executable_node` reported) after the C++ bootstrap's message box,
    /// and the error says so. Every later error drops the returned guard, which
    /// cleans the VM up.
    pub fn start(options: &Options) -> Result<Vm, String> {
        /* `RUBY_INIT_STACK`. The C++ bootstrap took the address of a local in
         * `mriBindingExecute`; this frame is the same place one call deeper.
         * Ruby 3.1 takes its own marker again inside `ruby_options` and
         * `ruby_exec_node` (`ruby_init_stack((void *)&iseq)`), so the bound
         * that stays for the game is theirs — the same one the C++ ended with;
         * this call is only the one made before the VM exists. */
        let mut stack_marker: VALUE = 0;
        unsafe {
            let mut argc: c_int = 0;
            let mut argv: *mut *mut c_char = ptr::null_mut();
            rb_sys::ruby_sysinit(&mut argc, &mut argv);
            rb_sys::ruby_init_stack((&mut stack_marker as *mut VALUE).cast());
            rb_sys::ruby_init();
        }

        let mut command_line = command_line(options);
        // Unlike the native build, the WASI distribution starts without any
        // installed gems. Do not autoload RubyGems from the VM prelude.
        if cfg!(target_os = "wasi") {
            command_line.insert(1, "--disable-gems".to_string());
        }
        /* `ruby_options` may write to the strings (`setproctitle`), and it reads
         * them as C strings; the storage therefore outlives the call. */
        let mut arguments: Vec<Vec<u8>> = command_line
            .iter()
            .map(|argument| {
                let mut bytes = argument.as_bytes().to_vec();
                bytes.push(0);
                bytes
            })
            .collect();
        let mut pointers: Vec<*mut c_char> = arguments
            .iter_mut()
            .map(|argument| argument.as_mut_ptr().cast())
            .collect();

        let node = unsafe { rb_sys::ruby_options(pointers.len() as c_int, pointers.as_mut_ptr()) };
        let mut state: c_int = 0;
        let valid = unsafe { rb_sys::ruby_executable_node(node, &mut state) };
        if valid != 0 {
            state = unsafe { rb_sys::ruby_exec_node(node) };
        }
        if state != 0 || valid == 0 {
            /* The C++ bootstrap's message, shown before the cleanup. */
            engine_module::show_message_without_vm(
                "An error occurred while initializing Ruby. (Invalid JIT settings?)",
            );
            unsafe { rb_sys::ruby_cleanup(state) };
            return Err("the Ruby VM could not be initialized (invalid JIT settings?)".to_string());
        }

        let ruby = match Ruby::get() {
            Ok(ruby) => ruby,
            Err(error) => {
                /* The VM is up but this thread cannot use it: never leave it
                 * behind. */
                unsafe { rb_sys::ruby_cleanup(0) };
                return Err(format!("the Ruby VM is not available here: {error}"));
            }
        };
        let vm = Vm {
            ruby,
            cleaned: false,
        };
        set_default_encodings(&vm.ruby)?;
        if cfg!(target_os = "wasi") {
            // The upstream WASI archive provides the three built-in
            // encodings but omits their constants along with encdb.
            vm.ruby
                .eval::<Value>(
                    "{ UTF_8: 'UTF-8', US_ASCII: 'US-ASCII', ASCII_8BIT: 'ASCII-8BIT', \
                     BINARY: 'ASCII-8BIT' }.each { |name, enc| \
                     Encoding.const_set(name, Encoding.find(enc)) unless Encoding.const_defined?(name, false) }",
                )
                .map_err(|error| format!("encoding constants: {error}"))?;
            // Games are written for mkxp-z's Ruby 3.1; the WASI guest runs
            // 3.4, which dropped these. Restore exactly the 3.1 behaviour.
            vm.ruby
                .eval::<Value>(RUBY_31_COMPAT)
                .map_err(|error| format!("Ruby 3.1 compatibility: {error}"))?;
        }
        set_argv(&options.launch_args)?;
        // With no explicit override, keep the mounted stdlib paths set by
        // ruby_options on WASI. The native engine has its own search policy.
        if !cfg!(target_os = "wasi") || !options.load_paths.is_empty() {
            set_load_path(&options.load_paths, options.current_directory.as_deref())?;
        }
        Ok(vm)
    }

    /// The VM's handle. Valid until [`Vm::finish`] or the guard's drop.
    pub fn ruby(&self) -> &Ruby {
        &self.ruby
    }

    /// `ruby_cleanup(0)`: runs `END{}`/`at_exit`, finalizes, frees the VM.
    /// Consumes the guard so nothing can use the handle afterwards.
    pub fn finish(mut self) {
        self.clean();
    }

    fn clean(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        unsafe { rb_sys::ruby_cleanup(0) };
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        self.clean();
    }
}

/// The command line `ruby_options` gets, exactly as the C++ bootstrap built it:
/// the program name, the empty `-e` program (`"-e "`, the C++ string's trailing
/// space included), then the JIT options in the order `--mjit`, verbose,
/// max-cache, min-calls — or `--yjit`.
pub fn command_line(options: &Options) -> Vec<String> {
    let mut arguments = vec!["mkxp-z".to_string(), "-e ".to_string()];
    if options.jit.enabled {
        /* `RAPI_FULL >= 310`: Ruby 3.1 renamed `--jit` to `--mjit`. */
        let (jit, verbose, max_cache, min_calls) = if rb_sys::RUBY_API_VERSION_CODE >= 30100 {
            (
                "--mjit",
                "--mjit-verbose=",
                "--mjit-max-cache=",
                "--mjit-min-calls=",
            )
        } else {
            (
                "--jit",
                "--jit-verbose=",
                "--jit-max-cache=",
                "--jit-min-calls=",
            )
        };
        arguments.push(jit.to_string());
        arguments.push(format!("{verbose}{}", options.jit.verbose_level));
        arguments.push(format!("{max_cache}{}", options.jit.max_cache));
        arguments.push(format!("{min_calls}{}", options.jit.min_calls));
    } else if options.yjit {
        arguments.push("--yjit".to_string());
    }
    arguments
}

/// `rb_enc_set_default_internal`/`_external` with UTF-8, the C++ bootstrap's
/// two calls. Wrapped in `protect`: a non-Encoding argument raises in Ruby.
fn set_default_encodings(ruby: &Ruby) -> Result<(), String> {
    let nil = ruby.qnil().as_value().as_raw();
    let utf8 = unsafe { rb_sys::rb_utf8_encoding() };
    let encoding = unsafe { rb_sys::rb_enc_from_encoding(utf8) };
    protect(|| {
        unsafe { rb_sys::rb_enc_set_default_internal(encoding) };
        nil
    })
    .map_err(|error| format!("the default internal encoding: {error}"))?;
    protect(|| {
        unsafe { rb_sys::rb_enc_set_default_external(encoding) };
        nil
    })
    .map_err(|error| format!("the default external encoding: {error}"))?;
    Ok(())
}

/// `rb_get_argv`, the configured launch arguments appended and `uniq!` run:
/// what the C++ bootstrap did before the VM ran any game code.
fn set_argv(arguments: &[Vec<u8>]) -> Result<(), String> {
    let Some(argv) = array_of(protect(|| unsafe { rb_sys::rb_get_argv() })) else {
        return Err("ARGV is not an array".to_string());
    };
    for argument in arguments {
        let argument = utf8_string(argument)?;
        argv.push(argument)
            .map_err(|error| format!("ARGV: {error}"))?;
    }
    /* "Duplicates get pushed for some reason" — the C++ bootstrap's words; the
     * game sees one of each. */
    let _: Value = argv
        .funcall("uniq!", ())
        .map_err(|error| format!("ARGV.uniq!: {error}"))?;
    Ok(())
}

/// `$:` (the load path) cleared and replaced by the configured paths, or by the
/// working directory for a build without `WORKDIR_CURRENT`.
fn set_load_path(paths: &[Vec<u8>], current_directory: Option<&[u8]>) -> Result<(), String> {
    let Some(load_path) = array_of(protect(|| unsafe { rb_sys::rb_gv_get(c":".as_ptr()) })) else {
        return Err("$: is not an array".to_string());
    };
    load_path
        .clear()
        .map_err(|error| format!("$: clear: {error}"))?;
    if !paths.is_empty() {
        for path in paths {
            /* `rb_str_new(path.c_str(), path.size())`: a binary string, NULs
             * included, exactly the C++ bootstrap's call. */
            let path = binary_string(path)?;
            load_path
                .push(path)
                .map_err(|error| format!("$: push: {error}"))?;
        }
    } else if let Some(directory) = current_directory {
        /* The C++ used `rb_utf8_str_new_cstr` here, unlike the configured
         * paths' `rb_str_new`: UTF-8, and cut at the first NUL. */
        let directory = utf8_string(directory)?;
        load_path
            .push(directory)
            .map_err(|error| format!("$: push: {error}"))?;
    }
    Ok(())
}

/// A `VALUE` from a protected Ruby call, as an array (`rb_get_argv`, `$:`).
fn array_of(value: Result<VALUE, Error>) -> Option<RArray> {
    let value = value.ok()?;
    /* SAFETY: `protect` only returns a value Ruby produced. */
    RArray::from_value(unsafe { Value::from_raw(value) })
}

/// `rb_str_new`: a binary string of exactly `bytes`, NULs included. Protected,
/// because allocation can raise in Ruby.
fn binary_string(bytes: &[u8]) -> Result<RString, String> {
    let value =
        protect(|| unsafe { rb_sys::rb_str_new(bytes.as_ptr().cast(), bytes.len() as c_long) })
            .map_err(|error| format!("a binary string: {error}"))?;
    /* SAFETY: `protect` only returns a value Ruby produced, and `rb_str_new`
     * makes a String. */
    RString::from_value(unsafe { Value::from_raw(value) })
        .ok_or_else(|| "rb_str_new made no string".to_string())
}

/// `rb_utf8_str_new` over the bytes up to the first NUL: the C++ bootstrap's
/// `rb_utf8_str_new_cstr(argument.c_str())`, which stops at an embedded NUL.
fn utf8_string(bytes: &[u8]) -> Result<RString, String> {
    let bytes = match bytes.iter().position(|byte| *byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    };
    let value = protect(|| unsafe {
        rb_sys::rb_utf8_str_new(bytes.as_ptr().cast(), bytes.len() as c_long)
    })
    .map_err(|error| format!("a UTF-8 string: {error}"))?;
    /* SAFETY: `protect` only returns a value Ruby produced, and
     * `rb_utf8_str_new` makes a String. */
    RString::from_value(unsafe { Value::from_raw(value) })
        .ok_or_else(|| "rb_utf8_str_new made no string".to_string())
}

/// What Ruby 3.2-3.4 removed and RGSS games (written for mkxp-z's Ruby 3.1)
/// still call. Each is the 3.1 definition; nothing is added that 3.1 lacked.
const RUBY_31_COMPAT: &str = r#"
[File, Dir].each do |klass|
  unless klass.respond_to?(:exists?)
    klass.define_singleton_method(:exists?) { |path| klass.exist?(path) }
  end
end
unless FileTest.respond_to?(:exists?)
  FileTest.define_singleton_method(:exists?) { |path| FileTest.exist?(path) }
end
Object.const_set(:Fixnum, Integer) unless Object.const_defined?(:Fixnum, false)
Object.const_set(:Bignum, Integer) unless Object.const_defined?(:Bignum, false)
{ taint: :self, untaint: :self, trust: :self, untrust: :self, tainted?: false, untrusted?: false }.each do |name, answer|
  next if Object.method_defined?(name)
  Object.send(:define_method, name) { answer == :self ? self : answer }
end
"#;

#[cfg(test)]
mod tests {
    use super::{Jit, Options, command_line};

    fn jit(enabled: bool, verbose_level: i32, max_cache: i32, min_calls: i32) -> Options {
        Options {
            jit: Jit {
                enabled,
                verbose_level,
                max_cache,
                min_calls,
            },
            ..Options::default()
        }
    }

    #[test]
    fn a_plain_vm_gets_the_empty_program_only() {
        assert_eq!(command_line(&Options::default()), ["mkxp-z", "-e "]);
    }

    /// The C++ bootstrap's order: the JIT switch, then verbose, max-cache and
    /// min-calls, all after `-e`.
    #[test]
    fn the_jit_flags_keep_the_cpp_order() {
        let expected = if rb_sys::RUBY_API_VERSION_CODE >= 30100 {
            [
                "mkxp-z",
                "-e ",
                "--mjit",
                "--mjit-verbose=2",
                "--mjit-max-cache=10000",
                "--mjit-min-calls=5",
            ]
        } else {
            [
                "mkxp-z",
                "-e ",
                "--jit",
                "--jit-verbose=2",
                "--jit-max-cache=10000",
                "--jit-min-calls=5",
            ]
        };
        assert_eq!(command_line(&jit(true, 2, 10000, 5)), expected);
    }

    #[test]
    fn yjit_is_one_flag_and_loses_to_the_jit() {
        let yjit = Options {
            yjit: true,
            ..Options::default()
        };
        assert_eq!(command_line(&yjit), ["mkxp-z", "-e ", "--yjit"]);

        // The C++ `if (jit.enabled) ... else if (yjit.enabled)`: MJIT wins.
        let both = Options {
            jit: Jit {
                enabled: true,
                ..Jit::default()
            },
            yjit: true,
            ..Options::default()
        };
        let line = command_line(&both);
        assert!(line.iter().any(|argument| argument.starts_with("--mjit")));
        assert!(!line.iter().any(|argument| argument == "--yjit"));
    }

    #[test]
    fn a_jit_with_default_numbers_spells_them_out() {
        let line = command_line(&jit(true, 0, 0, 0));
        assert_eq!(line.len(), 6);
        assert!(line[3].ends_with("=0"));
        assert!(line[4].ends_with("=0"));
        assert!(line[5].ends_with("=0"));
    }
}
