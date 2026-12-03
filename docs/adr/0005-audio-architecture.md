# ADR 0005: Three playback paths, one presentation mixer

**Status:** Owner-approved initial-release architecture. Required does not mean implemented or qualified. QOA samples, streamed Opus and native tracker music must all work before release. MIDI and SoundFont are a future **additional** path, not replacements or launch dependencies.

## Why three paths?

A pitched or looped effect needs quick access to a small sample; QOA lets us reuse ZX’s codec without inheriting its mono wrapper. Applying the same resident-sample policy to a whole soundtrack would charge memory for the entire song. Streaming Opus instead keeps only the playback window resident. Rendering tracker modules to Opus would preserve one performance but discard the module’s patterns and embedded samples; a new AX sequencer would make AX responsible for tracker compatibility. libxmp-lite plays those formats directly. The upstream references below establish these capabilities, not their cost on AX hardware.

Revisit the implementation if Cue Desk cannot reproduce an authored loop, seek or module passage, or if concurrent playback misses callback deadlines or exceeds measured memory on a supported target. Test the failing asset and workload before changing a codec or dropping a required path; changing a release requirement needs a new owner decision.

## Which asset plays where?

| Cartridge asset | Use | Authoring and playback contract |
| --- | --- | --- |
| QOA sample | Short effects, individual samples, programmable sample voices | Reuse ZX’s `nether-qoa` coding routines where suitable. ZX’s framing is not standard QOA; its convenience encoder is mono and its decoder downmixes. Give AX a validated format version, source rate, frame count, channels and loop range. Preserve authored stereo and duration; do not inherit ZX’s 22,050 Hz mono policy or require authors to preconvert. |
| Opus stream | Recorded music, dialogue and long ambient beds | Default **stereo music** export to **64 kbps total**, adjustable. Use a mature Opus encoder/decoder. Stream from bounded cartridge data, with bounded read-ahead, decoder scratch and seek support. Do not decode whole recordings to resident PCM. |
| Native MOD, S3M, XM or IT module | Sequenced music | Pin and integrate **libxmp-lite with IT support enabled**. Retain the module and its embedded samples in their native representations on disk; charge the library’s decoded sample/context memory at runtime. Let the library interpret tracker effects and timing. Do not convert modules to QOA banks, flattened songs or an AX sequence format. |

### Export ordinary asset packs

Accept WAV, FLAC, MP3, Ogg Vorbis and Opus recordings using maintained readers. Choose the output from usage, not extension or an opaque duration cutoff: the same WAV can be a QOA effect or an Opus song. Recognize supported modules as modules. A usage override should not require a separate audio tool. Offer format-appropriate quality, resampling, mono/stereo conversion and validated loop metadata; preserve embedded module loops. Convert authored loop points to the target frame timeline after resampling or codec trim. Do not silently discard a channel or repeatedly transcode lossy input when a validated passthrough satisfies the settings.

Use the [existing optimizing exporter](0004-cartridge-budget-and-export.md). Count every audio payload, header, index and loop table toward the **16,777,216-byte** complete compressed ROM. Report source/compiled bytes per asset and audio category, deduplication, final file size and remaining capacity; flag expensive settings with remedies. The compressed package must permit bounded stream reads/seeks without materializing the whole recording as PCM. The ROM ceiling does not authorize a larger decoded pool.

## Playback and rollback

One host-owned **48 kHz stereo** mix feeds the device or a test sink; resample at the device boundary if needed. Sample voices support gain, pitch, pan, looping and listener-relative spatial playback (position, distance attenuation and stereo placement). Music sources share gain, seek, loop and crossfade, including Opus ↔ module transitions. Define the supported musical seek granularity and distinguish stream frames from module positions. During a crossfade budget both sources; release the outgoing source afterward. Programmable sample playback means game-issued voice commands, not guest DSP code or a callback inside the audio device thread.

Only fixed-tick gameplay is authoritative. It may emit a stable event ID or desired persistent sound state. Start with confirmed-only one-shots; if speculative playback is offered, deduplicate replay and cancel/fade invalidated voices where possible—already heard audio cannot be undone. Key persistent loops and music by logical identity: reconcile desired start, stop and parameter changes after resimulation, without restarting a surviving voice/song. Epoch changes invalidate stale commands and decoders. Never snapshot or query the mixer cursor, decoded PCM, device latency or tracker position from gameplay. Silent/headless, muted and real-device runs must agree on confirmed gameplay, not identical PCM across machines.

## Trust, evidence and exclusions

Treat compressed audio and native module bytes as untrusted, even when the exporter produced them. Validate structural declarations, loop/seek ranges and library inputs; bound decoded and temporary memory, module samples/voices, stream/read-ahead buffers, concurrent players, event queues and parse/seek/callback work. Read only the declared cart slice: no host filesystem, network or external sample resolution. Bound admission and reject/fade/drop presentation work predictably on exhaustion. Unload, failed replacement and a stalled stream must leave the next valid cart usable. Keep decode, I/O and unbounded work out of the device callback. Pin maintained upstream revisions and retain notices; do not maintain a tracker fork to emulate every historical quirk.

Use [Cue Desk](https://github.com/nethercore-systems/nethercore-ax/issues/56) for real import → pack → play of all three systems and all four module formats. Compare landmark sounds and rollback IDs with controls; keep human listening separate from a passing sink trace. On named low-spec Windows/Linux hardware measure decode, sequencing and mixer costs, callback deadline misses/underruns, peak live/scratch memory and concurrent QOA voices plus Opus and a module during crossfade and correction. Select numeric limits from those measurements; untested hardware is not qualified. A missing required path blocks release rather than becoming an undocumented optional feature. No launch music editor, proprietary tracker engine or custom sequence format.

**Implementation references:** [ZX nether-qoa](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/nether-qoa/src/lib.rs) · [Opus stream I/O and seeking](https://opus-codec.org/docs/opusfile_api-0.12/index.html) · [upstream libxmp-lite scope/build options](https://github.com/libxmp/libxmp/blob/5c63c2f7809dc6f17342df738a3dde5ca65221c9/lite/README).
