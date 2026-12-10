# Test games

Two tiny synthetic games, generated from source, that exercise the engine and
Susanoo's host. Results are `SANITY:` lines printed with `System.puts`
(Android logcat tag `mkxp`, desktop stderr); `SANITY: DONE <ok> ok, <failed>
failed` ends a run. Each step catches every exception, so a failure is logged
and the later steps still run.

| Game | Generator | RGSS | Checks |
|---|---|---|---|
| Susanoo Test | `tests/game/make.sh` (`main.rb`) | 1 (XP) | 38 |
| Susanoo Test VX | `tests/game/make-vx.sh` (`vx.rb`) | 3 (VX Ace) | 3 |

## Build

From the repository root:

```sh
tests/game/make.sh /tmp/SusanooTest        # needs nix: ffmpeg, sox, ruby
tests/game/make-vx.sh /tmp/SusanooTestVX   # needs nix: ruby
```

Without an argument they write to `tests/game/out/` (gitignored). Re-running
removes and recreates the output directory.

## Run on the emulator

```sh
adb -s emulator-5554 push /tmp/SusanooTest /tmp/SusanooTestVX /sdcard/Games/
android/dev/launch.sh /sdcard/Games/SusanooTest 100     # by path, not by card
adb -s emulator-5554 logcat | grep SANITY
```

`android/dev/launch.sh` (and `tests/golden/check.sh`, through the same
`android/dev/harness.sh`) starts a game through the debug launch intent, so the
library does not have to know the folder: no **Scan**, no search text and no
card to tap. For a run by hand, the folder still appears in the library after
**Scan**. Do not use the phone unless asked to.

## What the RGSS1 game checks

Boot metadata; `rust_ruby` (a class defined in Rust, `Susanoo.engine`);
`http` (HTTPS through the host, needs network; the WASI guest has none and is
checked to refuse it instead); looping OGG BGM and its
position; BGS, ME, repeated and pitched SE; BGM fade; mono MP3; MIDI with a
CC#111 loop marker (the bundled GeneralUser GS bank); a missing-file error;
an OGV movie; images pixel by pixel (PNG, JPEG, BMP, GIF, `to_file`);
bitmap taint tracking; `bitmap_store` (texture/oversized CPU copies, cached
reads and writes, raw replacement, cropped blits, blur, animation edits);
`bitmap_extended` (decoded GIF frames, playback/selection, animated blits,
hires cloning, pixel averaging, text redirection and alpha compression);
an RGSSAD archive; the Marshal forms of
`Table`/`Color`/`Tone`/`Rect`; the save directory; `graphics` (brightness
round-trip, `fadeout`/`fadein` reaching 0 and 255, `frame_count`, `delta`,
`average_frame_rate`); input; and the `render` step.

## Render scenes and golden frames

The `render` step shows one scene per kind of object (sprite, sprite
effects, viewport, viewport effects, plane, window, tilemap, tilemap with a
tileset taller than any texture, text, bitmap operations, sprite wave,
transitions); the VX game shows text (with the shadow and outline its Font
adds), windows and
tilemaps (animated A1, A2–A5, B–E, shadows, scrolling, flash). Each scene
logs `SANITY: INFO render scene <name>` first and ends by saving its last
frame (`Graphics.snap_to_bitmap`) under
`System.data_directory/golden/<xp|vx>/<name>.png` — never into the game
folder.

The `tilemap_mega` scene builds the same map twice: once with a 64-row
tileset, once with a 20000-row one whose drawn pixels are repeated at the top
and at the bottom. The engine keeps a tileset that tall in memory instead of a
texture, so the atlas is filled row by row and folded into the lanes below the
autotiles; the two scenes must come out pixel for pixel the same, which is
what the two goldens check.

The `if_wrapped_tileset` scene covers the way Infinite Fusion 6.9.2 draws its
maps. The game does not use RGSS's `Tilemap` at all: its own renderer
(`Data/Scripts/006_Map renderer`) copies a tileset taller than one texture into
a wrapped bitmap of `256 * columns` by `Bitmap.max_size` with one
`Bitmap#blt` per column, and every tile is a sprite whose `src_rect` is the
32x32 source of that tile in the wrapped bitmap, moved into its column by
`getWrappedRect`. The scene does the same to the generated `WrapProbe` tileset
(20000 pixel rows, every tile a colour of its own with a white corner mark),
checks with `get_pixel` that every sampled tile sits where the wrapper looks
for it — logging `SANITY: INFO wrap probe …` — and draws a whole screen of
them, so the golden covers both the copy out of the mega bitmap and the sprite
sampling of the wrapped one. The `sprite_src_rect` step pins the rule the
renderer depends on: `bitmap=` makes the source rectangle the whole bitmap,
`src_rect=` copies the argument's values into the sprite's own `Rect` (the
object the getter returns, which the renderer then mutates), and mutating that
object reaches the picture.

The two `text` scenes cover what is left of the engine's own drawing besides
bitmaps: `Bitmap#draw_text` with sizes, colours, bold and italic, the three
alignments, a rectangle narrower than the text (RGSS squeezes it in), and —
in the VX game only, because RGSS1's `Font` has no such properties — a shadow
and an outline with its own colour.

`tests/golden/` holds the reference copies (17 scenes). Every change to rendering or to
a display class must keep all of them pixel-identical; how to pull and
compare them is in `AGENTS.md`. They were taken when the host's frames were found to be
identical to the engine's own drawing, which is what makes them a reference.
