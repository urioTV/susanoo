# Lead verification of the PokeDaisy fixture on emulator-5554

**Not run by the agent that wrote this.** Nothing here calls adb or a device; the commands are for the lead to run.
Everything the lead needs from the host is already built and checked by `tests/pokedaisy/verify.sh`.

## 0. Facts from the PokeDaisy checkout (read-only research)

Checkout: `~/Projects/android/pokedaisy` (read only, nothing changed there).

- **Import**: the library's `+` menu, `ADD A PC GAME` (`LibraryActivity` → `pickPcGame`, an `OpenDocument` picker for
  `*/*`) → `PcLibrary.import`: a `.zip` or `.7z` is unpacked into `pc/games/<title>/`, the `Game.ini` found up to four
  folders deep. Title on the card: `Game.ini`'s `Title=`, here **PokeDaisy Fixture**.
- **Flags** (`FeatureFlags.kt`): a flag is on by build property or by a marker file `<root>/features/<name>`:
  - `pc-games` → PC games visible (`FEATURE_PC_GAMES` or the marker);
  - `susanoo` → the Susanoo backend (`FEATURE_SUSANOO` or the marker). A build without `-Ppokedaisy.susanooCore=<dir>`
    has `FEATURE_SUSANOO` false, so the marker is the only switch for a debug build.
- **Root** (`AppStorage.root`): the external files folder `/sdcard/Android/data/<id>/files/` if the app can use it, else
  the app's private `files/` (a `storage-internal` file in the private `files/` says so: `AppStorage.choose`). `<id>` is `com.pokedaisy.app.dev` for the `dev`
  build (`make install-dev`), `com.pokedaisy.app` for the others. Check which one the device has before writing a marker.
- **Play** (`LibraryActivity.playPc`): `SusanooBackend.refusal(context) == null` → `SusanooGameActivity` (its own process
  `:susanoo`); refused → the mkxp-z path. Refusal rules: flag off, Android below 9, ABI not arm64-v8a / x86_64, no core
  in `nativeLibraryDir`.
- **Core**: `libsusanoo_libretro.so` is built in the Susanoo worktree with
  `crates/susanoo-libretro/build-android.sh` (native runtime by default, so the
  library carries CRuby 3.1 itself) into `android/out/libretro/{arm64-v8a,x86_64}/`,
  the latter for an x86_64 emulator. `RUNTIME=wasm` builds the optional guest
  core instead; the emulator check below expects the native one. A build with it needs a folder `<dir>/<abi>/libsusanoo_libretro.so` plus `<dir>/LICENSE`, passed as
  `-Ppokedaisy.susanooCore=<dir>` (the `dev` variant's build command: check `Makefile` / `docs/DEVELOPMENT.md`). Whether
  that build is wanted on the emulator is the lead's call.
- **Preload**: `SusanooGameActivity` stages the app's companion preload (`SusanooPreload.stage`) and hands it to the core
  before the game loads (`susanoo_libretro_set_preload`, or `SUSANOO_LIBRETRO_PRELOAD`). The gap notices show when it
  does not reach the game: `THE COMPANION PRELOAD ISN'T IN THIS BUILD`, `THIS CORE HAS NO COMPANION`,
  `THE GAME HAS NO COMPANION CHANNEL`. Any of them on screen = the companion part is not tested.

## 1. Build the ZIP (host, no device)

```sh
tests/pokedaisy/verify.sh     # builds /tmp/pokedaisy-fixture/PokeDaisyFixture(.zip) and runs the host checks
```

Expect `RESULT ok` seven times (the ZIP, runs A-F) and `== done:` with the ZIP's sha256 (`69b1db35cc1084e39693da48e76af50a583ea21757215c954dcc1a1a0a02e6a9`
for the version this file was written against; a change in the fixture changes it, and a rebuild must not).

## 2. Install and flags (lead, on emulator-5554)

These are the steps; the agent did not run them.

