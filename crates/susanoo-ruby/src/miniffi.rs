//! `Win32API` (`MiniFFI`): the class of `runtime/mkxp-z/binding/
//! miniffi-binding.cpp`, written in Rust. Calls are made here, through `dlopen`
//! and `dlsym`, as the C++ made them.
//!
//! `MiniFFI.new(library, function, imports = nil, exports = nil)` opens the
//! library (`RTLD_NOW | RTLD_LOCAL`), finds the function and keeps the import
//! and export codes. `call(*args)` converts each argument by its import code and
//! calls the function with up to 16 machine words, then converts the result by
//! the export code.
//!
//! Codes (the C++'s letters): `N n L l` are numbers, `P p` pointers, `I i`
//! integers, `B b` booleans; an export `V v` (or no export) is void. Imports
//! take the same letters; an unknown import letter is skipped, as the C++
//! skipped it (it does not count as a parameter).
//!
//! Behaviour kept from the C++:
//! - the import list is an array of strings or one string of letters (each
//!   string's first letter counts); more than 16 parameters raise
//!   `RuntimeError: too many parameters: N/16`;
//! - a call with the wrong number of arguments raises `RuntimeError: wrong
//!   number of parameters: expected N, got M`;
//! - a missing library raises the loader's own message (`dlerror`), and so does a
//!   missing symbol; the library is closed when the object goes away;
//! - `new` yields the object when a block is given;
//! - the call runs without the GVL (`rb_thread_call_without_gvl`), as the C++
//!   ran it, so a long foreign function does not hold up the VM;
//! - `P` takes nil (NULL), an Integer (the address), or a String (its bytes with
//!   a terminating NUL, as `RSTRING_PTR` gives them, in a copy the call may
//!   write into — the write stays in the copy, not in the Ruby string);
//! - `I` keeps the low 32 bits of the value on 64-bit targets.
//!
//! The state is Rust's: the C++ kept `_func`, `_funcname`, `_libname`,
//! `_imports` and `_exports` in instance variables, which this port keeps in the
//! object's typed data. A script that introspects those variables sees none.
//!
//! Behaviour the C++ leaves undefined, and what this port does instead:
//! - an unknown export letter: the C++ left its code uninitialised; this port
//!   uses void, the code of `V`, so the call returns 0;
//! - a `P` export that returns NULL: the C++ passed it to
//!   `rb_utf8_str_new_cstr`, which reads through it; this port returns nil;
//! - `call` on a `MiniFFI` that was never initialised: the C++ read a nil
//!   function address and raised a TypeError from `NUM2ULONG`; this port raises
//!   the same TypeError.
//!
//! What this port does not reproduce: the 32-bit Windows assembly trampoline of
//! the C++; the engine ships for 64-bit Android and Linux only. Calls go through
//! one `extern "C"` function of sixteen words, as the C++'s call did on every
//! other platform.

use std::ffi::{CStr, CString, c_char, c_void};

use magnus::rb_sys::AsRawValue;
use magnus::typed_data::Obj;
use magnus::{
    DataTypeFunctions, Error, Module, RString, Ruby, TypedData, Value, method, prelude::*,
};

use crate::binding;
use crate::host::without_gvl;

/// `MINIFFI_MAX_ARGS`.
pub const MAX_ARGS: usize = 16;

/// The conversion of one argument or the result (`_T_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Void,
    Number,
    Pointer,
    Integer,
    Bool,
}

/// `N n L l` → number, `P p` → pointer, `I i` → integer, `B b` → bool.
pub fn import_code(letter: u8) -> Option<Code> {
    match letter {
        b'N' | b'n' | b'L' | b'l' => Some(Code::Number),
        b'P' | b'p' => Some(Code::Pointer),
        b'I' | b'i' => Some(Code::Integer),
        b'B' | b'b' => Some(Code::Bool),
        _ => None,
    }
}

