# Security policy

Susanoo runs RPG Maker games, and **a game is code**: its Ruby scripts execute
inside the app's own process, with the app's permissions. A game you would not
run on a desktop is not made safe by this app. Treat a downloaded game the way
you would treat a downloaded program.

## Reporting a vulnerability

Please do **not** open a public issue for a security problem. Use GitHub's
private reporting on this repository: *Security → Report a vulnerability*
(GitHub Security Advisories). If that is unavailable, open an issue that says
only that you have a security report, without details, and a maintainer will
make contact.

Useful in a report:

- what is affected (the launcher, the engine, the file system layer, the
  renderer, the JNI boundary),
- how to reproduce it, ideally with a minimal game or save that triggers it,
- the build you tested (`git rev-parse HEAD`) and the device.

## Scope and known ground truth

These are deliberate properties, not vulnerabilities:

- **Games run arbitrary Ruby.** There is no sandbox, and adding one is not a
  current goal: a game's scripts own the process by design.
- **Games may read and write their own folder.** Susanoo itself never writes
  there; the game's own code is allowed to, exactly as it is on a PC.
- **A game's save files and settings are the player's.** The app keeps its own
  data in its private directory (`filesDir/data/susanoo/`), separate from the
  game folder.
- **The on-screen pad, shortcuts and second-screen data are read-only views of
  the running game.** The companion script that reads a game's party, bag and
  map is part of this project, is evaluated from memory, and never modifies the
  game's state.

Out of scope: bugs that need a modified APK, a rooted device or a game the
reporter has crafted specially, when the result is only that the game can do what
any game can already do (see above).

## Supported versions

The project is pre-release; only the current `main` receives fixes. Security fixes
are stated in the release notes when they exist.
