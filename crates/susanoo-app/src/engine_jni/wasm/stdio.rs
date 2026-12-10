//! The guest's own `stdout` and `stderr`, in logcat.
//!
//! A WASI guest writes the engine's `Debug` output (`System.puts`, a script's
//! `puts`) and every error to its standard streams, which the host inherits
//! (`wasm_host::Game::boot`): `inherit_stdout`/`inherit_stderr`, the same thing
//! the libretro core does so a developer sees the guest's lines on the
//! terminal. An Android application has no terminal — the process's file
//! descriptors 1 and 2 point at `/dev/null` — so on the device the guest's
//! output simply vanished, and with it every `SANITY:` line the test games use
//! as their evidence and the text of the error that ended a run.
//!
//! [`forward_to_logcat`] replaces this process's standard output and error with
//! a socket pair and logs each line through [`crate::host::log`] under the
//! engine's own `susanoo` tag, prefixed `guest:` so a host line and a guest
//! line are told apart. It must run before the guest is booted: the WASI
//! context duplicates the process's descriptors when it is built.
//!
//! Nothing of the guest's behaviour changes: the bytes are still written to a
//! stream, only its reader is logcat now. A guest that writes far faster than
//! logd drains the buffer fills and the writer waits, as it would on a slow
//! terminal.

use std::io::{BufRead, BufReader};
use std::os::raw::c_int;
use std::os::unix::net::UnixStream;
use std::sync::Once;

/// Prefix on every forwarded line: the engine's own log lines have none, so a
/// reader can tell `guest: SANITY: OK bgm` from `audio: guest output at …`.
const PREFIX: &str = "guest: ";

unsafe extern "C" {
    /// `dup2` from bionic; `newfd` is closed first when it is open.
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
}

/// Points this process's stdout and stderr at logcat, once.
///
/// Idempotent: the second call does nothing (a second pipe would take the
/// lines the first one is already reading).
pub(super) fn forward_to_logcat() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (reader, writer) = match UnixStream::pair() {
            Ok(pair) => pair,
            Err(error) => {
                crate::host::log(&format!(
                    "wasm: cannot forward the guest's output to logcat: {error}"
                ));
                return;
            }
        };
        let fd = std::os::fd::AsRawFd::as_raw_fd(&writer);
        // SAFETY: both descriptors are open; dup2 only replaces the process's
        // own 1 and 2, which is the point of the call. The socket stays open
        // through the duplicates after `writer` is dropped below.
        let out = unsafe { dup2(fd, 1) };
        let err = unsafe { dup2(fd, 2) };
        if out < 0 || err < 0 {
            crate::host::log(&format!(
                "wasm: cannot point stdout/stderr at the forwarder (dup2 {out}/{err})"
            ));
            return;
        }
        drop(writer);
        let spawned = std::thread::Builder::new()
            .name("guest-stdio".to_string())
            .spawn(move || {
                let mut lines = BufReader::new(reader);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match lines.read_until(b'\n', &mut line) {
                        // The guest closed its streams; nothing more will come.
                        Ok(0) => break,
                        Ok(_) => {
                            while matches!(line.last(), Some(b'\n' | b'\r')) {
                                line.pop();
                            }
                            if !line.is_empty() {
                                crate::host::log(&format!(
                                    "{PREFIX}{}",
                                    String::from_utf8_lossy(&line)
                                ));
                            }
                        }
                        Err(error) => {
                            crate::host::log(&format!(
                                "wasm: the guest's output cannot be read: {error}"
                            ));
                            break;
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            crate::host::log(&format!(
                "wasm: cannot start the guest's output reader: {error}"
            ));
        }
    });
}
