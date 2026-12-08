# Contributing

Susanoo is an open-source player for RPG Maker XP / VX / VX Ace games, written in
Rust and Kotlin, Android first. Contributions are welcome — bug reports, test
runs on real devices, documentation, and code.

By contributing you agree that your work is licensed under the project's licence,
**GPL-3.0-or-later** (`LICENSE`), and that you have the right to submit it. Do not
paste code from other players or from Android mkxp-z forks; see `NOTICE` for what
may be used.

## Before you start

- Read `README.md` (what the project is) and `docs/rust-engine.md` (the engine's
  state and the rules that keep it sane). `AGENTS.md` describes the working rules
  this repository follows, including the ones written for coding agents.
- For anything larger than a small fix, open an issue first. It is cheaper than a
  rejected pull request.

## Building

Everything runs in Nix devshells; nothing is installed imperatively.

```sh
nix develop .#rust        # engine only: fast gates
nix develop .#default     # engine + Android SDK/NDK + Ruby tools + adb
nix develop .#emulator    # the emulator AVD (android/emulator.sh start|stop)
```

The Ruby the engine embeds is mkxp-z's fork; build it once:

```sh
nix develop .#default --option builders '' -c ./runtime/ruby-host/build.sh all     # desktop
nix develop .#default --option builders '' -c ./runtime/ruby-android/build.sh all  # Android
```

The APK: `android/compose/build-apk.sh` (see `docs/android.md`, *Building*).

## The gates

A change is done when these are green:

```sh
nix develop .#rust --option builders '' -c bash -c '
  cargo fmt --all --check &&
  cargo clippy --workspace --all-targets -- -D warnings &&
  cargo nextest run --workspace &&
  cargo deny check'

nix develop .#default --option builders '' -c gradle --project-dir android/compose \
  --no-daemon --console=plain :app:testDebugUnitTest :app:lintDebug
```

On-device suites live in `tests/` (`tests/android-ui/check.sh`, `tests/pad`,
`tests/golden`, …). Each has a README; they run on the emulator, never on a
phone.

## What a good change looks like

- **Behaviour is the contract.** Games depend on exceptions, object identity,
  draw order, input timing and file lookup. A port must not change what a game
  can observe.
- **No C++ boundary, no Ruby from Rust.** A Ruby exception is a `longjmp`: it is
  raised inside a `magnus` call and must never cross a Rust frame. Every
  `extern "C"` entry point is panic-safe.
- **One user-facing application.** One APK, one launcher icon, one library; no
  second app is added to work around a problem.
- **Never write into a game folder.** Settings, saves, caches and anything else
  the player's game does not own live in Susanoo's data directory.
- Prefer a maintained crate over hand-written code, and check its licence against
  `deny.toml`.
- Comments and documentation say *why*, and are written in English. Commit
  messages are English too, in the imperative, and should say what a reader
  cannot see from the diff.
- Small commits, each one verified. A pull request that cannot be reviewed in one
  sitting should be split.

## Reporting bugs

Use the issue template. A useful report has: the game (and engine version), your
device and Android version, the exact steps, and the log:

```sh
adb logcat -d | grep -E 'SANITY|susanoo|mkxp'
```

Never attach a game, a save file or anything else you do not have the right to
share.

## Security

Please report vulnerabilities privately — see `SECURITY.md`.