```sh
# the PokeDaisy build the lead chooses (dev variant recommended: its own package id, its own data)
adb -s emulator-5554 shell getprop ro.product.cpu.abi            # arm64-v8a or x86_64 (Susanoo needs one of them)
adb -s emulator-5554 push /tmp/pokedaisy-fixture/PokeDaisyFixture.zip /sdcard/Download/PokeDaisyFixture.zip
# flags: pick the root that exists first
adb -s emulator-5554 shell ls /sdcard/Android/data/com.pokedaisy.app.dev/files/
adb -s emulator-5554 shell mkdir -p /sdcard/Android/data/com.pokedaisy.app.dev/files/features
adb -s emulator-5554 shell touch /sdcard/Android/data/com.pokedaisy.app.dev/files/features/pc-games \
                                 /sdcard/Android/data/com.pokedaisy.app.dev/files/features/susanoo
```

If the external root is not used (the private `files/storage-internal` marker exists), use `adb shell run-as com.pokedaisy.app.dev`
with the private `files/features/` instead (debug builds only).

## 3. Import and launch (manual, in the app)

1. Open PokeDaisy's Library, `+` → **ADD A PC GAME**, pick `PokeDaisyFixture.zip` from Downloads. Expected: the import
   finishes, a card **PokeDaisy Fixture** appears. (`There's no Game.ini in it` = the wrong ZIP.)
2. Tap the card. Expected: the game opens in `:susanoo` (the Susanoo screen), the BGM (MIDI) starts, the red block moves
   by itself. No gap notice (section 0).
3. The game's own folder must stay unchanged. Lead check after the run (read-only):
   `adb -s emulator-5554 shell run-as com.pokedaisy.app.dev find files/pc -newer /sdcard/Download/PokeDaisyFixture.zip`
   Expect no file inside `pc/games/PokeDaisyFixture/` changed. (Saves go to the Susanoo save folder, never there.)

## 4. The key script (in order; each step waits up to 20 s)

