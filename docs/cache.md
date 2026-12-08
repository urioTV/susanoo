# Game caches

Games remain in their original folders. Caches contain derived data only;
removing them cannot remove a game, its configuration or its saves.

## Startup path index

The index stores file names, not file contents. It preserves path spelling and
mount order and is checked against directory modification times and archive
metadata. Replacing the contents of a loose file does not require rebuilding
an index of its name. Adding, renaming or removing a file does. Cache format 3
eliminates duplicate metadata queries for directories contributed by archives;
Android can validate a large directory list with up to four workers. Hashing
still follows the same order as sequential validation.

Each on-disk index is capped at 32 MiB, and writers publish complete entries via
atomic rename. An unavailable, oversized, outdated or unreadable index never
prevents a regular walk. Susanoo never writes an index into a game folder.

The foreground library builds a missing disk index in the background for one
likely next game: the first filtered result, or the most recently played
visible game if the search is empty. Changing the candidate, starting a game,
or leaving for the background cancels this work cooperatively. Play never
waits on this worker and validates the disk index even after a successful
warmup. This preserves ordinary folder updates and mod changes.

A launch can also overlap index preparation with SoundFont initialization.
The result is consumed once and only for the matching game root. For A/B
runs, set `SUSANOO_DISABLE_INDEX_WARMUP=1` or `SUSANOO_SEQUENTIAL_STARTUP=1`
(Android: the corresponding `debug.susanoo.*` properties).

`perf: path-index` separates canonicalization, disk read, decoding, validation,
walk and publish times. Compare the same installation and game over several
runs, distinguishing a cold index from a cache hit. A break-even comparison
must measure Play to first game frame, not only the duration of a thread that
was moved off the critical path. Desktop synthetic results do not predict
shared-storage FUSE latency on an Android device.

## Asset bytes during play

A process-local LRU stores up to 16 MiB and 64 entries, at most 4 MiB per
asset. It covers whole-file reads of common image and audio formats. It does
not cache saves, Ruby scripts, streaming reads, incomplete reads, archive
entries or decoded/GPU objects. Loaders receive independent byte buffers.

The VFS resolves and opens the file before looking up its device, inode,
length, modification time and change time. Therefore a replacement or a
new mount does not reuse the old entry, and the current VFS priority still
applies. Files changing during a read are not cached. File contents are
read outside the shared VFS lock.

Set `SUSANOO_DISABLE_ASSET_CACHE=1` for the control run, and
`SUSANOO_PROFILE_ASSET_CACHE=1` for hit/fill/bypass logs; Android has the
corresponding `debug.susanoo.*` properties.

`tests/game/make-cache-bench.py DIR --ruby PATH` creates a disposable fixture
with 28,764 loose markers and a synthetic 3.5 MB WAV. In a headless Linux
smoke run, 23 cache hits for that WAV had a median read-path time of 267 µs
versus 763 µs for 24 uncached reads. This is a stage measurement, not an FPS
result: the frame-limited fixture took about 1.2 s in both cases, and the first
cache fill still pays the disk read and copy. On an Android 15 x86_64 emulator with SwiftShader GLES, the fixture's
median Play-to-first-frame time was 938 ms with a completed library warmup
and 2,326 ms with warmup disabled (three alternating trials per mode, starting
without a disk index). Warmup moves work to library idle time; it does not
eliminate the walk, and an immediate Play may still need the foreground path.
Adding one marker after warmup forced a fresh listing at launch. For the
3.5 MB WAV, the median read stage was about 1.85 ms on a hit versus 3.69 ms
with caching disabled; the total repeated-play loop was inconclusive.
These are fixture results, not a claim about Vulkan, physical devices, or
any particular game's map-transition latency.
