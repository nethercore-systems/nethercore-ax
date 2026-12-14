# AX Opus controls

Original synthetic tones, MIT OR Apache-2.0 like the project. No sampled music. FFmpeg 8.1.2 generated these Ogg files; the Ogg serial may differ on regeneration. Keep the checked-in inputs for cross-host comparisons.

- `tone.opus` and `edit.opus`: `ffmpeg -f lavfi -i sine=frequency=440:duration=0.25 -ar 48000 -c:a libopus tone.opus`; change 440 to 770 for the edit.
- `pair.opus`: `ffmpeg -f lavfi -i 'aevalsrc=0.25*sin(2*PI*440*t)|0.2*sin(2*PI*1320*t):s=48000:d=2.013' -c:a libopus -b:a 96k -application lowdelay pair.opus`.
- `vorbis.ogg`: `ffmpeg -f lavfi -i sine=frequency=880:duration=0.1 -c:a libvorbis vorbis.ogg`. Negative control, including when named `.opus`.

For each Opus input, `ffmpeg -v error -i INPUT -map 0:a -c copy -f hash -hash sha256 -` hashes concatenated audio packets; `ffprobe -v error -show_entries packet=pts,size,duration -of csv INPUT` supplies independent boundaries. The ordinary [CPU tests](../support/opus.rs) pin both, plus source and whole-ROM hashes. The optional `reference_decode` check compares full libopus output exactly, then resets the decoder at each AX seek point and compares 10 ms against continuous decoding (relative RMS error below 10%, not sample equality after reset). The left and right channels must independently match their tone frequencies within one rising crossing per second. This is not a playback or listening test.
