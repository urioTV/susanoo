# The PokeDaisy companion channel

Status: **Susanoo side implemented and checked without a device**; not yet wired
into a host and not run against a real PokeDaisy game. The launcher's companion
(`companion.rb`, `SusanooHost`) is unchanged and remains the default.

PokeDaisy's companion extractor (`linux/pc_games/pokedaisy_companion.rb` in the
PokeDaisy repository) stays the extractor: it reads the game's party, bag,
Town Map, wild tables and battle, and its name and icon rules. This channel
only replaces how its output reaches the host and how the companion's picks
reach the game. Nothing game-specific is re-implemented in Rust.

## Where it lives

| File | Role |
|---|---|
| `crates/susanoo-app/src/companion/channel.rs` | Pure Rust state: one snapshot, one pending pick, the rules (no Ruby) |
| `crates/susanoo-app/src/companion/channel_ruby.rs` | Magnus: the `SusanooCompanionChannel` module the preload calls on the game thread |
| `crates/susanoo-app/src/companion/abi.rs` | C-ABI for a wrapper: host side (read, context, submit) and game side (publish, take) |
| `crates/susanoo-app/include/susanoo_companion.h` | The header for the C-ABI |
| `crates/susanoo-app/src/companion.rs` | `enable_pokedaisy_preload`, the opt-in branch of `install`, `clear` |
| `crates/susanoo-app/tests/companion_abi.rs` | Rust: the C-ABI against the shared channel |
| `crates/susanoo-app/tests/companion_channel_vm.rs` | Rust: the Ruby side in a real VM (one test; one VM per process) |
| `crates/susanoo-app/tests/companion_launcher_vm.rs` | Rust: without the opt-in, the launcher's companion installs as before |
| `crates/susanoo-app/tests/abi/` | C: header layout, the exported symbols, the whole round trip without Ruby |
| `tests/companion/pokedaisy/` | Ruby: the recommended PokeDaisy patch, run against stubs (both modes) |

## The contract

**Protocol 1.** Both sides check it. The Ruby side: `SusanooCompanionChannel.protocol`
must be `1` before the preload uses the channel. The C side:
`susanoo_companion_protocol()`.

### Game side (Ruby, game thread)

`SusanooCompanionChannel` is defined only when the app opted in (below), before the
preload runs. Every method is typed; none evaluates a string.

```ruby
SusanooCompanionChannel.protocol                          # => 1
SusanooCompanionChannel.publish(json, 1, frame, battle_id, menu)  # => true | false
SusanooCompanionChannel.take_action(frame, battle_id, menu)       # => {kind: :fight, index: 2} | nil
```

- `json`: the snapshot, a JSON object, at most 256 KiB. Anything else is refused
  (`false`), never raised.
- `frame`: Integer, the game's frame counter (`Graphics.frame_count`). Non-negative.
- `battle_id`: Integer (the battle's identity in the game, e.g. `battle.object_id`) or
  `nil` outside battles.
- `menu`: `"command"`, `"fight"`, `"party"`, `"bag"` or `nil` between menus.
- `take_action` returns the panel's pick for the game's next menu, or `nil`. Taking it
  forgets it. `kind` is one of `:action` (command menu: 0 FIGHT, 1 BAG, 2 POKéMON,
  3 RUN), `:fight` (move index), `:switch` (party slot), `:back` (index 0).

### Host side (C-ABI, any thread)

Header: `crates/susanoo-app/include/susanoo_companion.h`. Every function is panic-safe
(a panic returns `SUSANOO_COMPANION_PANIC`), calls no Ruby, and takes the caller's
buffers.

- `susanoo_companion_read(after_seq, buf, cap, &len, &seq)`: copies the newest snapshot
  if it is newer than `after_seq`. Returns `COPIED`, `UNCHANGED`, `TOO_SMALL` (with the
  size needed, nothing copied), or `NONE`.
- `susanoo_companion_context(&ctx)`: the newest snapshot's battle id and menu, which a
  pick must name.
- `susanoo_companion_submit(&pick)`: a typed pick (`kind`, `index`, `battle_id`,
  `menu` as the panel read them). Accepted (`0`) or refused with a negative code.

### Game side (C-ABI, for a binding that is not Magnus)

For a game that runs on another Ruby (the libretro core's mkxp-z): its binding calls
these from its own `SusanooCompanionChannel` methods, on the game thread.

- `susanoo_companion_game_publish(json, len, protocol, &state)`
- `susanoo_companion_game_take(&state, &pick)`: `TAKE_PICK` writes `pick`; `TAKE_NONE`
  writes nothing. A null `pick` is refused before the take, so nothing is lost.

`state` is `{frame, battle_id, has_battle, menu}`, the same values as the Ruby
arguments.

### Rules

- **Bounded.** One snapshot (the newest) and one pending pick. Nothing grows.
- **Fresh.** A pick is refused when the newest snapshot is older than 2 s of wall-clock
  time (the game stopped publishing). A pending pick expires after 180 game frames,
  counted on the game's own frame counter, so a paused game keeps it.
- **Checked against context.** `submit` needs: a snapshot, a battle in it, the battle
  and menu the panel named, a menu that takes that kind (`action`: command; `fight`:
  fight; `switch`: command or party; `back`: fight), an index in range, and for `fight`
  and `switch` an index within the active battler's moves / the party (read from the
  snapshot; the active battler is `battle.menuBattler`).
- **Checked again at the game.** `take` drops the pick when the battle is not the one
  it was made for, when it has expired, or when the game is in a menu that does not
  take it. Between menus (`nil`) it waits for its TTL.
- **One pending pick.** A later accepted pick replaces an earlier one.
- **Cleared per run.** `companion::clear()` (called at engine start) forgets the snapshot
  and the pick but not the sequence, so a reader's last sequence stays valid.

Refusal codes (C-ABI, negative): `-20` no snapshot, `-21` stale, `-22` no battle,
`-23` battle changed, `-24` menu changed, `-25` wrong menu for the kind, `-26` index out
of range, `-27` protocol, `-28` empty, `-29` too large, `-30` not a JSON object.
Argument errors: `-2` null pointer, `-3` a kind or menu code the protocol lacks.

## Opt-in and ordering

1. **The host opts in before the game starts:** `companion::enable_pokedaisy_preload(source)`
   with the app's trusted preload source (PokeDaisy's extractor, app-owned). Nothing
   else changes without this call. (No JNI entry point yet: the host adapter is a
   separate stage.)
