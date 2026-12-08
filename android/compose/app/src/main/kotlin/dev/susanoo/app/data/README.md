# Launcher data API (`dev.susanoo.app.data`)

Kotlin side of Susanoo's on-disk data: settings, game library, the library
session (what to restore after a game) and game discovery. It reads and writes
the same v1 files as the Rust app (`crates/susanoo-core`), so both sides see
the same library. Pure Kotlin/JVM, no Android UI types. The only Android-facing
input is `filesDir`.

Status: the API is stable for the launcher. Read from the game: `Game.ini`
title, engine, saves, and `System.rxdata` title and version id (a bounded
walker, see below). Covers are cached and shown (`launcher/GameCover.kt`).
Not ported yet: icons (`Game.exe` PE resources), packed-game `System` data (in
`.rgss*a` archives), pad presets and shortcuts.

## Entry point: `LibraryRepository`

```kotlin
val repo = LibraryRepository(SusanooPaths(context.filesDir))
```

Build it once and keep it. Every method reads the file on disk, applies the
change and writes it back, so screens never hold stale copies. **Call it off the
UI thread** (a coroutine on `Dispatchers.IO`). Methods are `synchronized`, so the
calls do not interleave, but `scan` holds the lock while it walks storage.

Errors: methods throw `IOException`. A `StoreException` subclass means the file
is damaged or from a newer app:

- `CorruptStoreException(file, reason)`: the file is not valid for this format.
  It is never overwritten.
- `UnsupportedVersionException(file, version, supported)`: written by a newer
  Susanoo. It is never read past or overwritten.

Show the message; the data stays as it is.

| Method | Returns | Notes |
|---|---|---|
| `settings()` | `Settings` | Missing file gives defaults. |
| `updateSettings { old -> new }` | `Settings` | Re-reads, applies, writes. Unknown keys survive. |
| `library()` | `GameLibrary` | Missing file gives an empty library. |
| `editLibrary { lib -> … }` | `GameLibrary` | For changes not covered below. |
| `setFavorite(id, favorite)` | `GameLibrary` | |
| `moveGame(id, delta)` | `GameLibrary` | `-1` up, `+1` down; no-op past the ends. |
| `reorder(ids)` | `GameLibrary` | Listed ids first, the rest after. |
| `removeFromLibrary(id)` | `GameLibrary` | Library entry only. The folder is never touched. |
| `markPlayed(id, unixSeconds)` | `GameLibrary` | Sets `lastPlayed`. |
| `scan(roots?, options?, progress)` | `ScanReport` | Merges and saves. See below. |
| `defaultRoots(settings)` | `List<StorageRoot>` | Android shared storage plus `settings.scanRoots`, existing only. |
| `saveSession(session)` | `Unit` | Writes the session of the screen being left. |
| `takeSession()` | `SessionTake` | One-shot: read and removed. Call it once at start-up. |
| `clearSession()` | `Unit` | |

`scan()` with no arguments walks `defaultRoots(settings())` at depth
`settings().scanDepth`. It returns `ScanReport(merge: MergeReport, issues:
List<ScanIssue>, roots: List<String>, library: GameLibrary)`. `merge` has
`added`, `updated`, `unchanged`, `removed`. A game is only removed when its
folder lies under a root that was walked, so a disconnected card keeps its games.

`SusanooPaths(filesDir)` gives the file locations: `settingsFile`, `libraryFile`,
`sessionFile`, `savesDir`. Nothing is written into a game folder.

## Model

### `GameLibrary`
The library in display order. `games: List<GameEntry>` is a read-only view.
Also `size`, `get(id)`, `favorites()`, and the mutators used by the repository
(`add`, `remove`, `swapOrder`, `setFavorite`, `reorder`, `update(id) { … }`,
`mergeScan`). Mutators change only this object; the repository saves it.

### `GameEntry`
Immutable data class.

| Field | Type | Meaning |
|---|---|---|
| `id` | `String` | Stable 16-hex id from the path. Use it for every action. |
| `path` | `String` | Game folder. |
| `title` | `String` | INI title; may be empty. |
| `displayTitle()` | `String` | `title`, or the folder name when blank. Show this. |
| `metaLine()` | `String` | Card line, for example `XP · 3 SAVES`. |
| `executable`, `icon`, `cover` | `String?` | Paths; `cover` is the cached PNG when one is recorded by a scan; `icon` is never set yet. |
| `engine` | `Engine` | `UNKNOWN`, `RGSS1` (XP), `RGSS2` (VX), `RGSS3` (VX Ace). `short`, `rgss`. |
| `runtime` | `RuntimeMode` | `AUTO`, `RUBY18`, `RUBY3_CLEAN`, `RUBY3_PLUS`, `RUBY3_ADAPTED`. `label`. |
| `saves` | `Int` | Save files found. |
| `favorite` | `Boolean` | |
| `lastPlayed` | `Long?` | Unix seconds. |
| `lastModified` | `Long?` | Folder mtime, unix seconds. |
| `manualOrder` | `Int` | Position in the library, 0-based, no gaps. |
| `versionId` | `Long?` | `@version_id` of `Data/System.rxdata`; `null` when absent. |

