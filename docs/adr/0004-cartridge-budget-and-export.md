# ADR 0004: Budget the shipped cartridge, not the source project

**Status:** Owner-approved cartridge budget and development framing direction. The development encodings below are not a compatibility freeze. See the [script export checks](#export-a-script-project) for implementation evidence.

## What counts

The hard ROM ceiling is **16 MiB (16,777,216 bytes)**. Measure the byte length of the complete distributable cartridge after compilation, optimization, packaging and final lossless compression. Count all bundled gameplay code, shaders, assets, metadata, game data and container overhead, including headers, tables, padding and trailers. An otherwise valid file exactly at the ceiling passes the size check; one byte more fails. An external build report or debug sidecar does not count and must not be needed to play.

AX targets small, polished, easily shared multiplayer games. **1–8 MiB** is a comfortable target for ordinary arcade games, not a minimum or a second ceiling. There is no AX limit on source-project size. Asset reuse, compression and procedural generation are encouraged; budget the bytes actually shipped, not an uncompressed equivalent. Generated content still consumes the normal runtime budgets when used. No borrowing between ROM, mutable simulation RAM, host rollback history, decoded assets, temporary decode/upload memory or GPU resources. This decision changes none of the runtime limits.

## Development cartridge framing

The [owner chose Option A](https://github.com/nethercore-systems/nethercore-ax/issues/13#issuecomment-7538867050): a short AX header and a separately versioned, length-delimited bitcode manifest. This reuses a serializer instead of maintaining a section table and handwritten manifest codec. AX still owns the bounds. The [#226 proposal and worked examples](https://github.com/nethercore-systems/nethercore-ax/issues/13#issuecomment-7638769091) give the reader and exporter this script-only development layout.

### File and validation order (envelope 1)

1. **Actual bytes first.** Stop acquisition at the first byte over the ceiling. Apply [`check_packaged_size`](../../src/cartridge.rs) to stable input before parsing, expansion or execution. Never reserve from a claimed length. Passing admits size only.
2. **Header.** All fields are byte-aligned, integers little-endian. Require a 16-byte header at zero-based offsets: `0: AXCR` (ASCII), `4: envelope u16 = 1`, `6: manifest schema u16 = 1`, `8: manifest bytes M u32`, `12: source bytes S u32`. Reject bad magic and unsupported versions without fallback. Use checked conversions and arithmetic throughout. Require `14 ≤ M ≤ 303625`, `S > 0`, `end = 16 + M` and `end + S = actual file length`.
3. **Borrow exactly** `[16,end)` for one manifest and `[end,EOF)` for one stored Luau entry (expanded length `S`). No section offsets, references, flags, gaps, padding, overlaps, duplicates or trailers. Reject truncation and extra data. Change the envelope version for new framing or compression, the schema version for a new manifest encoding. Neither substitutes for the match contract version.

### Envelope 2: compressed script entry

The [writer](../../src/cartridge/export.rs) emits envelope **2**. Keep the 16-byte header, manifest offset and schema 1 record checks. With [ordered actions](#export-a-script-project), use schema 2 and `15 ≤ M ≤ 308246`; otherwise retain schema 1 and its original bounds. Set the envelope word at offset 4 to 2. The word at offset 12 now counts **stored zlib bytes C**. Immediately after the manifest at `16 + M`, store the **expanded source length S** as a little-endian `u32`, then one zlib stream to EOF. Require `C > 0`, `S > 0` and `20 + M + C = actual file length`. No archive, external dictionary, concatenation, optional sections or fallback to raw data. Envelope 1 remains raw and unchanged.

After size, framing, manifest and optional session checks, reserve `M + S` against the **existing** aggregate resident pool (128 MiB working target), including any still-live installation. Charge staging (cap + 1), manifest scratch and decoder state simultaneously to the host's temporary pool before allocating the destination. The [reader](../../src/cartridge/reader.rs) makes one non-wrapping inflate call over exactly C bytes into exactly S bytes; the destination supplies the history window. Require completion, Adler-32 verification, C consumed, S produced and valid text. A checksum is not authentication. Recheck the fixed decoder state and Huffman scratch charges when changing the codec pin.

### Envelope 3: one unpacked static mesh (#214)

For [pickup](../../examples/pickup), `mesh = "pickup"` before `[modes]` selects the regular root file [mesh.json](../../examples/pickup/mesh.json). The value is a logical ID using the mode ID syntax, never a path or a content hash. Omit the declaration for byte-identical envelope 2, even when the file exists. This is a development reference, not release packing or a machine asset-count limit.

Set the envelope word to **3**. Keep the header, schema 1 or 2 manifest, expanded length and exactly C bytes of zlib source as above. At `20 + M + C` require exactly one mesh record through EOF. No padding, offsets, secondary stream or fallback. For `static-v1`, relative byte offsets, little-endian:

| Offset | Field |
|---|---|
| 0, 2 | `u16` version 1, `u16` position stride 12 |
| 4, 8 | `u32` vertex count V ≥ 3, `u32` index count I positive and divisible by 3 |
| 12, 24 | Min then max XYZ as three binary32 values each, exactly the component extrema over all positions |
| 36 | `u8` ID length K (1–32), then K ASCII bytes |
| 37 + K | V binary32 XYZ triples, then I zero-based `u32` indices in triangle order |
| 37 + K + 12V + 4I | 32-byte SHA-256 of all preceding bytes of this record, for corruption detection, not authentication |

The [validator](../../src/cartridge/mesh.rs) bounds counts by the exact remaining slice before traversal. Require finite positions and bounds, indices below V and nonzero 3D area for each triangle (#487). At least one adaptive orientation of the stored binary32 XY, YZ or ZX coordinates must be nonzero. There is no minimum area. Preserve authored index order: counterclockwise as viewed from the front defines that side, not an admission camera. Floors, back walls and closed surfaces use the same bytes and [ADR 0017](0017-spatial-conventions.md) axes. Nothing here defines collision.

Validate in the charged acquisition buffer with fixed temporary space for the view, extrema, triangle, orientation expansions and hash state, released before inflate. Before allocating destinations reserve `M + S + 37 + K + 12V + 4I` resident bytes and separately `12V + 4I` planned graphics bytes. Keep both guards with the installed ROM. No device allocation or upload occurs.

### Development mesh with one clip (#20)

With an explicit `skin` in `mesh.json`, [the pickup example](../../examples/pickup/pose.json) selects `skin-v2` instead of `static-v1`. No changes to static bytes or the static glTF/GLB input profile. This implements the ordinary clip in [ADR 0020](0020-skeletal-playback.md), not general animated import or a release format.

Keep the same header, source-space XYZ bounds, winding and index rules. Set version 2 and stride 44. After XYZ each vertex carries four `u32` joint indices then four binary32 weights. Supply one `influences` list per vertex with one to four distinct `[index, weight]` pairs: zero-based indices, finite positive weights ≤ 1 summing to 1 within 1e-6. Rigid means one weight of 1. Only the exporter pads unused lanes with zeros. No sorting, truncation or renormalization. Four is not a skeleton size limit.

After the indices, before the record SHA-256, store the following little-endian data. All floats are finite binary32. Counts must fit the remaining bytes before traversal. The [reader](../../src/cartridge/skin.rs) validates in place and requires exact consumption.

1. `u8` length and ASCII clip ID (mode ID syntax), positive `u32` joint count J, then J column-major 4×4 affine nonsingular inverse binds.
2. For each joint in order: `u32` parent (first joint has none, encoded as `0xffffffff`; others reference earlier joints), local translation XYZ in metres, rotation XYZW (unit length within 1e-6), scale XYZ, `u8` channel count, then its channels. At least one channel in the clip; no repeated path per joint.
3. Each channel: `u8` path (translation 0, rotation 1, scale 2), `u8` interpolation (STEP 1, LINEAR 2, CUBICSPLINE 3), positive `u32` key count, strictly increasing nonnegative seconds, then corresponding vectors of the path's width. Cubic requires at least two keys and incoming tangent, value and outgoing tangent per key. Unsupported paths, including morph weights, are errors.

Charge the whole payload excluding the digest as resident, `44V + 4I` as planned geometry, and [per-draw palettes](../render-measurements.md#pickup-pose-v2-one-clip-20) separately. The geometry hash covers the vertex and index buffers; the ROM hash also covers the animation.

Named glTF clips also expose [motion bindings](../luau-reference.md#bind-a-motion) without changing the ROM. For each clip hash the animated joints in palette order with SHA-256. Each contributes its little-endian `u32` index, `u8` channel count and the channel records above in path order. Prefix the first 16 digest bytes in lowercase hex with `@`. Prepare these keys once from the admitted immutable channels before Game load. The existing catalog work allowance bounds the key count. Each clip fills one slot in the Game heap. Positional IDs resolve directly to slots. Sampling still uses the byte index.

### Compressed presentation meshes (#42)

Add `"packing": {}` to a [surface](../render-measurements.md#authoring-and-packing) or skinned `mesh.json` to try development mesh v5. Omission preserves the original JSON mesh records. Shaded and skinned glTF/GLB imports try v5 automatically. The [exporter](../../src/cartridge/mesh/compact.rs) validates first, then welds exact full rows within a partition, before quantization. Optional `partitions` gives one unsigned 32-bit weld group per triangle (empty means one group); use distinct groups across material boundaries. These are not material bindings. Keep authored order for blending. Only `"independent": true` permits sorting whole triangles within contiguous groups by lowest interned index, and only for fewer misses in a cold 16-entry LRU. Remap vertices by first fetch. `"float": true` forces the same lossless, remapped control.

Use envelopes 3–4 unchanged. Mesh offsets 0–3 are `u16` version 5, `u8` target (2 skin, 4 surface, 6–9 named clips with or without a surface, 10 imported material), `u8` stored stride. Keep counts, XYZ bounds and ID. After the ID store the `u32` expanded body length and, **only** at stride 27, binary32 U min/max then V min/max. Follow with exactly one zlib stream (same pin and level 1 as the script) then SHA-256 over the record through the stream. All scalars little-endian. The body contains vertices, indices, target 10 material if present, then images if present and skin if present.

Target 10 keeps a [glTF material](../luau-reference.md#use-a-blender-material) outside the vertex rows. Use stride 24 for uniform static materials, 27 or 64 for mapped static surfaces, and 96 for skinned surfaces. The 25-byte material holds six binary32 values (linear RGBA, roughness, metallic) and one flag byte. Bits 0–2 mark base, ORME and normal layers in that order, bit 3 enables two sides and bit 4 selects linear filtering. Higher bits must be zero. Only present layers consume image bytes. No layers means no image header or filter bit. Named skins include the count byte even for two clips. Existing three-map unit, front-only, nearest records keep their bytes.

- `float-v5`: strides 24, 44, 64 or 96, original binary32 rows and `u32` indices. [Target 7](../render-measurements.md#pickup-skin-v1-textured-animation-320) uses only stride 96: a 64-byte surface row followed by four `u32` indices and four binary32 weights. After the triangle indices require the surface image header and exactly three RGBA8 layers, then the complete target 6 skin. Validate both parts before graphics admission. Neither lossy layout carries all these attributes.
- Compact: XYZ as three UNORM16 codes over the respective extrema; flat axes require code zero. Indices are `u16` through 65,536 vertices, otherwise `u32`.
- `compact-surface-v5` (27): after XYZ, octahedral normal, scale/bias UNORM16 UV (no clamp), octahedral tangent, sign byte (0 positive, 1 negative), linear UNORM16 RGBA. Each direction uses two signed 16-bit coordinates divided by 32767; reject −32768, unfold and normalize, then reproject T against N. With images, require the same repeat tile and nearest texel at each vertex on both axes. Where an edge crosses cells, also require the larger endpoint error on that axis times the UV reference resolution (at least 2048) not to exceed the original span. This bounds the movement of every interpolated crossing to one reference sample along the edge without enumerating repeats. It does not guarantee identical rasterized pixels.
- `compact-skin-v5` (18): after XYZ, four byte joint indices then four `u16` weights. Difference successive cumulative sums rounded in units of 1/32768. Require exact unit sum and retain all nonzero lanes. Fall back to float for a joint above 255, a lost influence or an unbounded pose. Only translation STEP/LINEAR with identity rotations, scales and inverse binds is qualified for lossy vertices. Other rigs retain ordinary playback.

For every pose, bound the shared palette by summing the largest local offset per joint (bind and keys), inflating each offset and running sum by `1 + ε` for sampling and parent addition, where ε is binary32 epsilon. Let R be that bound plus the larger of the two vertex lengths. Charge position error plus R times the sum of absolute weight errors, **plus** `16 ε × max(1 m, R)` for both binary32 skinning paths (translation, multiplication and up to four additions each). This is a model-space bound before instance offset and projection, not an endpoint sample test.

Require **strictly fewer shipped bytes** than the corresponding compressed float record (identical rest of ROM), valid decoded CCW geometry and maximum errors: XYZ 0.00005 m, N and T each 0.01°, exact handedness, UV 0.125 texel at the larger of 2048 and the largest image dimension, RGBA 0.000008 per channel, weights 0.00004 per lane and posed position 0.00025 m. Otherwise keep float. No collision or clip quantization. Preflight lengths, counts, strides, finite ordered bounds, ID and checksum; reserve the full resident destination and simultaneous scratch before inflation. Widen backwards in place, validate as v2/v4 before graphics admission and keep the same retained buffers. `compiled` and `resident` count this decoded record, `stored` includes stream, header and digest.

Run `cargo test --locked --release -p ax-core --lib --test console compact_mesh -- --nocapture --test-threads=1` on both hosts. The [checks](../../tests/support/compact.rs) export [editable pickup variants](../../tests/support/compact_fixture.rs), move only the ROM, check independent source corners, analytic poses, wire landmarks, fixed package hashes and fresh Console draws. Compare the printed hashes across hosts. Ordinary tests also decode into a reused destination and replace the installed ROM before checking live charges.

Measure CPU costs separately. Each barrier and pennant layout (float and compact) gets one warm-up and 256 timed decodes into preallocated storage. Admission averages 32 reads per ROM including acquisition and validation, also covering the ordered controls.

```sh
cargo test --locked --release -p ax-core --lib cartridge::mesh::compact::compact_mesh_decode_cost -- --ignored --exact --nocapture
cargo test --locked --release -p ax-core --test console compact::compact_mesh_admission_cost -- --ignored --exact --nocapture
```

For a Vulkan or DX12 adapter run `cargo test --locked --release -p ax-core --test console compact::compact_mesh_retained_draw -- --ignored --exact --nocapture` to compare retained texture draws against float (fewer than 0.1% of channels differ by more than one code).

### Static glTF source (#221)

In a copy of [pickup](../../examples/pickup), add `mesh_source = "mesh.gltf"` before `[modes]`. Keep `mesh = "pickup"` as the stable ID. This explicitly selects [mesh.gltf](../../examples/pickup/mesh.gltf) and its external `mesh.bin` instead of `mesh.json`. The exporter and headless document catalog share [one import](../../src/cartridge/export/gltf.rs); no discovery, fallback or new ROM fields. Omit `mesh_source` for existing projects. A record edit cannot switch the source.

The original baked path applies to one glTF 2.0 scene, one chain of nodes ending at mesh 0 and one indexed TRIANGLES primitive. [Rigid models](#envelope-9-for-rigid-models) can retain branching hierarchies and multiple primitives. Use positive scale, unit XYZW rotation (length within 1e-6, normalized) and translation. Bake parent × T × R × S in binary64, checking each world basis at binary32. Keep metres, +Y up and +Z facing. Local POSITION bounds must match the binary32 values; recompute bounds after transforming all positions. Keep index order and apply the shared 3D area check.

For untextured static meshes use two dense accessors in separate non-overlapping views: FLOAT VEC3 POSITION (optional aligned stride) and unsigned byte, short or int SCALAR indices. Use integer JSON tokens for counts and references. Read regular sidecar files alongside the declared glTF in a stable local project. For `mesh.gltf`, require the literal URI `mesh.bin` and exact `byteLength`; never decode a URI as a path. The [textured static profile](../render-measurements.md#pickup-import-v1-static-gltf-and-glb-318) adds normals, optional UVs and tangents, and one material, using the same transforms and the v5 packer. Neither static profile accepts extensions, matrices, morphs, skins, animation or inferred collision.

Blender custom properties in glTF or GLB `extras` stay in the source. AX counts their input bytes and checks JSON syntax and duplicate keys. The renderer ignores these annotations. They do not become Game records, resource paths or ROM payloads. Use explicit scene records for data the game needs at runtime.

Alternatively set `mesh_source = "mesh.glb"` (#258). This restricted [GLB 2](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#glb-file-format-specification) input requires an exact file length and just two four-byte-aligned chunks: a UTF-8 JSON object ending in `}` followed only by spaces, then BIN. Omit the URI on the sole buffer. Only `byteLength` bytes are addressable; BIN may end with up to three additional zero bytes for alignment. No external resources, extra chunks or fallback.

Both forms allow up to 1 MiB of JSON and 16 MiB of binary data, including chunk padding. This admits ordinary Blender level descriptions above 100 KiB with room for author edits. The host's per-file allowance also applies (one whole GLB including 28 framing bytes, or each external file separately). Stop at the first byte over the file allowance. These are tool safeguards. Workshop reserves 256 KiB for each distinct buffered recording (Opus, Vorbis, MP3 or FLAC) and the same amount for the combined mesh and atlas inputs. They share an additional 7.75 MiB of input capacity. Charge the extra reads against the remaining Editor dispatch at one unit per KiB. Document size, conversion checks, compressed ROM and decoded memory budgets stay independent.

The original dual-licensed fixture uses the pickup's five points in local coordinates, two transforms and twelve `u16` indices. Its base ROM must equal the JSON reference byte for byte. Change only the parent Y scale from 0.75 to 0.375: Y extrema halve to ±0.375 m; X, Z, indices, ID and rules stay fixed.

```sh
cargo test --locked --release -p ax-core --test script_export --test console gltf -- --nocapture --test-threads=1
# Separate hardware check; use a fresh directory and a Vulkan or DX12 adapter.
cargo build --locked --release --bin ax-devkit --bin ax-console
python tools/mesh_check.py "$TMPDIR/pickup-gltf" --gltf-texture
```

Compare the logged glTF and GLB ROM SHA-256 on Windows and Linux. CPU checks include failed re-export, cold play after removing the project and successful retry. The optional texture check packs the same pickup as GLB and requires identical ROMs for each source pair. It moves only the ROM, then compares both views at ticks 0 and 1 at both [pickup sizes](../render-measurements.md#pickup-unlit-v1-ordinary-console-215) against analytic coverage and color (RGB ±1, exact alpha). The edited frames must fail the original reference. No window or controller is needed.

### Envelope 4: flat scene records (#220)

This is a development implementation, not a format commitment. The optional `scene` table in [ax.toml](../../examples/pickup/records.toml) selects **4**. Omit it for unchanged envelope 2 or 3. Under `scene.fields`, declare each nonblank property name as `number`, `string` or `record` (a stable ID). Under `scene.records.ID`, supply `kind` (`marker` or `region`), optional `properties`, optional declared `mesh` ID and optional `parent` record ID. Missing properties are absent, not inferred. Use mode ID syntax for records. Only parent links must be acyclic; property references are values.

For [headless edits](../console.md#edit-the-source-without-a-window) and ordinary export, `amount = { type = "number", min = 1, max = 40 }` under `scene.fields` checks a finite, inclusive range with `min ≤ max`. Only the existing number tag and value ship; the bounds are source validation, not Game policy.

Optional local `translation`, `rotation` (XYZW) and `scale` use [ADR 0017](0017-spatial-conventions.md), defaulting to identity. The [baker](../../src/cartridge/scene.rs) normalizes the quaternion, composes parent × T × R × S in binary64 and stores the world affine basis and position in four XYZ columns of binary32. Require finite inputs, a nonzero quaternion, a nonzero scale on each axis, finite output and a nonsingular stored basis. Integer inputs must be exactly representable in binary64. No parents, entities or colliders ship.

Keep envelope 2 through the zlib entry. Append a positive little-endian `u32` scene byte length, that exact scene and, only if flagged, one envelope 3 mesh through EOF. All counts, indices, tags and UTF-8 byte lengths inside the scene are `u8` to bound borrowed validation tables and individual strings; these are development encoding bounds, not machine limits. In order:

1. Mesh present (0 or 1), positive record count, then length-prefixed IDs in strictly increasing byte order.
2. Field count, then strictly increasing length-prefixed names with type tags 1/2/3 for number/string/record.
3. One row per ID in directory order: kind 1/2 for marker/region, length-prefixed mesh ID (empty for none), world columns, property count. Each property has a strictly increasing zero-based field index, matching type tag and value: finite binary64, length-prefixed text or zero-based record index. Floats are little-endian. Reject unknown references, tags and extra bytes.

Rust checks the acquired slices with fixed, charged scratch before allocation, charges the installed scene bytes once to resident storage and copies scalar values into the bounded Game heap at load. Native table writes and scanning consume load work alongside Luau's recursive freeze; fitting the ROM does not guarantee the Game can start. [Named reads and pickup rules](../console.md#read-two-placements-of-one-pickup) use Luau, not native gameplay. Run `cargo test --locked --release -p ax-core --test script_export --test console --test game_host records -- --nocapture --test-threads=1` for the moved ROM, changed data, malformed input, recovery and rollback checks.

### Envelope 6: indexed Opus packets (#325)

For an existing compatible recording add `[streams]` and an inline row such as `theme = { source = "title.ogg", usage = "music", loop = [12345, 81234] }`. Use `music`, `dialogue` or `ambience`; omit `loop` for one pass. The half-open range counts audible 48 kHz frames after both trims, not bytes, milliseconds or the informational input rate. No conversion settings. Use 1–255 distinct asset IDs, disjoint from tracker and mesh IDs. Like atlas PNGs, `.ogg` and `.opus` can use [project-relative folders](../console.md#play-and-copy-staged-examples). Each folder and the leaf stem follow the tracker stem and device-name checks. Every directory and file must be local and free of links or reparse points. Catalog and export inspect the contents, not the suffix. Absent streams leave the earlier envelopes unchanged.

Ogg passthrough subset: one contiguous serial, sequential CRC-checked pages from BOS through EOS, complete packets only. Separate zero-granule pages for OpusHead v1 (mono or left/right, mapping 0, zero gain, pre-skip below 960) and unpadded OpusTags (UTF-8 vendor and comments, no embedded loop declarations). Comments and source names do not ship. Each audio packet is one nonempty 20 ms frame (2–1276 bytes including TOC) with matching channel count. Cumulative granules start at zero; only the last packet may be shortened, leaving positive output. Total untrimmed frames fit `u32`. This checks framing, not entropy decoding. No Vorbis, channel conversion of Opus, chained streams or silent fallback. #78 owns playback.

After the envelope 2 script, insert a positive `u32` block length and block before the envelope 5 tracker length (zero if absent), scene length and optional mesh. Container overhead is 32 bytes. All integers below are little-endian.

- `u8` count, then sorted rows: `u8` ID length, ID bytes, `u8` first-use payload index, `u8` usage (1/2/3 in the order above), two `u32` loop endpoints (both zero for none). Aliases retain their own usage and range.
- Each unique payload: `u32` body length, `u8` channels, `u16` pre-skip, `u32` audible frames, `u32` packet count N, N+1 `u32` offsets from zero through the exact packet byte length, then the original compressed packets. The final 32 bytes are SHA-256 of the preceding block contents, not authentication.
- One open per path, one copy per distinct indexed payload. The development importer bounds aggregate distinct-path input by the existing 128 MiB host allowance, plus the catalog's per-file limit. Per-ID stored cost includes its directory row and any first-use body and length. The count and checksum are shared. Admission charges the block minus checksum to residency, with fixed temporary validation storage for loop ends, digests and SHA work in addition to normal ROM staging. No PCM or upload charge. `Rom::stream` scans at most 255 rows and length prefixes; thereafter packet access reads two offsets and borrows one slice. `seek` returns a reset packet and discard count, including pre-skip once, with 3,840 frames of pre-roll or BOS. At most five packets reach a target. Stop at the audible frame count, including for a loop ending there.

RustAudio `ogg` 0.9.2 supplies page parsing, CRC and packet extraction without an async runtime or a decoder. Only the already locked `byteorder` is needed. Include its [BSD notice](../ogg-LICENSE.txt) with binaries. Run `cargo test --locked --release --test console opus:: -- --nocapture --test-threads=1` for the pinned cross-host cases. With FFmpeg/libopus available, add `--include-ignored` after `--` for the [reference decode](../../tests/support/opus.rs). No FFmpeg dependency in AX.

#### WAV to the same stream record (#327)

Under `[streams]` use `theme = { source = "theme.wav", usage = "music", loop = [12345, 41234] }`. All three usages accept `.wav`, `.ogg`, `.opus`, `.flac` and `.mp3` project-relative paths. Bytes select the reader. Supply little-endian RIFF/WAVE PCM16 with exactly a 16-byte `fmt ` chunk and one nonempty whole-frame `data` chunk, mono or left/right, 44100 or 48000 Hz. After `fmt `, optional `LIST`, `id3 `, `ID3 `, `JUNK` and `bext` chunks may precede or follow `data`. Skip their contents, including any embedded loop hints. Require exact RIFF and chunk extents with even-byte padding. For all conversions `bitrate = 64` is the default total VBR target in kbps (integer 32–128); `mono = true` averages left and right before resampling. Omit it to preserve channels. Neither option is accepted on Opus passthrough, even via an alias.

Integer linear interpolation at 48 kHz yields `ceil(input frames × 48000 / input rate)` frames, holding the last endpoint. This simple upsampler can attenuate high frequencies. Author loops in that output timeline. Encode 960 frames per packet with libopus 1.6.1 restricted low delay, forced channel count, complexity 10, fixed-point without SIMD. Verify the 120-frame lookahead and zero-fill through it to the next packet boundary. Only the audible duration ships alongside pre-skip; no duplicate loop or encoder settings in the ROM.

The catalog validates WAV headers, settings, work and ranges without reading sample or tag bodies. Chunk headers must fit the host document read allowance. Each stream ID covers the first KiB of header reads, with one Editor work unit per additional KiB. Export uses a buffered reader over the declared PCM region. Workshop hashes the entire source, including metadata, for the final revision check. Distinct encodings of one path reread its PCM through the same open file and must agree on the sample digest. Count each path once against the combined import input allowance (128 MiB in Workshop), and each path/rate/output-channel combination once against conversion work. Cap total encoder calls at 69,905 (128 MiB of mono PCM16 in whole 960-frame blocks), including flush. One encoder at a time, two interpolation endpoints, 1,920 `i16` samples and a 1,276-byte packet buffer. Converted packet and offset lengths together are at most 89,479,420 bytes before deduplication (1,280 per call plus one final offset per recipe). These are tool bounds, not RSS, allocator capacity, native codec state or machine limits. The ordinary finished-size and admission checks still apply.

Distribute the [wav_io](../wav_io-LICENSE.txt) and [opus](../opus-rs-LICENSE.txt) MIT notices and the [opusic-sys/libopus BSD notice](../libopus-LICENSE.txt). Cargo uses the bundled C sources and pregenerated bindings; `cmake` is build-only. The [WAV tests](../../tests/support/wav.rs) use original dual-licensed 440/1320 Hz triangles, an 880 Hz left edit and an unchanged Ogg control. The commands above exercise repeated exports, fixed ROM hashes, moved Console runs and the optional independent FFmpeg check of start, middle, loop boundaries and end (relative RMS under 10% against ideal 48 kHz signals). These are fixture checks, not general cross-platform bit identity, listening or runtime playback evidence.

#### Compressed sources to the same encoder (#329)

For example, `theme = { source = "title.flac", usage = "music", bitrate = 80 }`. The [readers](../../src/cartridge/export/streams/compressed.rs) accept one mono or left/right recording at 44100 or 48000 Hz. Decode to interleaved PCM16 before applying the WAV conversion settings. Author loops on the resulting 48 kHz timeline. No source metadata, decoder or new record type ships in the cartridge.

- Native PCM16 FLAC with sample count and matching MD5, optional UTF-8 Vorbis comments (up to 65535 bytes, no pictures) then optional zero padding. Require contiguous frames and exact input consumption.
- MPEG-1 Layer III with an unprotected Xing/Info frame, all four fields, exact byte and frame counts and a recognized gapless tag (1105 frames of delay and 1–1152 trailing frames after decoder compensation). One optional unflagged ID3v2.3/2.4 prefix, no trailer. Reject missing timing rather than encoding the priming silence. Check framing and decoded duration; lossy audio has no general integrity guarantee.
- Ogg Vorbis I uses the same CRC, serial and complete-page checks as Opus. Identification alone, then comments and setup together, then audio. Support stock libvorbis quality 3–5 mono/stereo setups with 256/2048 windows. The decoder caps individual codebooks but not their aggregate; verify SHA-256 of the setup packet alone against those presets before initialization. First audio packet primes overlap. Require cumulative sample granules from zero and trim only the last packet at EOS. Declare loops in the project, not in Vorbis comments.

Catalog and export decode once per path. In addition to the input and encoder bounds above, charge up to 128 MiB aggregate PCM16 work before decoding each block, including discarded frames. `source_decode_pcm16_bound` counts FLAC block lengths, 1152 frames per MP3 packet and conservatively 1024 per Vorbis audio packet, times channels and two bytes. Reject oversized declared totals early; never reserve from them. Grow only for actual samples and retain one trimmed buffer per path across recipes. This is tool memory, not ROM residency or process RSS. One decoder at a time: FLAC uses at most 65535 frames per channel, a 16 MiB fragment scan plus header/read-ahead and a queue of at most four prior fragments; MP3 uses one 1152-frame block; Vorbis uses one Ogg page at a time and fixed preset tables. Recheck these bounds on pin changes.

Symphonia 0.6.1 (© 2019–2026 The Project Symphonia Developers) supplies the Rust readers and codecs with only `flac`, `mp3`, `vorbis`; retain `ogg` for framing. No new native build or converter. Distribute the [MPL 2.0 license](../symphonia-LICENSE.txt) and source notice: unmodified sources for `symphonia`, `symphonia-core`, `symphonia-common`, `symphonia-metadata`, `symphonia-bundle-flac`, `symphonia-bundle-mp3` and `symphonia-codec-vorbis` are available from `https://crates.io/api/v1/crates/NAME/0.6.1/download` (substitute each name; checksums in Cargo.lock). Include MIT notices for [lazy_static](../lazy_static-LICENSE.txt) and [regex-lite](../regex-lite-LICENSE.txt).

Run `cargo test --locked --release -p ax-core --lib --test console compressed -- --nocapture --test-threads=1`. Add `--include-ignored` after `--` for independent FFmpeg checks. [Original tone inputs](../../tests/fixtures/opus/README.md) exercise repeatability, moved ROMs, edited left channel, unchanged controls and trimmed landmarks. Compare signal and accounting on both hosts; floating-point source decoders do not promise identical packet hashes across platforms.

### Envelope 5: native tracker music (#322)

Add `[trackers]` with entries such as `theme = "intro.xm"` and `encore = "intro.xm"`. Use mode-ID syntax for the IDs and filename stems, distinct asset IDs, and regular root files with lowercase `.mod`, `.s3m`, `.xm` or `.it` suffixes. No device names, paths or links. The suffix restricts project access; the [structural reader](../../src/cartridge/tracker.rs) identifies the data. The document catalog uses the same checks; a scene edit cannot change the mapping. Omit the table for unchanged older envelopes.

This development subset requires embedded mono 8-bit samples, bounded active loops, complete patterns and exact consumption. It accepts four-channel M.K. MOD; S3M unsigned PCM with default panning and pattern lengths including the length word; XM 1.04 with 263-byte sampled instruments, no envelopes or MIDI and delta samples; IT 2.x sample mode with signed uncompressed PCM, no sustain loops or extensions. S3M and IT require sample headers, patterns and sample data in that order, each in table order with at most 15 zero alignment bytes between sections. No external lookup. Effects are not interpreted. These are packaging checks, not playback qualification or permanent limits.

Keep envelope 2 through the script stream. Append a positive little-endian `u32` tracker block length, that block, then the envelope 4 scene length (zero if absent), scene and optional mesh. The block contains:

1. `u8` ID count (1–255), then strictly increasing IDs, each a `u8` byte length, ASCII bytes and `u8` payload index. Assign consecutive indices from zero at first use; identical native bytes share an index.
2. In index order, positive little-endian `u32` native and stored lengths, then exactly the stored bytes of one level-1 zlib stream per unique module. Finish with SHA-256 of the directory and framed streams, not authentication.

Preflight the directory, checksum, slices and aggregate lengths before expansion. Retain the directory and one length word plus native bytes per unique module. Charge the shared inflater, hash and fixed channel scratch alongside staging; never allocate a PCM bank. Read at most the resident allowance plus one byte per input (and respect smaller host grants). Report original bytes once per filename, compiled and stream bytes once per unique payload. Category `stored` includes directory, lengths and digest; `metadata` is that overhead, not an extra charge. The two outer lengths bring container bytes to 28.

Run `cargo test --locked --release -p ax-core --test console trackers:: -- --nocapture --test-threads=1`. The [original dual-licensed fixtures](../../tests/support/trackers.rs) each encode a note and a looping square wave. Compare pinned source and ROM hashes, moved-ROM bytes and the fresh Console's tick-1 score against the script-only control. Timings average 32 in-memory admissions including byte comparison and unload. Playback and listening remain with #79 and #56.

### Manifest preflight

Validate declarations without a launcher. The exporter concatenates separate native `bitcode::encode` results ([pin: 0.6.9](../../Cargo.toml)) in the order below. The reader checks each count and minimum remaining space within `M` before looping and passes only a checked, exact record slice to each `decode`. Reject any decode error, count mismatch or unconsumed manifest byte.

| Record | Bytes | Fields and checks in order |
|---|---|---|
| Once: `(u16,u16,u8,u16,u16)` | 9 | Check match contract **1** first, then mode count `N = 1..256`, duration tag, low and high seconds words. Tag 0 requires both words zero (absent); tag 1 gives `lo + 65536 × hi` seconds in `u32`, including zero. Reject other tags. |
| Each of N modes: `(&str,u8)` | `K + 2` | Peek the first byte and require `K = 1..32` **before decoding**. Require K ASCII bytes matching `[a-z][a-z0-9_-]*`, then layout count `L = 1..64`. |
| Immediately after each mode, L layouts: `(u8,u8)` | 2 each | Players `P = 1..16`, teams `T = 0..P`. Zero teams means free-for-all. |
| Immediately after each layout, T sizes: `u8` | 1 each | Positive, nondecreasing; for `T > 0` their sum in `u16` must equal P. |

Sort team sizes before export. Write modes in strictly increasing ID byte order and each mode’s layouts in strictly increasing lexicographic `(P, team-size sequence)` order. Reject duplicates on both paths and out-of-order records on read; only the previous keys are needed. The [decoded declarations](../../src/cartridge.rs) treat sizes as unordered. Their development bounds give `9 + 5N ≤ M ≤ 9 + N × (34 + 64 × 18)`, at most 16,384 layouts and 262,144 size bytes, not new machine limits.

Why individual records? On this pin, bitcode populates decoder state **before** checking end of input. A collection decoder can propagate untrusted lengths and allocate before AX sees the result. Here each tuple field has count one: `u8` and `u16` stay unpacked (hence two seconds words), and K cannot reach the 255 length escape. The ID borrows at most 32 bytes. Each call needs fixed decoder state and at most 34 input bytes. Recheck these properties on type or pin changes. [#166](https://github.com/nethercore-systems/nethercore-ax/pull/166) tested a fixed-size tuple, not variable-length safety.

### From declarations to Game

1. **Reserve before allocating.** After preflight, check capacity × element size and aggregate costs. Use the [resource ledger](../../src/cartridge/budget.rs) for resident data and simultaneous temporary storage separately. Include validation scratch, notably `validate_manifest`’s sets, or share its checks on ordered views. Refuse unbounded costs. No implicit inflation: the release exporter’s lossless compression needs a versioned envelope change. Check stored and expanded lengths, reserve output and decoder scratch before expansion, cap writes and require exact input consumption and output length.
2. **Admit without executing.** Require bounded UTF-8 Luau source, never supplied bytecode or project tools. A future compiled payload would require authenticated compiler output; no scheme is selected. [Game::start](../../src/game/mod.rs) expects admitted input; it is not a ROM reader.
3. **Match before guest execution.** Check the [agreed session](0006-gameplay-lifecycle-and-multiplayer.md) against the contract version and selected mode. Match the ordered slots to one complete layout: P slots, all unassigned for free-for-all or all assigned nonzero team IDs whose sorted group sizes match. Seed, parameters and assignments are session data. Duration is advisory; no timer or result is required.
4. **Launch.** Only the [host](0008-luau-first-applications.md) selects Game and installs limits and grants before loading Luau. Compile locally with the pinned compiler under enforced memory and work limits. Resolve `init`, `update` and `draw` as functions before `init`, even headlessly.

Keep the previous installation usable and charged until replacement succeeds. On failure unwind candidate reservations, allow a fresh retry and report one bounded, deterministic error with location, cause and remedy, never guest text.

### Worked admission (design check, not a golden)

Append the 67 bytes `local function noop() end; return {init=noop,update=noop,draw=noop}` without a newline to this hex prefix:

```text
41584352 0100 0100 11000000 43000000
0100 0100 00 0000 0000 04 6475656c 01 02 00
```

`M = 9 + 6 + 2 = 17`; source occupies `[33,100)`. Mode `duel` accepts two unteamed slots, not assigned teams; duration is absent. Change only byte 25 from `04` to `ff`: both lengths still fit, but stop before mode decode (`manifest mode 1 @25: ID length 255; use 1–32 ASCII bytes and re-export`). Independently change byte 30 from `01` to `41`: refuse 65 layouts before iteration.

### Envelope 7: ordered mesh records (#487, #488)

Use `[meshes]` instead of `mesh` to associate logical IDs with files, for example `block = "block/mesh.json"` and `globe = "globe/mesh.json"`. Each entry owns a distinct project subdirectory with a portable stem and one `mesh.json`, `mesh.gltf` or `mesh.glb` entry. Keep dependencies inside that directory. The [room](../../examples/pickup/room.toml) uses the same filename twice. Selection in Workshop does not filter export.

Zero or one record retains the previous framing. For two or more, follow envelope 6 through the scene, writing zero lengths for absent stream, tracker and scene sections. Append a little-endian u32 count, then for each ID in strictly increasing byte order a little-endian u32 stored length and that many bytes of the existing complete mesh record, including checksum. No trailing bytes. Validate scene references against the whole directory. Reserve reader scratch for the bounded count, decoded bytes and directory storage against resident capacity, and each mesh's geometry and images against planned graphics before replacing the installed cartridge.

Within one installation the Console shares identical vertex and index streams, even across different IDs. Texture reuse requires identical dimensions, layer count and RGBA bytes. Planned graphics stays conservative per record. The upload counters measure distinct transfers. Transforms, material factors and poses stay per instance. The forward pass preserves order wherever it can affect the image.

### Envelope 9 for rigid models

The [approved whole-model API](0020-skeletal-playback.md) keeps local transforms and shared geometry. Earlier envelopes remain readable. The exporter selects 9 only with at least one model. Reuse envelope 8 through the ordered mesh records, including zero lengths for absent sections. Count physical primitives. Adjacent equal IDs must be covered exactly by one model. Each primitive uses the standard mesh record, material and checksum.

Append a little-endian `u32` expanded directory length, one zlib stream and SHA-256 over that length and stream. Use little-endian `u32` counts and indices, length-prefixed UTF-8 names and binary32 TRS and time. The stream contains length-prefixed model bodies in strictly increasing physical order. Lengths exclude their own word.

1. First primitive index (zero-based), primitive count, node count and clip count. Each primitive then has a material reference. Zero owns its data. A positive one-based index within this model borrows the material and images of an earlier, directly stored primitive. Charge and upload those layers once.
2. For each clip, name and duration (last key across channels). For each node in parent-first order, name, one-based parent or zero for a root, zero-based first primitive within the model and count, local XYZ translation, unit XYZW rotation, positive XYZ scale and a byte-length-prefixed track block. Empty nodes have range (0,0). Shared ranges must match exactly. Distinct ranges partition the model.
3. Each track starts with its zero-based clip index followed by the [existing channel record](#development-mesh-with-one-clip-20). Group tracks by clip. Require unique named nodes for animation, one channel per target property in a clip and at least one channel per clip. Sample using the existing skin interpolation rules.
4. For a unique nonblank track name, hash byte 1 and the SHA-256 of the name, then the SHA-256 of each target node name and its property byte, in node name and property name order. This survives Blender rewriting low bits on a geometry-only re-export. For repeated or blank labels, start with byte 0 and use the same targets with full channel records in place of property bytes. Format the final SHA-256 as for named skins. Resolve only within the selected model.

Reserve expanded bytes before inflation. The immutable directory stays charged until the last holder (ROM or Game) releases it. Validate hierarchy, transforms, material references and channel ranges before installation. Static placements and real-time motion use the same primitive order. Inspect the [Winch example](../luau-reference.md#draw-an-intact-blender-model) before changing the format.

### Envelope 10 for resident samples

A nonempty `[samples]` table adds a positive `u32` block length and the sample block immediately after the compressed entry. Use the envelope 8 stream, tracker, scene, atlas and mesh fields after the block. If present, the remaining bytes must be a complete envelope 9 model directory. Repeated mesh IDs still require a model. Without samples the exporter writes exactly the earlier envelopes.

The block starts with version byte 1 and a positive `u32` ID count. In ID order each row contains the ID length (`u8`), ID, zero-based owner row (`u32`) and two `u32` loop endpoints. Zeroes mean no loop. An owner names itself and appends a `u32` length and one complete, static [QOA 1.0 file](https://qoaformat.org/qoa-specification.pdf) in the format’s big-endian byte order. An alias names an earlier owner and keeps its own loop. End the block with the SHA-256 of its preceding bytes. The outer length counts this checksum.

Validate all names, aliases, loops, QOA frame lengths, channels, rates, exact slice extents and final padding before reserving and decoding interleaved PCM16. Charge the resident directory separately. One owner stores one PCM buffer range. `Rom::sample(id)` borrows it. No compressed sample copy remains resident.

Use the [same source readers](#wav-to-the-same-stream-record-327) and path, decode and conversion allowances for both tables. For effects, charge one 960-value work block per started group of 960 values at the larger of the source and output frame counts, times the output channels. Share matching settings on a path and store identical results once. Preserve rate and channels by default. For an explicit rate change, Rubato 5.1.1 uses 1,024 input frames per block, a 128-tap Blackman² sinc with 32 phases and linear interpolation. Align the first frame to the common rate grid, account for the first output step and emit exactly `ceil(input frames × target / source)`. Author loops in these output frames. QOA encoding uses one block of up to 5,120 frames. Distribute the [resampler notices](../rubato-LICENSE.txt) alongside the recording codec notices.

Run `cargo test --locked --release --test console opus::wav:: -- --include-ignored --test-threads=1` with FFmpeg supporting QOA and Opus. The reference check compares both channels of actual exported QOA against FFmpeg and measures the error against the original signal. This checks the codec and sample bank independently of playback.

## Export a script project

From the repository root, with the [pinned build prerequisites](../../CONTRIBUTING.md#fresh-checkout):

```sh
cargo run --locked --release --bin ax-devkit -- export examples/duel target/duel.axrom
cargo test --locked --release -p ax-core --test script_export -- --nocapture --test-threads=1
```

Copy [the two editable files](../../examples/duel) to start a project. Pass its directory and a caller-selected `.axrom` file in an existing directory. In `ax.toml` set `contract = 1`, `entry = "main.luau"` and optionally `duration_seconds = 90` **before** `[modes]`. Each mode maps to an array of complete layouts: `arena = [[2], [3], [3, 2, 1]]` permits two or three unteamed players or teams of one and two. Duration is advisory; omission differs from zero. Mode, layout and team-size order do not affect output. Duplicate layouts after sorting are errors.

| Input | Packed development encoding | Reader and decoded limits | Loss |
| --- | --- | --- | --- |
| `ax.toml` Game declarations | Schema 1, uncompressed canonical bitcode records above | `CartridgeSlot::read_rom`, `Rom::visit_modes`; 14–303625 bytes, 1–256 modes, 1–64 layouts each, 1–16 players | Exact declarations |
| `actions` before `[modes]` | Envelopes 2–10, manifest schema 2: schema 1 records followed by one bitcode `u8` count and that many separate `(&str, u8)` records in declared order | `Rom::actions`; count 0–70, unique nonblank names of 1–64 UTF-8 bytes, one byte for each name length and kind. Tags 0/1/2/3 = button/scalar/vector/delta, at most 64/2/2/2. No trailing bytes. | Exact order, names and kinds |
| `main.luau` | UTF-8 source verbatim without imports, otherwise [linked source](0014-offline-modules.md); envelopes 2–10 store this entry in its own zlib stream (`miniz_oxide` 0.8.9, level 1) | Same reader, `Rom::source`; positive S, subject to aggregate resident reservation | Byte exact entry |
| `[samples]` [short effects](#envelope-10-for-resident-samples) | Envelope 10, QOA | `Rom::sample(id)` borrows PCM16, shared across aliases | Lossy |
| `[streams]` [Ogg Opus, PCM WAV, FLAC, MP3 or Ogg Vorbis](#envelope-6-indexed-opus-packets-325) | Envelope 6, indexed packets | `Rom::stream(id)`; encoded bytes and index in aggregate resident pool | Opus packet exact; other inputs lossy |
| `[trackers]` MOD, S3M, XM, IT [subset](#envelope-5-native-tracker-music-322) | Envelopes 5–10, unchanged manifest and optional scene/mesh encodings, independent level-1 zlib streams | `Rom::tracker(id)`; directory and unique native payloads in aggregate resident pool | Byte exact |
| `mesh.json` object: `positions` array of XYZ triples, `triangles` array of index triples, no other fields | Envelopes 3–6, `static-v1` above, raw positions and indices in authored order | `CartridgeSlot::read_rom`, `Rom::mesh`; exact file, resident and planned graphics checks above | JSON numbers read as binary32 positions and unsigned 32-bit indices; no further quantization |
| Same object plus `skin` | Envelopes 3–6, `skin-v2` above | Same admission, plus `Skin::sample` in presentation | Binary32 TRS, times, tangents, inverse binds and weights; no resampling |
| Surface or skin plus `packing` | [Mesh v5](#compressed-presentation-meshes-42), independent level-1 zlib body | Same reader, widened v4 or v2 resident and upload charges | Per-attribute and pose gates above or float |
| Untextured static `mesh.gltf` plus `mesh.bin` or `mesh.glb` | `static-v1`; count all external inputs or the whole GLB once in `original` for every profile | Same `Rom::mesh` | Baked binary32 positions and exact `u32` indices |
| [Static material](../render-measurements.md#pickup-import-v1-static-gltf-and-glb-318), including external or embedded PNGs | v5 target 4 or 10 | `Rom::mesh`, normal or surface rows and up to three RGBA8 layers | Surface gates above or float; representable emission only |
| [Two named clips](../render-measurements.md#two-named-clips-from-gltf-or-glb-278), no material | v5 target 6 | `Rom::mesh`, one skeleton and both clips | Pose gates above or float; no key reduction |
| [Two named clips with material](../render-measurements.md#pickup-skin-v1-textured-animation-320) | v5 target 7 or 10 | `Rom::mesh`, `96V + 4I + 4WHL` planned graphics bytes with L layers (three for target 7, zero to three for target 10), separate draw palettes | Float rows and original keys |

The [DevKit CLI](../../apps/devkit/main.rs) uses [shared operations](../../apps/devkit/devkit.rs) over `cartridge::export::build`, `Build::report` and `Build::publish`. Use regular files, not symlinks, in a stable local project. Only the literal root entry, fixed Game imports and declared project assets are addressable; unknown fields, tools, alternate paths and bytecode are refused. No directory discovery or generation. Use the [Game syntax subset](../../src/game/source.rs) without runtime imports or dynamic code. The locked Luau 748 compiler (`mlua` 0.12.3, optimization 0, debug 1, type info and coverage 0) checks the entry without executing it. Errors identify the file and line. No compiler output, project paths or report ship. Callback resolution and gameplay are Console work (#212); release optimization is separate (#208).

For the [Console](../console.md), declare e.g. `actions = [["move", "button"]]` or `actions = []` for no actions. Omission still exports schema 1 for inspection, not play. Schema 2 adds only the count and bounded records to `M`; charge them to the same package and resident budgets. See [fresh Console and malformed input checks](../../tests/console.rs).

Count the original `ax.toml` once under metadata even when it also supplies the scene. `compiled` for code measures discarded validation bytecode; only category `stored` bytes plus the 20 container bytes (24 for envelope 4, 28 for envelope 5) count toward `final`. For the pickup mesh, `compiled` and `resident` are 151 bytes; `stored` includes the checksum (183 bytes). `planned_gpu` and total `upload` estimate destination buffers (108 bytes), not measured VRAM. `resident` is decoded storage, not compiler memory. On oversize, inspect `over` and the suggested remedy; publication fails before opening the destination. A successful build syncs and length-checks a new sibling `.axrom.partial` before renaming it over the output. A stale stage blocks publication; check that no writer owns it before removing it.

Run `cargo test --locked --release -p ax-core --test script_export --test console mesh -- --test-threads=1`. The [export/reader checks](../../tests/script_export.rs) compare reordered builds, independently specified geometry, malformed bytes with recomputed checksums, pool pressure and recovery. Compare the `static-v1` hashes and report across hosts; elapsed CLI export and in-memory admission times are observations, not thresholds. The [fresh Console check](../../tests/console.rs) moves the ROM and deletes the project. Raising the tip from 0.25 to 0.5 m changes geometry and bounds without changing the ID, rules or winner. Rendering belongs to #215.

The [locked tests](../../tests/script_export.rs) check independent complete bytes for both declaration orders, reopen the CLI's duel with the production reader, compare source and declarations, then change the starting positions and verify the new source. They also exercise exact finished-file boundaries, truncated and corrupt streams, failed replacement and retry. On the example, the 380-byte entry stores in 195 bytes: 243 total versus 424 with raw envelope 1. The pure Rust codec adds only `adler2` transitively and exposes bounded input/output counts and fixed state directly. This measures a development example, not a release codec comparison.

## Default export path

Authors supply normal source assets, not hand-packed console files. The compiler converts them, deduplicates equivalent compiled payloads while preserving logical IDs, packages them in stable order and losslessly compresses the package. Reuse proven ZX tools and packing routines where they fit; do not import its ROM ABI or limits. Choose codecs and error tolerances from measured AX fixtures. Optimize distribution size, decode time/peak memory, GPU residency and rendering cost separately: ROM storage need not match GPU layout.

- **Meshes:** quantize positions and UVs (e.g. scale/bias UNORM16, with a suitable representation for tiled or negative UVs); octahedrally encode normals and tangents, retaining handedness. Compact colors, joint indices and normalized weights. Deduplicate full vertex tuples without losing seams or skinning, then optimize index order for the vertex cache and vertex order for fetch locality where draw order permits. Do not quantize authoritative collision as a side effect. Cook explicitly authored collision shapes and optional static indices separately; the [collision contract](0007-deterministic-collision.md) defines validation, stable IDs and resource accounting.
- **Textures:** select formats by use, alpha, color space and supported adapters. Generate suitable mip chains and use GPU-native blocks where appropriate; provide a portable fallback. Respect sRGB color, linear ORME, cutout coverage, normals and pixel-art sampling.
- **Skeletal clips:** quantize local transforms and remove redundant keys within stated position, angular and scale error. Measure poses between keys as well as at endpoints; preserve STEP discontinuities, quaternion interpolation and clip timing.
- **Audio:** Route ordinary recordings by usage: QOA for samples/effects, streamed Opus for long recordings (64 kbps default for stereo music). Retain native MOD/S3M/XM/IT module samples. Include audio payloads, loop metadata and seek/index overhead in the same report and 16 MiB gate; preserve bounded stream access. See the [audio contract](0005-audio-architecture.md).
- **Code:** use the pinned Luau toolchain to optimize, safely minify distributed source and strip debug-only data where applicable. Keep useful source diagnostics in external build artifacts. Preserve confirmed gameplay traces and the existing code trust policy. Shader assets must retain versioning and validation data required at load.

## Report and rejection

On success **and** oversize refusal, report original source and compiled bytes by individual asset and category, final compressed ROM bytes, and remaining capacity (`16,777,216 − final bytes`, reported as bytes over if negative). Show shared source containers, deduplicated aliases and container overhead without double-charging them. If joint compression makes exact per-asset compressed attribution impossible, label estimates or shared bytes; sums of separately compressed assets are not the final file length. Name oversized or inefficient assets and give a specific next action.

The exporter measures the finished artifact **before publishing** and preserves the last good cart on failure. The untrusted reader independently checks actual input length before unpacking. An in-budget file still has to pass expansion, decoded-memory and GPU checks. Test cap−1/cap/cap+1, a larger source that compresses to fit, duplicate assets, and a fitting ROM that exceeds a separate runtime budget.

## Evidence and ownership

[#207](https://github.com/nethercore-systems/nethercore-ax/issues/207) owns the reader, independent Windows/Linux golden, measured allocation bounds, early refusal, identical diagnostics and recovery with the [decode ledger](https://github.com/nethercore-systems/nethercore-ax/issues/14). With the example manifest, vary valid source and update `S` to 16,777,182 / 16,777,183 / 16,777,184. The actual 16,777,215 / 16,777,216 / 16,777,217 byte files must pass size / pass size / fail before parsing.

The first [script-only export and report](https://github.com/nethercore-systems/nethercore-ax/issues/15) does not wait for [mesh packing](https://github.com/nethercore-systems/nethercore-ax/issues/42), [glTF conversion](https://github.com/nethercore-systems/nethercore-ax/issues/24) or shader support. Reuse the [arena](https://github.com/nethercore-systems/nethercore-ax/issues/33) for ordinary size evidence and [Budget Bay](https://github.com/nethercore-systems/nethercore-ax/issues/59) for boundary/recovery checks. Measurements may change an encoding or default, not this ceiling without a new owner decision.

ZX starting points: [attribute packing](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/zx-common/src/packing.rs) · [texture compression](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-export/src/texture.rs) · [animation conversion](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-export/src/animation.rs) · [ROM writer](https://github.com/nethercore-systems/nethercore/blob/b39531611831d3f7eee08b591daa48cf90fd98bc/tools/nether-cli/src/pack/output.rs).
