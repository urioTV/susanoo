# CRuby/WASI with the production Table binding

Run `./check.sh` on Linux. It uses the pinned WASI SDK and CRuby installation
archives (verified by SHA-256), then builds a reactor and runs it with a native
wasmi host. Build outputs live under `GUEST_ROOT` (`/tmp/susanoo-wasm-guest`
by default); neither the Android APK nor the root workspace build uses this
reactor yet.

This test links the actual Rust RGSS `Table` class and scene record. It checks
explicit GC, multidimensional access, mutation and resize, a Ruby exception
from the class, and successful use after the exception. `entry.c` runs VM
boot, binding registration and each protected evaluation through CRuby's
Asyncify dispatcher; result strings are copied across linear memory.

Do not run `wasm-opt -O2` on the uninstrumented linked module. WASI SDK 22's
Clang finds `wasm-opt` on `PATH` and runs it by itself at `-O2`. That extra
pass was reproduced causing a trap on Asyncify rewind inside the reactor.
The script isolates the linker's PATH, and instruments before optimizing.

The guest shares the native `ValueObjects` adapter. It round-trips the four
value classes (`Table`, `Rect`, `Color`, and `Tone`) through Ruby Marshal. The
remaining RGSS classes, game runner, rendering and save states are not
implemented by this probe.
