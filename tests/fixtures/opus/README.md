# AX Opus controls

Original synthetic tones, MIT OR Apache-2.0 like the project. No sampled music. FFmpeg 8.1.2 generated these Ogg files; the Ogg serial may differ on regeneration. Keep the checked-in inputs for cross-host comparisons.

- `tone.opus` and `edit.opus`: `ffmpeg -f lavfi -i sine=frequency=440:duration=0.25 -ar 48000 -c:a libopus tone.opus`; change 440 to 770 for the edit.
- `pair.opus`: `ffmpeg -f lavfi -i 'aevalsrc=0.25*sin(2*PI*440*t)|0.2*sin(2*PI*1320*t):s=48000:d=2.013' -c:a libopus -b:a 96k -application lowdelay pair.opus`.
- `vorbis.ogg`: `ffmpeg -f lavfi -i sine=frequency=880:duration=0.1 -c:a libvorbis vorbis.ogg`. Mono conversion control even when named `.opus`; never passthrough.

For each Opus input, `ffmpeg -v error -i INPUT -map 0:a -c copy -f hash -hash sha256 -` hashes concatenated audio packets; `ffprobe -v error -show_entries packet=pts,size,duration -of csv INPUT` supplies independent boundaries. The ordinary [CPU tests](../../support/opus.rs) pin both, plus source and whole-ROM hashes. The optional `reference_decode` check compares full libopus output exactly, then resets the decoder at each AX seek point and compares 10 ms against continuous decoding (relative RMS error below 10%, not sample equality after reset). The left and right channels must independently match their tone frequencies within one rising crossing per second. This is not a playback or listening test.

## Compressed source controls (#329)

Same license and generator. From this directory:

```sh
ffmpeg -f lavfi -i 'aevalsrc=0.35*sin(2*PI*443*t)|0.3*sin(2*PI*1331*t):s=44100:d=1.25' -sample_fmt s16 -c:a flac left.flac -c:a libmp3lame -b:a 160k -id3v2_version 0 left.mp3 -c:a libvorbis -q:a 4 left.ogg
ffmpeg -f lavfi -i 'aevalsrc=0.35*sin(2*PI*887*t)|0.3*sin(2*PI*1331*t):s=44100:d=1.25' -c:a libmp3lame -b:a 160k -id3v2_version 0 change.mp3
ffmpeg -f lavfi -i 'sine=frequency=777:sample_rate=48000:duration=0.25' -c:a flac -sample_fmt s16 mono.flac -c:a libmp3lame -b:a 128k mono.mp3
ffmpeg -f lavfi -i 'anullsrc=r=48000:cl=stereo:d=1' -c:a flac -sample_fmt s16 -metadata_header_padding 0 -fflags +bitexact silence.flac
ffmpeg -f lavfi -i 'aevalsrc=0.3*sin(2*PI*345*t):s=48000:d=2' -c:a libvorbis -q:a 5 mono48.ogg
ffmpeg -f lavfi -i 'aevalsrc=0.3*sin(2*PI*345*t)|0.2*sin(2*PI*1205*t):s=48000:d=2' -c:a libvorbis -q:a 4 stereo48.ogg
```

The 48 kHz Vorbis controls have 96,000 audible frames. To reproduce the setup table, vary `s` over 44100 and 48000 and `-q:a` over 3, 4 and 5 for each layout. Hash the third Ogg packet including `05 76 6f 72 62 69 73`, not the page or file. Equal packet lengths do not imply equal setups across rates.

The 44.1 kHz stereo sources have 55,125 audible frames. `ffprobe -show_packets left.mp3` reports 1,105 skipped samples and 218 discarded at the end. [Tests](../../support/compressed.rs) decode packaged packets against the analytic signals on both CI hosts. The optional `independent_decode` compares FFmpeg source decoding and resampling against independently rewrapped libopus output. The 216-byte silent FLAC expands to 192,000 PCM bytes; the library test checks exact and one-byte-short allowances.
