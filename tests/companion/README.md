# The companion probe

`probe.rb` is not a game: it makes the objects an Essentials-based game publishes
(`$Trainer` with a party, `$PokemonBag` with pockets, a Pokédex, `$game_map`) and
runs an RGSS loop. A stand-in `PokemonIconSprite` draws a two-frame sheet, so the
icon path (PNG in the data directory, name and frames in the snapshot) is
exercised too. It exists so the companion channel can be checked on a device
without a Pokémon game.

```sh
tests/companion/make.sh /tmp/SusanooCompanion
adb -s emulator-5554 push /tmp/SusanooCompanion /sdcard/Games/
android/dev/launch.sh /sdcard/Games/SusanooCompanion 15
adb -s emulator-5554 logcat -d | grep companion
```

`run.sh` runs the battle takeover against a fake `Scene_Battle`: the commands and
moves it publishes, the codes it answers, and the fallbacks that hand the choice
back to the game.

The engine logs `companion: installed` once the hook is in, then
`companion: first snapshot (party 2, bag 4): {…}` with the JSON the panel
receives. A second display is needed to *see* the panel: on an emulator, set one
up with `adb shell settings put global overlay_display_devices "1080x1240/320"`
(and clear it with an empty value afterwards).
