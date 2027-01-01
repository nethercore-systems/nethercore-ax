# CC0 audio and archived graphics test kit

Two CC0 WAV files remain here for audio checks. The graphics comparison kit, provenance, hashes and comparison notes are archived in the [media kit at 6bb59b6f](https://github.com/nethercore-systems/nethercore-ax/tree/6bb59b6f06fe6d57b6a50a0158759788103d767c/tests/fixtures/media-kit), which includes the [Blender script](https://github.com/nethercore-systems/nethercore-ax/blob/6bb59b6f06fe6d57b6a50a0158759788103d767c/tests/fixtures/media-kit/render_refs.py). The two historical PNGs are in the [captures folder at 6bb59b6f](https://github.com/nethercore-systems/nethercore-ax/tree/6bb59b6f06fe6d57b6a50a0158759788103d767c/fixtures/material-inspector/captures).

From the repository root with commit `6bb59b6f06fe6d57b6a50a0158759788103d767c` available, choose a new output name if `../ax-original-fixtures.zip` already exists, then create the original fixture archive with this command.

```sh
git archive --format=zip --output=../ax-original-fixtures.zip 6bb59b6f06fe6d57b6a50a0158759788103d767c -- tests/fixtures/media-kit fixtures/material-inspector/captures
```

Extract the archive outside the checkout and avoid overwriting existing files.

## Audio checks

`pickup.wav` is 5,796 mono frames at 44.1 kHz. Its first sample above 1% full scale is frame 2. `title-loop.wav` is 498,071 stereo frames at 44.1 kHz; repeat `[0, 498071)` with no inserted silence. Compare several repeats at matched gain, listening for a clipped pickup attack, a pause at the wrap, or a new click relative to the unedited WAV.

```text
qoaconv pickup.wav pickup.qoa
qoaconv pickup.qoa pickup-decoded.wav
ffmpeg -i title-loop.wav -c:a libopus -b:a 96k title.opus
ffmpeg -i title.opus title-decoded.wav
```

Checked with the reference QOA converter (phoboslab/qoa `93b0680030d1312e7a2829e53272353cc1de6ece`) and FFmpeg 8.1.2: QOA decoded all 5,796 frames (1% threshold at frame 0), not a cropped tail or attack. Opus decodes at 48 kHz; explicitly resampling it to 44.1 kHz produced 498,072 frames, one more than the source. Don’t reuse 44.1 kHz frame indices in a 48 kHz decoder. Compare the decoded seam against the original, which itself has a nonzero last-to-first step. These are external codec checks, not an audible AX playback verdict. Generated encodes and decodes are not shipped.

## Provenance and hashes

Retrieved December 4, 2026. The two WAVs are CC0-1.0 under Junkala’s archive notices, not the AX code license. The relevant lines from Junkala’s archive `INFO.txt` notices are preserved below.

> These sound effects have been released under CC0 creative commons license.

> These music tracks have been released under CC0 creative commons license.

| File | Creator / source | License | Change | SHA-256 |
|---|---|---|---|---|
| `pickup.wav` | [Juhani Junkala](https://opengameart.org/content/512-sound-effects-8-bit-style) | [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/) | Unchanged `General Sounds/Coins/sfx_coin_single3.wav`. | `12c495610ac1b97076edb19e0bc6c180c30dfc9a49d134c31cb4107b191d6500` |
| `title-loop.wav` | [Juhani Junkala](https://opengameart.org/content/5-chiptunes-action) | [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/) | Unchanged `Juhani Junkala [Retro Game Music Pack] Title Screen.wav`. | `d1590ec1b4a9e0ff948437c8e1d7f416ee382600af6e454fa0452903d8de1964` |

Verify the two WAV hashes from a clean checkout with `sha256sum` or PowerShell `Get-FileHash`.
