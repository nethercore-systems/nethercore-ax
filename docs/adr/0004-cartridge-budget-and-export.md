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

### Release framing (#242)

The [writer](../../src/cartridge/export.rs) emits `AXZ1` at offset zero. The envelope number (2–11) selects the sections and the schema number selects the manifest. Re-export development `AXCR` envelopes 2–11. The raw envelope 1 above remains a reader control.

After asset packing and deduplication, use [one Zstd frame](../../src/cartridge/codec.rs) per independently loaded payload. Keep lengths, manifest and the directories specified below readable for admission. Pin `zstd` 0.14.5 and bundled Zstandard 1.6.0 via Cargo.lock, level 9, single thread, 2 MiB window, pledged content size, checksum on, no dictionary. Include the [BSD notices](../zstd-LICENSE.txt) with binaries. An absent optional section has length zero. Reject extra frames, trailing data, missing sizes, checksum failures and length mismatches. The 16 MiB gate covers the entire file including framing.

### Envelope 2: compressed script entry

For script-only cartridges keep the 16-byte header, manifest offset and schema 1 record checks. With [ordered actions](#export-a-script-project), schema 2 uses 15–308246 bytes. An optional display title adds 2 to the schema number and default parameters add 4. Include both in `M`. Set the envelope word at offset 4 to 2. The word at offset 12 counts **stored bytes C**. Immediately after the manifest at `16 + M`, store the **expanded source length S** as a little-endian `u32`, then one Zstd frame to EOF. Require `C > 0`, `S > 0` and `20 + M + C = actual file length`.

After size, framing, manifest and optional session checks, reserve `M + S` against the [aggregate resident pool](../machine.md) (256 MiB), including any still-live installation. Charge staging (cap + 1), manifest scratch and decoder state simultaneously to the host's temporary pool. The [reader](../../src/cartridge/reader.rs) decodes directly into each reserved destination, which supplies the history window. Check the decoder context against its 128 KiB reservation. Require exact output and valid source text. A checksum does not authenticate the author.

### Envelope 3 with one static mesh (#214)

For [pickup](../../examples/pickup), `mesh = "pickup"` before `[modes]` selects the regular root file [mesh.json](../../examples/pickup/mesh.json). The value is a logical ID using the mode ID syntax, never a path or a content hash. Omit the declaration for byte-identical envelope 2, even when the file exists. This is a development reference, not release packing or a machine asset-count limit.

Set the envelope word to **3**. Keep the header, manifest, expanded length and exactly C bytes of compressed source as above. At `20 + M + C` require exactly one mesh record through EOF. Use [mesh v12](#compressed-presentation-meshes-42) on disk. Its static target has the following little-endian `static-v1` layout in memory.

| Offset | Field |
|---|---|
| 0, 2 | `u16` version 1, `u16` position stride 12 |
| 4, 8 | `u32` vertex count V ≥ 3, `u32` index count I positive and divisible by 3 |
| 12, 24 | Min then max XYZ as three binary32 values each, exactly the component extrema over all positions |
| 36 | `u8` ID length K (1–32), then K ASCII bytes |
| 37 + K | V binary32 XYZ triples, then I zero-based `u32` indices in triangle order |

The [validator](../../src/cartridge/mesh.rs) bounds counts by the exact remaining slice before traversal. Require finite positions and bounds, indices below V and nonzero 3D area for each triangle (#487). Before packing, at least one adaptive orientation of the source binary32 XY, YZ or ZX coordinates must be nonzero. There is no minimum area. glTF errors identify the source mesh, primitive, triangle and indices. Preserve authored index order: counterclockwise as viewed from the front defines that side, not an admission camera. Floors, back walls and closed surfaces use the same bytes and [ADR 0017](0017-spatial-conventions.md) axes. Nothing here defines collision.

Check the packed header, lengths and checksum in the charged acquisition buffer. Validate decoded geometry before installation. Before allocating destinations reserve `M + S + 37 + K + 12V + 4I` resident bytes and separately `12V + 4I` planned graphics bytes. Keep both guards with the installed ROM. No device allocation or upload occurs.

### Development mesh with one clip (#20)

With an explicit `skin` in `mesh.json`, [the pickup example](../../examples/pickup/pose.json) selects `skin-v2` instead of `static-v1`. Both are decoded layouts. See [ADR 0020](0020-skeletal-playback.md) for playback.

Keep the same header, source-space XYZ bounds, winding and index rules. Set version 2 and stride 44. After XYZ each vertex carries four `u32` joint indices then four binary32 weights. Supply one `influences` list per vertex with one to four distinct `[index, weight]` pairs: zero-based indices, finite positive weights ≤ 1 summing to 1 within 1e-6. Rigid means one weight of 1. Only the exporter pads unused lanes with zeros. No sorting, truncation or renormalization. Four is not a skeleton size limit.

After the indices, before the record SHA-256, store the following little-endian data. All floats are finite binary32. Counts must fit the remaining bytes before traversal. The [reader](../../src/cartridge/skin.rs) validates in place and requires exact consumption.

1. `u8` length and ASCII clip ID (mode ID syntax), a `u32` holding positive joint count J in the low 31 bits, then J column-major 4×4 affine nonsingular inverse binds. If bit 31 is set, insert a label block immediately before the binds. A `u32` byte length covers exactly J entries in joint order, each a `u32` byte length followed by UTF-8. An unnamed joint has length zero. With no label block, all joints are unnamed.
2. For each joint in order: `u32` parent (first joint has none, encoded as `0xffffffff`; others reference earlier joints), local translation XYZ in metres, rotation XYZW (unit length within 1e-6), scale XYZ, `u8` channel count, then its channels. At least one channel in the clip; no repeated path per joint.
3. Each channel: `u8` path (translation 0, rotation 1, scale 2), `u8` interpolation (STEP 1, LINEAR 2, CUBICSPLINE 3), positive `u32` key count, strictly increasing nonnegative seconds, then corresponding vectors of the path's width. Cubic requires at least two keys and incoming tangent, value and outgoing tangent per key. Unsupported paths, including morph weights, are errors.

Charge the whole payload excluding the digest as resident, `44V + 4I` as planned geometry, and [per-draw palettes](../render-measurements.md#pickup-pose-v2-one-clip-20) separately. The geometry hash covers the vertex and index buffers; the ROM hash also covers the animation.

Named glTF clips also expose [motion bindings](../luau-reference.md#bind-a-motion) computed from the channels. For each clip hash the animated joints in palette order with SHA-256. Each contributes its little-endian `u32` index, `u8` channel count and the channel records above in path order. Prefix the first 16 digest bytes in lowercase hex with `@`. Prepare these keys once from the admitted immutable channels before Game load. The existing catalog work allowance bounds the key count. A unique nonblank name resolves to the same slot as its key. Reserve positional IDs and explicit binding syntax even when stale. The hierarchy and slot indices use the Game heap. The sampler reads the shared admitted channel data.

### Compressed presentation meshes (#42)

[All mesh sources](https://github.com/nethercore-systems/nethercore-ax/issues/599#issuecomment-7892833723) use the same [packer](../../src/cartridge/mesh/compact.rs). Validate first, weld exact full rows within a partition, keep triangle order and remap vertices by first fetch. In `mesh.json` the optional `packing.partitions` array gives one unsigned 32-bit weld group per triangle. Omission or an empty array means one group. Only `"independent": true` permits reordering triangles within a contiguous group, and only for fewer misses in a cold 16-entry LRU. An explicit `"float": true` inside `packing` supplies a lossless remapped comparison. The exporter never selects this control on its own.

Mesh offsets 0–3 hold little-endian `u16` version 12, `u8` target and `u8` stored stride. Target bit 7 marks stored vertex color. The low bits identify the installed layout (1 static, 2 skin, 3 smooth, 4 surface, 6–9 named clips, 10 imported material, 11 shared skin). Keep counts, XYZ bounds and ID. After the ID store the `u32` expanded body length. For compact surfaces add binary32 U min/max then V min/max. Follow with one Zstd frame then SHA-256 over the preceding record bytes. Store vertices, indices, material, images and skin in that order, omitting absent sections. Re-export earlier development meshes.

Target 10 keeps the [glTF material](../luau-reference.md#use-a-blender-material) outside the vertex rows. Store six binary32 values (linear RGBA, roughness, metallic) and a flag byte. Bits 0–2 mark base, ORM and normal layers in order. Bit 3 enables two sides and bit 4 selects linear filtering. Bit 5 appends three nonnegative finite binary32 values for linear emissive RGB including strength. Absent means black. Bit 6 appends an emissive image to the layer list. Bit 7 reuses the base layer for emission and requires bit 0. Bits 6 and 7 are mutually exclusive. Material size is 25 or 37 bytes for a plain or blended finish.

For [glTF MASK](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.schema.json), prefix the flag byte with the otherwise invalid combination `0xc0` and a binary32 cutoff. Accept zero or a positive normal value. Reject underflow in the importer and subnormal thresholds in the reader, as the GPU may flush them to zero and fill every hole. The following flag byte uses the ordinary rules above. This adds five bytes per stored cutout finish. The default cutoff is 0.5. Different cutoffs can share the same layers. Vertex alpha within half a UNORM16 step of a cutoff can cross it.

For [thin glass](0003-rendering-and-shader-contract.md), write `0xc1`, a positive normal binary32 transmission factor up to one and one unsigned byte for the layer. This six-byte prefix goes before the optional cutoff and ordinary flags. Omit it at zero. Layer zero means a constant factor. A positive index can select any existing layer's linear red channel or append exactly one RGBA8 layer carrying red. Reject gaps and repeated prefixes.

For [unlit](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_unlit), write `0xc2` before the optional cutoff and ordinary flags. Only base color, sidedness and filtering flags apply. Omit all lighting maps. If the primitive has no normals, store the unlit tag locally and use zero normals throughout. A lit replacement then uses the deformed face direction.

For [KHR_materials_specular](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_specular), write `0xc5` after any cutoff and before transforms. Store finite nonnegative binary32 linear RGB, then a binary32 strength in [0,1] and two unsigned bytes for the color and strength layers. Zero means no map. Assign color first, then strength. Each index can select an existing layer or append the next layer without gaps. Pack new color in RGB and new strength in alpha together when sizes match. Use 255 for unused channels. Omit defaults and reject this prefix on unlit materials.

For non-default normal scale or occlusion strength, write `0xc6` after any specular record and before transforms. Store two binary32 values, normal scale then occlusion strength. Normal scale must be finite. Occlusion strength must be in [0,1]. Each defaults to one and requires its corresponding map when changed.

When metallic-roughness and occlusion use different sizes, write `0xc7` after any map factors and before transforms. The ordinary ORM layer keeps G and B with red set to 255. Append the occlusion red layer after the ordinary maps and before any new transmission and specular layers. Inspect `occlusion_map` for its one-based index.

For mapped materials with different image sizes, write zero for both width and height in the image header, then the usual layer count. Follow it with one pair of positive little-endian u32 dimensions per layer, before the pixel data. The number of pairs must match the material, including the implicit three-map profile. Equal sizes retain the single width and height.

Share prepared mapped images by dimensions and final RGBA8 bytes across the cartridge. Factors, samplers, transforms and logical layer numbers stay with the material. Identical full sets within a model can still use the shorter [whole-material link](#envelope-9-for-rigid-models).

When any layer borrows texels, set bit 31 of the layer count. After any size table write one little-endian u32 pair per logical layer. A zero pair owns pixels here. Each nonzero pair names a one-based primitive in cartridge order and a one-based stored layer on it. Require an earlier primitive, a direct owner and identical dimensions. Reject partial zeros, links without a mapped material and tables without a link. Write tightly packed RGBA8 only for owned layers, in slot order. Without bit 31 all layers own pixels. Inspection reports these links under `layer_sources` with `null` for local slots.

Reserve texture bytes once at the owner. A standalone Workshop preview borrows the referenced pixels from the loaded ROM and uploads the layers it needs independently of the previous selection. Export distinguishes packed geometry, unique image bytes, inline rigs and animation, and remaining framing and material data before Zstd. The complete stored frame has one measured size. Keep shared model data in the model directory tally.

For [KHR_texture_transform](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_texture_transform), write `0xc4` after any map factors, followed by a nonzero byte mask. Bits 0–7 select base color, metallic-roughness, normal, emission, transmission, occlusion, specular color and specular strength. Each set bit carries five finite binary32 values in order of increasing bit number, offset XY, rotation in radians and scale XY. Clear bits mean identity. Omit the record for identity placement. Transforms require corresponding layers. AO and metallic-roughness can sample one packed layer at different coordinates.

If magnification and minification differ, write `0xc3` immediately before the ordinary flag byte, after any transform record. Bit 4 then selects linear magnification and minification uses the opposite filter. Otherwise bit 4 sets both. The image owner and each borrower specify their own filters.

A mapped rigid part borrowing from an [earlier layer owner](#envelope-9-for-rigid-models) may end after its own material. No layers means no image header or filter bit. Named skins include the count byte even for two clips. Three-map unit, front-only, nearest surfaces without emission, cutout or transmission can omit the material record.

| Vertex attributes | Bytes per vertex | Encoding |
|---|---:|---|
| Position | 6 | Three UNORM16 coordinates over the primitive’s XYZ bounds |
| Position and normal | 10 | Add two signed octahedral coordinates divided by 32767. Reserve (−32768, −32768) for an absent unlit normal |
| Textured surface | 16 | Add two UNORM16 coordinates over the authored UV bounds and one tangent word |
| Authored color | +8 | Linear UNORM16 RGBA. An absent color decodes to white |
| Skin | +10, +14 or +22 | Add four joint IDs of 1, 2 or 4 bytes each and three cumulative `u16` weight boundaries |

The tangent uses 15 bits for a full turn in the plane of the decoded normal. Use glam’s `any_orthonormal_pair` at export and load, with +X and +Y for the unlit sentinel. Bit 15 marks negative handedness. The highest referenced joint determines the integer width. Reserve a quantum for each positive weight, difference successive boundaries in units of 1/32768 and infer the last weight from the exact unit sum. Apply this to rotating, translated and scaled rigs with or without a surface. Keep clip data unchanged. Use `u16` indices through 65,536 vertices and `u32` above. The float control uses the installed stride and `u32` indices.

Flat axes require code zero. XYZ and UV rounding is at most half of one range step before the final binary32 cast. Tiled and negative UVs retain their range. A sample near a texel boundary can move. Very small faces can flatten or reverse after rounding. Reject repeated corner indices and out-of-range indices even in a packed record. Collision uses separate geometry.

Preflight counts, strides, finite ordered bounds, ID and checksum. Reserve the resident destination and graphics geometry before inflation. Widen backwards in place and validate decoded data, including materials and all weights, before installation. `compiled` and `resident` count the decoded record. `packed` counts header, packed body and digest. `stored` replaces that body with its Zstd frame. GPU uploads use the same expanded rows as before.

Run `cargo test --locked --release -p ax-core --lib --test console compact_mesh -- --nocapture --test-threads=1` on both hosts. The [checks](../../tests/support/compact.rs) export [editable pickup variants](../../tests/support/compact_fixture.rs), move only the ROM, check independent source corners, analytic poses, wire landmarks, fixed package hashes and fresh Console draws. Compare the printed hashes across hosts. Ordinary tests also decode into a reused destination and replace the installed ROM before checking live charges.

Measure CPU costs separately. Each barrier and pennant layout (float and compact) gets one warm-up and 256 timed decodes into preallocated storage. Admission averages 32 reads per ROM including acquisition and validation, also covering the ordered controls.

```sh
cargo test --locked --release -p ax-core --lib cartridge::mesh::compact::compact_mesh_decode_cost -- --ignored --exact --nocapture
cargo test --locked --release -p ax-core --test console compact::compact_mesh_admission_cost -- --ignored --exact --nocapture
```

For a Vulkan or DX12 adapter run `cargo test --locked --release -p ax-core --test console compact::compact_mesh_retained_draw -- --ignored --exact --nocapture` to compare retained texture draws against float (fewer than 0.1% of channels differ by more than one code).

### Static glTF source (#221)

In a copy of [pickup](../../examples/pickup), add `mesh_source = "mesh.gltf"` before `[modes]`. Keep `mesh = "pickup"` as the stable ID. This explicitly selects [mesh.gltf](../../examples/pickup/mesh.gltf) and its external `mesh.bin` instead of `mesh.json`. The exporter and headless document catalog share [one import](../../src/cartridge/export/gltf.rs); no discovery, fallback or new ROM fields. Omit `mesh_source` for existing projects. A record edit cannot switch the source.

The original baked path applies to one glTF 2.0 scene, one chain of nodes ending at mesh 0 and one indexed TRIANGLES primitive. [Rigid models](#envelope-9-for-rigid-models) can retain branching hierarchies and multiple primitives. Use positive scale, unit XYZW rotation and translation. Normalize node and joint quaternions, rotation key values and surface directions in binary64 during import. Reject directions or rotations that cannot be normalized. Use the [glTF tangent basis](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#meshes) to project an authored tangent onto its surface before applying scale. Keep the exact ±1 sign. A parallel pair supplies no tangent direction. Source rounding needs no separate angle or length threshold. Leave cubic spline derivatives untouched. Stored values still meet the mesh and animation tolerances above. Bake parent × T × R × S in binary64, checking each world basis at binary32. Keep metres, +Y up and +Z facing. Local POSITION bounds must match the binary32 values; recompute bounds after transforming all positions. Preserve triangle and corner order and apply the shared 3D area check.

For a normal map without `TANGENT`, follow [glTF geometry](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#geometry). Generate MikkTSpace frames for that primitive in local mesh space from positions, normalized normals and the map's UVs before baking TRS. [Negate the generated W](https://archive.threejs.org/docs/examples/en/utils/BufferGeometryUtils.html) for glTF's texture convention. Split differing frames at shared vertices, copying color and joint influences. Reject a corner without a usable frame. Keep supplied frames subject to the checks above. No tangent generation runs in the Player.

Untextured static meshes use dense FLOAT VEC3 POSITION and unsigned byte, short or int SCALAR indices in separate non-overlapping views. Vertex attributes can share a view with an aligned [byteStride](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#data-alignment). Check each accessor against its view. Unused accessors do not change the mesh. Use integer JSON tokens for counts and references. Read regular sidecar files alongside the declared glTF in a stable local project. For `mesh.gltf`, require the literal URI `mesh.bin` and exact `byteLength`; never decode a URI as a path. The [textured static profile](../render-measurements.md#pickup-import-v1-static-gltf-and-glb-318) adds normals, optional UVs and tangents, and one material, using the same transforms and the v12 packer. The importer accepts `KHR_materials_unlit`, `KHR_materials_emissive_strength`, `KHR_materials_specular` and `KHR_materials_transmission` on materials and `KHR_texture_transform` on texture references. Declare each use in `extensionsUsed`. The required list must be a subset. For optional `KHR_materials_ior` only, apply the [fixed 1.5 fallback](0003-rendering-and-shader-contract.md#ax-gltf-material-profile) during import. Reject required IOR. Neither static profile accepts matrices, morphs, skins, animation or inferred collision.

Blender custom properties in glTF or GLB `extras` stay in the source. AX counts their input bytes and checks JSON syntax and duplicate keys. The renderer ignores these annotations. They do not become Game records, resource paths or ROM payloads. Use explicit scene records for data the game needs at runtime.

Alternatively set `mesh_source = "mesh.glb"` (#258). This restricted [GLB 2](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#glb-file-format-specification) input requires an exact file length and just two four-byte-aligned chunks: a UTF-8 JSON object ending in `}` followed only by spaces, then BIN. Omit the URI on the sole buffer. Only `byteLength` bytes are addressable; BIN may end with up to three additional zero bytes for alignment. No external resources, extra chunks or fallback.

Bound memory that is needed together. The host grants space for one GLB including framing and padding, or glTF JSON, its BIN and the current external PNG. Release each encoded PNG after decoding. Process subsequent meshes, atlases and sky faces under the same grant. Count every input in the report. Check file size before buffering and detect changes during reads. The packaged cartridge still has to fit in 16 MiB.

Workshop and the CLI use [available host memory](../../src/cartridge/export/memory.rs) for buffered reads and decode work. Smaller host grants still apply. Leave half of available memory for the system and other applications. Respect tighter Linux address space and cgroup limits. The disposable Workshop importer also enforces an OS process limit and a 60-second watchdog. The standalone compiler keeps its 128 MiB process limit. Viewport assets can coexist during replacement. Admit the candidate separately under the same resident and graphics rules as Console.

Validate sources on open. Record SHA-256 for artwork including sidecars. Reopen declared regular files during listing and edits, charging per file. Reuse validation while their local file versions match. On Windows use the open file’s identity and update sequence number when available. On Linux only reuse a change time older than the current coarse clock tick. Timestamps can repeat across saves. If another writer has the file open or the version is missing, check the contents. Compare artwork and buffered recordings with the observed digests. Revalidate changed recordings and recheck WAV headers when needed. If the replacement would exhaust the running Editor dispatch, return a diagnostic directing the author to Refresh Assets. Leave the document and history intact. Save checks the full artwork and current manifest. Refresh and Export recheck all observed inputs by length and digest before committing. File versions come from the editor's own handles and never authorize publication. Keep the last good output, preview and edits if the job fails or is cancelled.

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

Keep envelope 2 through the script. Append a positive little-endian `u32` stored length, one scene frame and, only if flagged, one envelope 3 mesh through EOF. All counts, indices, tags and UTF-8 byte lengths inside the scene are `u8` to bound borrowed validation tables and individual strings; these are development encoding bounds, not machine limits. In order:

1. Mesh present (0 or 1), positive record count, then length-prefixed IDs in strictly increasing byte order.
2. Field count, then strictly increasing length-prefixed names with type tags 1/2/3 for number/string/record.
3. One row per ID in directory order: kind 1/2 for marker/region, length-prefixed mesh ID (empty for none), world columns, property count. Each property has a strictly increasing zero-based field index, matching type tag and value: finite binary64, length-prefixed text or zero-based record index. Floats are little-endian. Reject unknown references, tags and extra bytes.

The reader checks the stored frame and reserves its declared expanded length against resident storage before allocating the scene. It decodes straight into that buffer and validates transforms and mesh references with fixed, charged scratch. Failure releases the new buffer and keeps the previous installation. At Game load the host copies scalar fields into the Game heap and freezes each table as it finishes writing it. The scene charge covers the scan and table writes once. A game can fit the ROM and still exceed those budgets. [Named reads and pickup rules](../console.md#read-two-placements-of-one-pickup) stay in Game Luau. Run `cargo test --locked --release -p ax-core --test script_export --test console --test game_host records -- --nocapture --test-threads=1` for the moved ROM, changed data, malformed input, recovery and rollback checks.

### Envelope 6: indexed Opus packets (#325)

For an existing compatible recording add `[streams]` and an inline row such as `theme = { source = "title.ogg", usage = "music", loop = [12345, 81234] }`. Use `music`, `dialogue` or `ambience`; omit `loop` for one pass. The half-open range counts audible 48 kHz frames after both trims, not bytes, milliseconds or the informational input rate. No conversion settings. Use 1–255 distinct asset IDs, disjoint from tracker and mesh IDs. Like atlas PNGs, `.ogg` and `.opus` can use [project-relative folders](../console.md#play-and-copy-staged-examples). Each folder and the leaf stem follow the tracker stem and device-name checks. Every directory and file must be local and free of links or reparse points. Catalog and export inspect the contents, not the suffix. Absent streams leave the earlier envelopes unchanged.

Ogg passthrough subset: one contiguous serial, sequential CRC-checked pages from BOS through EOS, complete packets only. Separate zero-granule pages for OpusHead v1 (mono or left/right, mapping 0, zero gain, pre-skip below 960) and unpadded OpusTags (UTF-8 vendor and comments, no embedded loop declarations). Comments and source names do not ship. Each audio packet is one nonempty 20 ms frame (2–1276 bytes including TOC) with matching channel count. Cumulative granules start at zero; only the last packet may be shortened, leaving positive output. Total untrimmed frames fit `u32`. This checks framing, not entropy decoding. No Vorbis, channel conversion of Opus, chained streams or silent fallback. #78 owns playback.

After the envelope 2 script, insert a positive `u32` block length and block before the envelope 5 tracker length (zero if absent), scene length and optional mesh. Container overhead is 32 bytes. Store the directory and packet bodies together in one Zstd frame, followed by SHA-256 of the frame. The block length includes both. All integers below are little-endian.

- `u8` count, then sorted rows: `u8` ID length, ID bytes, `u8` first-use payload index, `u8` usage (1/2/3 in the order above), two `u32` loop endpoints (both zero for none). Aliases retain their own usage and range.
- Each unique payload: `u32` body length, `u8` channels, `u16` pre-skip, `u32` audible frames, `u32` packet count N, N+1 `u32` offsets from zero through the exact packet byte length, then the original compressed packets.
- One open per path, one copy per distinct indexed payload. Allow each buffered source under the current host grant. Release it after its last use. Per-ID `packed` cost includes its directory row and any first-use body and length. Report `stored` once for the shared frame and checksum. Admission charges the expanded directory and bodies to residency, with fixed temporary validation storage for loop ends, digests and SHA work in addition to normal ROM staging. No PCM or upload charge. `Rom::stream` scans at most 255 rows and length prefixes; thereafter packet access reads two offsets and borrows one slice. `seek` returns a reset packet and discard count, including pre-skip once, with 3,840 frames of pre-roll or BOS. At most five packets reach a target. Stop at the audible frame count, including for a loop ending there.

RustAudio `ogg` 0.9.2 supplies page parsing, CRC and packet extraction without an async runtime or a decoder. Only the already locked `byteorder` is needed. Include its [BSD notice](../ogg-LICENSE.txt) with binaries. Run `cargo test --locked --release --test console opus:: -- --nocapture --test-threads=1` for the pinned cross-host cases. With FFmpeg/libopus available, add `--include-ignored` after `--` for the [reference decode](../../tests/support/opus.rs). No FFmpeg dependency in AX.

#### WAV to the same stream record (#327)

Under `[streams]` use `theme = { source = "theme.wav", usage = "music", loop = [12345, 41234] }`. All three usages accept `.wav`, `.ogg`, `.opus`, `.flac` and `.mp3` project-relative paths. Bytes select the reader. Both `[samples]` and `[streams]` accept little-endian RIFF/WAVE, mono or left/right, 8000–48000 Hz. Start with one `fmt ` chunk (16 bytes, 18 with an empty extension, or 40 for [WAVEFORMATEXTENSIBLE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ksmedia/ns-ksmedia-waveformatextensible)). Accept an unspecified channel mask, mono center or stereo front left/right. Require one nonempty whole-frame `data` chunk. Skip other metadata before or after the samples, including embedded loop hints. Validate exact RIFF and chunk extents and even-byte padding. A pad byte never adds a frame.

Use 8-bit unsigned PCM, signed PCM in 16-, 24- or 32-bit words, or IEEE float32. Convert to PCM16 as in the compressed readers before mixing down or resampling. Offset unsigned samples around 128. Keep the high 16 bits of a wider signed sample whose valid bits are left-aligned. Scale finite float samples by 32768, truncate toward zero and saturate to the signed 16-bit range. Nonfinite samples fail export. No dither or automatic normalization.

For all stream conversions `bitrate = 64` is the default total VBR target in kbps (integer 32–128); `mono = true` averages left and right before resampling. Omit it to preserve channels. Neither option is accepted on Opus passthrough, even via an alias.

Integer linear interpolation at 48 kHz yields `ceil(input frames × 48000 / input rate)` frames, holding the last endpoint. This simple upsampler can attenuate high frequencies. Author loops in that output timeline. Encode 960 frames per packet with libopus 1.6.1 restricted low delay, forced channel count, complexity 10, fixed-point without SIMD. Verify the 120-frame lookahead and zero-fill through it to the next packet boundary. Only the audible duration ships alongside pre-skip; no duplicate loop or encoder settings in the ROM.

The catalog validates WAV headers, settings and ranges without reading sample or tag bodies or running the encoder. Chunk headers must fit the host document read allowance. Each stream ID covers the first KiB of header reads, with one Editor work unit per additional KiB. Export uses a buffered reader over the declared PCM region. Workshop hashes the entire source, including metadata, for the final revision check. Distinct encodings of one path reread its PCM through the same open file and must agree on the sample digest. Count each path once in the source report and reuse identical conversion settings. Only one encoder runs at a time. A WAV stream needs two interpolation endpoints, 1,920 `i16` samples and a 1,276-byte packet buffer. Reuse those buffers for the duration of the recording. Charge retained sources, packets, indexes and packed bytes against available host memory. Validate the complete cartridge against the usual size and playback limits.

Distribute the [wav_io](../wav_io-LICENSE.txt) and [opus](../opus-rs-LICENSE.txt) MIT notices and the [opusic-sys/libopus BSD notice](../libopus-LICENSE.txt). Cargo uses the bundled C sources and pregenerated bindings; `cmake` is build-only. The [WAV tests](../../tests/support/wav.rs) use original dual-licensed 440/1320 Hz triangles, an 880 Hz left edit and an unchanged Ogg control. The commands above exercise repeated exports, fixed ROM hashes, moved Console runs and the optional independent FFmpeg check of start, middle, loop boundaries and end (relative RMS under 10% against ideal 48 kHz signals). These are fixture checks, not general cross-platform bit identity, listening or runtime playback evidence.

#### Compressed sources to the same encoder (#329)

For example, `theme = { source = "title.flac", usage = "music", bitrate = 80 }`. The [readers](../../src/cartridge/export/streams/compressed.rs) accept one mono or left/right recording at 44100 or 48000 Hz for MP3 and Vorbis. FLAC accepts the same 8000–48000 Hz range as WAV. Decode to interleaved PCM16 before applying the WAV conversion settings. Author loops on the resulting 48 kHz timeline. No source metadata, decoder or new record type ships in the cartridge.

- Native 8-, 16- or 24-bit FLAC with sample count and matching MD5, optional UTF-8 Vorbis comments (up to 65535 bytes, no pictures) then optional zero padding. Require contiguous frames and exact input consumption.
- MPEG-1 Layer III with an unprotected Xing/Info frame, all four fields, exact byte and frame counts and a recognized gapless tag (1105 frames of delay and 1–1152 trailing frames after decoder compensation). One optional unflagged ID3v2.3/2.4 prefix, no trailer. Reject missing timing rather than encoding the priming silence. Check framing and decoded duration; lossy audio has no general integrity guarantee.
- Ogg Vorbis I uses the same CRC, serial and complete-page checks as Opus. Identification alone, then comments and setup together, then audio. Support stock libvorbis quality 3–5 mono/stereo setups with 256/2048 windows. The decoder caps individual codebooks but not their aggregate; verify SHA-256 of the setup packet alone against those presets before initialization. First audio packet primes overlap. Require cumulative sample granules from zero and trim only the last packet at EOS. Declare loops in the project, not in Vorbis comments.

Catalog and export decode once per path. Release temporary storage after the last recipe that needs it. Include live recording buffers, packet indexes and packed output when admitting the next source. Stream aliases need only a directory row after packing. Keep the original Opus packets if a later effect needs a PCM decode. Charge PCM16 work against the host workspace before decoding each block, including discarded frames. `source_decode_pcm16_bound` counts FLAC block lengths, 1152 frames per MP3 packet and conservatively 1024 per Vorbis audio packet, times channels and two bytes. Reject oversized declared totals early; never reserve from them. Grow only for actual samples and retain one trimmed buffer per path across recipes. This is tool memory, not ROM residency or process RSS. One decoder at a time: FLAC uses at most 65535 frames per channel, a 16 MiB fragment scan plus header/read-ahead and a queue of at most four prior fragments; MP3 uses one 1152-frame block; Vorbis uses one Ogg page at a time and fixed preset tables. Recheck these bounds on pin changes.

Symphonia 0.6.1 (© 2019–2026 The Project Symphonia Developers) supplies the Rust readers and codecs with only `flac`, `mp3`, `vorbis`; retain `ogg` for framing. No new native build or converter. Distribute the [MPL 2.0 license](../symphonia-LICENSE.txt) and source notice: unmodified sources for `symphonia`, `symphonia-core`, `symphonia-common`, `symphonia-metadata`, `symphonia-bundle-flac`, `symphonia-bundle-mp3` and `symphonia-codec-vorbis` are available from `https://crates.io/api/v1/crates/NAME/0.6.1/download` (substitute each name; checksums in Cargo.lock). Include MIT notices for [lazy_static](../lazy_static-LICENSE.txt) and [regex-lite](../regex-lite-LICENSE.txt).

Run `cargo test --locked --release -p ax-core --lib --test console compressed -- --nocapture --test-threads=1`. Add `--include-ignored` after `--` for independent FFmpeg checks. [Original tone inputs](../../tests/fixtures/opus/README.md) exercise repeatability, moved ROMs, edited left channel, unchanged controls and trimmed landmarks. Compare signal and accounting on both hosts; floating-point source decoders do not promise identical packet hashes across platforms.

### Envelope 5: native tracker music (#322)

Add `[trackers]` with entries such as `theme = "audio/intro.xm"` and `encore = "audio/intro.xm"`. Use distinct asset IDs and the same project-relative path rules as recordings. A regular file must have a lowercase `.mod`, `.s3m`, `.xm` or `.it` suffix. The suffix restricts project access and the [structural reader](../../src/cartridge/tracker.rs) identifies the data. The document catalog uses the same checks; a scene edit cannot change the mapping. Omit the table for unchanged older envelopes.

Keep the original module, including embedded samples. AX checks the layout, playable orders and active loop ranges on import and ROM admission. [libxmp-lite](0005-audio-architecture.md#playback-and-rollback) owns sequencing, envelopes, effects and playback.

| Source | Supported self-contained forms |
| --- | --- |
| MOD | `M.K.`, numeric `xCHN` and `xxCH` tags for 1–32 channels, 8-bit PCM. |
| S3M | Signed or unsigned 8/16-bit mono or stereo PCM, optional channel panning. Pattern lengths include the length word. The player accepts up to 255 patterns and 255 declared orders including any end marker. Order values 254 and 255 remain reserved. |
| XM 1.04 | Short or padded order tables, 1–64 channels, up to 255 instruments with 0–32 samples each, volume and pan envelopes, 8/16-bit mono or stereo delta samples. Lengths and loop offsets count bytes across both channels. After the complete sample data AX preserves an optional opaque suffix starting with `XTPM`. The core player ignores the entire suffix. |
| IT 2.x through 2.15 | Sample or instrument mode, envelopes, sustain loops, 8/16-bit mono or stereo PCM and native compressed samples. Edit history, highlights and song messages are allowed. |

Sample headers, patterns and sample data in S3M and IT may be stored out of order. Sections must be complete, disjoint and separated only by zero padding. A zero pattern pointer denotes an empty pattern. Use a single order list without gaps or skip markers. Trailing unused pattern numbers are outside the playable range and cannot be used for seeking. External samples, MIDI instruments, ADPCM and arbitrary tracker extensions are outside this subset. An extension or file suffix alone does not establish compatibility.

The pinned IT loader can replace a failed decode with silence. Validate compressed blocks with its own decoder during admission. Limit decoded samples to the resident allowance and discard each block before reading the next. The ROM reader releases each Zstd context before checking the song. Its 128 KiB reservation covers either decoder, including the IT section table, channel history and 96 KiB block workspace. Source checks use the same bounded stack space on the authoring host. The mixer independently accounts for each prepared player.

Keep envelope 2 through the script stream. Append a positive little-endian `u32` tracker block length, that block, then the envelope 4 scene length (zero if absent), scene and optional mesh. The block contains:

1. `u8` ID count (1–255), then strictly increasing IDs, each a `u8` byte length, ASCII bytes and `u8` payload index. Assign consecutive indices from zero at first use; identical native bytes share an index.
2. In index order, positive little-endian `u32` native and stored lengths, then exactly the stored bytes of one Zstd frame per unique module. Finish with SHA-256 of the directory and framed streams, not authentication.

Preflight the directory, checksum, slices and aggregate lengths before expansion. Retain the directory, both length words, one validated format byte and native bytes per unique module. Inspection and playback share this header. Charge the shared decoder, hash and fixed channel scratch alongside staging; never allocate a PCM bank. Read at most the resident allowance plus one byte per input (and respect smaller host grants). Report original bytes once per filename, compiled and stream bytes once per unique payload. Category `stored` includes directory, lengths and digest; `metadata` is that overhead, not an extra charge. The two outer lengths bring container bytes to 28.

Run `cargo test --locked --release -p ax-core --test console trackers:: -- --nocapture --test-threads=1`. The [original dual-licensed fixtures](../../tests/support/trackers.rs) each encode a note and a looping square wave. Compare pinned source and ROM hashes, moved-ROM bytes and the fresh Console's tick-1 score against the script-only control. Timings average 32 in-memory admissions including byte comparison and unload. The same test suite compares [four original scores](../../tests/fixtures/trackers/README.md) with independently rendered libxmp-lite output. Device listening remains a separate check.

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

### Envelope 8 for HUD atlases

After the scene field and before the mesh count, store a positive little-endian `u32` byte length and one Zstd frame containing the atlas directory and RGBA pixels. Validate the expanded dimensions and reserve the texture bytes for upload. Later envelopes write length zero when there are no atlases.

### Envelope 9 for rigid models

The [approved whole-model API](0020-skeletal-playback.md) keeps local transforms and shared geometry. Earlier `AXZ1` envelopes remain readable. The exporter selects 9 only with at least one model. Reuse envelope 8 through the ordered mesh records, including zero lengths for absent sections. Count physical primitives. Adjacent equal IDs must be covered exactly by one model. Each primitive uses the standard mesh record, material and checksum.

For a shared rig, store the named skin payload once after the material directory and any placement table. The directory's clip count (0–256) replaces the inline count byte. Single-primitive animated skins without a named material retain their inline records.

* A zero node count draws each physical primitive once with vertex weights. Target 11 uses stride 44 for weights and positions or 96 with surface attributes. The latter carries a target 10 material with local or referenced layers. Validate all influences against the shared palette. Remap authored joint indices through the glTF joint list.
* Node count `0xffffffff` marks a rig with linked placements. Store a byte-length-prefixed sequence of little-endian `u32` pairs in mesh order, then source node order for that mesh, then primitive order. The first word indexes a physical primitive within the model, starting at zero. First appearances cover the directory in order. A mesh used both rigidly and with weights has a separate layout for each role. Share geometry within each role and reuse mapped images.
* A zero second word selects vertex weights. A positive word selects a one-based pose row with an identity inverse bind for a rigid primitive in the ordinary static layout. Include attachment transforms in the parent-first pose. If the node is also a joint with a nonidentity inverse bind, give its geometry an unnamed identity child. Several pose roots share an unnamed identity parent. Charge draw work for every placement, including repeats.

Append a little-endian `u32` expanded directory length, one Zstd frame and SHA-256 over that length and frame. Use little-endian `u32` counts and indices, length-prefixed UTF-8 names and binary32 TRS and time. The stream contains length-prefixed model bodies in strictly increasing physical order. Lengths exclude their own word.

1. First primitive index (zero-based), primitive count, node count and clip count. Each primitive then has a material reference. Zero owns its data. A positive one-based index within this model borrows the images of an earlier, directly stored primitive. Without a local material the borrower inherits the owner's factors. A local material must use the same physical layers. Whether emission also samples the base layer can differ. Charge and upload the layers once. Match the source images and all operations baked into their pixels, including alpha handling. Texture records, roughness, metallic, emissive factors, face visibility and other per-draw settings can differ.
   - Bit 31 of the primitive count marks a [material directory](../luau-reference.md#switch-a-display-or-tint-a-uniform) immediately after the image references. The remaining bits give the count. Every primitive already needs four resident bytes for its reference, so earlier records always have this bit clear.
   - Store the number of materials (1 through the primitive count), their cumulative UTF-8 end offsets in glTF order, the zero-based material indices sorted by (name bytes, index), the concatenated names and a one-based material slot per primitive. Slot zero means no assigned material. Require valid string boundaries, strict search order and in-range indices and slots. A duplicate or blank label still has a numeric slot. Keep the search index and assignment table with the decoded asset. Building a table per primitive in Game exhausted module work for a 216-model library in [#668](https://github.com/nethercore-systems/nethercore-ax/issues/668).
2. For each clip, name and duration (last key across channels). For each node in parent-first order, name, one-based parent or zero for a root, zero-based first primitive within the model and count, local XYZ translation, unit XYZW rotation, positive XYZ scale and a byte-length-prefixed track block. Empty nodes have range (0,0). Shared ranges must match exactly. Distinct ranges partition the model.
3. Each track starts with its zero-based clip index followed by the [existing channel record](#development-mesh-with-one-clip-20). Group tracks by clip. Require unique named nodes for animation, one channel per target property in a clip and at least one channel per clip. Sample using the existing skin interpolation rules.
4. For a unique nonblank track name, hash byte 1 and the SHA-256 of the name, then the SHA-256 of each target node name and its property byte, in node name and property name order. This survives Blender rewriting low bits on a geometry-only re-export. For repeated or blank labels, start with byte 0 and use the same targets with full channel records in place of property bytes. Format the final SHA-256 as for named skins. Resolve only within the selected model.

Reserve expanded bytes before inflation. At load, reserve and prepare 64 resident bytes per rigid node for the local affine, parent, primitive range and source offset. Compose each parent in order at draw so transformed sockets and primitives retain the same rounding. The immutable directory and prepared rows stay charged until the last holder (ROM or Game) releases them. Validate hierarchy, transforms, material references and channel ranges before installation. Static placements and real-time motion use the same primitive order. Inspect the [Winch example](../luau-reference.md#draw-an-intact-blender-model) before changing the format.

### Envelope 10 for resident samples

A nonempty `[samples]` table adds a positive `u32` block length and the sample block immediately after the compressed entry. Use the envelope 8 stream, tracker, scene, atlas and mesh fields after the block. If present, the remaining bytes must be a complete envelope 9 model directory. Repeated mesh IDs still require a model. Without samples or skies the exporter writes exactly the earlier envelopes.

The block starts with version byte 1 and a positive `u32` ID count. In ID order each row contains the ID length (`u8`), ID, zero-based owner row (`u32`) and two `u32` loop endpoints. Zeroes mean no loop. An owner names itself and appends a `u32` stored length and one Zstd frame containing a complete, static [QOA 1.0 file](https://qoaformat.org/qoa-specification.pdf) in the format’s big-endian byte order. An alias names an earlier owner and keeps its own loop. End the block with the SHA-256 of its preceding bytes. The outer length counts this checksum.

Validate all names, aliases, loops, QOA frame lengths, channels, rates, exact slice extents and final padding before reserving and decoding interleaved PCM16. Charge the resident directory separately. One owner stores one PCM buffer range. `Rom::sample(id)` borrows it. Stream one owner at a time into a QOA frame buffer. Reserve the 2 MiB window, block buffers and decoder context as temporary memory. No compressed sample copy remains resident.

Use the [same source readers](#wav-to-the-same-stream-record-327), paths and host memory safeguards for both tables. The output channels and frame count determine the packed QOA size. Check PCM residency independently and apply the download ceiling only after compression. Share matching settings on a path and store identical results once. Preserve rate and channels by default. For an explicit rate change, Rubato 5.1.1 uses 1,024 input frames per block, a 128-tap Blackman² sinc with 32 phases and linear interpolation. Align the first frame to the common rate grid, account for the first output step and emit exactly `ceil(input frames × target / source)`. Author loops in these output frames. QOA encoding uses one block of up to 5,120 frames. Distribute the [resampler notices](../rubato-LICENSE.txt) alongside the recording codec notices.

Run `cargo test --locked --release --test console opus::wav:: -- --include-ignored --test-threads=1` with FFmpeg supporting QOA and Opus. The reference check compares both channels of actual exported QOA against FFmpeg and measures the error against the original signal. This checks the codec and sample bank independently of playback.

### Envelope 11 for baked skies

A nonempty [sky declaration](../luau-reference.md#light-a-scene-with-a-sky) adds a positive little-endian `u32` block length and the block immediately after the compressed script. Continue with the envelope 10 sample length (zero when absent) and remaining fields. Projects without skies keep the earlier framing.

Each block has a positive `u32` directory byte length, the directory, one Zstd frame and SHA-256 over the preceding block bytes. In ascending asset ID order store one byte of ID length, the ID and a little-endian `u16` face side per sky. All names share the mesh and audio namespace. From each power-of-two side derive the [complete mip chain](../render-measurements.md#sky-lighting-44). Store tight RGBA8 sRGB rows by sky, then level from largest to 4 × 4, then face in +X, −X, +Y, −Y, +Z, −Z order. Alpha is unused.

Read each sky face path once. Charge source bytes to the first sky using that path and list the six paths in face order for every ID. Report the compiled mip bytes per sky and the stored block as shared because the cubes compress together.

Check the digest, directory, aggregate resident and planned graphics bytes before inflation. Require exactly the derived output length with no trailing stream data. The directory stays resident for restarts. Release pixel storage after a successful upload and drain. Distribute the [assetc-ibl notice](../assetc-ibl-LICENSE.txt) with the exporter.

## Export a script project

From the repository root, with the [pinned build prerequisites](../../CONTRIBUTING.md#fresh-checkout):

```sh
cargo run --locked --release --bin ax-devkit -- export examples/duel target/duel.axrom
cargo test --locked --release -p ax-core --test script_export -- --nocapture --test-threads=1
```

Pass the project directory and a caller-selected `.axrom` file in an existing directory. For solo play `ax.toml` needs only `entry = "main.luau"`. Omitting `[modes]` supplies contract 1, `solo = [[1]]` and, if omitted, `actions = []`. Declare actions for interactive play. An explicit empty modes table or unsupported contract is invalid.

For custom layouts set `contract = 1`, `entry = "main.luau"`, `actions` and optionally `duration_seconds = 90` **before** `[modes]`. The declaration `arena = [[2], [3], [3, 2, 1]]` permits two or three unteamed players or teams of one and two. Explicit modes retain the distinction between an absent action schema (inspection only) and an empty list. Duration is advisory. Omission differs from zero. Mode, layout and team-size order do not affect output. Duplicate layouts after sorting are errors.

| Input | Packed development encoding | Reader and decoded limits | Loss |
| --- | --- | --- | --- |
| `ax.toml` Game declarations | Schema 1, uncompressed canonical bitcode records above | `CartridgeSlot::read_rom`, `Rom::visit_modes`; 14–303625 bytes, 1–256 modes, 1–64 layouts each, 1–16 players | Exact declarations |
| `actions` before `[modes]` | Envelopes 2–11, manifest schema 2: schema 1 records followed by one bitcode `u8` count and that many separate `(&str, u8)` records in declared order | `Rom::actions`; count 0–70, unique nonblank names of 1–64 UTF-8 bytes, one byte for each name length and kind. Tags 0/1/2/3 = button/scalar/vector/delta, at most 64/2/2/2. No trailing bytes. | Exact order, names and kinds |
| Optional `default_params` table | Add 4 to the schema number when nonempty. After any actions, store a `u8` count and that many records sorted by key. Each key is a bitcode `&str` followed by a little-endian `i32`. | 1–32 distinct parameter IDs in strictly increasing order. A supplied session overrides matching keys. Enforce the 32-key maximum after merging. | Exact keys and values |
| Optional `title` before any table | Envelopes 2–11 append the title directly after the counted declarations. A title adds 2 to the schema number. The title follows the optional default parameters. | `Rom::title` reads the remaining manifest bytes as one nonblank UTF-8 line without control characters or line separators. The original record limits still apply. | Exact display text |
| `main.luau` | UTF-8 source verbatim without imports, otherwise [linked source](0014-offline-modules.md); envelopes 2–11 store this entry in its own Zstd frame | Same reader, `Rom::source`; positive S, subject to aggregate resident reservation | Byte exact entry |
| `[skies]` [cube faces](#envelope-11-for-baked-skies) | Envelope 11, filtered sRGB mips | `Artwork::skies()` before upload, `sky_names()` after | Sharp RGB preserved, filtered levels quantized |
| `[samples]` [short effects](#envelope-10-for-resident-samples) | Envelopes 10–11, QOA | `Rom::sample(id)` borrows PCM16, shared across aliases | Lossy |
| `[streams]` [Ogg Opus, PCM WAV, FLAC, MP3 or Ogg Vorbis](#envelope-6-indexed-opus-packets-325) | Envelope 6, indexed packets | `Rom::stream(id)`; encoded bytes and index in aggregate resident pool | Opus packet exact; other inputs lossy |
| `[trackers]` MOD, S3M, XM, IT [subset](#envelope-5-native-tracker-music-322) | Envelopes 5–11, unchanged manifest and optional scene/mesh encodings, independent Zstd frames | `Rom::tracker(id)`; directory and unique native payloads in aggregate resident pool | Byte exact |
| `mesh.json`, `mesh.gltf` with sidecars or `mesh.glb` | [Mesh v12](#compressed-presentation-meshes-42) | `CartridgeSlot::read_rom`, `Rom::mesh` and `Skin::sample` | Fixed vertex formats, exact corner order by default, original animation keys |
| [Static material](../render-measurements.md#pickup-import-v1-static-gltf-and-glb-318), including external or embedded PNGs | v12 target 4 or 10 | `Rom::mesh`, normal or surface rows and up to eight native-size RGBA8 layers | Packed surfaces and independent linear RGB emission |
| [Two named clips](../render-measurements.md#two-named-clips-from-gltf-or-glb-278), no material | v12 target 6 | `Rom::mesh`, one skeleton and both clips | Packed skin, original keys |
| [Two named clips with material](../render-measurements.md#pickup-skin-v1-textured-animation-320) | v12 target 7 or 10 | `Rom::mesh`, `96V + 4I + 4 × Σ(wᵢhᵢ) + U` planned graphics bytes summed over image layers (three for target 7, zero to eight for target 10), separate draw palettes | Packed surfaces with skin and original keys |

For rigid and skinned parts, `U` is 288 bytes for a stored nonidentity UV placement, specular record or map factors, otherwise zero. All three share one uniform. The planner reserves per stored record. Identical installed bindings share a buffer. Console reports their combined upload once under `material_bytes`.

The [DevKit CLI](../../apps/devkit/main.rs) uses [shared operations](../../apps/devkit/devkit.rs) over `cartridge::export::build`, `Build::report` and `Build::publish`. Use regular files, not symlinks, in a stable local project. Only the literal root entry, fixed Game imports and declared project assets are addressable; unknown fields, tools, alternate paths and bytecode are refused. No directory discovery or generation. Use the [Game syntax subset](../../src/game/source.rs) without runtime imports or dynamic code. The locked Luau 748 compiler (`mlua` 0.12.3, optimization 0, debug 1, type info and coverage 0) checks the entry without executing it. Errors identify the file and line. No compiler output, project paths or report ship. Callback resolution and gameplay are Console work (#212); release optimization is separate (#208).

For the [Console](../console.md), declare e.g. `actions = [["move", "button"]]` or `actions = []` for no actions. Omitting actions exports an inspection-only ROM with schema 1, 3, 5 or 7. The actions, default parameters and title count toward the package and resident budgets. A title affects the whole-file digest. It does not select a mode or identify a save. See [fresh Console and malformed input checks](../../tests/console.rs).

Count the original `ax.toml` once under metadata even when it also supplies the scene. Code `compiled` measures discarded validation bytecode. Total `packed` counts the complete container with each frame replaced by its uncompressed payload, preserving all framing widths and counting shared payloads once. Sum category `stored` and `container` for the exact download size. `resident` measures decoded storage. `planned_gpu` and total `upload` estimate destination buffers. On oversize, inspect `over` and the suggested remedy. Publication fails before opening the destination. A successful build syncs and length-checks a new sibling `.axrom.partial` before renaming it over the output. A stale stage blocks publication. Check that no writer owns it before removing it.

Run `cargo test --locked --release -p ax-core --test script_export --test console mesh -- --test-threads=1`. The [export/reader checks](../../tests/script_export.rs) compare reordered builds, independently specified geometry, malformed bytes with recomputed checksums, pool pressure and recovery. Compare the `compact-static-v12` hashes and report across hosts; elapsed CLI export and in-memory admission times are observations, not thresholds. The [fresh Console check](../../tests/console.rs) moves the ROM and deletes the project. Raising the tip from 0.25 to 0.5 m changes geometry and bounds without changing the ID, rules or winner. Rendering belongs to #215.

The [locked tests](../../tests/script_export.rs) check independent complete bytes for both declaration orders, reopen the CLI's duel with the production reader, compare source and declarations, then change the starting positions and verify the new source. They also exercise exact finished-file boundaries, truncated and corrupt streams, failed replacement and retry.

## Default export path

Authors supply normal source assets, not hand-packed console files. The compiler converts them, deduplicates equivalent compiled payloads while preserving logical IDs, packages them in stable order and losslessly compresses the package. Reuse proven ZX tools and packing routines where they fit; do not import its ROM ABI or limits. Choose codecs and error tolerances from measured AX fixtures. Optimize distribution size, decode time/peak memory, GPU residency and rendering cost separately: ROM storage need not match GPU layout.

- **Meshes:** quantize positions and UVs (e.g. scale/bias UNORM16, with a suitable representation for tiled or negative UVs); octahedrally encode normals and tangents, retaining handedness. Compact colors, joint indices and normalized weights. Deduplicate full vertex tuples without losing seams or skinning, then optimize index order for the vertex cache and vertex order for fetch locality where draw order permits. Do not quantize authoritative collision as a side effect. Cook explicitly authored collision shapes and optional static indices separately; the [collision contract](0007-deterministic-collision.md) defines validation, stable IDs and resource accounting.
- **Textures:** select formats by use, alpha, color space and supported adapters. Generate suitable mip chains and use GPU-native blocks where appropriate; provide a portable fallback. Respect sRGB base and emissive color, linear ORM, cutout coverage, normals and pixel-art sampling.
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