/// The export letter: `V v` void, the others as the import letters. Unknown
/// letters are void (see the module docs).
pub fn export_code(letter: u8) -> Code {
    match letter {
        b'V' | b'v' => Code::Void,
        other => import_code(other).unwrap_or(Code::Void),
    }
}

/// The machine word a call passes or returns.
pub type Word = usize;

/// The function type the call goes through: sixteen words in, one word out. A
/// call with fewer arguments passes zeros in the rest, which is what the C++'s
/// fixed-arity call did on every non-32-bit-Windows target.
type Callee = unsafe extern "C" fn(
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
    Word,
) -> Word;

/// The object's state: the library handle (`dlopen`), the function's address
/// and the codes. `None` for the handle means the object was never initialised.
#[derive(Default)]
pub struct State {
    library: Option<usize>,
    function: Option<usize>,
    imports: Vec<Code>,
    export: Option<Code>,
}

impl Drop for State {
    fn drop(&mut self) {
        // MiniFFI_UnloadLibrary: a NULL handle is a no-op.
        if let Some(library) = self.library.take() {
            unsafe { libc::dlclose(library as *mut c_void) };
        }
    }
}

/// The `MiniFFI` object (`Win32API`).
#[derive(TypedData, DataTypeFunctions)]
#[magnus(class = "MiniFFI", free_immediately, size)]
pub struct MiniFfi {
    state: std::cell::RefCell<State>,
}

impl Default for MiniFfi {
    fn default() -> Self {
        Self {
            state: std::cell::RefCell::new(State::default()),
        }
    }
}

/// A `RuntimeError`, as the C++ raised its `Exception(RuntimeError, ...)`.
fn runtime_error(ruby: &Ruby, message: impl Into<String>) -> Error {
    Error::new(ruby.exception_runtime_error(), message.into())
}

/// `dlerror()`'s message, or the C++'s fallback when the loader says nothing.
fn loader_error() -> String {
    let message = unsafe { libc::dlerror() };
    if message.is_null() {
        "dynamic loader error".to_string()
    } else {
        unsafe { CStr::from_ptr(message) }
            .to_string_lossy()
            .into_owned()
    }
}

/// The import letters of the `imports` argument: an array (each string's first
/// letter) or one string (each byte). Other letters are skipped.
fn import_letters(ruby: &Ruby, value: Value) -> Result<Vec<u8>, Error> {
    if value.is_nil() {
        return Ok(Vec::new());
    }
    if let Some(array) = magnus::RArray::from_value(value) {
        let mut letters = Vec::new();
        for index in 0..array.len() {
            let entry: Value = array.entry(index as isize)?;
            let text = string_bytes(ruby, entry)?;
            letters.push(text.first().copied().unwrap_or(0));
        }
        return Ok(letters);
    }
    string_bytes(ruby, value)
}

/// `SafeStringValue`: the argument's bytes, through `to_str`.
fn string_bytes(ruby: &Ruby, value: Value) -> Result<Vec<u8>, Error> {
    let mut raw = value.as_raw();
    let converted = binding::protect_raw(|| unsafe { rb_sys::rb_string_value(&mut raw) })?;
    let string = RString::from_value(converted).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "no implicit conversion into String",
        )
    })?;
    Ok(unsafe { string.as_slice() }.to_vec())
}

