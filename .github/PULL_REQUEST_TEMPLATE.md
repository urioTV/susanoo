## What this changes

<!-- One paragraph: what a player or a game sees differently. -->

## Why

<!-- The problem, the game that exposed it, or the rule this keeps. -->

## How it was verified

<!--
The gates and what else you ran: cargo fmt/clippy/nextest/deny, the Gradle JVM
tests and lint, the on-device suites (tests/android-ui, tests/pad, tests/golden),
a specific game on the emulator. Say what is *not* covered.
-->

- [ ] `cargo fmt --all --check`, `clippy -D warnings`, `nextest`, `deny check`
- [ ] `gradle :app:testDebugUnitTest :app:lintDebug`
- [ ] on-device suites, or a note saying why they were not run

## Notes for review

<!--
Anything a reviewer cannot see from the diff: a golden that changed and why, a
behaviour that deliberately differs from the game, a follow-up this leaves open.
-->
