# SFNT reference golden

`golden/bundled.txt` is the output the C++ reference harness (`ref.cpp`, the
part of `runtime/mkxp-z/src/display/font.cpp` that Susanoo replaces in Rust:
`decodeSfntName`, the `name`-table grouping of the font-set callback,
`load_VDMX`, `get_fixed_windescent`, `calc_ppem_for_height`, and the
VDMX-then-calc choice in `getFont`) produced on real FreeType 2.14.3 for the
two bundled fonts. It was captured before the C++ engine was deleted and is
kept as the fixed reference: `tests/sfnt_golden.rs` reads it and compares the
Rust implementation in `crates/susanoo-font/src/sfnt.rs` name by name and
height by height.

The harness itself is gone with the engine: the golden file is the referee
now, and a failing test means the Rust implementation moved away from it.

## Format

One block per font, starting with `font <path>`; then the `name` entries, the
family/style pair and one `ppem <height> <value>` line per height. The
`vdmx_hits`/`calc_hits` counters the harness printed to stderr were never part
of the golden file.

## Fixtures

The unit tests in `sfnt.rs` build small SFNT images (VDMX, OS/2, name, hhea,
head) and pin the same behaviour on them, without the golden file.