### `Settings`
`launch: LaunchSettings`, `scanRoots: List<String>`, `scanDepth: Int`,
`sort: String`, `view: String`, `displayMode: DisplayMode`,
`fastForwardMultiplier: Int`.

- `LaunchSettings`: `debug`, `displayFps`, `vsync`, `fullscreen`,
  `fixedAspectRatio`, `pixelPerfect`, `smoothScaling`, `ambilight` (all
  `Boolean`), `soundfont: String?`, `musicVolume`, `effectsVolume` (`Int`, 0..100 in the UI).
- `DisplayMode`: `AUTO`, `SINGLE`.
- Read tolerantly, as in Rust: `displayMode` (unknown means `AUTO`) and
  `fastForwardMultiplier` (unknown means 3).

Prefer the typed `LibraryLayout`, `LibrarySort` and `LibrarySection` (below)
over the raw strings `view` and `sort`. Their `fromKey` falls back as the UI does.

### `LibrarySort`, `LibraryLayout`, `LibrarySection`
- `LibrarySort`: `TITLE_ASC` ("title_asc"), `TITLE_DESC` ("title_desc"),
  `RECENTLY_PLAYED` ("recent"), `MANUAL` ("manual"). `key`, `label`, `fromKey`.
- `LibraryLayout`: `GRID` ("grid"), `LIST` ("list").
- `LibrarySection`: `LIBRARY` ("library"), `FAVORITES` ("favorites").

Store the `key` in settings (`sort`, `view`), never the enum name.

### `LibraryView`
Pure function, safe to call on every recomposition:

```kotlin
LibraryView.arrange(library, section, sort, search): List<GameEntry>
```

It filters by section, then by search (every whitespace-separated word must
occur in the display title or folder name, case-insensitive), then sorts. The
sort is stable. `MANUAL` keeps `games` order, which is the move-button order.

### Session
- `LibrarySession(section, search, scroll: Float, launch: PendingLaunch?)`:
  what the library showed when a game started. Its `isEmpty` is true when there
  is nothing to restore; an empty session is not written.
- `PendingLaunch(gameDir, configPath, title)`: a game to start on the process
  that comes back, when the engine cannot run in this one.
- `SessionTake`: `None`, `Restored(session)`, `Quarantined(moved: File, reason)`
  (a corrupt record moved aside, not deleted), `Unsupported(version)` (newer
  record, left in place).

### Discovery
- `StorageRoots.android()`: `/storage/emulated/0` when readable, else empty.
  Reading it needs `MANAGE_EXTERNAL_STORAGE`; the shell asks for it.
- `StorageRoot(path, label)`, `ScanOptions(maxDepth = 4, skipHidden = true,
  skipAndroidFolder = true)`, `GameScanner(savesDir).scan(roots, options,
  progress): ScanOutcome`. The repository calls this for you.

## Files and formats (v1)

| Path under `filesDir` | Format |
|---|---|
| `.config/susanoo/settings.json` | `Settings` |
| `data/susanoo/game-library.json` | `GameLibrary` |
| `data/susanoo/library-session.json` | `LibrarySession` (one-shot) |
| `data/susanoo/saves/<name>-<hash8>/` | save files of one game (read only) |

Writes are atomic (temp file, fsync, rename). Unknown fields are kept and written
back.

## Suggested launcher flow

1. Start: `repo.takeSession()` → restore section, search, scroll, and start
   `launch` if present. Then `repo.library()` and `repo.settings()`.
2. Scan (background): `repo.scan()`; show `merge` counts and `issues`.
3. Show: `LibraryView.arrange(library, section, sort, search)`, styled by
   `settings.view`.
4. Actions: favourite, move, remove, mark played → repository calls; re-render
   from the returned `GameLibrary`.
5. Leaving to play: `repo.saveSession(LibrarySession(...))`, then `markPlayed`.

## Known gaps and decisions

- No Android-specific code yet. Emulator checks (filesDir path equals Rust's
  `HOME`, atomic rename on the device) are still to do.
- Stores are single-writer. The repository's lock covers one process only.
- Titles are read as UTF-8 (with replacement characters), as `Game.ini` always
  was here. A Shift-JIS title shows garbled, as in the Rust code.
- A packed game (no `Data/` folder) takes its title from `Game.ini` only. The
  Rust code also reads `System` from the archive; not ported.
- `System.rxdata` is read by `SystemRxdata`, which walks the Marshal stream
  and keeps two fields. It does not build objects or run anything. Limits: file
  at most 8 MiB, depth 128, 2^20 values; a file over a limit or a malformed one
  gives no title and no version, and the scan goes on.
- Covers: a scan records `covers/<id>.png` when it exists and is not older
  than the game's best image (`CoverFinder`, the Rust order). The card makes the
  cover on first show: decode (bounded sample size, 64 MiB source cap, two at a
  time), scale to 512 px, write PNG through a temporary file. Decoding is
  `BitmapFactory`, so it is not covered by JVM tests.
- `mergeScan` renumbers after removals (no gaps). Rust leaves gaps until load.
