# Controls fixtures (compat)

Files written by Susanoo's Rust code (`susanoo-core`) for the Kotlin on-screen
controls in `android/compose/app/src/main/kotlin/dev/susanoo/app/controls`. The
Kotlin unit tests read them and check that Kotlin reads them the way Rust does.

| File | Written by | Used by |
|---|---|---|
| `pad-presets-v1-rust.json` | `PadPresets::save` (13 slots, one edited, scale, opacity, style, haptics off) | `PadPresetsStoreTest` |
| `pad-presets-12-slot-rust.json` | the twelve-slot file older builds wrote: the top level is assembled with the serializer of `FreePad`, because `Stored` is private to `pad_presets.rs` | `PadPresetsStoreTest` (migration, no loss) |
| `shortcuts-v1-rust.json` | `Profile::save` (three rows: a pad button, a row off the bar, a key with no pad button) | `ShortcutsStoreTest` |
| `shortcuts-kept-rows-v1.json` | **written by hand** in Rust's format: Rust cannot write rows it does not know. Rows with a key name or a scancode this version does not know, next to two it does. | `ShortcutsStoreTest` (kept rows); `check-rust-load.rs.txt` (the Rust loader reads it: 2 rows) |

## Regenerating

`generate-rust-fixtures.rs.txt` is the generator, kept as text because it is not
part of the workspace. Copy it to `src/main.rs` of a scratch binary crate outside
the repository that depends on `crates/susanoo-core` by path (with its own empty
`[workspace]` table), and run it with an output folder. Review the diff: the
expected values must not change without a reason in the commit message.

## Checks run against the Rust side

`check-rust-load.rs.txt` is a scratch binary (same setup as the generator) that
loads a shortcut file with `Profile::load` and prints its rows. It was run on
`shortcuts-kept-rows-v1.json`: Rust loads 2 rows and drops the 2 it does not
know, without error. That is the compatibility Kotlin relies on when it keeps
those rows.

## Paths

The pad settings file is `pad-presets.json` in the data directory
(`SusanooPaths.padPresetsFile`); the shortcut profile is `shortcuts.json` in the
game's own data directory, which the caller passes in. Nothing is written into a
game folder.