| # | Action on the device | Expect in logcat (`PKFIX:`) |
|---|---|---|
| 1 | nothing for 6 s (boot, 300 frames of self-motion) | `BOOT`, `OK bgm`, `OK asset_png`, `OK asset_icon`, `LOAD none` (first run), `FRAME …` every 120 frames, `AUTO done` |
| 2 | hold **RIGHT** about 1 s | `KEY RIGHT down`, `OK input_move x=…` |
| 3 | press **X** (menu), then **B** | `KEY X down`, `MENU open`, `KEY B down`, `MENU close … by=B`, `OK menu` |
| 4 | press **C** (battle starts), wait 1 s; press **C** (FIGHT), wait 1 s; press **DOWN** once, wait 1 s; press **C** (the second move) | `KEY C down`, `BATTLE start`, `BATTLE turn command=0 move=1`, `BATTLE pick_path=input`, `BATTLE end result=0 money=1100`, `OK battle` |
| 5 | press **A** (save, then reload) | `OK save_write bytes=182 sum=12086 …` (the state's size and byte sum: the same numbers on a clean run of this fixture that used no field action), `OK reload x=… y=… money=1100 party=Pip,Moss`, `OK save` |
| 6 | (end) | `PKFIX: DONE ok=9 fail=0 frames=…`, then the game exits |

Logcat, read-only: `adb -s emulator-5554 logcat -d | grep -E 'PKFIX|companion|susanoo'` (use `logcat -c` before a run).

Pass: `DONE ok=9 fail=0`, the order above, no `FAIL` and no gap notice. The `bytes`/`sum`/`x` values are whatever the run
produced; they must match between `save_write` and `reload` (reload's x/y/money = what was saved).

## 5. Second run: the save comes back (same folder, same game)

Close the game (BACK held, the app's own close), wait ~8 s, tap the card again without re-importing.
Expect `PKFIX: LOAD found x=<the x of step 5's reload> y=<its y> money=1100 frames=…` and the block starts there, not at 0.
A fresh import (new folder name) is a new game for Susanoo's save key: `LOAD none` again. That is expected, not a failure.

## 6. Companion (the second screen or the one-screen window)

Only if no gap notice showed (section 0). Read-only checks, then the picks of section 7:

- PARTY: **Pip** (Pebblet, Lv 12, 30/52 HP, moves Nudge and Grow Moss) and **Moss** (Mossling, Lv 9, 28/49 HP, moves
  Splash Pat, Ember Dot, **Sky Hop** = `:FLY` and **Glow Lamp** = `:FLASH`).
- BAG: **Items** (Tonic ×3, Snare Ball ×5, **Ward Spray** = `:REPEL` ×1), **Medicine** (Salve ×1), **Key Items**
  (Fixture Key ×1, **Fixture Bike** = `:BICYCLE` ×1, **Long Rod** = `:SUPERROD` ×1).
- Map: **Fixture Field**. HUD over the picture while walking; hidden while the menu (X) is open and during the battle.
- BATTLE tab during step 4: the player's Pip against a wild **Mossling**, the menu **command** then **fight**.

The companion reads come from the channel (`SusanooCompanionChannel`), not the mailbox that the host runs used, so this
section is the only check of that path.

## 7. The companion's picks: tap the move, the game plays it

The fixture's battle takes the panel's picks the way a real game's battle does (`scripts/battle_picks.rb`): at the command
stage it asks the channel for a pick for the menu it is showing and applies it (0 FIGHT, 1 BAG, 2 POKEMON, 3 RUN); at the
fight stage a move's index, or BACK. Keys are only the fallback when no pick comes (and when there is no channel at all).

1. Start the battle (step 4 of section 4: **C** on the field). Do **not** press C or the arrows in the battle: leave the
   menus to the panel. Clear logcat before the run (`adb -s emulator-5554 logcat -c`) so the lines are easy to read.
2. On the companion's BATTLE tab, tap **FIGHT** (ACTION). Expected in logcat:

   | log line | meaning |
   |---|---|
   | `PKFIX: PICK kind=action index=0 menu=command` | the command window's pick (FIGHT = 0) |
   | `PKFIX: PICK kind=fight index=1 menu=fight` | the fight window's pick: move 1, the second move (tap the first move for `index=0`) |
   | `PKFIX: BATTLE turn command=0 move=1` | the turn the game ran: FIGHT, move 1, as if the keys had picked it |
   | `PKFIX: BATTLE pick_path=channel` | the turn came from the panel, not the pad |

3. The game must not be stuck: the turn ends, money goes to 1100, `BATTLE end result=0 money=1100`, then `OK battle`.
4. Optional, the other buttons: tap **RUN** on the command window and the turn ends with `PICK kind=action index=3
   menu=command` and `BATTLE turn command=3 move=nil` (no fight menu); tap **BAG** or **POKEMON** (indices 1 / 2) and
   the turn ends the same way with that index. Then press **A** for the save and let the run finish (`DONE ok=9 fail=0`).
5. A tap during the fight menu on nothing (or the panel's BACK) gives `PKFIX: PICK kind=back index=nil menu=fight`, the
   command menu opens again, and the next tap on FIGHT starts a new fight menu entry.

Two runs of the same game can be compared: with keys `pick_path=input`, with taps `pick_path=channel`; the `BATTLE turn`
line is `command=0 move=1` in both when the same FIGHT and the same move are chosen.

The tap's response is not instant (the panel sends the pick, the game reads it on its next frame), and a pick older than
the menu it was made for is dropped by the channel: tap again if the menu has moved on.

## 8. SAVE NOW: the companion asks the game to save itself

The fixture has Essentials v20+'s save routine (`Game.save`): the companion's SAVE NOW queues a `REQUEST_SAVE` on the
channel, the preload takes it on the field and answers `0 OK` (or `-1 NOT_NOW` when the player is not on the field),
and the app shows `SAVED` (`SUSANOO_ANSWER` → `SusanooSaveNow`), or `NOT NOW: GO TO THE MAP` for `-1`.

Do it in a run whose battle is over (section 4's steps 1-4 done), so the field is free:

1. Clear logcat (`adb -s emulator-5554 logcat -c`), then open the companion's **SETTINGS** and tap **SAVE NOW**. The
   button only shows when the core exports the request symbols (`canSaveNow`), so a missing button is the gap notice of
   section 0, not a fixture failure.
2. Expected on screen: the notice **SAVED**. Expected in logcat:

   | log line | meaning |
   |---|---|
   | `PKFIX: SAVE request ok bytes=<n>` | the game's own routine ran and wrote `pkfix/save.rxdata` in Susanoo's data directory |
   | `save now: SAVED` (the app's own line) | the app read the answer `0` |

   `bytes=` must be a positive number, the size of the state as the A key's save writes it (144 bytes for this run, where
   the frame counter has the same digit count; the A key's own save still logs `OK save_write bytes=… sum=…` when it is
   pressed).
3. The refusal: press **X** (the menu is open, so the field is not free) and tap **SAVE NOW** again. Expected: the notice
   **NOT NOW: GO TO THE MAP**, `save now: NOT_NOW` in logcat, and **no** new `PKFIX: SAVE request ok` line.
4. The file must be the game's own: after the run,
   `adb -s emulator-5554 shell run-as com.pokedaisy.app.dev find files -name save.rxdata` lists it under Susanoo's saves
   (never inside `files/pc/games/PokeDaisyFixture/`), and the next launch starts where the save left off (`PKFIX: LOAD
   found x=… y=… money=1100`), as section 5's A-key save does.

The same path is checked on the host, without the app: `tests/pokedaisy/verify.sh`'s run E (three requests: menu → -1,
battle → -1, field → 0, the file's state equal to the A key's reload), and `host/check_save.rb` (the routine's false and
its failed marker off the field). What that cannot check is the panel's button, the app's notices and the core's own
request bookkeeping.

## 9. The field actions: one QUICK MENU tile each

Every field action the companion offers has a positive path in this fixture (a real early game only shows the refusals:
no field move, no repel, no bike, no rod, no dark map). The QUICK MENU is held open by its hotkey (**L3** by default) and
shows the tiles the player enabled in PokeDaisy's **SETTINGS → QUICK MENU**; a tile that is missing there is a setting or
the core, not the fixture. Do these on the free field of a run whose battle is over (section 4's steps 1-4), clearing
logcat (`adb -s emulator-5554 logcat -c`) before each tap, and read `adb -s emulator-5554 logcat -d | grep PKFIX`.

| QUICK MENU tile | Where in the game | Expect in logcat (`PKFIX:`) | What it changed |
|---|---|---|---|
| **HEAL** | anywhere on the field | `FIELD HEAL ok party=2 healed=2 hp=Pip 52/52,Moss 49/49` | Pip was hurt (30/52): the party is healed |
| **PC** | anywhere on the field | `FIELD PC ok mode=storage party=2` | the game's own PC routine ran (the fixture's is a marker: no PC screen opens) |
| **FLY** | anywhere on the field | `FIELD FLY ok pick=2,4,8` then `FIELD FLY ok mon=Moss dest=2,4,8` | the region map's pick (fixed, no map screen) and the hidden move used to it |
| **FLASH** | while the map is dark (it starts dark; **L** - the pad's **L1** - on the field turns the flag back on) | `FIELD FLASH ok mon=Moss dark=true->false` | the map lit: `dark` went `true→false` |
| **REPEL** | anywhere on the field, once | `FIELD REPEL ok item=REPEL steps=100 bag=1` then `FIELD REPEL bag item=REPEL qty=1->0` | `$PokemonGlobal.repel` = 100 steps, the Ward Spray used up |
| **BIKE** | on the fixture's map (it allows the bike) | `FIELD BIKE ok state=mounted map=1` (tapping again: `state=dismounted`) | `$PokemonGlobal.bicycle` on / off |
| **ROD** | facing the water: press **RIGHT** first (the player starts facing right, at the water tile (4, 6)) | `FIELD ROD ok rod=SUPERROD kind=3 water=true bite=fixture` | the fishing scene ran (`pbFishing(true, 3)`; the fixture's is a marker) |

Notes on what each tile's answer means in the app:

- **0 OK**: HEAL shows **Your POKéMON are fully healed.** (the shared text); PC, FLY, FLASH, REPEL, BIKE and ROD are
  silent and the game's own screen or message is what the player sees (here: the marker).
- **-1 NOT NOW** (`NOT NOW: GO TO THE MAP`) on the field: REPEL while a repel is still running (tap it twice), or ROD
  with no water in front (turn **UP**/**DOWN**/**LEFT** with the arrows, then tap). These are the preload's own refusals,
  and no `FIELD` marker follows them.
- **-1 NOT NOW** off the field: press **X** (the menu) or start the battle (**C**) and tap any tile: every one is refused
  before it runs (`-1`, no marker).
- **-2 THIS GAME CAN'T DO THAT FROM HERE**: the routine, the party move, the bag item, the map flag or the water is
  missing - this fixture has them all, so on it this answer means the core reached another game.

The same paths are checked on the host without the app: `tests/pokedaisy/verify.sh`'s run F queues all eight codes
(SAVE and the seven actions) three times - with the menu open, in the battle and on the free field - and checks the
sixteen refusals, the eight answers, each action's marker and the state it changed (HEAL's HP, REPEL's steps and the
item, BIKE's flag, FLASH's dark flag, FLY's destination, the rod's water), plus the preload's own `field` flag in its
snapshots; `host/check_field.rb` calls the routines directly and reads the state back. What that cannot check is the
tiles themselves, the app's notices and the core's request bookkeeping.

## 10. Failure triage

| Symptom | Likely cause |
|---|---|
| Card missing after import | the `pc-games` flag marker is missing, or the zip's Game.ini is not found (`There's no Game.ini`) |
| Tap does nothing / "NO GAME FOUND" | the marker file path is wrong (`PcLibrary.iniOf` finds nothing) |
| Game opens in mkxp-z, not Susanoo | the `susanoo` marker is missing, the device is below Android 9, or the ABI is not arm64-v8a/x86_64 |
| `FAIL bgm` | the song did not start: no SoundFont in the core, or the file is missing |
| `FAIL asset_png` / `asset_icon` | the pictures were not unpacked (ZIP damaged or re-packed) |
| No `KEY …` lines | keys not reaching the core: check the pad / keyboard mapping in PokeDaisy's Susanoo settings |
| `FAIL battle`, `BATTLE start` but no `end` | the menu did not get its C press (press C again); `FAIL` after 20 s is a real timeout |
| a tap does nothing, `pick_path=input` | the channel did not answer: check the gap notice (section 0), that the tap was on a button of the shown menu, and the run's `SusanooCompanionChannel` lines in logcat |
| `INFO pick ignored kind=… menu=…` | the host sent a pick for another menu (a stale tap): tap again on the menu that is up |
| `FAIL reload` | the save's file was not read back: check `System.data_directory` in logcat (`save_write dir=`) |
| SAVE NOW says `THIS GAME CAN'T SAVE FROM HERE` | the answer was `-2 UNSUPPORTED`: the running game has no `Game.save`/`pbSave`; this fixture always has one, so the core reached another game |
| SAVE NOW says `THE SAVE FAILED` | the answer was `-3 FAILED`: `Game.save` raised or found no field scene; logcat has `PKFIX: SAVE request failed …` |
| SAVE NOW says `NOT NOW: GO TO THE MAP`, no `save now: SAVED` | the field is not free (menu, battle, message) or the game never took the request (10 s: the core expires it) |
| A QUICK MENU tile says `NOT NOW` on the field | the preload's own refusal: REPEL while one is running, ROD with no water in front (turn to the water first); no `FIELD` marker follows |
| A QUICK MENU tile says `THIS GAME CAN'T DO THAT FROM HERE` | the answer was `-2 UNSUPPORTED`: the game lacks the routine, the party move, the item, the map flag or the water. This fixture has them all (only a repel already running or a rod facing away refuse), so the core reached another game |
| No `FIELD …` marker after a tile | the preload answered but the routine did not run: `PKFIX: SAVE request failed`-style -3 lines, or the request expired (10 s) before the field was free |
| A gap notice | companion not in this build (section 0): the rest of the game is still a valid check |

## 11. Not checked (by the agent, on purpose or by limit)

- Nothing on an emulator or a device; no adb call; no install; no app run; no Susanoo engine run.
- The engine's own behaviour of the fixture's calls (`Bitmap#get_pixel` values, `blt`, `Audio.bgm_play` on a SoundFont,
  `Marshal`, `System.data_directory`): the host mock is a stand-in only.
- The Susanoo core's preload setter and the channel (`SusanooCompanionChannel`): checked only as far as the host mock
  allows (the mailbox).
- SAVE NOW (section 8): the host run checks the game's side with a stand-in channel and PokeDaisy's real preload; the
  panel's button, the core's request ids and expiry, and the app's notices were not run.
- The field actions (section 9): the game's side is checked on the host (run F and `host/check_field.rb`), the QUICK MENU
  tiles, the app's notices and the core's request bookkeeping were not; FLY's region map and PC's screen are markers, not
  the games' screens. `host/check_field.rb` and run F are the only place the routines' state changes were read back.
- The Ruby 3.1 runtime of the engine: the scripts were compiled by Ruby 3.4 only.
- The PokeDaisy app's import UI and the Library card: read from the code, not run.
