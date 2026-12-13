# The PokeDaisy companion channel

Status: **implemented in Susanoo and carried by PokeDaisy's own preload since
`03bb72d4`** (the device-verified `5ef81675` adds the quick menu's fields, the
in-flight `93f2804` the bike's state); the
launcher's companion (`companion.rb`, `SusanooHost`) stays the default for games
without a preload. Protocol stays **1**: snapshots, picks and the three original
C functions are byte-for-byte unchanged; requests
(`SUSANOO_COMPANION_REQUEST_*`) are additive.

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
| `crates/susanoo-app/src/companion/abi.rs` | C-ABI for a host: protocol, atomic read, submit, request |
| `crates/susanoo-app/src/companion/request.rs` | Pure Rust: the one pending request, its id, its answer and its expiry (no Ruby) |
| `crates/susanoo-app/include/susanoo_companion.h` | The C header of that ABI |
| `crates/susanoo-app/src/companion.rs` | `enable_pokedaisy_preload`, the opt-in branch of `install`, `clear` |
| `crates/susanoo-app/tests/companion_abi.rs` | Rust: the C-ABI (atomic read, tokened picks, async reads) |
| `crates/susanoo-app/tests/companion_channel_vm.rs` | Rust: the Ruby glue in a real VM (one test; one VM per process) |
| `crates/susanoo-app/tests/companion_request_abi.rs` | Rust: the request C-ABI end to end (queue, busy, take, answer, expiry, new run, every code in range) |
| `crates/susanoo-app/tests/companion_request_vm.rs` | Rust: `take_request`/`answer_request` in a real VM (one test; one VM per process) |
| `crates/susanoo-app/tests/companion_fixtures.rs` | Rust: the snapshots the preload emits on each variant, through the channel |
| `crates/susanoo-app/tests/companion_launcher_vm.rs` | Rust: without the opt-in, the launcher's companion installs as before |
| `crates/susanoo-app/tests/abi/` | C: the header compiled against the cdylib (layout, constants, symbols, errors) |
| `tests/companion/pokedaisy/` | Ruby: the preload checks (the channel's historical patch, `test.rb` in both modes, `variants.rb` for generic, reborn and classic through the real hooks, `fixtures/`, `run.sh`) |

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

Header: `crates/susanoo-app/include/susanoo_companion.h`. Five functions; each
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
int32_t  susanoo_companion_request(uint32_t request, int32_t arg, uint64_t *out_id);
int32_t  susanoo_companion_request_result(uint64_t id, int32_t *out_code);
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

The two request functions are the other direction and have their own section
below (`requests`).

### No game-side C export

There is no C export for the game side. The game runs in the same Magnus VM as
the engine (`ruby_host.rs`): the libretro core (`susanoo-libretro`) hands its
preload to `enable_pokedaisy_preload` and gets the Magnus module, as the launcher
does. In the core's optional WASM runtime the same preload travels as
`wasm_host::Options.preload` and the guest's own companion installs it; the
channel's C ABI (`susanoo_companion_*`) is exported from the one library either
way. A C game-side entry would have no consumer, so it is not part of the ABI.

## Requests: asking the game to do something

A **request** is the one thing the host asks the game to *do*: save, heal, fly, use a
Repel, or any other field action the host and its preload agree on. It is one code
plus one integer argument, carried the same way for every code and run by **the
game's own Ruby**, at a moment it chooses.

The **core transports any code in `1..=SUSANOO_COMPANION_REQUEST_MAX` (1023)**, with
its argument unchanged, and never interprets either. `0` and anything above the
maximum are refused `-3 BAD_CODE`. The meanings belong to the host and to the
preload it ships: a new field action is a line in the host and a line in its
preload, never a new Susanoo release.

The well-known codes are the ones the PokeDaisy host uses. They are documentation
for the core: nothing in Susanoo branches on them.

| Code | Constant | The host asks for | `arg` | Essentials' own routine (the host's choice) |
|---|---|---|---|---|
| `1` | `SUSANOO_COMPANION_REQUEST_SAVE` | a save | 0 (unused) | `Game.save` on v20+, `pbSave` on older ones |
| `2` | `SUSANOO_COMPANION_REQUEST_HEAL` | the party healed | 0 (unused) | `pbHealAll` / `$player.heal_party` |
| `3` | `SUSANOO_COMPANION_REQUEST_PC` | the game's own Pokémon storage PC, opened on the field | 0 (unused) | `pbPokeCenterPC` |
| `4` | `SUSANOO_COMPANION_REQUEST_FLY` | a flight to a destination | the destination id (the host's convention) | the game's own fly routine |
| `5` | `SUSANOO_COMPANION_REQUEST_FLASH` | the field lit up with Flash | 0 (unused) | the game's own Flash routine |
| `6` | `SUSANOO_COMPANION_REQUEST_REPEL` | a Repel used | 0 (unused) | the game's own Repel routine |
| `7` | `SUSANOO_COMPANION_REQUEST_BIKE` | the bicycle mounted or put away | 0 (unused) | the game's own bike routine |
| `8` | `SUSANOO_COMPANION_REQUEST_ROD` | the fishing rod used | 0 (unused) | the game's own rod routine |
| `9` | `SUSANOO_COMPANION_REQUEST_WILD` | wild encounters turned on or off | 1 on, 0 off | the game's own encounter switch |
| `10`..`1023` | — | whatever the host and its preload agree on | the host's | the host's |

A screen expansion is the same shape and needs no core export: the host asks
through a code its preload honours (PokeDaisy's `EXPAND` is `11`), the game
resizes itself (`Graphics.resize_screen`), and the core announces the new
picture size with `RETRO_ENVIRONMENT_SET_GEOMETRY` before the next picture.

The right column and the well-known codes above `3` are the **host's** knowledge,
not Susanoo's. The core checks that a code is in range and transports it with its id
and its answer; it never learns what SAVE, FLY or WILD means, and it never reads the
argument. A save request is deliberately not an emulator save state
(`retro_serialize` was reverted): the file the game writes is the game's, with its
own correctness rules. Susanoo carries the request, the id and the number the game
answered with, and nothing else.

State: `crates/susanoo-app/src/companion/request.rs` (plain Rust, in the same
mutex as the snapshot and the pick). The Ruby side and the C side reach it the
same way they reach the rest of the channel.

### Game side: taking a request (Ruby, game thread, a Magnus call)

```ruby
SusanooCompanionChannel.take_request
  # => [id, request, arg] | nil    (marks it taken; the first call of a run also
                                  #  registers that the preload supports requests)
SusanooCompanionChannel.answer_request(id, code)
  # => true | false                (false for a stale id, one already answered or
                                  #  expired, and for a code only the core may give)
```

`take_request` is called every frame from the preload's `Graphics.update` hook, as
`take_action` is; it returns `nil` when there is nothing to take, and it never
raises. The `request` it hands over is the code the host queued — the well-known one
from the table, or any other in `1..=1023` — with its argument unchanged. A request
is taken once. `answer_request` must be given the id it took; the game's codes are
`0` OK, `-1` NOT_NOW (not on the field, busy — retry), `-2` UNSUPPORTED (the game
has no such routine) and `-3` FAILED (the routine raised or returned false). `-4`
is the core's own and is refused from Ruby.

### Host side: queueing one and reading the answer (C-ABI, any thread, no Ruby)

```c
#define SUSANOO_COMPANION_REQUEST_MAX 1023u /* the largest code the protocol carries */
#define SUSANOO_COMPANION_REQUEST_SAVE 1u   /* the game saves through its own routine; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_HEAL 2u   /* the game heals the party through its own routine; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_PC 3u     /* the game opens its own Pokémon storage PC; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_FLY 4u    /* the game flies the player to the destination in arg */
#define SUSANOO_COMPANION_REQUEST_FLASH 5u  /* the game lights the field up with Flash; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_REPEL 6u  /* the game uses a Repel; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_BIKE 7u   /* the game mounts or puts away the bicycle; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_ROD 8u    /* the game uses the fishing rod; arg unused, 0 */
#define SUSANOO_COMPANION_REQUEST_WILD 9u   /* the game turns wild encounters on (arg 1) or off (0) */
/* Any other code in 1..=SUSANOO_COMPANION_REQUEST_MAX is carried the same way;
 * the argument is carried verbatim for every code and never read by the core. */

#define SUSANOO_COMPANION_REQUEST_ACCEPTED 0     /* queued: *out_id written */
#define SUSANOO_COMPANION_REQUEST_BUSY (-40)     /* one is queued/taken, unanswered */
#define SUSANOO_COMPANION_REQUEST_UNKNOWN (-41)  /* not the latest request */
#define SUSANOO_COMPANION_REQUEST_NO_GAME (-42)  /* the game never took one this run */
#define SUSANOO_COMPANION_REQUEST_ANSWERED 0     /* result: *out_code written */
#define SUSANOO_COMPANION_REQUEST_PENDING 1      /* result: queued or running */

#define SUSANOO_COMPANION_ANSWER_OK 0
#define SUSANOO_COMPANION_ANSWER_NOT_NOW (-1)
#define SUSANOO_COMPANION_ANSWER_UNSUPPORTED (-2)
#define SUSANOO_COMPANION_ANSWER_FAILED (-3)
#define SUSANOO_COMPANION_ANSWER_EXPIRED (-4)    /* the core's own */

int32_t susanoo_companion_request(uint32_t request, int32_t arg, uint64_t *out_id);
int32_t susanoo_companion_request_result(uint64_t id, int32_t *out_code);
```

- **`request`** queues one request of any code in `1..=SUSANOO_COMPANION_REQUEST_MAX`
  (the well-known ones or the host's own) and writes a fresh,
  non-zero id. Results: `0` queued; `-2` a null `out_id`; `-3` `0` or a code above
  the maximum; `-40` another request is queued or taken and unanswered;
  `-42` the game never took a request this run, so its preload does not support
  requests. A request is *not* treated as "there is a game running": that is what
  the snapshot is for. The rules below are the same for every code.
- **`request_result`** reports how it stands: `1` pending (queued, or taken and
  running), `0` answered with `*out_code` written (one of the `ANSWER_*` codes —
  the game's own, or the core's `-4`), `-41` an id that is not the latest (a newer
  request replaced it, or a new run began), `-2` a null `out_code`.
- **One at a time.** A second request while the first is queued or taken is `-40`.
  Once answered — by the game or by the core's expiry — the queue is free again.
- **Ids never repeat.** They count up across runs, so an answer meant for the last
  run names nothing in this one (`-41`); a new run (`clear()`) also forgets which
  requests were pending and that a taker existed.
- **Expiry is the core's, and it is wall clock.** A request the game does not take
  within **10 seconds** is answered `-4 EXPIRED` by the core: the next
  `request_result` returns `0` with `-4`, and `take_request` will not hand it out.
  Wall clock, not game frames, because `take_request` carries no frame number and
  a frozen game (its frames stopped) must expire too.
- **A taken request has no core deadline.** Once the game took it, its routine is
  running and the answer is the only honest end; a frontend that wants a bound
  uses its own timeout (and sees `1` until the answer or the end of the run).

### A reference preload snippet (the HOST's code, not Susanoo's)

What SAVE, HEAL and PC mean is decided here, in the host's Ruby, and nowhere else —
and the same goes for FLY, FLASH, REPEL, BIKE, ROD, WILD and every code above them:
the core carries any code in range, so a new field action is a case in `routine_for`
below and a button in the host. This is the shape a PokeDaisy preload would use: take
a request every frame, refuse when the game is not on the field, call the game's own
routine for the code, then answer with the game's result.

```ruby
# PokeDaisy's preload, not Susanoo. HOST code: the request codes and the
# routine each one runs are this file's business, not the channel's. Included for
# illustration; not applied by this repository and not part of the contract.
module PokeDaisyRequests
  SAVE = 1        # SusanooCompanionChannel request code: SUSANOO_COMPANION_REQUEST_SAVE
  HEAL = 2        # SUSANOO_COMPANION_REQUEST_HEAL
  PC   = 3        # SUSANOO_COMPANION_REQUEST_PC
  KINDS = [SAVE, HEAL, PC].freeze
  OK = 0
  NOT_NOW = -1
  UNSUPPORTED = -2
  FAILED = -3

  module_function

  # Called every frame from the preload's Graphics.update wrapper, after the
  # game's own menus have been served for that frame.
  def tick
    request = SusanooCompanionChannel.take_request
    return if request.nil?

    id, kind, _arg = request
    SusanooCompanionChannel.answer_request(id, run(kind))
  end

  # One code, one answer. A routine that returns at once (SAVE, HEAL) is answered
  # in this frame; PC runs the game's storage scene until the player leaves it, so
  # its answer comes when it returns (a taken request has no core deadline).
  def run(kind)
    return UNSUPPORTED unless KINDS.include?(kind)
    return NOT_NOW unless on_the_field?

    routine = routine_for(kind)
    return UNSUPPORTED if routine.nil?

    # The routine is the game's: only an explicit false (or a raise, below) is a
    # failure, since some builds end a routine with nil.
    routine.call == false ? FAILED : OK
  rescue SystemExit
    raise                       # a game that must stop still stops
  rescue Exception => error     # the engine's MKXPError is not a StandardError
    warn("request: kind #{kind} raised #{error.class}: #{error.message}")
    FAILED
  end

  # The game's own routine for a code, or nil when this build has none.
  def routine_for(kind)
    case kind
    when SAVE then save_routine
    when HEAL then heal_routine
    when PC   then pc_routine
    end
  end

  # "On the field" is the host's judgement: a map scene, a player, no message
  # window and no menu. Saving, healing or opening the PC mid-battle or mid-message
  # is the game's problem to refuse, so only the obvious states are accepted here.
  def on_the_field?
    return false unless defined?($scene) && $scene.is_a?(Scene_Map)
    return false if defined?($game_temp) && $game_temp && $game_temp.message_window_showing
    defined?($game_player) && !$game_player.nil?
  end

  # Essentials v20+ `Game.save`, older `pbSave` (a private top-level method), or
  # nil. Calling the old one on `main` is what the game's own menus do.
  def save_routine
    if defined?(Game) && Game.respond_to?(:save)
      -> { Game.save }
    elsif (main = TOPLEVEL_BINDING.receiver).respond_to?(:pbSave, true)
      -> { main.send(:pbSave) }
    end
  end

  # Essentials' `pbHealAll` (a private top-level method), or the player's own
  # `heal_party` on a build that has it. `pbHealAll` returns nil, which is a
  # success, so it is only ever compared against false.
  def heal_routine
    main = TOPLEVEL_BINDING.receiver
    if main.respond_to?(:pbHealAll, true)
      -> { main.send(:pbHealAll) }
    elsif defined?($player) && $player.respond_to?(:heal_party)
      -> { $player.heal_party }
    end
  end

  # Essentials' `pbPokeCenterPC` (a private top-level method): it opens the game's
  # own storage scene and returns when the player leaves it.
  def pc_routine
    main = TOPLEVEL_BINDING.receiver
    -> { main.send(:pbPokeCenterPC) } if main.respond_to?(:pbPokeCenterPC, true)
  end
end

# The preload's existing Graphics.update wrapper calls PokeDaisyRequests.tick.
```

Rules the snippet keeps, which any preload must keep for every code: answer with the
id `take_request` returned (in that frame for a routine that returns at once, when it
returns for one that runs a scene, as PC does), never take twice, answer `-2` when
the game has no such routine rather than raising, and answer `-3` for a raised or
false routine instead of leaving the host waiting. It also never writes into the
game's folder: the save file is the game's own, written by the game's own routine,
the PC is the game's own, and the log line is `warn` (the engine's stderr), not a
new file.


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

## PokeDaisy changes (applied upstream; the patch is the historical recipe)

PokeDaisy applied the change in its commit `03bb72d4` (*Susanoo companion: the
final ABI, and the PokeDaisy preload patch applied*). The device-verified
`5ef81675` adds the quick menu's `repel` field to the channel's snapshot, and the
in-flight `93f2804` (the REPEL host callback) adds `bike`; a checkout at `5ef81675`
or later needs nothing from this repository.

`tests/companion/pokedaisy/pokedaisy-channel.patch` is kept as the historical
recipe for a checkout that predates that commit: it applies to
`linux/pc_games/pokedaisy_companion.rb` at `2b8a9c04` (the last pre-channel
revision). The runner uses it only on such a file; a preload that already carries
`SusanooCompanionChannel` is used as it is. Edits, all guarded so the mailbox
stays the default:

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

- the checkout is recognised: an integrated preload (one that already carries
  `SusanooCompanionChannel`, PokeDaisy `03bb72d4` or later) is used as it is, so no
  patch is applied; a pre-channel one gets the historical patch applied to a copy,
  and either way the result passes `ruby -c`;
- `test.rb` channel mode: publishes and takes with the seven and five typed
  arguments, counts menu entries, survives a raising channel;
- `test.rb` legacy mode, and the legacy mailbox is byte-identical to the base
  preload's (SHA-256 `8ef4093b…6da070` for the stub run). The base is the last
  pre-channel revision from the checkout's git history (`POKEDAISY_PRISTINE=…` for
  a copy without history); without one the comparison is skipped, not failed. The
  mailbox's bytes deliberately do not change: `repel`, `bike` and `dark` are added
  to the snapshot only for the channel (`snapshot(with_syms)`), never to the
  mailbox;
- `variants.rb` on generic, reborn and classic: the battle is driven through the real
  `pbStartBattle` hook and the real menu wrappers (command for battler 0, command for
  battler 2, fight, bag); each entry gets its own `menu_id`, the battle field names the
  menu and battler the channel was told, and the active battler's move count is the
  battle's;
- the fight menu's snapshot of each variant is committed in `fixtures/` and compared
  with what the preload emits (`UPDATE=1` regenerates, from a preload that has both
  fields); `companion_fixtures.rs` feeds each one to the channel. The fixtures were
  generated from PokeDaisy `93f2804` and carry `repel`/`bike`. A preload that
  predates a field is compared without it, since it cannot emit it: the
  device-verified `5ef81675` has `repel` but not `bike`, and the historical
  pre-channel preload neither. A difference anywhere else still fails.

The runner needs PokeDaisy's file (`POKEDAISY_PRELOAD=…`, default
`~/Projects/android/pokedaisy/linux/pc_games/pokedaisy_companion.rb`) and skips with
exit 77 without one. `pokedaisy-channel.patch` has blank context lines (a single
space each), which unified diff requires; `.gitattributes` in that directory turns
off the whitespace check for the `.patch` file only, so `git show --check` stays
clean for the rest.

## Device evidence (emulator-5554)

A PokeDaisy APK built at `5ef81675`, with the Susanoo core from this tree's libretro
build, ran the `tests/pokedaisy` fixture game on `emulator-5554`. The app's UI
reached the core and the preload over the channel: FLY (Moss, destination 2,4,8),
FLASH (the dark flag true -> false), BIKE (mounted) and ROD (SUPERROD, on water);
an earlier run's HEAL healed Pip to 52/52. The next APK (`93f28041f`) added REPEL
(the fixture's 100-step repel, the bag's count 1 -> 0, so the item was used through
the game's own `pbRepel`) and BIKE's GET OFF while riding. REPEL's argument is the
kind the shared menu picked (0 = the best in the bag, 1 / 2 / 3 the requested kind;
PokeDaisy maps its item ids onto them).

A real Essentials game was run too: Infinite Fusion, on the same emulator. SAVE NOW
saved through the game's own routine (its field save persisted, the file written in
the app's save folder), was refused while a message was up, and a restored save was
picked up by the game's own Continue; HEAL answered OK on the free field (the party
was already full, so no HP change was seen); PC opened the game's built-in screen;
the field HUD stayed hidden while a message was up. The fixture and the variants
distinguish (the fixture's own markers name which routine ran).

Nothing was run on a physical phone; logcat from the emulator is the evidence.

**Libretro and desktop:** their VMs do not define `SusanooCompanionChannel` unless
they opt in, so the mailbox stays their transport until a build opts in.

## Gaps and open issues

- **One real Essentials game was run** (Infinite Fusion: SAVE NOW, HEAL, PC, the
  field HUD, the battle panel — *Device evidence*); the other variants (Reborn,
  Rejuvenation, the v16 / v17 engines) are still stubs of their objects only, so a
  real-game check per variant remains.
- **Requests, game side: the fixture answers them.** `tests/pokedaisy` is the
  fixture that answers a SAVE: it has Essentials v20+'s `Game.save` (writing its own
  save under `System.data_directory`), and `tests/pokedaisy/verify.sh` drives the
  request path on the host with PokeDaisy's real preload and a stand-in channel —
  `-1 NOT_NOW` with the menu open and in a battle, `0 OK` on the field, the
  routine's marker, and the file the answer found. Its run F queues every request
  code (SAVE, HEAL, PC, FLY, FLASH, REPEL, BIKE, ROD) three times: off the field
  each is `-1` with no routine run, on it each is `0` with the game's own routine
  (a stub of Essentials' one) logging `PKFIX: FIELD …` and changing the fixture's
  state — the party healed, the repel's steps and item, the bike, the dark map, the
  fly destination, the water in front. Not run: SAVE NOW and the QUICK MENU's
  notices on the device, the core's ids and expiry (`companion_request_abi.rs`
  covers those in Rust), and a real Essentials game (which the fixture stands in
  for).
- **Variant stubs are not the games.** `variants.rb` stubs the methods the preload
  calls on each engine's objects (the names come from the preload's own code). A
  mismatch with a real game's method names would show as a missing field (guarded
  to nil), not as an error, so a real-game check is still needed per variant.
