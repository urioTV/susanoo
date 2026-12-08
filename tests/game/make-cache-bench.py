#!/usr/bin/env python3
"""Generate a disposable XP fixture for startup and repeated asset-read timing.

Pass a new directory and a Ruby executable (host Ruby, not an Android target).
The fixture never writes into any existing game or accesses the network.
"""
import argparse
import math
from pathlib import Path
import struct
import subprocess
import wave

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("directory", type=Path)
parser.add_argument("--ruby", default="ruby")
args = parser.parse_args()
root = args.directory
root.mkdir()
(root / "Data").mkdir()
(root / "Audio" / "BGM").mkdir(parents=True)
(root / "Game.ini").write_text("[Game]\nTitle=Cache Bench\nScripts=Data/Scripts.rxdata\n")
(root / "Game.exe").write_bytes(b"MZ")

# Match the order of magnitude of a large loose-file game without shipping
# anyone's assets. The markers are never opened by the engine.
for directory in range(1682):
    folder = root / "Fixture" / f"d{directory:04d}"
    folder.mkdir(parents=True)
    for index in range(directory, 28764, 1682):
        (folder / f"f{index:05d}.bin").touch()

# A 3.5 MB PCM file, short enough to stay in the asset cache. Alternating
# stop/play forces whole-file loading and gets past same-track short-circuiting.
with wave.open(str(root / "Audio/BGM/CacheTone.wav"), "wb") as output:
    output.setparams((2, 2, 44100, 0, "NONE", "not compressed"))
    frames = b"".join(struct.pack("<hh", sample, sample) for sample in
                      (int(300 * math.sin(i * math.tau * 440 / 44100)) for i in range(44100)))
    output.writeframes(frames * 20)

script = r"""
Graphics.update
started = Process.clock_gettime(Process::CLOCK_MONOTONIC)
24.times do
  Audio.bgm_play('Audio/BGM/CacheTone.wav', 30, 100)
  Graphics.update
  Audio.bgm_stop
  Graphics.update
end
System.puts("CACHE_BENCH: 24 repeats; elapsed_ms=#{((Process.clock_gettime(Process::CLOCK_MONOTONIC) - started) * 1000).round}")
loop do
  Graphics.update
  Input.update
  break if Input.trigger?(Input::B)
end
"""
subprocess.run([args.ruby, "-rzlib", "-e",
                "File.binwrite(ARGV[0], Marshal.dump([[1, 'Cache Bench', Zlib::Deflate.deflate(STDIN.read)]]))",
                str(root / "Data/Scripts.rxdata")], input=script, text=True, check=True)
