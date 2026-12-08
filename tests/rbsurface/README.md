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

The dump runs headless (no display server) and passes
`SUSANOO_RENDER=shadow`; the Vulkan loader finds the host's driver through
`LD_LIBRARY_PATH`, as `rs-test-gpu` does.

Regenerate the baseline only when the surface is *meant* to change, and say why
in the commit message.
