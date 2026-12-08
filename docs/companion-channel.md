# The PokeDaisy companion channel

Status: **Susanoo side implemented and checked without a device**; not yet run in a
real PokeDaisy game and not wired into a host by this repository. The launcher's
companion (`companion.rb`, `SusanooHost`) is unchanged and stays the default.

PokeDaisy's companion extractor (`linux/pc_games/pokedaisy_companion.rb` in the
PokeDaisy repository) stays the extractor: it reads the game's party, bag, Town
Map, wild tables and battle, and owns their names and icons. This channel only
replaces how the snapshot reaches the host and how the companion's picks reach the
game. Nothing game-specific is re-implemented in Rust.

## Where it lives

| File | Role |
|---|---|
| `crates/susanoo-app/src/companion/channel.rs` | Pure Rust state: one snapshot, one pending pick, menu incarnations and the rules (no Ruby) |
| `crates/susanoo-app/src/companion/channel_ruby.rs` | Magnus: `SusanooCompanionChannel`, called by the preload on the game thread |
| `crates/susanoo-app/src/companion/abi.rs` | C-ABI for a host: protocol, atomic read, submit |
| `crates/susanoo-app/include/susanoo_companion.h` | The C header of that ABI |
| `crates/susanoo-app/src/companion.rs` | `enable_pokedaisy_preload`, the opt-in branch of `install`, `clear` |
| `crates/susanoo-app/tests/companion_abi.rs` | Rust: the C-ABI (atomic read, tokened picks, async reads) |
| `crates/susanoo-app/tests/companion_channel_vm.rs` | Rust: the Ruby glue in a real VM (one test; one VM per process) |
| `crates/susanoo-app/tests/companion_fixtures.rs` | Rust: the snapshots the preload emits on each variant, through the channel |
| `crates/susanoo-app/tests/companion_launcher_vm.rs` | Rust: without the opt-in, the launcher's companion installs as before |
| `crates/susanoo-app/tests/abi/` | C: the header compiled against the cdylib (layout, constants, symbols, errors) |
| `tests/companion/pokedaisy/` | Ruby: the recommended PokeDaisy patch, `test.rb` (stubs, both modes), `variants.rb` (generic, reborn, classic through the real hooks), `fixtures/`, `run.sh` |

## Menu incarnations (why a pick can be trusted)

A pick answers one **menu incarnation**: one visible entry into one battle menu,
for one battler, in one battle. The same menu shown again (the same command menu
next turn, the same menu re-entered, another battler's menu, a replayed round, a
new battle or a new run) is a different incarnation, and a pick made for the old
one must never reach the new one.

- The game counts its menu entries: every `menu_enter` (the wrapper of every battle
  menu in every variant) bumps `menu_id`.
- Each frame the game reports its observation `(battle_id, menu_id, menu,
  battler)`; each publish reports the same. The channel gives every distinct
  observation a **token**: contiguous identical observations keep it, any change
  gives a new one. Tokens are monotonic and never reused, not even across runs.
- A snapshot carries the token it was published under. The host reads the snapshot
  and that token **in one call**; a pick names the token. It is accepted only if the
  token is the current one, and the battle, battler and menu it names are the
  current ones.
- Repeated equivalent snapshots keep the token, so a pick on a repeated snapshot of
  the same menu is accepted (no sequence match is needed, so a pick made after a newer
  snapshot of the same menu is accepted too). A pick is refused only when the menu
  really changed.
- A pick the game has not taken is dropped as soon as the game observes a different
  incarnation, and after 180 game frames in the same one.

## The contract

**Protocol 1.** The Ruby side checks `SusanooCompanionChannel.protocol == 1` before
using the channel; the C side `susanoo_companion_protocol()`.

### Game side (Ruby, game thread, a Magnus call)

`SusanooCompanionChannel` is defined only when the app opted in (below), before the
preload runs. Typed arguments only; nothing is evaluated.

```ruby
SusanooCompanionChannel.protocol
  # => 1
SusanooCompanionChannel.publish(json, 1, frame, battle_id, menu, battler, menu_id)
  # => true | false          (false = refused, never raised)
SusanooCompanionChannel.take_action(frame, battle_id, menu, battler, menu_id)
  # => {kind: :fight, index: 2} | nil
```

- `json`: the snapshot, a JSON object, at most 256 KiB; a larger string is refused
  before it is copied.