2. **`companion::install(ruby)`** (called by `ruby_host.rs` as before, before the game's
   scripts): when opted in, it defines `SusanooCompanionChannel`, then evaluates the
   preload. The launcher's `SusanooHost` and `companion.rb` are **not** evaluated in
   that VM.
3. **The preload then**, per `Graphics.update` (the game thread): hooks, then
   `take_action` for a pick (handed to the game's own `request`), then the snapshot
   every 15 frames through `publish`. Picks are asked each frame; snapshots every 15.
4. **The host** reads the snapshot and the context, shows the panel, and submits the
   pick with the battle and menu it read. The game takes it at its next frame where it
   is still valid.
5. **`clear()`** runs at engine start (`nativeStart`), before the VM. A new run inherits
   nothing.

## Recommended PokeDaisy changes (not applied; PokeDaisy is untouched)

The patch is `tests/companion/pokedaisy/pokedaisy-channel.patch`, against
`linux/pc_games/pokedaisy_companion.rb` as of PokeDaisy commit `2b8a9c04` (the last
commit touching that file; the file is unchanged at `4e867f72`). It makes four
surgical edits, all guarded so that the mailbox path is the default:

1. Constant: `CHANNEL_PROTOCOL = 1`.
2. `channel?`: asks once whether `SusanooCompanionChannel` is defined on protocol 1.
3. `game_frame`, `take_channel_pick`: the per-frame pick, through the game's own
   `request(kind, index)`. Errors are rescued; a raising channel never reaches the game.
4. `publish`: when `channel?`, calls `SusanooCompanionChannel.publish(data, 1,
   game_frame, battle&.object_id, menu)` and returns; otherwise the mailbox code runs
   unchanged. `tick` calls `take_channel_pick if channel?` before its every-15-frames
   publish.

Checked in `tests/companion/pokedaisy/run.sh`: the patch applies to a copy of the file,
passes `ruby -c`, the channel mode publishes and takes as above (including a raising
channel), and the legacy mode's mailbox is **byte-identical** to the unpatched file's
(SHA-256 `8ef4093b…6da070` for the stub run).

The runner needs PokeDaisy's file (`POKEDAISY_PRELOAD=…`, default
`~/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb`); it skips with
exit 77 without one.

**What stays for the libretro core and the desktop:** those VMs do not define
`SusanooCompanionChannel`, so the mailbox remains their transport. Replacing it there
needs the core's Ruby binding to call the game-side C-ABI (above) — a separate worker's
work.

## Gaps and open issues

- **Not run in a game.** The Ruby side is checked against stubs and the Rust side in a
  real VM, not against Essentials or PokeDaisy objects.
- **No host adapter.** Nothing calls `enable_pokedaisy_preload`, reads the snapshot
  into the companion, or submits picks from the Android app or the libretro host. The
  C-ABI is the contract for that stage.
- **Symbols.** The `susanoo_companion_*` functions are exported from `libsusanoo` (the
  cdylib); checked with `nm -D` on the desktop build. Not checked in the Android `.so`.
- **Battle identity.** `battle&.object_id` is stable for one battle in one VM. A
  binding that cannot give one must pass `nil` and gets no picks (safe, but no picks).
- **Move and party counts** come from the snapshot. A snapshot without `menuBattler`
  skips the move check; the game's own menu still refuses a bad move.
- **Snapshot size.** PokeDaisy's largest snapshot is ~6 KB in the notes; the bound is
  256 KiB. Over the bound, the snapshot is refused and the host keeps the previous one.
- **No device, no emulator, no network** were used. Nothing here is on a phone.
