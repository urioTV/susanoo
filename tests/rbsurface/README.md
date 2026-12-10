# The Ruby surface dump

`baseline.txt` is what a script can observe of the engine's Ruby surface, taken
from the last commit whose bindings were still C++ (main, taken before the first port: 643 lines).
The bindings move to Rust class by class; after each port run

    nix develop .#default -c tests/rbsurface/dump.sh /tmp/after.txt
    diff tests/rbsurface/baseline.txt /tmp/after.txt

and the diff must be empty. It covers every engine class, its ancestors, its
constants, every method with its arity, the exact message of every wrong call,
the defaults a fresh object reads back as, the Marshal bytes of the value
classes, `dispose`/`disposed?`, and the `Font` surface.

The dump is per machine for the values that legitimately are: `System.nproc`,
`System.memory`, `System.user_name`, `System.user_language`. Everything else is
normalised (the game path, the engine's data directory, object addresses), so a
diff means a real change.

`RGSS_VERSION=3` packages the same script as a VX Ace game. Its dump does not
finish yet — creating an RGSS3 `Window` needs a shadow renderer and the
headless desktop has no Vulkan adapter for it — so the VX surface is covered by
the emulator goldens until that is sorted out.

## Two hosts, two verdicts

`check.sh` compares the dump with the baseline on the host it names:

    nix develop .#default -c tests/rbsurface/check.sh                  # wasm (default)
    SURFACE_HOST=native nix develop .#default -c tests/rbsurface/check.sh
    nix develop .#default -c tests/rbsurface/check.sh --strict          # wasm, raw

- **native** is strict: after the machine-value normalisation (`System.nproc`,
  `memory`, `user_name`, `user_language`: presence kept) the dump must equal the
  baseline. It passes today (1038 lines).
- **wasm** is the WASI guest, which runs Ruby 3.4 with a WASI feature set. Its
  differences are listed in `wasm-contract.txt`, one `<`/`>` line each with its
  category, and the verdict is that the changed lines are exactly the list. A
  new difference fails; a listed one that disappears fails too (the list would
  be stale). `--strict` prints the full wasm difference and fails while any
  contract line exists: that is the strict WASM path, and it is red on purpose.

### The contract: what the wasm difference is

Each category is proved, not assumed. Ruby-level facts come from one probe run
on the mkxp-z Ruby 3.1 binary (`runtime/ruby-host/install/bin/ruby`, the native
engine's Ruby) and on Ruby 3.4.13 (`nixpkgs#ruby_3_4`), so the difference is
the interpreter's, not the engine's. The engine-level facts are code facts.

| category | lines | what it is | proof |
|---|---|---|---|
| `ruby34` | 28 | Ruby 3.4 core: the `taint`/`trust` family and `Kernel#=~` are gone; `String#dedup`, `dup`, `byteindex`, `byterindex`, `bytesplice`, `append_as_bytes` and `String.new` are defined; `Kernel.Integer` takes `(arg, base, exception:)`; `NoMethodError` says `for an instance of Font` | identical probe (`tests/rbsurface/contract/ruby34.rb`): the 3.1 binary and Ruby 3.4.13 print the 3.1 and 3.4 forms respectively |
| `wasi-syscall` | 2 | `Kernel#syscall` is the unimplemented stub (arity 0, `NotImplementedError: syscall() function is unimplemented on this machine`) | run on the guest: `probe.sys` `[] 0` and the `NotImplementedError` text (one-off probe on the guest, not kept in the repo) |
| `wasi-ffi` | 16 | no `MiniFFI`/`Win32API`: the module is not compiled for `wasi` | `crates/susanoo-ruby/src/lib.rs`: `#[cfg(not(target_os = "wasi"))] miniffi::define` |
| `wasi-fs` | 8 | no `/tmp` in the guest: the guest mounts `/game` (read-only) and `/data` (writable) only; `save_data`, `File.open` and `File.delete` on `/tmp` fail with `ENOENT` | `crates/susanoo-app/src/wasm_host/mod.rs`: `preopened_dir` for `/game` and `/data` only |
| `wasi-net` | 4 | no network: `HTTPLite` answers `network unavailable` | `crates/susanoo-app/src/http_host.rs`: `#[cfg(target_os = "wasi")] perform` |
| `wasi-host` | 8 | `System.data_directory` is `/data`; `user_name` and `user_language` are empty (the guest env has `HOME`, `XDG_DATA_HOME`, `RUBYLIB` and no `USER`/`LANG`); `memory` is 0 (no `sysconf` on wasi) | `wasm_host/mod.rs` env list; `system_host.rs` (`sysconf_megabytes` is `None` on wasi, `user_name` reads `$USER`/`$LOGNAME`) |

What is **not** in the contract: `Graphics.update` (the companion's wrapper
passes its arguments on, `4245de3`) and `System.nproc` (a count, normalised).
The `wasm` default therefore fails on any new line, and `--strict` shows the
whole list.

Not checked: the causes of the Ruby 3.4 items are proved on the interpreter
level, not on the guest binary; the WASI items are proved by code and mount
configuration, not by a probe on each item (except `syscall`).


The dump runs headless (no display server) and passes
`SUSANOO_RENDER=shadow`; the Vulkan loader finds the host's driver through
`LD_LIBRARY_PATH`, as `rs-test-gpu` does.

Regenerate the baseline only when the surface is *meant* to change, and say why
in the commit message.
