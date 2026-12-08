# Android data fixtures (compat)

Files written by Susanoo's Rust code (`susanoo-core`) for the Android data
layer in `android/app/src/main/kotlin/dev/susanoo/app/data`. The Kotlin unit
tests in `android/app/src/test/kotlin/dev/susanoo/app/data` read them, and check
that Kotlin reads them the way Rust does and writes the same documents back.

| File | Written by | Used by |
|---|---|---|
| `settings-v1-rust.json` | `Settings::save` | `SettingsStoreTest` |
| `game-library-v1-rust.json` | `GameLibrary::save` | `LibraryStoreTest` |
| `library-session-v1-rust.json` | `session::save_to` (with a pending launch) | `LibrarySessionStoreTest` |
| `library-session-no-launch-v1-rust.json` | `session::save_to` (no launch) | `LibrarySessionStoreTest` |
| `stable-ids-rust.json` | `entry::stable_id` | `DiscoveryParsingTest` |
| `scan-tree/` + `scan-expected-rust.json` | `scan::scan_roots` over the tree | `GameScannerTest` |
| `system-rxdata-ruby31.rxdata` | `Marshal.dump` (Ruby 3.1, the `metadata.rs` test vector) | `SystemRxdataTest`: title `From System`, version 42 |
| `system-rxdata-ruby34.rxdata` | `generate-rxdata-fixtures.rb.txt` (Ruby 3.4) | `SystemRxdataTest`: title `Gra ünïcode テスト`, version 2^40 |
| `system-rxdata-minimal.rxdata` | `generate-rxdata-fixtures.rb.txt` (Ruby 3.4) | `SystemRxdataTest`, `ScanMetadataTest`: title `Plain`, version 42 |

## Regenerating

`generate-rust-fixtures.rs.txt` is the generator, kept as text because it is
not part of the workspace. To regenerate: copy it to `src/main.rs` of a scratch
binary crate outside the repository that depends on
`crates/susanoo-core` by path, and run it with the fixture folder as its
argument. Then review the diff: the expected values must not change without a
reason in the commit message.

## Paths

Android paths are derived from `filesDir` in `SusanooPaths.kt`:
`.config/susanoo/settings.json`, `data/susanoo/game-library.json`,
`data/susanoo/library-session.json` and `data/susanoo/saves/`. The scan
fixture's saves folder is derived at run time from the canonical path, so it is
not a fixture.
