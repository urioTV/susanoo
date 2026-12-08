# Decoder fixtures

All tones are generated, unlicensed sine-wave test audio using FFmpeg's lavfi source; each is under 30 KiB.

```sh
ffmpeg -f lavfi -i sine=frequency=440:duration=0.3:sample_rate=22050 -ac 1 -c:a libvorbis -q:a 2 mono.ogg
ffmpeg -f lavfi -i sine=frequency=660:duration=0.3:sample_rate=44100 -ac 2 -c:a libvorbis -q:a 2 stereo.ogg
cp mono.ogg loop.ogg
vorbiscomment -a -t LOOPSTART=1000 -t LOOPLENGTH=2000 loop.ogg
ffmpeg -f lavfi -i sine=frequency=440:duration=0.3:sample_rate=22050 -ac 1 -codec:a libmp3lame -b:a 32k tone.mp3
ffmpeg -f lavfi -i sine=frequency=440:duration=0.3:sample_rate=22050 -ac 1 -c:a pcm_s16le tone.wav
ffmpeg -f lavfi -i sine=frequency=440:duration=0.3:sample_rate=22050 -ac 1 -c:a pcm_f32le float.wav
```
