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
- **Core**: `libsusanoo_libretro.so` is built in the Susanoo libretro worktree
  (`/tmp/ratpi-worktrees/susanoo-abd39590-susanoo-libretro/android/out/libretro/{arm64-v8a,x86_64}/`, the latter for an
  x86_64 emulator). A build with it needs a folder `<dir>/<abi>/libsusanoo_libretro.so` plus `<dir>/LICENSE`, passed as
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

Expect `RESULT ok` six times (ZIP, runs A-E) and `== done:` with the ZIP's sha256 (`44bbf81d3221cff1b8244cccf058e81f9e4f5efbea6799f4ed10417826a09139`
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
| 5 | press **A** (save, then reload) | `OK save_write bytes=144 sum=9736 …` (the state's size and byte sum: the same numbers on a clean run of this fixture), `OK reload x=… y=… money=1100 party=Pip,Moss`, `OK save` |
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

- PARTY: **Pip** (Pebblet, Lv 12, 30/52 HP, moves Nudge and Grow Moss) and **Moss** (Mossling, Lv 9).
- BAG: **Items** (Tonic ×3, Snare Ball ×5), **Medicine** (Salve ×1), **Key Items** (Fixture Key ×1).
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

## 9. Failure triage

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
| A gap notice | companion not in this build (section 0): the rest of the game is still a valid check |

## 10. Not checked (by the agent, on purpose or by limit)

- Nothing on an emulator or a device; no adb call; no install; no app run; no Susanoo engine run.
- The engine's own behaviour of the fixture's calls (`Bitmap#get_pixel` values, `blt`, `Audio.bgm_play` on a SoundFont,
  `Marshal`, `System.data_directory`): the host mock is a stand-in only.
- The Susanoo core's preload setter and the channel (`SusanooCompanionChannel`): checked only as far as the host mock
  allows (the mailbox).
- SAVE NOW (section 8): the host run checks the game's side with a stand-in channel and PokeDaisy's real preload; the
  panel's button, the core's request ids and expiry, and the app's notices were not run.
- The Ruby 3.1 runtime of the engine: the scripts were compiled by Ruby 3.4 only.
- The PokeDaisy app's import UI and the Library card: read from the code, not run.
