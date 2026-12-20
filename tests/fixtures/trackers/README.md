# Two orders, four original arrangements

These AX scores and their embedded 32-sample waves are original contributions under the repository's MIT or Apache-2.0 license. Each plays a four-part phrase with a bass line and countermelody, then reverses the lead over a new progression. No external instruments or recordings are needed.

At speed 3 each order has 64 rows. Tempo effects set 125 BPM in the first and 150 in the second. The second order begins at stereo frame 184,320 and the first repeat at 337,920. A fresh jump to order 1 plays 153,600 frames before the repeat. Notes below are libxmp channel 0 note numbers at those boundaries.

| Source | Start | Order 1 | Repeat |
|---|---:|---:|---:|
| lantern.mod | 60 | 67 | 60 |
| signal.s3m | 68 | 63 | 68 |
| riverside.xm | 74 | 71 | 74 |
| all-clear.it | 63 | 74 | 63 |

The [packaged playback test](../../support/trackers.rs) checks every stereo sample against a separate stock build of [libxmp-lite 4.7.4](../../../crates/ax-tracker/build.rs) on x86-64. To reproduce the reference, build the pinned archive with CMake's default IT support. Call `xmp_load_module` on the original file, then `xmp_start_player(ctx, 48000, 0)`. For the jump only, call `xmp_set_position(ctx, 1)` before playing. After each `xmp_play_frame`, read `xmp_get_frame_info`. Check `pos`, `row`, `bpm`, `channel_info[0].note` and `loop_count` at the frames above. Concatenate the reported buffers and hash the first 360,000 frames for continuous playback or 153,600 for the jump, signed 16-bit little-endian stereo without a WAV header. Expect exact equality on these pieces. The remainder after a one-shot must be silence.

These checks cover offline mixing. They make no guarantee of bit-exact PCM for other songs, random tracker effects or different devices.