- **The publish dedupe.** `publish` skips a snapshot equal to the last one. Snapshots
  carry `frame`, so consecutive snapshots never match and every 15-frame publish goes
  out; a menu entry is therefore visible to the host within at most 15 frames.
- **Symbols.** The change exports only the five host functions, from the cdylib
  (`libsusanoo`) and from `libsusanoo_libretro`: checked with `nm -D` on the desktop
  build and in both Android libraries (arm64-v8a and x86_64).
- **Counts.** A fight or switch pick needs the move count or party size in the
  snapshot of its token; without them it is refused (`-26`), never guessed.
- **Battle identity.** `battle&.object_id` is stable for one battle in one VM. A
  binding that cannot give one must pass nil and gets no picks (safe).
- **Requests on a device: the fixture game only.** `request.rs`, the two C
  functions and the two Ruby methods are unit- and VM-tested (queue, busy,
  unknown, expiry, answer, new run, a code at each end of the range, `0` and
  `MAX + 1` refused, FLY's destination and WILD's flag crossing both ways) and the
  C header compiles against the library. On the emulator the fixture game answered
  the field codes (HEAL, FLY, FLASH, REPEL, BIKE, ROD; earlier builds' runs also
  covered SAVE, PC, the HUD and the battle panel there), and Infinite Fusion answered
  SAVE NOW, HEAL and PC through its own routines (see *Device evidence*). The fixture
  in `tests/pokedaisy` answers them all on the host, through stubs of the routines
  the preload calls.
- **`-42` before the game's first frame.** The "a taker exists" flag is set by the
  preload's first `take_request` of the run, which is a frame hook. A host that
  requests a save before the game has run one frame is told `-42`; ask once the
  game is running (a snapshot is a good sign) and treat `-42` as "not yet", or
  retry.
- **A taken request has no core deadline.** A preload that takes one and never
  answers leaves the host at `PENDING` until the run ends. The preload must answer
  as soon as it has its code — the same frame for SAVE and HEAL, when the scene PC
  opens returns for PC — and the frontend should still bound its own wait.
- **Expiry is wall clock.** A device that stalls for ten seconds between queueing
  and the game's next frame gets `-4` even though the game was alive; the host may
  simply ask again.
- **No physical phone, no network**: the only device run was the emulator above;
  the stub and host checks still stand in for the real games' objects.
