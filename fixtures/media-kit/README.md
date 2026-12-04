# CC0 graphics and audio test kit

Open `BoomBox.glb` in Blender or another glTF viewer. All GLB images and buffers are embedded; `SimpleSkin.gltf` has data URIs. Open `kloofendal.hdr` in an HDR-capable viewer or use it as an environment texture. Play the two WAVs directly; no pack downloads are needed. These are test inputs, not evidence that AX imports, renders or plays them.

## What to compare

- **BoomBox:** front controls versus the plain rear. Check mesh, tangents and UVs; base color, roughness G/metallic B, shared occlusion R, normal and distinct RGB emissive. It is also an input for #24’s faithful bake-or-diagnose behavior; do not silently replace independent RGB emission with AX’s albedo-based mask.
- **SimpleSkin + InterpolationTest:** animated joint rotation, and STEP/LINEAR/CUBICSPLINE for translation, rotation and scale. Compare at held keys and between keys, not just at clip endpoints.
- **NormalTangentTest + TextureCoordinateTest:** generated tangent space and authored texture-coordinate placement. The Khronos validator reported zero errors for all six models and one expected tangent-space warning for `NormalTangentTest`. **AnimatedMorphCube** exercises a morph-weight channel as an explicit unsupported-path case for the skeletal slice (#86); it is not a skeletal animation pass. The kit is not a promise of blanket glTF extension support or a replacement for #24’s packed skinned/proxy/negative fixtures.
- **Dock textures:** base is sRGB; `dock-normal-gl.jpg` and `dock-arm.jpg` are data. ARM is AO R, roughness G, metallic B. Inspect the grain and normal direction without treating data maps as sRGB.
- **Environment:** the horizon and off-center sun make orientation visible. The polished sphere should keep the sharp sun and ground detail; the rough sphere should spread the same highlight.

![Front and back of the prop above polished and rough spheres](reference.jpg)

The sheet was rendered from these inputs in Blender 5.1.0 (Cycles, 32 samples, AgX, exposure 0) and reduced from the three 640×400 frames. Camera, exposure and roughness (0.04 / 0.48) are in the script. From this directory:

```text
blender -b --factory-startup --python-exit-code 1 --python render_refs.py -- ./reference-out
```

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

Retrieved December 4, 2026; glTF sources are pinned to the commits in their links. The listed media assets are CC0-1.0 under each upstream notice, not the AX code license. Khronos’s model license notices distinguish the CC0 model files from their CC BY 4.0 metadocumentation and exclude trademarks; no upstream previews or metadocumentation are copied. Poly Haven’s asset terms apply to the HDR/texture downloads, not site previews. The relevant lines from Junkala’s archive `INFO.txt` notices are preserved below.

> These sound effects have been released under CC0 creative commons license.

> These music tracks have been released under CC0 creative commons license.

| File | Creator / source | License | Change | SHA-256 |
|---|---|---|---|---|
| `BoomBox.glb` | [Microsoft](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/BoomBox) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/BoomBox/LICENSE.md) | Four embedded PNGs box-filtered from 2048² to 512²; geometry and material bindings unchanged. | `1f3b9f165d18280b2e89e9d848b01fdada38ac41b2f1b9afb214262c931e926c` |
| `SimpleSkin.gltf` | [Marco Hutter](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/SimpleSkin) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/SimpleSkin/LICENSE.md) | Embedded buffers unchanged; trimmed JSON trailing whitespace. | `2543e1b1aa9316c4baf71d1b3fe26cf6632738e86170f804827a0b3b32de7d2a` |
| `InterpolationTest.glb` | [Khronos](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/InterpolationTest) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/InterpolationTest/LICENSE.md) | Unchanged. | `a86eb331b4a083715e75fe19a1f747eac5692d5b9ff120f1eaa457c23ba72bca` |
| `NormalTangentTest.glb` | [Ed Mackey (Analytical Graphics, Inc.)](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/NormalTangentTest) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/NormalTangentTest/LICENSE.md) | Unchanged. | `5ac0932355ae1ea05a7485eeddcc3f1fbe56c678e00b519075feced80e9e9d6a` |
| `AnimatedMorphCube.glb` | [Microsoft](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/AnimatedMorphCube) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/AnimatedMorphCube/LICENSE.md) | Unchanged. | `214ee56160a50dbf22543a1d66dbf860986e87f0efac3d89feac1359d0e6aeab` |
| `TextureCoordinateTest.glb` | [Ed Mackey (Analytical Graphics, Inc.)](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/TextureCoordinateTest) | [CC0-1.0](https://github.com/KhronosGroup/glTF-Sample-Assets/blob/e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea/Models/TextureCoordinateTest/LICENSE.md) | Unchanged. | `fe75a63a0423c9a682bf46c3045b6328ae9c55abefc9a50adf3ec1d6dc6ea3b9` |
| `dock-base.jpg` | [Rob Tuytel](https://polyhaven.com/a/wood_planks_dirt) | [CC0-1.0](https://polyhaven.com/license) | Unchanged 1K download. | `230bb4aabaebde24ead3ae593a48f8f45e93705aaf3cfdc438589bb49c2a7af3` |
| `dock-normal-gl.jpg` | [Rob Tuytel](https://polyhaven.com/a/wood_planks_dirt) | [CC0-1.0](https://polyhaven.com/license) | Unchanged 1K download. | `877bf561c0bc83a583238c5133c221026ff25052f8f567174c6b285af4b74f0e` |
| `dock-arm.jpg` | [Rob Tuytel](https://polyhaven.com/a/wood_planks_dirt) | [CC0-1.0](https://polyhaven.com/license) | Unchanged 1K download. | `a07318d2e53dfd574dd2751a9ea9367ab6a9e891e2f7f55aa4d7aea9f5e2fc27` |
| `kloofendal.hdr` | [Greg Zaal](https://polyhaven.com/a/kloofendal_43d_clear) | [CC0-1.0](https://polyhaven.com/license) | Unchanged 1K download. | `5077cc68a6fe4d0606099f871a8fe47162dbc48956c7d8d952f43ab40442bb11` |
| `pickup.wav` | [Juhani Junkala](https://opengameart.org/content/512-sound-effects-8-bit-style) | [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/) | Unchanged `General Sounds/Coins/sfx_coin_single3.wav`. | `12c495610ac1b97076edb19e0bc6c180c30dfc9a49d134c31cb4107b191d6500` |
| `title-loop.wav` | [Juhani Junkala](https://opengameart.org/content/5-chiptunes-action) | [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/) | Unchanged `Juhani Junkala [Retro Game Music Pack] Title Screen.wav`. | `d1590ec1b4a9e0ff948437c8e1d7f416ee382600af6e454fa0452903d8de1964` |

`reference.jpg` is the AX team’s derived comparison, not an upstream preview (SHA-256 `faa8258e338fc64e94f03ba5a93d5eaa46ddf2c7a6c20863839d0e1be7a94171`). Verify the media hashes from a clean checkout with `sha256sum` or PowerShell `Get-FileHash`.