/// `MiniFFI#initialize(library, function, imports = nil, exports = nil)`, with
/// the C++'s checks in its order: the library and the function (opened and
/// resolved first, so a failure raises the loader's message), then the imports,
/// then the export. A missing symbol closes the library.
fn initialize(ruby: &Ruby, this: Obj<MiniFfi>, argv: &[Value]) -> Result<Value, Error> {
    binding::arity_range(argv.len(), 2, 4).map_err(|error| binding::arg_error(ruby, error))?;
    let library_name = string_bytes(ruby, argv[0])?;
    let function_name = string_bytes(ruby, argv[1])?;

    {
        let mut state = this.state.borrow_mut();
        *state = State::default();

        let library_c = CString::new(library_name).map_err(|_| {
            Error::new(
                ruby.exception_arg_error(),
                "library name contains a NUL byte",
            )
        })?;
        let handle = unsafe { libc::dlopen(library_c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        state.library = if handle.is_null() {
            None
        } else {
            Some(handle as usize)
        };

        let function_c = CString::new(function_name).map_err(|_| {
            Error::new(
                ruby.exception_arg_error(),
                "function name contains a NUL byte",
            )
        })?;
        let symbol = if handle.is_null() {
            std::ptr::null_mut()
        } else {
            unsafe { libc::dlsym(handle, function_c.as_ptr()) }
        };
        if symbol.is_null() {
            let message = loader_error();
            // The C++ kept the handle on its object; the object is dropped by
            // the exception path, which closes it, so the state is cleared here.
            *state = State::default();
            return Err(runtime_error(ruby, message));
        }
        state.function = Some(symbol as usize);
    }

    // The import and export letters are parsed only once the function resolved:
    // the C++ opened and resolved before it looked at them.
    let imports = match argv.get(2) {
        Some(value) => import_letters(ruby, *value)?,
        None => Vec::new(),
    };
    let export = match argv.get(3) {
        Some(value) if !value.is_nil() => {
            let letters = string_bytes(ruby, *value)?;
            Some(export_code(letters.first().copied().unwrap_or(0)))
        }
        _ => None,
    };
    // The imports keep their order; letters that are not codes are skipped.
    let codes: Vec<Code> = imports
        .iter()
        .filter_map(|letter| import_code(*letter))
        .collect();
    if codes.len() > MAX_ARGS {
        let mut state = this.state.borrow_mut();
        *state = State::default();
        return Err(runtime_error(
            ruby,
            format!("too many parameters: {}/{}\n", codes.len(), MAX_ARGS),
        ));
    }

    let mut state = this.state.borrow_mut();
    state.imports = codes;
    state.export = Some(export.unwrap_or(Code::Void));
    // Released before the block runs: it may call back into this object.
    drop(state);

    if ruby.block_given() {
        ruby.yield_value::<_, Value>(this.as_value())?;
    }
    Ok(ruby.qnil().as_value())
}

/// `MiniFFI#call(*args)`: exactly one argument per import, converted by its
/// code, then the function; the result converted by the export code.
fn call(ruby: &Ruby, this: &MiniFfi, argv: &[Value]) -> Result<Value, Error> {
    let state = this.state.borrow();
    let Some(function) = state.function else {
        // An object never initialised: the C++ read a nil function address.
        return Err(Error::new(
            ruby.exception_type_error(),
            "no implicit conversion from nil to integer",
        ));
    };
    if argv.len() != state.imports.len() {
        return Err(runtime_error(
            ruby,
            format!(
                "wrong number of parameters: expected {}, got {}",
                state.imports.len(),
                argv.len()
            ),
        ));
    }

    let mut words = [0 as Word; MAX_ARGS];
    // Strings passed by pointer must stay alive through the call: the byte
    // buffers are owned here and their addresses are the call's arguments.
    let mut keep: Vec<Vec<u8>> = Vec::new();
    for (index, (code, value)) in state.imports.iter().zip(argv.iter()).enumerate() {
        words[index] = match code {
            Code::Pointer => {
                if value.is_nil() {
                    0
                } else if magnus::Integer::from_value(*value).is_some() {
                    let number: i64 = magnus::TryConvert::try_convert(*value)?;
                    number as usize
                } else {
                    // `RSTRING_PTR` is NUL-terminated; the copy must be too, or
                    // the callee reads past it.
                    let mut bytes = string_bytes(ruby, *value)?;
                    bytes.push(0);
                    keep.push(bytes);
                    keep.last().map_or(0, |bytes| bytes.as_ptr() as usize)
                }
            }
            Code::Bool => binding::bool_value(ruby, *value)? as Word,
            Code::Integer => {
                // (RB2MVAL(v) & UINT32_MAX) on 64-bit targets.
                let number = number_word(ruby, *value)?;
                number & (u32::MAX as Word)
            }
            Code::Number | Code::Void => number_word(ruby, *value)?,
        };
    }

    let target: Callee = unsafe { std::mem::transmute::<usize, Callee>(function) };
    // The C++ called through `rb_thread_call_without_gvl`; so does this port.
    // The arguments are copies, so a collection during the call cannot move
    // them out from under the foreign function.
    let result = without_gvl(|| {
        let [
            w0,
            w1,
            w2,
            w3,
            w4,
            w5,
            w6,
            w7,
            w8,
            w9,
            w10,
            w11,
            w12,
            w13,
            w14,
            w15,
        ] = words;
        unsafe {
            target(
                w0, w1, w2, w3, w4, w5, w6, w7, w8, w9, w10, w11, w12, w13, w14, w15,
            )
        }
    })
    .ok_or_else(|| runtime_error(ruby, "the foreign call did not return"))?;
    drop(keep);

    match state.export.unwrap_or(Code::Void) {
        Code::Number | Code::Integer => Ok(ruby.integer_from_u64(result as u64).as_value()),
        Code::Pointer => {
            if result == 0 {
                Ok(ruby.qnil().as_value())
            } else {
                let text = unsafe { CStr::from_ptr(result as *const c_char) };
                Ok(ruby
                    .enc_str_new(text.to_bytes(), ruby.utf8_encindex())
                    .as_value())
            }
        }
        Code::Bool => Ok(ruby.into_value(result != 0)),
        Code::Void => Ok(ruby.integer_from_u64(0).as_value()),
    }
}

/// `RB2MVAL`: a Ruby number as a machine word (`NUM2ULONG`).
fn number_word(_ruby: &Ruby, value: Value) -> Result<Word, Error> {
    let number: i64 = magnus::TryConvert::try_convert(value)?;
    Ok(number as Word)
}

/// Defines `MiniFFI` (as `Win32API` too) with `initialize`, `call` and `Call`.
pub fn define(ruby: &Ruby) -> Result<(), Error> {
    let class = ruby.define_class("MiniFFI", ruby.class_object())?;
    class.define_alloc_func::<MiniFfi>();
    class.define_method("initialize", method!(initialize_fn, -1))?;
    class.define_method("call", method!(call_fn, -1))?;
    class.define_alias("Call", "call")?;
    ruby.class_object().const_set("Win32API", class)?;
    Ok(())
}

fn initialize_fn(ruby: &Ruby, this: Obj<MiniFfi>, argv: &[Value]) -> Result<Value, Error> {
    initialize(ruby, this, argv)
}

fn call_fn(ruby: &Ruby, this: Obj<MiniFfi>, argv: &[Value]) -> Result<Value, Error> {
    call(ruby, &this, argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_letters_map_to_their_codes() {
        for letter in *b"NnLl" {
            assert_eq!(import_code(letter), Some(Code::Number));
        }
        assert_eq!(import_code(b'P'), Some(Code::Pointer));
        assert_eq!(import_code(b'p'), Some(Code::Pointer));
        assert_eq!(import_code(b'I'), Some(Code::Integer));
        assert_eq!(import_code(b'b'), Some(Code::Bool));
        assert_eq!(import_code(b's'), None);
        assert_eq!(import_code(b'f'), None);
    }

    #[test]
    fn export_letters_and_the_unknown_one_are_void() {
        assert_eq!(export_code(b'V'), Code::Void);
        assert_eq!(export_code(b'v'), Code::Void);
        assert_eq!(export_code(b'i'), Code::Integer);
        assert_eq!(export_code(b'p'), Code::Pointer);
        // Unknown export letters: void, as this port documents.
        assert_eq!(export_code(b'd'), Code::Void);
        assert_eq!(export_code(b'\0'), Code::Void);
    }
}
