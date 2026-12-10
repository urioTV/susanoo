# Saves

Susanoo never writes a game's saves into the game's folder. Every game has its
own app-owned save directory, and the engine's data directory is that
directory: `susanooDataPath` in the engine's configuration, `System.data_directory`
in Ruby. On Android it is `<app data>/saves/<game>-<hash>/` and in the libretro
core the frontend's save directory (`docs/android.md`, "Save data";
`docs/libretro.md`). This document is the referee for what the engine does with
save files and what it deliberately does not.

## The two kinds of save code

- **Essentials v19 and newer, Reborn and Rejuvenation** decide the location
  themselves: `SaveData::FILE_PATH` is `File.join(System.data_directory,
  'Game.rxdata')` when that directory exists, and the MultiSaves plugin puts its
  slots next to it. Those are absolute paths and the host already owns
  `System.data_directory`; nothing in the engine is involved.

`System.data_directory` ends with **one** `/`, as mkxp-z reports it, because
games concatenate a bare name onto it: Infinite Fusion's
`PokemonLoadScreen#copyKeybindings` copies `Data/keybindings.mkxp1` to
`System.data_directory + 'keybindings.mkxp1'`. Without the separator that is
`/savekeybindings.mkxp1` — a file beside the directory, which the host cannot
open (`No such file or directory @ rb_sysopen`) — so the getter adds it
(`crates/susanoo-ruby/src/engine_module.rs`, `system_data_directory`). The
host's own value is left exactly as it answers it (the save overlay
canonicalises that one), so nothing else about a host's paths or the engine's
configuration changes, and both hosts — the application's engine and the WASI
guest — get it from the same place. `File.join(dir, name)` and `dir + '/name'`
keep working: a doubled separator is the same directory.
- **The stock RGSS save screens** (`Scene_File`, `Scene_Save`, `Scene_Load` in
  RPG Maker XP/VX/VX Ace) use *bare* names in the game's working directory: XP
  writes `Save1.rxdata` with `File.open(name, "wb")` and `Marshal.dump`,
  VX writes `Save2.rvdata`, VX Ace `Save3.rvdata2`, and their data managers ask
  `Dir.glob('Save*.rxdata')`/`Dir.glob('Save*.rvdata2')` whether a save exists
  at all (the title screen's "Continue"). Ruby's own `File.open` and `Dir.glob`
  resolve those names against the working directory, which the engine makes the
  **game's folder** — so without help a stock game writes its saves into the
  game's folder, which Susanoo forbids.

The second kind is what the save overlay in
`crates/susanoo-ruby/src/filesystem.rs` covers.

## What the overlay takes over

A **save name** is one path component (no `/`, no `\`, no `.`/`..`, no NUL) with
one of RPG Maker's save extensions: `.rxdata`, `.rvdata`, `.rvdata2`. That is
exactly the shape the stock save screens and the RGSS save API use, and it
cannot name packaged data (`Data/System.rxdata` has a folder) or any other
asset. The extension match is case-sensitive, like the game's own globs.

The **save root** is `System.data_directory`, canonicalised. The overlay refuses
it when the host names nothing, names a relative path, or names the game's own
working directory or a directory inside it: in those cases every method below
behaves exactly as it did before the overlay, which keeps the working directory
and may write into the game folder (the host's own configuration did that), but
no name ever means two places.

| Ruby call | With a save name | Outside the save names |
|---|---|---|
| `Kernel.save_data(obj, name)` | writes `<save root>/<name>` | unchanged |
| `Kernel.load_data(name, raw = false)` | reads the save root's file when it is there, else the engine's VFS | unchanged (packaged data) |
| `File.open`/`File.new` | a read opens the save root's file when it is there; a write (`"w"`, `"a"`, `"r+"`, integer flags) always opens the save root's file | unchanged |
| `File.exist?`, `File.file?`, `FileTest.exist?`, `FileTest.file?` | true when the save root has the file | unchanged |
| `File.mtime` | the save root's file's time | unchanged |
| `File.delete` | deletes the save root's file | unchanged |
| `File.binread` | the save root's file | unchanged |
| `Dir.glob(pattern)` | for a one-component pattern with a save extension and no `base:`, the save root's matching entries are added to Ruby's list (deduplicated, sorted like `Dir.glob`) | unchanged |

Reads only ever *add* a place a name can come from; they never hide the game's
folder. A save an earlier Susanoo (or the game itself) left in the game folder
is still found: `File.exist?` falls through to Ruby's answer, `File.open` opens
it read-only, `load_data` reads it through the engine's VFS, and `Dir.glob`
lists it. The overlay never moves, rewrites or deletes it — the next save of
that slot writes the save root, and the game's folder keeps its old copy. A slot
that a game updates in place (`File.open(name, "r+")`) has the game folder's copy
seeded into the save root first, because an update needs a file there; the
original is only read.

A symbolic link in the save root is never followed: a read does not see it
(`File.exist?` answers false) and a write does not go through it (that write
keeps its old behaviour instead of escaping the root). Names with a folder, `..`
or an absolute path are not save names at all and are Ruby's to resolve. A hard
link inside the save root is a regular file like any other.

The methods are defined once, keep Ruby's own under `__susanoo_*` aliases, and
forward every argument, keyword hash and block to it, so arity messages,
coercions, pattern rules and a block's `break`/`return` are Ruby's (the test
covers both). Defining the overlay twice is a no-op, so a wrapper can never end
up calling itself. One reflection difference: `Dir.glob` is defined by Ruby with
arity `-2` and `rb_define_method_id` (which every Rust-defined method goes
through) registers `-1`; calls and messages are identical.

## What is not covered

The overlay is a save-file policy, not a sandbox, and it does not claim to
contain arbitrary Ruby. In particular, all of these still resolve against the
game's working directory, exactly as before:

- a save written or read with a relative name the overlay does not recognise
  (`File.open("save.dat", "wb")`, `save_data(obj, "Data/Save1.rxdata")`, any name
  inside a folder) or through an API it does not override (`File.write`,
  `File.binwrite`, `File.read`, `File.size`, `File.rename`, `FileUtils`, `IO.write`,
  `Kernel#open`, `System.file_exist?`, `Dir[]`);
- `File.open`/`Dir.glob` with `base:` (the additions are relative to the working
  directory, so they are skipped), `Dir.glob` patterns with a folder or without a
  save extension, and `Dir[]`;
- an absolute path the game builds itself (`File.expand_path("Save1.rxdata")`);
- any other relative file a game writes.

The exact fix for each is the same one this change made for the stock names:
take the name over in `filesystem.rs` (`save_name`/`save_pattern` and the
method's wrapper), map it through `save_file`/`save_write_target`, and add a
check to `crates/susanoo-ruby/tests/save_routing.rs`. For `File.write`-family
methods and `File.size` that is a wrapper forwarding its arguments as
`File.binread`'s does; for `Dir[]` the same merge `dir_glob` does; for `base:`
and for names with a folder, the policy has to resolve the name against the
save root with a containment check (and `Dir[]`/`File.open` with a base would
have to map the base too).

A game that hides its saves in a folder of its own, under a name of its own, or
through `File.expand_path`, therefore still writes the game's folder. Real games
that do that are usually Essentials-based, and Essentials uses
`System.data_directory` (absolute) instead.

## How to verify

- `cargo nextest run -p susanoo-ruby` — `tests/save_routing.rs` runs the overlay
  in a real VM against a temporary game folder and save root: `save_data`,
  `load_data` (including the `raw` form), `File.open`/`File.new` writes and
  reads, `File.exist?`/`file?`/`mtime`/`delete`/`binread`, `Dir.glob` with and
  without a block, `sort: false` and `base:`, the legacy-save fallbacks, the
  `r+` seeding, a symbolic link in the save root, packaged `Data/` loads, the
  refused roots, and Ruby's own argument messages. The unit tests in
  `filesystem.rs` pin the name and pattern policy.
- `tests/rbsurface/check.sh` — the dump must not change: the overlay is not part
  of the engine's Ruby surface, and its absolute-path probes still answer the
  same (`load_data` of an absolute path is still `Errno::ENOENT`).
- On the emulator (lead): a stock RPG Maker XP/VX/VX Ace save, load and the
  title's "Continue" must work with nothing in the game's folder, and an
  Essentials game's saves must stay in the same directory as before.