- `frame`: non-negative Integer, the game's frame counter (`Graphics.frame_count`).
- `battle_id`: Integer (the battle's identity; `battle.object_id`), or nil.
- `menu`: `"command"`, `"fight"`, `"party"`, `"bag"`, or nil between menus.
- `battler`: the battler whose menu it is (Integer), or nil.
- `menu_id`: the game's menu entry counter (Integer). A menu without it is observed
  as no menu.
- `take_action` returns the pick for the game's own request, or nil. `kind` is
  `:action` (command menu: 0 FIGHT, 1 BAG, 2 POKéMON, 3 RUN), `:fight` (move index),
  `:switch` (party slot), `:back` (index 0). Taking it forgets it.

### Host side (C-ABI, any thread, no Ruby)

Header: `crates/susanoo-app/include/susanoo_companion.h`. Three functions; each
returns a code and never unwinds (a panic returns `-100`).

```c
typedef struct SusanooCompanionSnapshot {  /* 48 bytes */
  uint64_t seq; uint64_t token; int64_t battle_id; size_t len;
  int32_t battler; uint32_t has_battle; uint32_t menu;
} SusanooCompanionSnapshot;

typedef struct SusanooCompanionPick {      /* 32 bytes */
  uint32_t kind; int32_t index; int32_t battler; uint32_t menu;
  int64_t battle_id; uint64_t token;
} SusanooCompanionPick;

uint32_t susanoo_companion_protocol(void);
int32_t  susanoo_companion_read(uint64_t after_seq, uint8_t *buf, size_t cap,
                                SusanooCompanionSnapshot *out);
int32_t  susanoo_companion_submit(const SusanooCompanionPick *pick);
```

- **`read`** copies the newest snapshot if it is newer than `after_seq`. The JSON
  and the header (`seq`, `token`, battle, battler, menu, `len`) come from the same
  stored snapshot under one lock, so they cannot be mixed. Results: `0` copied
  (buffer holds `len` bytes, `out` written), `1` unchanged (nothing written), `2`
  too small (`out` written, `out->len` is the size to retry with), `-1` no snapshot
  yet, `-2` a null pointer.
- **`submit`** takes a pick that names the token it was shown under. Results: `0`
  accepted (it waits for the game's next frame in that menu), otherwise a refusal:
  `-20` no snapshot, `-21` snapshot older than 2 s, `-22` no battle, `-23` another
  battle, `-24` another menu, `-25` the menu does not take that kind, `-26` index out
  of range (or the move/party count is not in the snapshot), `-27` protocol, `-28`
  empty, `-29` too large, `-30` not an object, **`-31` token is not the current menu
  incarnation**, **`-32` another battler**. Argument errors: `-2` null pointer, `-3`
  a kind or menu code the protocol lacks (a pick always names menu 1..4).

Menu codes: 1 `command`, 2 `fight`, 3 `party`, 4 `bag`; 0 is "none" (a snapshot
between menus; never a pick's menu). Battler `-1` is "none".

### No game-side C export

There is no C export for the game side. The game runs in the same Magnus VM as
the engine (`ruby_host.rs`): the libretro shim in the sibling worktree
(`susanoo-libretro`) hands its preload to `enable_pokedaisy_preload` and gets the
Magnus module, as the launcher does. A C game-side entry would have no consumer, so
it is not part of the ABI.

## Opt-in and ordering

1. **The host opts in before the game starts:** `companion::enable_pokedaisy_preload(source)`
   with the app's trusted preload source. The libretro core does this in
   `retro_load_game`, under its `pokedaisy-companion` feature (on by default), from the
   file the frontend named before the load:

   ```c
   /* Optional, not a libretro entry point: resolve it with dlsym before retro_load_game. */
   void susanoo_libretro_set_preload(const char *ruby_path); /* NULL or "" clears */
   uint32_t susanoo_libretro_api_version(void);              /* 2 (1 had no data dir) */

   /* Or, for a host that cannot resolve extra symbols: */
   SUSANOO_LIBRETRO_PRELOAD=/path/to/pokedaisy_companion.rb
   ```

   The core reads the file once (regular, UTF-8, at most 1 MiB), hands its text to
   `enable_pokedaisy_preload` before the engine's thread starts, and the engine's
   `companion::install` does the rest. A missing or unreadable file is a warning, not a
   failed load. The path is the application's own file: the core never looks for a
   preload in the game's folder. `docs/libretro.md` has the core's side, and the three
   `susanoo_companion_*` C functions are exported from `libsusanoo_libretro.so` as well
   (the same library the frontend loads as a core). Nothing else changes without the call.
2. **`companion::install(ruby)`** (from `ruby_host.rs`, before the game's scripts): when
   opted in it defines `SusanooCompanionChannel`, then evaluates the preload. The
   launcher's `SusanooHost` and `companion.rb` are not evaluated in that VM.
3. **The preload, per `Graphics.update` (game thread):** the battle hook and menu
   wrappers run as the game calls them (each menu entry calls `menu_enter`); then
   `take_action` (every frame, so a pick is taken in the frame its menu is open); then
   the snapshot every 15 frames through `publish`.
4. **The host** reads the snapshot with `read`, shows the panel, and submits a pick
   with the token it read. The game takes it at its next frame, if still valid.
5. **`clear()`** runs at engine start (`nativeStart`), before the VM. Tokens keep
   counting, so nothing from the last run is valid in the next.

## Recommended PokeDaisy changes (not applied; PokeDaisy is untouched)

The patch is `tests/companion/pokedaisy/pokedaisy-channel.patch`, against
`linux/pc_games/pokedaisy_companion.rb` at PokeDaisy commit `2b8a9c04` (the last
commit touching that file; unchanged through `4e867f72`). Edits, all guarded so the
mailbox stays the default:

1. Constant `CHANNEL_PROTOCOL = 1`.
2. `channel?` (asked once per VM), `game_frame`, `take_channel_pick`.
3. `menu_enter(kind, battler = menu_battler)` and `menu_id`: the counter that makes
   each menu entry its own incarnation. Every place that set `menu` now calls it:
   the generic command, fight, bag and party wrappers, Reborn's shared
   `hook_scene` wrappers (command, fight, fight DX, bag, party for switches) and the
   battle's own item-menu wrapper. Exits still set `menu = nil`. The battler is kept
   when a menu names none, as before.
4. `publish` passes `(data, CHANNEL_PROTOCOL, game_frame, battle&.object_id, menu,
   menu_battler, menu_id)` when `channel?`; otherwise the mailbox code runs unchanged.
   `tick` calls `take_channel_pick if channel?` (every frame, before its every-15-frames
   publish), which passes `(game_frame, battle&.object_id, menu, menu_battler, menu_id)`
   and hands a pick to the game's own `request`.

What the variant checks found about the battle field the preload already emits (no
change needed for it): every variant's battle hash carries `menu` and `menuBattler`,
and `player` entries carry `index` and `moves`. Generic (`battle_snapshot`), Reborn
(`PokeDaisyReborn.battle`) and Classic (`PokeDaisyClassic.battle`) all do. The
fight-menu count the channel checks is the moves of the battler `menuBattler` names.
Turn numbers are not in the battle field and are not needed: a new turn always enters
a menu again, which is a new `menu_id`.

Checks, in `tests/companion/pokedaisy/run.sh`:

- the patch applies to a copy of the file and passes `ruby -c`;
- `test.rb` channel mode: publishes and takes with the seven and five typed
  arguments, counts menu entries, survives a raising channel;
- `test.rb` legacy mode, and the legacy mailbox is byte-identical to the unpatched
  file's (SHA-256 `8ef4093b…6da070` for the stub run);
- `variants.rb` on generic, reborn and classic: the battle is driven through the real
  `pbStartBattle` hook and the real menu wrappers (command for battler 0, command for
  battler 2, fight, bag); each entry gets its own `menu_id`, the battle field names the
  menu and battler the channel was told, and the active battler's move count is the
  battle's;
- the fight menu's snapshot of each variant is committed in `fixtures/` and compared
  byte for byte (`UPDATE=1` regenerates); `companion_fixtures.rs` feeds each one to the
  channel.

The runner needs PokeDaisy's file (`POKEDAISY_PRELOAD=…`, default
`~/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb`) and skips with
exit 77 without one. `pokedaisy-channel.patch` has blank context lines (a single
space each), which unified diff requires; `.gitattributes` in that directory turns
off the whitespace check for the `.patch` file only, so `git show --check` stays
clean for the rest.

**Libretro and desktop:** their VMs do not define `SusanooCompanionChannel` unless
they opt in, so the mailbox stays their transport until a build opts in.

## Gaps and open issues

- **Not run in a game.** The Ruby side is checked against stubs of the variants'
  objects; the Rust side in a real VM and against the committed fixtures. No
  Essentials or PokeDaisy game was run.
- **Variant stubs are not the games.** `variants.rb` stubs the methods the preload
  calls on each engine's objects (the names come from the preload's own code). A
  mismatch with a real game's method names would show as a missing field (guarded
  to nil), not as an error, so a real-game check is still needed per variant.
- **The publish dedupe.** `publish` skips a snapshot equal to the last one. Snapshots
  carry `frame`, so consecutive snapshots never match and every 15-frame publish goes
  out; a menu entry is therefore visible to the host within at most 15 frames.
- **Symbols.** This change exports only the three host functions from the cdylib
  (`libsusanoo`), checked with `nm -D` on the desktop build. Not checked in the
  Android `.so`.
- **Counts.** A fight or switch pick needs the move count or party size in the
  snapshot of its token; without them it is refused (`-26`), never guessed.
- **Battle identity.** `battle&.object_id` is stable for one battle in one VM. A
  binding that cannot give one must pass nil and gets no picks (safe).
- **No device, no emulator, no network**: nothing here ran on a phone or in a
  game.
