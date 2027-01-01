# Rendering measurements

Console preserves draw order for overlapping objects, including a mesh that crosses the eye plane. It uses conservative screen bounds to batch separated rigid instances. Transparent depth follows the posed joint bounds. These ordering tests do not choose a display resolution.

For a material change in a game, start with [the exported pickup material check](#check-the-console). It compares Console output with expected HDR and display colors. For editing, [change one material in Workshop](../README.md#change-a-material-in-workshop-on-windows).

The matrix below separates the internal [sphere calibration fixture](../fixtures/material-inspector) from planned Light Room (#53), arena (#33) and Budget Bay (#59) comparisons. Only Console and DevKit ship. Freeze the input and expected result before measuring. Give a changed camera, asset, shader, sample count or reference a new scenario version.

| Scenario | Fixed input and matched control | Expected result |
| --- | --- | --- |
| `sphere-v1` (implemented subset) | Inspector's baked unit sphere at the origin, 128×128 linear RGBA16F, 1 sample, no UI. Eye (0,0,4), 38° vertical FOV, light toward (−0.4,0.6,0.7). White metal; change only roughness 0 → 0.05. Then draw unlit with linear RGB (0.25,0.5,1) and turn the light around. | All HDR channels finite. Repeated identical draws match byte-for-byte on one device; roughness change affects at least one RGB channel. Center texel of the unlit sphere equals the supplied color and alpha 1 exactly (binary16-representable); reversing the light changes no unlit texel. Not a cross-driver golden or a test of the whole BRDF. |
| Light Room / PBR and textures | Two sphere instances, fixed camera, one override; marked cubemap, low-poly textured mesh with sRGB and linear swatches. | Reference instance unchanged. Match independent numerical BRDF samples in linear HDR, marked cube face and expected swatch decoding; verify rough reflection broadens and unlit ignores lighting. |
| Light Room / sparse and dense lights | Same fixed geometry and light list; run unculled forward control against clustered forward, including a transparent triangle spanning clusters. | No missing or duplicate light contribution at any sampled pixel; image agrees with unculled control before comparing cost. |
| Light Room / transparency and shadows | Overlap two known colors at ordered depths, then swap order. Mark a cutout and a displaced caster; vary only shadows. | Sample interiors against ordered alpha composition; test shadow mask against projected coverage. Swapping blend order or omitting deformation in the shadow pass must fail. |
| Arena / water and programmable materials | Fixed tick, camera, view and seed; compare known analytic vertex displacement and a constant Surface hook to its standard equivalent. | Markers move to the projected positions; standard-equivalent hook preserves color. Rewinding to the same tick restores the same pose without changing confirmed gameplay. |
| Arena / sprites and cart-driven particles | Scripted tick and spawn count, a clipped quad crossing a marked viewport, one untouched HUD swatch. | Coverage stays inside clip; known interior colors match the blend oracle. Replay restores count and positions, no double spawn; HUD unaffected by scene exposure. |
| Budget Bay / shader limits | Same scene and host-declared test allowance; use valid at-limit and one-over variants, then load the known good variant again. | At-limit admitted, one-over rejected for the named limit, last good scene remains usable; record memory before load, peak and after teardown. No guest-defined ceiling. |

Only `sphere-v1` has results in this matrix. The other rows are proposed tests. See the individual Console checks below for implemented features. Pin the resolution, mask, numeric tolerance and a negative control that can fail before collecting a new capture. Record the human visual verdict separately.

### Canvas workload protocol v1

Use the [fixed Bitmap check](canvas-shaders.md#renderer-regression), the exported Frames project and the Pickup atlas. Keep the tick at 59 (half a second), one sample, BGRA8 sRGB and a Vulkan CPU adapter. Pin this protocol before collecting the numbers. The workload fixes the inputs for host measurements. Use the [palette walkthrough](canvas-shaders.md) to run an attached effect with a matching kit.

| Case | Control and change | Expected result |
| --- | --- | --- |
| Admission | Compare identity with bounded helpers and loops, fixed value and texture declarations, and independent vertex or fragment hooks. Exercise each candidate allowance at its boundary and one unit over. | DevKit and an independent ROM load agree. The first excess names the affected limit before compilation. A failed replacement leaves the good ROM usable. |
| Installation | Prepare A, B, A. Alternate the same two effects for 100 frames. Then fill the available pipeline slots, request one more, and repeat with failed integer targets. | Stable keys compile once. No waiting jobs accumulate. A refused attempt leaves the previous valid pipeline usable. Unload, reload and check the first miss. |
| Overlap | Draw one fog layer, then two identical spark layers. Hold the left, top and bottom clips at 16, 10 and 170. Move the right edge from 290 to 291 and then 304. | With an experimental allowance of four logical canvases, each group fits alone. At 290 both fit. At 291 and 304 the next custom group must stop before submission. Keep the original ordinary sprites available. Compare the confirmed play with the same inputs. |
| Draw pressure | Place 64 columns by 64 rows of 5x2 tiles at (5i, 2j) in 320x180. Give all tiles a full clip, then alternate its bottom edge between 180 and 179. | The same 40,960 pixels draw with one then 4,096 batches. A further quad must fail before append. |
| Stage pressure | Compare a 160x90 identity draw to 44 arithmetic iterations (512 units). Then use 1,024 bytes of declarations and all 15 texture slots with seven vertex and eight fragment reads. | The heavy arithmetic fits. At 160x90 two possible triangles use the whole sample allowance before adding 42 vertex reads. At 159x90 both stages fit. |
| Native size | Repeat the same logical scene at 320x180, 1280x720, 1920x1080 and 3840x2160. | Resizing must preserve the decisions and content. Report the actual target pixels and timing separately. |

Use a 320x180 logical canvas. Fog has ten columns and six rows of 48x48 sprites at `(32i - 8, 30j - 12)`. Sparks have sixteen columns and nine rows of 24x24 sprites at `(20i - 2, 20j - 4)`. Indices start at zero. Include overlap in the sum. The 348 sprites cover 229,720, 230,604 and 241,632 logical pixels respectively. At the widest clip, fog contributes 108,000 and each spark layer 66,816. For identity geometry at 4K the corresponding multiplier is 144. Check a fully clipped draw and an untouched neighbor as well.

Use release builds. Separate first preparation, warm reuse and changes of key. Exclude five warmups from each set of 100 timed submissions. Keep raw samples and report nearest-rank p50, p95 and p99. CPU submission ends at queue return. Device timestamps bracket the Bitmap pass. Drain outside both intervals. Record host ledger usage before load, peak, live and after teardown, and identify any unobserved allocations. A missing timestamp is **NOT RUN**. These measurements do not qualify hardware or live pacing.

#### Reproduce the Canvas checks

Use the Linux CPU Vulkan setup in [Renderer regression](canvas-shaders.md#renderer-regression). Run from the checkout and retain stdout with the revision. The three ignored checks require the software adapter. No live window is needed.

```sh
git rev-parse HEAD
cargo test --locked --release -p ax-core --lib --test game_host shader
cargo test --locked --release -p ax-graphics --lib canvas::
cargo test --locked --release -p ax-core --bin ax-console presentation::shaders:: -- --ignored --nocapture --test-threads=1
```

Require three passing renderer tests. `software_vulkan` compares 14 draws, including unchanged clipped text, changed values and a different atlas on the same pipeline. It checks that a cached key still needs validation workspace. `canvas_work_v1` prints the ROM hash, installation times, clipped pixel counts, refusals, pool usage and raw `[CPU, device]` pairs in nanoseconds. Each timed case reuses the recorded, uploaded input. CPU time includes encoder creation, target clear, Bitmap passes, optional timestamp resolution and queue submission. Device timestamps surround only the Bitmap passes. Report nulls as **NOT RUN**. Sort each series independently and read samples 50, 95 and 99, counting from one.

#### What the host meters

These are **revisable qualification settings** for the [Canvas hooks](canvas-shaders.md#workload-checks). Neither the ROM nor the Game chooses them. Revisit them with a representative texture library and the named hardware profiles.

* **Build and load.** Count the validated Naga functions in dependency order. Each non-emit statement costs one unit. Expressions in an emit range, inputs available at function entry and locals cost at least one unit each, rounded up per 16 bytes of result or storage. Include the called helper at each call, sum both branch bodies and all switch arms, multiply nested loops using the proven unsigned upper bounds and include the final guard. Unknown bounds fail. Arithmetic saturates. Each additional texture load also counts once against the sample allowance. The two stages have separate budgets. A future per-light hook must multiply both quantities by the full supported light count. The arithmetic control charges 512 operations and 128 samples for 128 calls at four units and one read each. Canvas has no per-light stage.
* **Installation.** Permit eight simultaneous pipeline keys per installed cache, one synchronous compile, no queue and 16 attempts including failures. This leaves room for one complete device rebuild without repeated eviction. Each preparation matches the Canvas record against the current load, rebuilds the source and material and reserves the same workspace, even for a pipeline hit. Without an exact match it repeats admission. A failed candidate leaves the working keys installed. Console prepares the installed artwork once in asset ID order. Each admitted material retains its pipeline and packed defaults. Unload drops them. One Bitmap upload supplies every atlas view. Frame size, tick, parameter values and texture selections never select a pipeline.
* **One frame across views.** Charge only groups with an active hook. Count each submitted quad, including clipped ones, up to 4,096. The existing 40,000-unit Game meter applies separately per view. For example, 8,192 ordinary characters in a Frames draw spent 32,768 text units per view. Ordinary sprites and text never spend shader units.
* **Coverage.** One logical canvas costs 921,600 units (1280 × 720). For each quad clip in logical coordinates and round its fraction of the area up to whole units. For view-local pixels before a canvas declaration, intersect with the clip and positive axes. Divide each span by the larger of the view extent and that span’s far edge. This includes some offscreen work so a larger window revealing an existing sprite cannot increase the charge. Scaling the entire scene and view together preserves the fraction. Count overlaps, and count both triangles if a vertex hook could fold them. Charge each vertex hook six times per quad. Scale fragment operations and samples by the coverage units. Allow four canvases of coverage. For work and samples, allow the equivalent of 128 operations and four additional reads per reference pixel across the whole frame.
* **Refusal.** Check the combined totals before appending geometry or material data. Return the first crossed quantity, requested amount and allowance. Console draws that group normally, preserving order, clip, target size and gameplay. Later groups can still use the remaining allowance. A shader estimate never rejects the game or changes its resolution.

#### Surface and direct light

Use the [Winch finish](surface-shaders.md) in an exported cartridge and compare with the original placement, `return v;` in `surface` and `return v.standard;` in `light`. Keep lighting, tick, camera and sample count fixed. The identity checks on Windows x64 Vulkan (GeForce RTX 3080) matched the ordinary display bytes at 640×320. Changing only roughness from 0.6 to 0.3 on a front-lit swatch raised the red HDR highlight from 0.290 to 0.842.

These are revisable host settings. They give mesh hooks their own allowance and leave Canvas and Screen capacity intact.

* **Admission.** Apply the Naga stage costs above to each hook, including helpers. The mesh supplies 13 fixed interpolants and keeps 11 texture slots available for maps, lighting and glass. Up to five declared auxiliary textures fit on the same device profile.
* **Installation.** Up to eight distinct Surface modules and 16 attempts, reported under `graphics.surface_shaders`. A separate table remembers 16 successful or failed mesh pipeline keys at first use. The keys include the actual shader, layout, pass, transmission, blend and sample count where applicable. Changing a uniform or an atlas selection reuses the same key. Failed keys cannot evict working ones. Unload releases the table.
* **Frame.** Sum across cameras. Count up to 4,096 hooked instance submissions, including separate caster projections. Estimate color coverage from projected mesh bounds, rounded up to 1/1024 of a view, with 1280×720 reference pixels divided among all views. Count each affected shadow projection at a reference 1024². Opaque depth and light-only depth use the ordinary caster. Allow 16 reference screens of coverage, 2,048 operations and 24 texture samples per reference pixel in aggregate. This estimate includes bounds and raster padding. It is not a hardware invocation count.
* **Direct lights.** Multiply the per-light cost by the covered lit color area and the actual number of directional and local lights in the view. This charges even a cluster that could contain all those lights. Depth, unlit surfaces, ambient and sky add no per-light work. Check `light_pixels` in `graphics.last_frame.surface`. One full-view read under 24 point lights reached exactly 22,118,400 samples. A 25th requested 23,040,000. Only that batch reverted to its standard finish. A following small batch used 157,500 samples.
* **Refusal.** Admit a batch's visible and casting passes together. Keep the original order, material and resolution on refusal. Inspect `first_refusal` for the shader and reason. A declined batch consumes no frame allowance. A later frame can recover from pressure without changing the installation.

On Windows with an offscreen Vulkan or DX12 adapter, run this check.

```sh
cargo test --locked --release -p ax-core --bin ax-console presentation::bloom::surface_finishes_survive_pressure_and_sample_changes -- --ignored --exact --nocapture
```

The check uses the launcher's 4× request and the supported count. It leaves only ordinary graphics capacity free, compares the fallback picture, releases pressure, then draws five different transmitting finishes and their caster passes. On a multisampling adapter it next exercises the live single-sample fallback. Expect five distinct HDR red levels, stable variant counts on repeats and all four charged pools back at zero after unload.

One release observation on GeForce RTX 3080 Vulkan used ten mesh variants at 4× and fifteen after the 1× transition. CPU mesh encoding took 401 ms on the first frame that compiled all five glass and caster pairs together, then 0.15 ms. The first 1× frame took 8.03 ms and the next 0.14 ms. These include first use on a 160×96 control, with no frame-time guarantee. Switching finishes one at a time can still expose a first-use pause. A separate seven-piece opaque finish and its reflection used one variant, with 819,000 estimated color pixels and 2,457,000 light evaluations for one directional and two local lights.

#### Attached Game check

`attached_game` exports a two-seat Game, records both views and renders through the Console presentation path. At 640x180, then 1280x360, then 640x180 again, expect five preparations, two atlas uploads, 22 visible quads and 14 batches in a single Bitmap pass. The first view checks palette changes, a vertex flip, a procedural disk, colored glyphs, an empty clip, translucent overlap and two texture selections. The second view's fourth full-screen effect exceeds the combined coverage allowance. Require ordinary white in its place and the next green effect and yellow neighbor intact. The first and last captures must match and all four pools must return to zero.

A release run on Linux x86-64 with Mesa 21.2.6 llvmpipe (LLVM 12.0.0, Vulkan) reported 34.70, 1.86 and 1.27 ms of HUD device time respectively. These are individual checks, including first use, separate from the 100-sample workload. Both sizes refused the same 3,752,512-unit request against 3,686,400 allowed. The accepted native pixel counts were 176,820 and 707,280.

#### Canvas v1 measurements

The table records the original qualification run before attaching Game materials. The current workload keeps the same sprites and clips and submits both layers in one pass with one atlas upload.

Linux x86-64, Vulkan, Mesa 21.2.6 llvmpipe (LLVM 12.0.0, 256 bits). Release build of the [original workload](https://github.com/nethercore-systems/nethercore-ax/blob/c837bea57814229f5bebe8103d062b78277b76e8/apps/console/presentation/shaders/workload.rs) at Git blob `b5a0bddc4a77`, exported ROM SHA-256 `8384e51fe3bbe12246d064f4a01328b8ce9c8ff66699776a134d3ff5c326bd14`. Each cell gives p50 / p95 / p99 in milliseconds. **Device** means real Vulkan timestamps on this software adapter. Both columns use the same CPU.

| Workload | CPU submission | Device |
| --- | --- | --- |
| Ordinary layers, 320×180 | 0.071 / 0.131 / 0.141 | 2.357 / 2.703 / 2.874 |
| Custom layers, 320×180 | 0.085 / 0.132 / 0.146 | 3.082 / 3.491 / 3.566 |
| Custom layers, 1280×720 | 0.102 / 0.146 / 0.194 | 13.343 / 17.983 / 19.167 |
| Custom layers, 1920×1080 | 0.102 / 0.158 / 0.163 | 26.386 / 30.843 / 33.578 |
| Custom layers, 3840×2160 | 0.124 / 0.174 / 0.197 | 100.739 / 136.856 / 149.151 |
| 4,096 tiles, one batch | 0.124 / 0.188 / 0.235 | 3.917 / 5.374 / 6.034 |
| Same tiles, 4,096 batches | 0.547 / 0.843 / 0.892 | 6.930 / 9.316 / 10.190 |
| Identity after a failed replacement, 160×90 region | 0.115 / 0.160 / 0.215 | 1.280 / 1.703 / 1.856 |
| 512 fragment units, 160×90 region | 0.125 / 0.181 / 0.204 | 1.670 / 2.294 / 2.401 |
| Full declarations, 159×90 region | 0.095 / 0.151 / 0.197 | 1.216 / 1.698 / 1.835 |

**Choosing the starting values.** The last five rows use a 320×180 target. Changing clips alone made 4,096 batches cost 3.8 times as much CPU submission time at p99 as one batch. Use the 64×64 tile field as the initial bound on submitted custom quads. Quad 4,097 in another view failed before append. Four logical canvases fit the dense fog and sparks at the 290 edge, already 33,079,680 native pixels of overlap at 4K. Increasing the clip to 291 cost 3,689,664 reference units against 3,686,400 allowed. The test replaced just the second effect with ordinary sprites at 291 and 304. It checked black neighbors and the ordered half-alpha interior (green with the effect, blue on fallback, tolerance two channel steps). The Frames game ran 60 neutral ticks and two with both buttons held, seed 2. Its confirmed input digest and tick-61 match result agreed with the control.

The 512-unit setting fits a 44-iteration helper with arithmetic and the aggregate allowance permits that work on a quarter canvas. Eight reads fit a nested 2×4 loop. Four extra reads per reference pixel permit those reads on half a canvas. The vertex case also charges for possible triangle overlap. Its extra 42 reads rejected the full quarter-canvas case and a one-column reduction restored it. A 1 KiB payload leaves room for 64 four-component values. Fifteen texture declarations leave a slot for the sprite in a 16-texture stage. Only the host can change its five interpolant locations. A sixth generated location failed on the CPU. The asset test checks the first representable excess at export and independent ROM load for the other quantities.

**Cache and recovery.** Eight first preparations took 1.697–8.228 ms each, 24.751 ms total. A repeated hit with full revalidation took 0.381 / 0.457 / 0.508 ms. The two effects needed a total of two compile attempts across all sizes. The ninth key failed before compilation. Keeping eight accommodates this mix while bounding setup and retained pipelines. On a new installation one good preparation and 15 failed integer-format attempts exhausted the allowance. The failures cost 13.322 ms total. Attempt 17 stopped before compilation. The installed identity still drew, then a different valid ROM loaded with a fresh miss. Limits bound the burst of setup work without spending the same allowance every frame.

**Memory in bytes.** All four host pools started at zero and returned to zero on both unload checks. The installed ROM used 19,005 resident and 12,692 planned graphics bytes at peak. Temporary memory peaked at 16,932,063 during load. Live temporary and display estimates were 29,280 and 33,552 in the layer case, 344,112 and 393,288 with the tile field. The second view brought display peak to 393,456. The fixed host cache occupied 592 bytes outside those pools. These figures omit process overhead, test targets, repeated fixture atlas uploads, Naga internals and opaque driver allocations. Planned graphics bytes are estimates.

**Remaining gaps.** Integrated, discrete and handheld hardware, live presentation and human visual acceptance are **NOT RUN**. Submitting the same logical content at a larger native resolution still costs more. Rounding, helper lanes, divergence, filtering, caches, compiler transformations, resource contention and driver scheduling can all change actual time. This policy bounds estimated work and outstanding requests. It provides no GPU or driver time guarantee.

#### Reusing Canvas admission during installation

The [nine-shader workload](../apps/console/presentation/shaders/workload.rs) exported the same 3,518-byte ROM in both builds (SHA-256 `9e5ce6a4d83b8240497b66d1f80ea1453041aebaf9ca878b6e9da51f16b5a6c3`). The reader validated nine modules instead of 18. Preparing eight distinct pipelines and repeating two preparations added zero AX parses, previously 16 and four respectively. The device still compiled each new pipeline.

| Elapsed host time in ms, median of each run | [Before](https://github.com/nethercore-systems/nethercore-ax/commit/57dc6a3eaa82c63041ca0abef96fc27d86f0ca8a) | With reuse |
| --- | --- | --- |
| Admit the full-declarations shader | 2.706 / 2.713 | 1.260 / 1.262 |
| Read the complete ROM, including that shader | 6.309 / 6.260 | 2.212 / 2.234 |
| Prepare eight new keys, including backend creation | 20.048 / 19.545 | 13.702 / 13.910 |
| Repeat the full-declarations key | 2.772 / 2.755 | 0.043 / 0.043 |

A temporary probe timed `read_rom`, the full-declarations row inside admission and `ShaderCache::prepare` with a host clock. Run order was before, with reuse, with reuse, before. Each process used one Vulkan device, five warmups and 100 new slots and caches on Linux x86-64 under WSL, Rust 1.94.1 release, Mesa 21.2.6 llvmpipe (LLVM 12). This measures only the reader and preparation calls. Device creation, frame presentation and physical GPUs are outside this comparison.

The nine 104-byte records raised resident use after load from 19,005 to 19,941 bytes. Peak temporary use stayed at 16,932,383 bytes. All four ledgers returned to zero after every unload. Modules that might declare a constant, type alias or struct still get a full linked check. So do possible function name collisions with the host stages.

## Frame costs and reuse (#759)

In a temporary directory with the release pair on PATH, compare the same cartridge, seats, inputs, size and ticks across builds. For an animated shared view, use the packaged Winch game.

```sh
ax-devkit copy winch Winch
ax-devkit export Winch winch.axrom
cp Winch/session.json session.json
ax-console check-texture winch.axrom --session session.json --ticks 180 --neutral --local-slots 1,2 --size 1920x1080 --out pictures
```

In `pictures/report.json`, compare the frame hashes and shadow plans first. Each game view uploads at most one draw buffer and one surface buffer. `instance_buffers` counts both, `palette_buffers` counts actual joint uploads, and `mesh_batches` counts the runs shared by color and shadow passes. `indexed_draws` includes the casters. `bind_groups` counts group creations, including composition. Check `frame_upload_bytes`, pool peaks and zero live bytes on unload. Repeat with separate cameras and different materials. Remove the temporary directory after inspection.

`instances` counts recorded primitives across cameras. `uploaded_instances` counts those still needed by color or any shadow pass after conservative clipping, once per view. Subtract `shadow_draws` from `indexed_draws` for color draws. Compare display and HDR hashes on the same adapter with the same shadow plan. A light can still need a caster outside the camera. Admission reserves the full recording even when fewer bytes reach the GPU.

For pacing, play the ROM in Console with F3 details. Record the adapter, backend, power mode, active views, resolution and background load. Alternate builds, skip startup and compare the same interval, including p95 and p99 frame times. Check CPU work, GPU time when available, acquire, present and wait separately. A live frame can finish on the GPU during the next update and recording. The wait includes retiring the previous submission before reusing targets. Captures wait for their own readback and cannot measure live pacing.

## pickup-unlit-v1: ordinary Console (#215)

From the checkout with a visible desktop and a fresh evidence directory outside the checkout:

```sh
cargo test --locked --release --lib game::draw_tests -- --nocapture --test-threads=1
cargo test --locked --release --bin ax-console presentation::retained_installation -- --ignored --exact --nocapture
cargo test --locked --release --bin ax-console draw_receipt_reserves_both_vectors -- --exact --nocapture
cargo test --locked --release --bin ax-console presentation::surface_admission -- --ignored --exact --nocapture  # Windows desktop
cargo build --locked --release --bin ax-devkit --bin ax-console
python tools/mesh_check.py "$TMPDIR/pickup-unlit-v1"
cd "$TMPDIR/pickup-unlit-v1/base"
```

Set `TMPDIR` to an existing private scratch directory first. For an interactive view, run the built `ax-console window game.axrom --session session.json --ticks 1 --neutral --out view` from `base` using the executable's absolute path. Resize and close the window to finish the receipt. This presents the final confirmed mesh recording, not a live arena. `run` still skips drawing and `draw` still reports only rectangles. No native HUD, physical input, GGX qualification or general tick-selection/capture interface here.

The [regression](../tools/mesh_check.py) exports the ordinary pickup, moves only the ROM, removes the source copy and starts fresh Console processes. Seed 2, local slots 1 and 2, both press then hold. `check-texture` and `check-window` replay the last two completed local recordings (one for a single update) at 640×256 then 768×320, one sample. The latter copies the actual acquired surface before presenting and requires a matching OS size event before the second pair. Both use the same indexed pass, Depth24Plus less/write, linear RGBA16F and tone-mapped sRGB blit. Read `report.json` for adapter, format, frame identity, charges, CPU queue submission and optional GPU encoder timestamps in ns (null = not measured). No warmup; these are individual observations, not performance thresholds. Raw, tightly packed top-down `frame-N.raw` bytes follow the reported BGRA/RGBA order. Compare with `expected-N.rgba`, not a captured golden.

Oracle: two equal side-by-side views, eye (0,0,4) toward −Z, orthographic vertical extent 2 m, depth distances 0–8. At each pixel centre use `abs(x-cx)/0.5 + abs(y)/0.75 < 1`. At tick 0 the first instance (cx = −0.25, z = 1; cyan for slot 1, green for slot 2) covers the later red instance (cx = 0.25, z = 0) throughout the overlap: the mesh relief is only 0.25 m. At tick 1 contact removes only the first instance. Expect 1–0 on tick 1 throughout. Use linear clear (0.024, 0.031, 0.044), binary16 rounding, `c/(1+c)` and sRGB transfer. Allow one byte code per RGB channel for conversion, exact opaque alpha, no excluded pixels. Moving the first instance to z = −1 must reverse occlusion; lowering the top vertex to 0.375 must change upper coverage. Each must fail the unchanged reference and pass its own on both sinks and sizes.

Each Game view records its commands before the renderer submits them. For a rigid model, `ax.mesh` records a root transform and expands the [prepared placement](luau-reference.md#draw-an-intact-blender-model) directly into the final commands. Flat sets of instances need no temporary pose. Hierarchies share one Game scratch buffer through the largest parent index in the view. `ax.model` records the transforms and visible primitive ranges while building the pose. The `ax.mesh` form and `ax.model` with positive glow or [material controls](luau-reference.md#switch-a-display-or-tint-a-uniform) add a shared material row. Each selected material adds three units for the slot, tint and emission multiplier. Only `ax.model` publishes the pose to Luau. The host budgets for the densest possible recording per work unit. For live and diagnostic frames the Console reserves that maximum for one camera at a time. Only actual vector capacities overlap later cameras, other retained ticks, upload and readback. The temporary pool covers upload staging and ordered commands for every camera. A single view bounds the CPU draw and surface arrays because the renderer releases them after each batch upload.

The Console plans one forward color pass per view plus any [shadow depth passes](#shadows-61) and a second color pass for [thin glass](#thin-glass-655). Identical uploaded geometry and image layers can be shared across assets. Compatible commands use indexed instancing. In an A, B, A sequence the last A can join the first when its projected rectangle is disjoint from B or only B is in the other depth-write group. The planner preserves possible depth ties, pose order, view boundaries and HUD order. One render submission covers the frame. Large texture uploads can require separate copy submissions. The interactive Console reuses one scratch color and depth pair until the render extent or view span changes. It clears the pair for every view. Budget 12 bytes per view pixel plus four per output pixel, uniforms, instances and any timestamp resolve. Staging and readback have separate charges. These estimates exclude driver overhead and swapchain depth.

Console and Workshop try the native target first. Resizing a window changes the number of pixels even when the scene and draw commands stay the same. Measure the actual cost with GPU timestamps where available. Check `size`, `render_size`, `gpu_ns`, `mesh_pass_ns` and the adapter. A high count of overlapping surfaces can still make a game slow.

If the device cannot supply the target or HUD buffers, a live Console can reuse the recorded views at a smaller size and scale the result to the window. A check or capture always requests the exact size. Workshop can also retry a smaller preview target on allocation failure.

The CPU `draw` receipt retains the actual allocation for all command vectors until the views are dropped, even though only rectangles are serialized. Confirmed capture reserves space for each camera when its update confirms. Earlier selections retain their actual command storage alongside the audio mix. Console checks the full audio cost in advance and reserves the WAV staging bytes again at publication, when no camera is recording. The Console admits Game data and prepares the new color and depth attachments before acquiring a surface. Display accounting includes the old output until configuration replaces it. Same-size reconfiguration reuses the charge. A requested display size in `check-texture` reads only the final color, writing and hashing unpadded rows directly from the mapped buffer. The Windows pressure test leaves one byte too little for the Game draws, then retries at capacity across a resize and a same-size reconfiguration.

## Daylight and explicit lights (#45)

For the current shader, label runs `daylight-v1` with the underlying workload. Use distinct timing series from the original single-light shader. Each view upload uses 272 bytes including camera, palette stride, mode, ambient RGB, directional count, four padded direction/radiance pairs and the sky selection, tint and rotation. [Distance fog](luau-reference.md#fade-distant-scenery) shares this upload. The linear RGB24 color shares a word with the sky presence flag. The start and finish distances precede sky rotation. The two light counts stay independent of fog color. The provisional four-directional budget keeps the list in one uniform and bounds direct evaluations. Compare one through four, the fifth-light diagnostic and recovery. Per-light intensity stops at finite binary16 white. Sum contributions in binary32 before clamping the HDR target.

With no submissions, the two world-space directions toward the sources are (2,6,4) and (−4,2,−0.5). Their linear RGB radiances are (3.5,3.5,3.5) and (0.68,0.76,0.9). Ambient is (0.10,0.12,0.15). Normalize each direction before the GGX evaluation below. Add `ambient × AO × (1−F0) × (1−metallic) × base` and emission once. Ambient represents diffuse irradiance divided by π. See [Game calls](luau-reference.md#light-a-view).

Local lights follow the [glTF punctual light conventions](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_lights_punctual#range-property). Game supplies a finite range for clustering. At distance `d` in metres, multiply linear intensity by `max(1 - (d / range)⁴, 0) / max(d², 0.001²)`. At the exact source there is no incident direction and the contribution is zero. A spot multiplies this by the square of the clamped interpolation from `cos(outer)` to `cos(inner)` at the cosine of the angle to its axis. Compute the equivalent squared chord lengths for precision near the axis. Evaluate the same direct GGX term for all light types. Only the direct contribution repeats.

The CPU builds a 16 × 9 × 24 grid for each view with local lights and meshes. Perspective depth is logarithmic, orthographic depth linear. The fragment intersects three 128-bit masks and visits candidates in submission order. All 128 can overlap. Each view adds 800 bytes for the header and 49 masks plus 48 bytes per point or spot to the graphics upload. A view without local lights skips this allocation. The 128 limit is provisional. It bounds list length without guaranteeing a frame time.

In a `check-texture` receipt, `frame.clusters` reports total build time in nanoseconds and bytes uploaded. Per view, `local` counts submissions, `assignments` sums the candidate counts of all 3,456 cells and `peak` is the largest list. These counts include unoccupied cells. For the cost on visible surfaces check `mesh_pass_ns` on adapters with timestamp support. For a replay check, run `ax-devkit copy winch dock` and `ax-devkit test dock --scenario crates --capture`. Removing the beam fails tick 197. Removing the flash fails tick 198.

### Sky lighting (#44)

The [six faces](luau-reference.md#light-a-scene-with-a-sky) define one distant environment. The exporter decodes sRGB to linear light, builds source mips for sampling footprints and uses [assetc-ibl 0.9.0](https://docs.rs/assetc-ibl/0.9.0/assetc_ibl/fn.specular.html) to filter GGX with 256 samples. Level zero preserves the source. Subsequent levels use perceptual roughness `level / last` through 4 × 4. The final lobe with the view along the normal samples the hemisphere uniformly and weights radiance by cosine. It approximates diffuse irradiance divided by π at low resolution. This lets one texture supply both contributions. Quantization can lose faint highlights. The current source and baked texels have no HDR headroom.

Console uploads all levels before presenting. With a sky selected, standard shading adds two trilinear cube lookups. Sample the normal at the final level and add to ambient before occlusion. Sample the reflected view at `filtered roughness × last` and apply the [Karis split-sum approximation](https://www.unrealengine.com/en-US/blog/physically-based-shading-on-mobile) to F0 and the view angle. Specular remains independent of occlusion. After opaque depth, a fullscreen triangle samples the sharp image at clear depth before any blended geometry. Unlit materials skip environment lighting.

For side N the destination costs `6 × 4 × (4N² − 16) / 3` bytes. Compare the export report with `graphics.skies` for bytes, uploads and total padded staging traffic. See `cpu_artwork` for retained and released bytes. `last_frame.sky_draws` counts background triangles. Time the same game and adapter with explicit directional light alone and with the sky added. Compare first and repeated `gpu_ns` and `mesh_pass_ns` separately. Rotate a bright marker behind the viewer and compare the reflected width at roughness 0, 0.5 and 1. A box pyramid or fixed level zero should fail the width and shoulder comparison.

### Shadows (#61)

A directional fits its orthographic map to the submitted casters in their current poses. A lit backdrop with `cast_shadow=false` can still receive a shadow beyond the last caster without widening the map. Widely separated casters reduce detail, and changing bounds can move the sampling grid. A spot projects offsets from the bulb into its outer cone from `range / 4096` to `range`. Objects closer to the bulb do not block it. Both use a depth comparison with linear filtering and slope bias. Very thin surfaces, grazing angles and extreme ranges can lose contact detail.

Depth passes use the same indexed batches, instance buffers, joints, winding, base samples and [alpha rules](luau-reference.md#light-a-view) as color. Disabled casters stay in the color batch. Depth draws skip their instance ranges. With all casters disabled the request costs zero depth passes. Projectors add 16 bytes per receiving view plus 64 per shadowed light to the light buffer. Each depth pass adds the same 272 bytes per view-uniform upload as color.

`mesh_pipelines`, `blend_pipelines` and `shadow_pipelines` report installed variants. For N distinct mesh layouts at 1×, all three fields report N. With MSAA actually installed, each layout contributes two solid and two blended color pipelines, including the 1× fallback, and one single-sample shadow pipeline. The first two fields report 2N and `shadow_pipelines` reports N. An adapter that cannot install the requested samples falls back to 1× at installation and reports N, N and N with `requested_samples` and `sample_fallback`. A later display-memory fallback uses the installed 1× pipelines and keeps the counts.

Adjacent cameras can share depth when the same casters appear in the same recorded order, including off-camera casters. The Console compares assets, transforms, materials and animation. For an explicit pose it checks the joint matrices each caster references. Adding, moving or editing a mesh with `cast_shadow=false` can shift those rows without changing their values. Every light projection must match a distinct previous layer by matrix and origin. Light order, brightness, camera, HUD and sky may differ. Shading keeps the current camera’s light indices and submission order.

The first camera of a live frame can also use the last depth set written to the same array under the same comparison. The first camera must cover the full array and no later camera may need more layers. The retained comparison data belongs to host display memory. If it cannot be retained, the next frame draws depth normally. A new array, resize, missing acquisition or fallback discards the match. Offscreen and check captures start fresh.

The `views` list in `graphics.last_frame.shadows` records the depth plan in camera order. `first` starts a set. `previous_frame` reuses the last live frame’s layers in the first camera. `reused` shares the preceding camera’s set. `draws_changed`, `joints_changed` and `projections_changed` identify the first mismatch between adjacent cameras. Even with zero passes, every receiving camera still uploads its light keys and projections. `none` means the view has no shadow request, no caster or no camera candidates. Check the same report for requested projections across all views, actual depth passes after reuse, side length, depth storage, uploads and any fallback. `mesh_passes`, `indexed_draws` and `mesh_pass_ns` include depth passes. Each provisional 1024² layer costs an estimated 4 MiB of host depth storage. The views take turns using one array. If the device allocation fails, try 512, 256 and 128. If none fits or the extra uploads are unavailable, keep all lights without shadows. A light with an unrepresentable projection loses only its own shadow. The requested color dimensions and simulation are unchanged. Compare captures at the same shadow setting and actual side length. Revisit the four-layer profile with hardware evidence in #35 and #38.

#### Receiver changes across cameras (#763)

Use the [two-seat Pickup inputs](../tools/pickup_support.py) and this draw body for both ticks.

```luau
local second = ax.view().slot == 2
ax.camera("orthographic", {if second then 0.1 else 0, 0, 4}, {0,0,0}, 2, 0.1, 8)
ax.light("directional", {toward={-1,0,3}, intensity=3.5, shadows=true})
ax.mesh(-0.25, 0, 1, {base=0xdd8844})
ax.mesh(0.25, 0, 0, {base=if second then 0x00ff00 else 0x00ffff}, {cast_shadow=false})
```

At 640 × 256 and 768 × 320, `check-texture` changed from `first, draws_changed` to `first, reused`. Depth draws fell from two to one, pipeline binds from four to three, bind groups created from six to five, and shadow uploads from 704 to 432 bytes. Both color draws remained. Moving the caster 0.125 m right or reversing the light’s X direction in seat two still required both passes with a common cyan receiver. Display and HDR bytes matched the original in all three cases.

On a shared Windows host (RTX 3080, Vulkan, 66% CPU load), six alternating release pairs against `b2e51669` yielded 18 samples per build after excluding the first capture of each process. Median GPU mesh time summed across both cameras fell from 35.84 to 26.11 µs. CPU planning went from 215.05 to 201.35 µs and encoding from 142.8 to 149.2 µs. Whole-capture GPU time rose from 185.86 to 222.72 µs with overlapping ranges. This measures a saved depth pass and establishes no overall frame-time gain.

#### Live shadow reuse (#980)

On Windows with a Vulkan adapter, run the [live depth check](../apps/console/presentation/shadows/tests.rs) on its own.

```sh
cargo test --release --locked --bin ax-console presentation::shadows::tests::live_depth -- --ignored --exact --nocapture
```

Two 320 × 256 Pickup views share one 1024² directional light. The first two submissions print the plan with the monitor off. The next 23 warm the live monitor. Then collect 120 CPU render samples and every fourth GPU timestamp. Alternate the eye or the first caster by 0.125 m on successive frames. The same test checks the last camera’s pixels with swapped light order, a different final writer, memory refusal, recovery and resize.

On a shared Windows host (i9-12900K, RTX 3080, Vulkan) the release test ran in two pairs, reversing the order for the second pair. Mean host CPU load ranged from 34% to 51% per run. The original used the same sampling loop on `6903bdeb` before adding reuse. Times are p50 / p95 / p99 in microseconds over both runs per build, 240 CPU and 60 GPU samples per row. CPU excludes acquire, submit, present and wait. GPU includes the monitor.

| Scene | CPU original | CPU updated | GPU original | GPU updated |
| --- | --- | --- | --- | --- |
| Static | 258.8 / 461.4 / 611.5 | 238.5 / 479.4 / 588.5 | 36.86 / 36.86 / 37.89 | 27.65 / 27.65 / 28.67 |
| Camera moves | 276.3 / 508.0 / 587.1 | 220.8 / 391.3 / 486.0 | 36.86 / 37.89 / 37.89 | 27.65 / 27.65 / 28.67 |
| Caster moves | 305.4 / 480.9 / 584.3 | 263.3 / 459.4 / 558.1 | 122.88 / 132.10 / 132.10 | 36.86 / 129.02 / 130.05 |

Static and camera-only frames saved one draw and 272 upload bytes. Lighting still used 160 bytes. Two mesh records and no joint overrides added 696 bytes to Display. Moving frames kept all three indexed draws. Their GPU samples clustered around both 36 and 125 µs in both builds, so the median difference gives no reliable moving-scene improvement. These results cover this scene and adapter only.

### Thin glass (#655)

The importer validates the [glTF transmission factor and texture](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/KHR_materials_transmission) alongside emission. Inspect the [ROM fields](adr/0004-cartridge-budget-and-export.md) separately from alpha. The GPU takes a UNORM16 factor and an optional layer index in unused instance flag bits. Linear red can share a layer with paint, occlusion, normal or emission. A metallic-roughness image loses its original red when combined with occlusion, so that source can need a separate layer.

At installation, Console and Workshop check every material sharing a mesh layout. If none can transmit, the shader skips the backdrop filter entirely. A glass finish keeps it available for that layout, even if an opaque finish loads first. A color override can still disable transmission for one draw. Check this with [Pickup’s glass test](../tests/console.rs). The cyan pane removes red from a white wall in the clear view and from magenta fog in the other. After contact, both backgrounds return and neither view needs a copy.

Console and Workshop draw opaque paint and sky, then sort [layers](#smoke-and-sparks). Before the farthest transmitting run, copy the active HDR rectangle including farther alpha and additive draws. Resume with color and depth intact. Each glass sample replaces the transmitted fraction of diffuse light with that scene filtered by base color, the nonmetallic fraction and the energy left after reflection. The dielectric reflects at fixed IOR 1.5. Direct highlights, sky reflections and emission remain. A clear sample reads one pixel. Roughness widens a tent filter up to four pixels on either side with at most 25 bilinear reads. Clamp to the active camera even on uneven splits.

Coverage still controls depth. Opaque and surviving cutout samples write depth. Blends leave it unchanged. Nonzero transmission through the dielectric skips binary shadow casting at that sample. Zero-weight areas and full metal retain the ordinary shadow test. The shared picture cannot show recursive transmission. The closest depth-writing pane wins. Blended objects between panes can be absent from the picture, and intersecting bounds have the usual sorting limitation.

Budget one reusable RGBA16F copy at the largest view extent, eight bytes per pixel in host display memory. Only views with transmitting draws copy and resume. The interactive Console reuses this storage across frames until the target changes. `graphics.last_frame.transmission` reports the extra passes and copy size. `mesh_pass_ns` includes the copy and both passes for each affected camera.

### Distance fog (#890)

For a surface with local radiance `L`, fog fraction `f`, air color `H` and RGB transmission `T`, the linear result before coverage is `(1−f)L + f(1−T)H + T B`. The background `B` already includes its own fog. Opaque paint has zero transmission. Additive light contributes only `(1−f)L`. No extra scene pass or copy is needed.

The same solid and blended pipelines draw clear and fogged views. Switching fog on changes the view uniform. It needs no additional pipeline, warm-up draw or backdrop copy.

These release measurements used an i9-12900K and RTX 3080 on Windows. The first two columns of times compare clear [Pickup](../examples/pickup) setup before distance fog and with the shared shader. The remaining times compare CPU mesh encoding at a late fog switch with a prototype that compiled a separate pipeline on demand. All four output images matched in each comparison.

| Backend | Clear setup before fog | Clear setup now | Late switch on demand | Late switch now | Repeat after resize now |
|---|---:|---:|---:|---:|---:|
| Vulkan | 13.4 ms | 14.5 ms | 2.15 ms | 0.20 ms | 0.09 ms |
| DX12 | 308.3 ms | 180.7 ms | 296.02 ms | 0.42 ms | 0.18 ms |

Use `check-texture` with the [two-camera Pickup check](../tests/console.rs), its dim red material, ambient light and unlit front token. For the late switch, keep both cameras clear until contact. After 118 neutral ticks, press and hold Move in both seats. Enable blue fog in both cameras on contact at tick 119. Compare `frame.mesh_encode_ns` on that tick at 640 × 256 and again at 768 × 320. Use `graphics.setup_us` for setup. Each result is the median of four fresh processes per build in alternating order with normal driver caches. Mean CPU load was 43.0% for clear setup and 39.6% for the late switch on this shared host.

To check the last local light independently of the fog color, light a white mesh with a green sky and 127 out-of-range point lights. Add a red point light in range as the 128th light and swap partial blue fog between the two cameras. Removing the last light should remove only red. Removing the sky should remove only green from the mesh. Only the fogged seat should add blue. The sky background stays clear.

In [the glass check](../tools/test_gltf_material.py), a cyan pane 2 m away transmits green and blue from a white wall at 4 m. The second view fades from 1 m to 5 m toward `0xff8000`. Its red comes from 25% fog at the pane. Green and blue come from the wall with 75% fog. Compare both views before tone mapping and check the magenta HUD after it.

### Player bloom (#46)

Select [Bloom in Console](console.md#graphics-on-windows) before opening a game. Each window chooses one tone-map pipeline. With bloom on, that pass reads the completed linear HDR view, including glass, before drawing the HUD. Each neighbor contributes only the part of each channel above 1. The four edge neighbors have weight 4/256 each, the four diagonal neighbors 2/256 each and the four axis neighbors two pixels away 1/256 each. Add these contributions before mapping `x/(1+x)`. Bloom needs no extra pass or image. With bloom off, the pass reads only the center.

The [two-seat check](../apps/console/presentation/bloom.rs) uses the launcher’s Off → On → Off choices with the same recorded picture at 1001×607. Check the two sides of the seam and the spare column of the shared HDR target. At a red input of 1/16 next to an isolated 16, the addition is 15×4/256. That changes the display code from 69 to 132. At a distance of three pixels it stays 69.

For the [outdoor panels](https://github.com/nethercore-systems/nethercore-ax/issues/890), `ax-devkit test outdoor-light --capture` gives the off control. Add `"texture":"scene"` to the frame request to see linear HDR. At 1920×1080, x=312 and y=567, the first pixel below the insert stayed RGB (69,94,111) with bloom off. With the same ROM and the launcher’s on setting it read (106,94,111) at confirmed tick 1 and (164,120,111) at tick 3. The other three panels agreed. The HDR images were unchanged.

On Windows with a GeForce RTX 3080 and Vulkan, a release check alternated the settings on the same offscreen device at tick 3. Median GPU time includes the diagnostic HDR copy. Display bytes include readback.

| Size | Pairs | Off | On | Display bytes in either mode |
| --- | ---: | ---: | ---: | ---: |
| 1920×1080 | 5 | 0.684 ms | 0.716 ms | 58,060,864 |
| 3840×2160 | 4 | 2.683 ms | 2.810 ms | 232,243,264 |

The first pair after resizing to 4K added 0.126 ms with bloom. The return to 1080p added 0.031 ms. Resident assets stayed at 72 bytes and game graphics at 1,304 bytes. All pools returned to zero after teardown.

### Scene MSAA (#46)

The same [launcher check](../apps/console/presentation/bloom.rs) opens a fresh installation for each sample count. It sweeps a red edge from 0 to 8 in linear HDR across one pixel. A half-covered pixel resolves to 4 and displays red 231. Averaging the two display codes would give 121. The sweep accepts the supported coverage fractions without prescribing the GPU's sample locations.

A cyan glass pane forces the first resolve and a copy of the visible background. The resumed pass keeps the individual color and depth samples. A translucent panel behind the edge fills only the uncovered samples, bringing the whole pixel to the same final radiance. Bloom reads the final resolve. Text and sprites stay in the single-sample display pass.

At 1× the shared scene target costs 12 bytes per pixel of the largest view. At 2× and 4× the multisampled color and depth plus the resolved color cost 32 and 56 bytes respectively. Glass adds one 8-byte copy per pixel at every setting. All of these are display charges. The check compares a simulated allocation refusal against the 1× image, resizes to 981×607 with the Room studio sky in one seat and only a clear in the other, then restores the original view and sample count.

The Windows release check on a GeForce RTX 3080 obtained all three counts on both backends at 1001×607. These are single observations in 1×, 2×, 4× order on a shared host after earlier runs of the panels. Setup includes the sky pipeline and the 1× fallback. GPU times are for the final bloom-off frame before resize, including diagnostic copies.

| Samples | Display bytes with readback | Vulkan setup | Vulkan GPU | DX12 setup | DX12 GPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1× | 15,971,496 | 21 ms | 0.259 ms | 414 ms | 0.263 ms |
| 2× | 22,053,636 | 23 ms | 0.285 ms | 457 ms | 0.301 ms |
| 4× | 29,352,204 | 23 ms | 0.291 ms | 434 ms | 0.303 ms |

The game graphics charge stayed constant. Display charges returned to zero after teardown. This exercises a simulated downgrade and offscreen recovery. Actual hardware exhaustion and physical mixed-DPI transitions remain unverified.

## pickup-direct-v1: one directional light (#19)

Pass a table instead of RGB24 to opt a draw into standard shading, e.g.
`ax.mesh(0,0,0,{base=13395507, roughness=0.5, metallic=0, specular=1})`.
The base is linear RGB24 (default white); the other factors are finite numbers
in [0,1], defaulting to 0.8, 0 and 1. Unknown keys are errors. Numeric RGB24
stays unlit, including beside a lit instance. The optional clip and seconds
arguments are unchanged. Only values cross out of `draw`; a later table edit
cannot affect an earlier instance. Budget 72 bytes per GPU instance, including
36 bytes for the three linear columns of the world transform and
one scalar for specular or the private unlit tag. This workload needs no image
or extra instance upload.

For smooth static shading, `mesh.json` can supply `normals` in position order.
This selects development mesh record version 3 (`smooth-v3`), stride 24:
the [static layout](adr/0004-cartridge-budget-and-export.md#envelope-3-with-one-static-mesh-214)
with a binary32 XYZ normal after each position. Validate squared length within
1e-6 of one on export and admission. Charge 24V + 4I geometry bytes. No change
to the envelope. All orientations use the same 3D area check. Position-only and
skinned meshes use the geometric face after posing; the interpolated normal
also falls back to that face below squared length 1e-12. For mapped static
meshes use the surface layout below.

From the root on Windows, after the same release build as pickup-unlit-v1:

```sh
python -B tools/direct_check.py "$TMPDIR/pickup-direct-v1"
```

Freeze before readback: same sizes, two slots, orthographic camera (parallel
V = +Z), depth, clear, single sample, transfer and two confirmed ticks as
pickup-unlit-v1. Use BGRA8 sRGB, Depth24Plus and linear RGBA16F. The
[pickup draw](../examples/pickup/direct.luau) reuses one indexed mesh. The
[offline source and oracle](../tools/direct_check.py) build a radius 0.25 m
front hemisphere (8 rings × 32 sectors, XY snapped to 1/4096 m) plus three
constant-normal triangles: aligned to H, nearly perpendicular to V, and
normalize(17,0,−11) on a tilted face. The last has N·L > 0 but N·H < 0;
clamping N·H to zero must still give GGX D = 1/π at roughness 1. Read the
first three columns as roughness 0, 0.5, 1; rows dielectric then metal; slots
specular 0 then 1. Last column: fractional factors and unlit. Remove just the
top-left draw in each view on contact. Run the separate unlit occlusion and
reversed-depth controls above as well.

At every pixel centre compute triangle coverage with the top-left rule and
interpolate normals in binary64. Evaluate helper lanes in the same triangle
for fine 2×2 differences of normalized normals. Add half the sum of squared
differences (capped at 0.18) to roughness⁴, then clamp to [0.08⁴,1]. This
filters within triangles, not silhouettes or jumps between flat faces; a
subpixel highlight can still shimmer. No temporal filtering or motion verdict.
The direct and material controls explicitly select one directional with no ambient.
Use light direction (0.6,0,0.8), radiance 3.5, Schlick with F0 interpolated
from 0.04 × specular to base by metallic, (1−F)(1−metal) Lambert and GGX D.
The independent reference uses 1/(1+ΛV+ΛL) for correlated Smith, not a
separable approximation. Floor N·V at 1e−4, return zero for N·L ≤ 0. The
shader guards half-vector length² at 1e−10 and visibility denominator at
1e−6, uses |N×H|² to avoid cancellation and caps radiance at binary16 max.

Require every HDR channel finite, alpha exactly one, RGB absolute error ≤
0.00015 + 0.005 × |binary16 reference| (half conversion and binary32
interpolation/derivatives), display RGB within one code, opaque alpha exact.
No pixel masks. Before launching, require over ten rejected samples per size
for fixed specular, no variance, wrong floor, wrong roughness power and
separable Smith. `check-window` replays the same lit recordings after resize
to a texture on the same device; require identical HDR and display within
one code. Also run `check-texture` independently. Each `.rgba16f` is top-down
in view order with the reported row stride. Check the reported backend, not
just the requested one. One submission per recording per sink and size, no
warmup. GPU frame time includes the diagnostic HDR copies; mesh pass time
excludes them. Use individual observations, not tail or hardware claims.

## pickup-material-v1: standard slots (#43)

Use the same `ax.mesh` table and [direct light](#pickup-direct-v1-one-directional-light-19).
`{}` works without images or a shader. For example, `{base_map=1, orm=2,
normal=3, metallic=1, vertex_color=true}` uses the first three images in
`mesh.json`. Each field is optional. IDs are positive one-based integers, not
GPU handles. An unknown ID fails the draw. Change a field before another call
to override just that instance; set it to `nil` to restore its default. See the
[editable pickup draw](../examples/pickup/material.luau), including three
neighbors sharing a table. Numeric RGB24 remains unlit.

| Input | Evaluation in linear light |
|---|---|
| `base_map` | Decode only RGB from sRGB. Multiply by linear RGB24 `base` (white). Multiply straight linear A by `opacity` (1). If `vertex_color=true`, multiply both by interpolated linear vertex RGBA. Missing or disabled color is white. |
| `orm` | Linear R × `ao` (1), G × perceptual `roughness` (0.8), B × `metallic` (0). Ignore A. Missing multipliers are one. Use `metallic=1` to keep the authored B channel. |
| `normal` | Linear tangent-space RGB. Map UNORM to −1…1, taking byte 128 as exact zero in X/Y. Ignore A. Flat `[128,128,255,255]` and omission preserve the smooth normal. |
| `emissive_map` | Decode RGB from sRGB and multiply by `emission` (white with this map). Ignore A. A number scales all three channels. An RGB table scales them separately. |

Without an emissive map, `emission={r,g,b}` gives constant linear light.
Numeric `emission` alone brightens the evaluated paint by that factor.
Emission accepts nonnegative finite binary32 values including values above one.
Other scalar factors are finite in [0,1]. Dielectric F0 is `0.04 × specular`
(default 1). AO scales only indirect diffuse, zero in this direct-only comparison.

### Smoke and sparks

A [mesh source rectangle](luau-reference.md#draw-smoke-and-sparks) selects the
same top-left pixel region in base, ORM, normal and emissive layers. Apply
the clamp after interpolation for nearest and linear sampling, including
cutout shadows. The glTF pickup capture selects a transparent cell for
one camera and a solid cell for the other. Verify that changing the source
table after submission cannot change the image and that AX renders a
separate shadow map when the selected cells differ.

The forward pass draws ordinary solids and cutouts first with strict less-than depth
and depth writes. At upload, AX records whether each image layer and the
vertex colors contain any alpha below one. A draw with a reduced opacity
factor or a selected source of alpha uses the blended path unless masked.
Fully solid inputs stay in the solid path. Additive draws always blend.

AX sorts blended and transmitting runs together from far to near within each camera. Compare
the midpoint of the projected depth range of each primitive’s local box,
or the union of its transformed joint boxes for a skin. Use view distance
before perspective division or linear orthographic depth. Keep submission
order for overlapping ties within a group. At equal depth draw depth-writing glass before blended runs. Do not sort individual triangles. Intersections
and large overlapping bounds can give approximate ordering. Blended draws
test strictly in front of solid depth and leave depth unchanged.

Supply straight color. The shader multiplies lit RGB including emission by
the final opacity once. Zero opacity discards. The HDR target adds this RGB
to the previous RGB multiplied by one minus the output alpha. The new alpha
replaces the old one. It equals opacity for `blend="alpha"` (default) and
zero for `blend="additive"`. Display alpha is opaque. For example, half-blue
then half-red over green gives linear RGB (0.5, 0.25, 0.25). Put an additive
spark of RGB (1, 0.5, 0.25) at opacity 0.5 between the two layers and expect
(0.75, 0.375, 0.3125) in a scene capture.

### Authoring and packing

Add `normals` and a `surface` object to
the [static JSON mesh](adr/0004-cartridge-budget-and-export.md#envelope-3-with-one-static-mesh-214).
Provide `uv` pairs, `tangents` XYZW and optional `colors` RGBA in position
order. Use finite binary32 values, color in [0,1], orthogonal unit N and T
(squared lengths and dot product within 1e−6), W = ±1 constant across each
triangle. Split mirrored seams. T follows increasing U. Reproject T against
interpolated N, normalize, use `B = W × cross(N,T)` for increasing V and
normalize `T*x + B*y + N*z`. A collapsed T falls back to N. The existing
normal-variance filter runs on the perturbed result.

Optional `surface.images` example: `{"size":[2,1],"layers":[[[8,128,220,153],[232,96,64,240]]]}`.
Each layer is width × height RGBA8 pixels, row-major, top left first. One UV
set, U right, V down, nearest repeat in both axes (including negative UVs),
level zero, no implicit transforms. Bake any common transform into UVs and
recompute tangents for the final basis. Reuse a layer ID rather than duplicating
pixels. This is a reference source, not automatic image or glTF import (#24).

glTF metallic-roughness supplies G/B. Occlusion supplies R. Pack them together
when dimensions match. Otherwise keep a separate occlusion layer. Missing channels use 255. Keep emissive
RGB separate from these data channels. A shared base and emissive image
needs only one layer and one sample. Decode before multiplying either factor.

`surface-v4` keeps the mesh header, indices, winding and checksum; version 4,
stride 64: XYZ, normal, UV, tangent and RGBA as little-endian binary32. An
optional tail before the digest holds positive little-endian u32 width, height
and layer count then exactly the RGBA8 bytes. Validate in place and charge
the full payload once as resident. Planned graphics is `64V + 4I + 4WHL`.
Each distinct array transfers `align256(4W) × H × L` bytes including padding.
`image_staging` reports that total. The peak temporary reservation covers
only the transfers in flight. If they exceed available staging, submit and
drain between transfers, splitting a large image along layer and row boundaries.
Each geometry buffer pair and each aligned image row must fit individually.
Check those costs and device dimensions before upload.
Batches using extra factors, tint or maps add 48 bytes per instance to the 72-byte
draw and reserve CPU and upload copies. The vertex stage forwards factors and
map IDs as flat attributes. On Mesa 21.2.6 Lavapipe, reading the normal map ID
from fragment storage produced a false variance spike along triangle edges
even with a constant normal map. The static and animated glTF checks below
include those pixels.

### Check the Console

```sh
cargo test --locked --release --test script_export surface_mesh_charges_and_recovers
cargo build --locked --release --bin ax-devkit --bin ax-console
python -B tools/material_check.py "$TMPDIR/pickup-material-v1"
```

The [check](../tools/material_check.py) freezes every HDR and display pixel
and rejecting controls before capture. Same two sizes, ticks, seats, camera,
light and output checks as pickup-direct-v1. Compare finite binary16 RGBA
within `0.00015 + 0.005 × |reference|`, exact opaque alpha, display RGB ±1
code. The split square has N=(0,0.6,0.8), T=±X, W=∓1; the mirrored halves
share B. Test both sides of the seam and all four texels without masking.
Require unchanged direct and emissive output as AO varies; this does not
qualify an environment. Use the daylight glTF checks below to exercise nonzero indirect diffuse.

Compare the moved image-free and mapped ROMs with drawing off, CPU drawing,
Vulkan and DX12 window and texture checks. Require a single retained upload,
same-device replay, matching gameplay, zero live charges after unload and
refusal of an invalid reference. A 33 MiB padded array must upload within
32 MiB of temporary space. `draws_by_map_count` groups standard draws by
the number of assigned map slots. Count each slot even when several sample
the same image. The usual five bins cover zero through four slots. A frame
using all four plus a transmission map appends a sixth bin for those draws.
Separate occlusion, specular color and specular strength can raise the slot count to eight.
Each visible square covers `(height/8)²` pixels.
The image-free case uses zero image bytes and one solid and one blended draw per seat. In the mapped case the last square shows the [spark between two wisps](#smoke-and-sparks). The solid backing joins the other opaque tiles. The two extra depths bring the total to four indexed draws per seat. Nine 2×2 layers use 144 bytes
and 4,608 staging bytes. This workload uses 55,296 and 86,400 logical
samples at the two sizes. Hardware traffic depends on the device.

## pickup-import-v1: static glTF and GLB (#318)

Select `mesh.gltf` or `mesh.glb` as in [ADR 0004](adr/0004-cartridge-budget-and-export.md#static-gltf-source-221).
Assign materials per indexed primitive. [Intact models](luau-reference.md#draw-an-intact-blender-model) can reference several meshes and materials. Export dense FLOAT `NORMAL` VEC3 for lit materials
and the selected `TEXCOORD_n` VEC2 for any active map. Interleaved vertex attributes share a
`bufferView` with a `byteStride`. Optional direction and UV bounds are ignored.
For a normal map, DevKit uses the supplied `TANGENT` VEC4 or generates
[MikkTSpace](https://docs.rs/bevy_mikktspace/1.0.0/bevy_mikktspace/) frames
at export. Generated frames split vertices where adjacent faces need different
directions or handedness. If you supply tangents, split mirrored seams in the
source and use unit orthogonal directions. The [importer](adr/0004-cartridge-budget-and-export.md#static-gltf-source-221)
uses the cross product of the source directions to reject parallel pairs.
It projects T off N before baking scale, uses inverse transpose for N, reprojects the
transformed T, keeps W and leaves UVs untouched. Optional `COLOR_0` is a
linear VEC3 or VEC4 per vertex in [0,1], stored as FLOAT or normalized
unsigned bytes or shorts. RGB implies alpha 1. Respect four-byte vertex alignment.
The v12 packer preserves triangle order by default. Select one UV set per material, using
the extension's `texCoord` in preference to the texture's. For each map,
scale UV, rotate about (0, 0) in radians, then add the offset. Transform
gradients without the offset so minification still follows the image.
Generated tangent frames use the normal map's transformed coordinates.
Store the selected UVs over their authored range for Game overrides.
A textured vertex uses 16 bytes plus any vertex color and joint data.
Negative and tiled coordinates work. Rounding can move a sample at a texel
boundary, especially under magnification or a large UV transform.

[Draw with the imported settings](luau-reference.md#use-a-blender-material).
The base RGBA, metallic and roughness factors are linear in [0,1] and multiply
the optional base color and metallic-roughness maps. `BLEND` uses straight
opacity. `OPAQUE` ignores alpha. For `MASK`, compare the filtered base
alpha times factor and vertex alpha against the cutoff. Equality passes.
A survivor writes opaque color and depth. A discarded fragment writes
neither. A two-sided back reverses the mapped normal.
A one-sided back contributes neither color nor depth. A reflection in the
world transform reverses winding too. Apply [normal scale](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.normalTextureInfo.schema.json)
to tangent-space X and Y after sampling and before normalization. Zero
leaves the geometric or interpolated direction. For [occlusion strength](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.occlusionTextureInfo.schema.json),
mix white toward sampled red by the strength. Both default to one.
Optional occlusion supplies R. Absent AO, roughness and metallic samples use
255. Decode emissive RGB from sRGB, ignoring alpha, then multiply by
linear `emissiveFactor` (default black) and
[`KHR_materials_emissive_strength`](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_emissive_strength)
(default one). Without a map the factor needs no texture. Pure black paint
can carry a bright sign. Neither vertex color nor AO changes its light.

The optional [glTF specular extension](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_specular)
multiplies the color factor by linearized texture RGB and the strength
factor by texture alpha. At fixed IOR 1.5, clamp 0.04 times the tint to one,
then multiply by strength. Use strength alone at grazing incidence.
Apply this weighting to direct highlights and the filtered sky. For diffuse
color and transmission, use the largest dielectric channel in AX’s usual
metallic mix. A white map at unit strength has the same effect as omitting
the extension. A fully metallic surface is unaffected.

[Per-instance glow](luau-reference.md#use-a-blender-material) adds evaluated paint
times strength to imported emission. A replacement table supplies its own factors.

With `KHR_materials_unlit`, only base color, vertex tint, sides and coverage
affect the imported finish. AX checks fallback image references and files
but excludes those lighting maps from the cartridge. Game glow still adds
light proportional to the paint. Both modes share the final display transform.

Within a material, all active maps share one UV set and one repeat sampler.
Keep native image dimensions. Equal grids use one texture array. Mixed sizes
use a texture per stored layer. Charge the sum of their actual RGBA8 bytes
and stage each with its own aligned row pitch. An explicit source rectangle
uses the same pixel coordinates in each selected image.
Choose nearest or linear separately for close-ups and distant surfaces. Different
materials may share the same images while keeping their own filters. Inspect
`material.linear` for magnification. Minification uses that setting unless
`material.min_linear` is present. With one level AX uses the
[glTF fallback](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/Specification.adoc#samplers)
for mip filters. 9984 and 9986 use nearest, 9985 and 9987 use linear.
Omitted filters default to linear. Base, emissive and specular RGB decode from sRGB before
filtering. Alpha, ORM and normal samples are linear. No unused images,
textures or samplers.

Use noninterlaced 8-bit RGB or RGBA PNG for sky faces, atlas sheets and
material images. AX checks chunk framing, CRCs and consecutive IDAT chunks.
It skips ancillary metadata, including timestamps and compressed text, without
unpacking or storing it. Use an alpha channel for transparency. AX rejects
`tRNS`, animated PNG chunks and unsupported critical chunks.
The consuming slot defines transfer and orientation.
It neither applies profiles nor follows EXIF. External PNG names resolve
beside the glTF after one UTF-8 percent decode. Spaces in names are fine.
Paths, reserved device names, leading dots or spaces, queries and fragments
are refused. GLB uses one separate untargeted, unstrided view per image with
`mimeType` `image/png`. The [host grant](adr/0004-cartridge-budget-and-export.md#static-gltf-source-221)
covers the JSON, mesh.bin and one external PNG at a time. Embedded bytes
already count in the GLB. The import workspace includes cached
RGBA8 images, baked layers and the current decoder buffers. Filtered rows
coexist first with joined IDAT data, then with RGBA8 output. A material's
first primitive takes its layers and the rest share them. Workshop also
bounds the entire worker process, including code, input and compression.

```sh
cargo build --locked --bin ax-devkit --bin ax-console
python -B -m unittest discover -s tools -p test_gltf_material.py
cargo build --locked --release --bin ax-devkit --bin ax-console
python -B tools/test_gltf_material.py "$TMPDIR/pickup-import-v1"
```

The first check runs in ordinary CI after Cargo tests on each host. It compares
repeat builds to a fixed whole-ROM hash, independently unpacks v12 including AO
and checks rejection, last-good preservation and retry.
The last command needs a new directory and Vulkan. It retains editable projects
beside separate play directories, moving only the ROM. Before capture it freezes
reference frames and rejecting controls for both versions of a split, mirrored
pickup. Use the #43 tolerances above on every HDR and display pixel at both
sizes, seats and ticks under default daylight. Reject flipped normal X or Y, swapped G/B, ignored AO, AO as roughness,
dropped emission, opacity as emission mask and ignored opacity. Changing only
the lower-left base texel must change exactly its projected footprint. Compare
CPU and GPU gameplay, one retained upload and zero live charges after unload.

## pickup-pose-v2: one clip (#20)

In `draw`, use `ax.mesh(x,y,z,rgb,"lift",seconds)` for the [pickup variant](../examples/pickup/pose.luau). Omit both final arguments for the unanimated pose. The game chooses finite binary32 seconds, e.g. from a checkpointed move counter. Only the admitted clip ID works. No pose or host clock enters `update`.

The Console samples each [channel](adr/0004-cartridge-budget-and-export.md#development-mesh-with-one-clip-20) at its own times. Clamp outside the keys, including one-key holds. STEP holds until the next key, LINEAR uses vector lerp or shortest-arc quaternion slerp, CUBICSPLINE uses component Hermite with tangents multiplied by the interval in seconds, without quaternion sign flips. Normalize sampled rotations; reject a zero quaternion or overflowing pose. In right-handed metres (+Y up, +Z facing), compose parent × T × R × S, then multiply each model matrix by its inverse bind. The unlit vertex shader sums weighted transformed positions before the instance offset and camera. Each instance adds 64 bytes per joint to the view's storage buffer; charge CPU palette and upload staging as temporary, GPU palette as planned graphics. Check the device binding size and frame budgets before allocation.

Ordinary tests check bind, authored and intermediate times, seeking, errors and redraw cadence. For CPU timing alone, run `cargo test --locked --release --bin ax-console presentation::pose::sample_cost -- --ignored --exact --nocapture`. After one warm-up, it times 10,000 two-joint samples at `i / 5000` seconds starting at zero, without drawing or opening a GPU device.

Run on Windows with both backends and a fresh output directory, without opening a window:

```sh
cargo test --locked --release --bin ax-console presentation::pose::palette_pressure -- --ignored --exact --nocapture
cargo build --locked --release --bin ax-devkit --bin ax-console
python -B tools/pose_check.py "$TMPDIR/pickup-pose-v2"
```

The [check](../tools/pose_check.py) replaces only the pickup mesh and draw callback, exports and removes the source copy. Same camera, sizes, clear and inputs as `pickup-unlit-v1`. Tick 0 shows bind and 0.25 s; tick 1 shows 0.75 and 2.25 s. Nine vertices, three isolated triangles. The second ROM weights the last triangle across joints 1–4 of five by 0.1/0.2/0.3/0.4. Before launching the Console, compute projected vertices, silhouettes and centroids independently using the authored polynomial and angle. Compare every BGRA pixel: opaque alpha, RGB within one code, either adjacent color within 0.03 px of the contour, maximum centroid error 0.65 px. Substituting the first key for 0.75 s must fail by over 100 pixels; substituting rigid for four weights must fail by over 50.

Compare `run`, `draw` and both `check-texture` results. Verify actual `graphics.backend`, not just `WGPU_BACKEND`. Each backend directory contains `report.json` and raw frames; `expected-N.json` and `.bgra` are the reference, not GPU captures. `mesh_pass_ns` brackets each view's indexed pass including clear, not the blit; `gpu_ns` covers the whole render, `mesh_encode_ns` includes CPU sampling and view encoding. Missing or null timestamps are unmeasured. These small offscreen draws do not qualify hardware, window behavior or artistic quality.

## Two named clips from glTF or GLB (#278)

Declare `mesh = "pickup"` and `mesh_source = "mesh.gltf"` or `"mesh.glb"` before `[modes]` in `ax.toml`. Use the [same root files, buffer rules and import allowances](adr/0004-cartridge-budget-and-export.md#static-gltf-source-221). The catalog and exporter read the source directly. No `mesh.json`, animation conversion step or source files at play time.

In `draw`, call `ax.mesh(0, 0, 0, 16777215, "clip-1", seconds)` for the second animation. Omit both final arguments for bind. The IDs `clip-0` and `clip-1` follow the glTF animation array, not the display names: renaming or duplicating a label leaves selection alone; reordering changes it. `Skin::clip_ids()` and `Skin::named` give the corresponding IDs, original labels and durations (last key in seconds across all channels). The game supplies each time, including any loop or hold. For attachments and blends, [sample or edit local poses in draw](luau-reference.md#mix-two-animations). The [single-clip sampling rules](#pickup-pose-v2-one-clip-20) apply independently, starting from local bind TRS on every draw.

Development import profile:

- Use one skin across the indexed primitives of one or more mesh leaves. Keep a common root for the joints and any attachment nodes. Use local TRS. The joint hierarchy determines the pose, including transformed ancestors. Ignore the mesh leaf's placement for skinning. Give animated transforms to the rig. Use source-space POSITION bounds, metres, +Y up and +Z facing. AX remaps joint slots and FLOAT MAT4 inverse binds together to parent-first order. Omitted inverse binds mean identity.
- Use dense views, unsigned byte or short VEC4 `JOINTS_0` and FLOAT VEC4 `WEIGHTS_0`. An optional matching `_1` pair is scanned too. Ignore zero weights before resolving indices. Require one to four distinct nonzero influences, positive and summing to one within 1e-6. Never truncate or renormalize.
- The example has two named animations. A rest-only skeleton works without a clip. Target a joint or attachment's translation, rotation or scale at most once per clip. Supply FLOAT SCALAR seconds with min/max and FLOAT VEC3 or XYZW VEC4 outputs; STEP, LINEAR (default) and CUBICSPLINE are sampled directly. Keep incoming/value/outgoing vectors for each cubic key. Each use of a shared sampler expands into a separate track. Expanded tracks must fit in host memory and the cartridge's resident pool. Materials follow the approved [glTF material profile](adr/0003-rendering-and-shader-contract.md#ax-gltf-material-profile) and share its [material variant selector](luau-reference.md#use-a-blender-material). No morphs, inferred collision or key reduction.

The exporter checks consumed accessor layouts and samples, not general glTF validity. POSITION bounds must match the vertices, optional index bounds must match the indices, and animation input min/max must match the first and last times. It does not compare optional animation output bounds with the keys. In an untextured skin, an unused accessor can refer to a missing bufferView without affecting the ROM. Textured skins also check unused accessor references and extents. Both containers check all declared bufferViews for range and overlap.

The [v12 packer](adr/0004-cartridge-budget-and-export.md#compressed-presentation-meshes-42) also accepts target 6 for this pair. Use v2 vertex, index and joint data with two differences: replace the single ID with two records (`u16` UTF-8 byte length, name, binary32 duration), and store two `u8` channel counts per joint followed by the two channel lists in order. One hierarchy and one set of inverse binds. Admission checks both lists and durations, even for an unplayed clip. The rotating rig uses the same 16-byte packed position and skin rows for both clips. Joint names use the optional [label block](adr/0004-cartridge-budget-and-export.md) before the binds. The mesh upload is unchanged.

Run `cargo test --locked --release -p ax-core --test console skinned_gltf -- --nocapture --test-threads=1`. The [fixture and oracle](../tests/support/skinned.rs) check input and whole-ROM SHA-256 on the normal test path. Add `--include-ignored` after `--` for offscreen GPU checks. By default the test releases its temporary files. To keep the sources, exports, reports and raw frames, set `AX_RIG_OUT` to a new directory on the same volume as your temporary directory. Compare the hashes across Windows and Linux, not GPU timestamps or exact pixels across adapters.

Two white squares mark the rigid tip and four-weight patch. Compare pose centres against the independently rounded position grid within 0.000002 m and all bright pixel centroids within 1 px, at both sizes. One view turns around (0.125, 0) by π/4 radians per second with a local STEP jump at 0.75 s. The other scales about that pivot and follows two cubic arcs with equal endpoint values and opposite slopes: displacement `slope × interval × u × (1−u)` over 0.5 and 2 seconds. Check bind, interior samples, either side of the jump, endpoints and clamping. Wrong clip, omitted binds and redistributed weights must each miss the affected marker by more than 5 px. Compare the confirmed result with no draw and require zero live charges after unload.

## pickup-skin-v1: textured animation (#320)

Use the [skinned profile](#two-named-clips-from-gltf-or-glb-278). Choose the [material and PNGs](#pickup-import-v1-static-gltf-and-glb-318) per primitive. Vertex attributes may share a view with `byteStride`. Keep each embedded image in its own non-overlapping view. Supply distinct surface and influence accessors. The same image, sampling, emission and path restrictions apply. Use `nil` for the imported material or supply a replacement table before the clip ID and seconds.

```luau
ax.mesh(0, 0, 0, nil, "clip-1", 2)
```

The [development record](adr/0004-cartridge-budget-and-export.md#compressed-presentation-meshes-42) welds complete rows before packing the surface and joint influences together. The Console binds the image array and palette together. At each vertex, transform T by the weighted linear basis and N by its inverse transpose, adjusting handedness for reflection. A singular blend has no inverse; the existing face-normal fallback applies for a collapsed normal. UVs and colors remain attached to the vertex. No animation in gameplay or collision.

Run the portable check above on both hosts. It requires repeated exports from both containers to match one fixed ROM digest, checks the edited digest, independently reads all rows, layers, binds and keys, and rejects corrupt records even with repaired checksums. Run this additional Windows Vulkan check in a new directory:

```sh
cargo build --locked --release --bin ax-devkit --bin ax-console
python -B tools/test_gltf_material.py "$TMPDIR/pickup-skin-v1" --skin
```

Both seats swap clips after the pickup. At 1 s of Slide (2 s), half weight on a child translated to −0.25 m with inverse bind −0.125 m gives X −0.1875 m relative to rest. Root Z scale 2 changes the normal to normalized (0, 0.6, 0.4). At 2 s of Turn (4 s), a quarter turn about +Z and translation give (0.25 − y, x, z). Freeze both full frames and the one-texel edit before capture at each size. Apply the #43 HDR and display tolerances above without masking. Require disjoint wrong-clip coverage in each view, reject bind-space and inverted normal controls, and compare the exact changed footprint with all other pixels unchanged. Check the moved ROM with `run`, `draw` and `check-texture`, one retained mesh upload, 256 palette bytes per frame and zero live charges after unload. This does not qualify general glTF selection, mips, GPU compression or collision proxies.

## bitmap-hud-v1: Console display pass (#21)

Run from the checkout with a Vulkan or DX12 adapter and a new output directory. No window is opened.

```sh
cargo test --locked --release -p ax-graphics
AX_HUD_OUT="$TMPDIR/bitmap-hud-v1" cargo test --locked --release --bin ax-console presentation::bitmap:: -- --ignored --nocapture --test-threads=1
cargo build --locked --release --bin ax-console --bin ax-devkit
python tools/hud_check.py "$TMPDIR/hud-edges"
```

The [split-view check](../tools/hud_check.py) exports each case and compares both complete Console `check-texture` frames (640×256 and 768×320). At 640×256, logical bottom 13 excludes row 100, top 13 includes it, and bottom 14 retains it. Left and right clips meet at local x=7.5. Both the 200-unit and two-billion-unit sprites change texel at local x=100; moving the latter left one unit moves the transition to 99. Clip, destination and internal texel edges are projected during CPU frame preparation, outside `hud.encode_ns`.

The [reference entry and independent oracle](../apps/console/presentation/bitmap.rs) use the ordinary exporter, ROM admission, read-only Game draw and Console texture sink. This entry draws no geometry over the scene clear. The existing rectangle receipt is not a GPU layer. During `draw()`:

- Start in view-local target pixels. Optionally call `ax.canvas(width, height)` once to fit the remaining sprites and text. The renderer splits the same HUD command list at that point and clips each part separately. With `"uniform"`, fit to the smallest local cell and center within the actual view. [Canvas](../crates/ax-graphics/src/canvas.rs) centers the largest fitting integer scale by default, fitting fractionally below 1×. [Fractional fit](console.md#window-size-and-scaling) also permits noninteger enlargement. Its `pointer` inverts that offset and scale, excluding bars and other views. The bars can show the scene and earlier HUD elements.
- `ax.sprite(id, sx, sy, sw, sh, x, y, width, height, rgba, clip)` scales a nearest region to a top-left destination. Coordinates are integers, sizes positive, tint straight linear RGBA8 packed red first (white: `4294967295`). Bundled 4×3 sRGB atlases 1 and 2 have white at (1,1) with alpha 255 and 128 respectively, opaque gray at (2,1) and magenta guard texels elsewhere.
- `ax.text(font, string, x, y, rgba, clip, align)` selects a bundled or [cartridge face](luau-reference.md#draw-a-bitmap-font-or-inline-icons). Font 1 keeps digits drawn at 2× from 3×5 ink cells, blank space and a hollow replacement box. Font 2 shares the 8×8 DevKit face for printable ASCII, including letters and punctuation, with `?` for unsupported scalars. The built-ins advance eight units. A line feed starts another line. Authored glyphs use the same nearest atlas and clipping as sprites. Both calls copy an optional half-open `{left, top, right, bottom}`. Empty clips paint nothing. Missing handles and invalid source regions increment frame diagnostics per affected quad and skip only that quad.

A shared screen uses the whole target. Split screens use vertical strips with edges at `floor(i × width / views)`. Mesh passes reuse a scratch target as wide as the widest strip. A scissor trims the spare column for narrower strips. HUD canvases use each strip's exact bounds.

Each view shares [40,000 work units](console.md#check-the-final-draw-without-a-display) between Luau and recorded commands. A shadowed light costs one extra unit. Each sprite or text scalar costs four, including spaces, line breaks, clipped quads and missing handles. A separate `ax.text_size` scan also costs four per scalar. The CPU receipt still allows 32 rectangles. Each quad counts as two triangles for frame admission. One display pass follows tone mapping, with linear premultiplied source-over in submission order. Only consecutive matching texture and scissor runs merge. The first valid HUD submission charges the three textures once (25,952 bytes each in resident and planned graphics, 107 aligned upload rows temporary); the scene holds them until teardown. The frame plan reserves CPU capacity per quad. The upload packs the 4-byte indices for visible sample columns and rows before the 52-byte instances. Charge one instance for each valid submission before rounding or scissoring, even when a tiny sprite covers no pixels. `hud.planned_bytes` reports that charge and `hud.instance_bytes` the visible upload. Display accounting covers the indices on the CPU, in staging and on the GPU, plus any padded readback and PNG packing. The separate admission check refuses one byte short in each pool before submission, then retries at capacity.

Compare every top-down BGRA8 sRGB pixel in `frame-1.raw` (640×480, 2× with 60-pixel bars) and `frame-2.raw` (240×135, 0.75×) with the corresponding `expected-WIDTH.rgba` after channel swap. Allow ±1 display code for RGB conversion and rounding, exact opaque alpha. Swapping blue and green or removing the text clip must each fail the base reference at both sizes and pass its own. `report.json` records actual batch and byte counts. Each size has one observation without warmup, first upload then retained reuse.

When Game submits HUD quads, `hud.encode_ns` covers CPU encoding after upload preparation. It includes the HUD, any display-stage [Screen effect](screen-shaders.md), fallback upscale and host overlay. The HDR stage runs earlier. `hud.gpu_ns` covers the same passes when at least one HUD batch draws and valid GPU timestamps are available. Otherwise it is null. With no HUD quads, the report omits `hud` even if a display effect runs. Check `screen` for the effect passes and frame-level `gpu_ns` for total GPU time when available. These observations set no performance threshold.

## Reproduce and compare

For the internal `sphere-v1` calibration only, run these commands from the repository root on a graphics host. The ignored test needs a GPU.

```sh
git rev-parse HEAD
cargo test --locked --release -p material-inspector --test roughness -- --ignored --nocapture
```

Keep the output with the source revision, OS, CPU, power policy and driver. Use the same cart/assets, camera/tick, adapter/backend, resolution/MSAA, build profile and warmup for comparisons. Report CPU submission separately from GPU timestamps. Keep raw samples; p50/p95/p99 use nearest rank. Treat a missing timestamp or unsupported adapter as **NOT RUN**, never zero. No cross-machine speed comparisons. Record resource bytes with their source (logical payload, allocator or device observation); do not call a payload sum peak VRAM. Separate process-first pipeline creation, warm reuse and driver-cache state; a new process does not guarantee a cold driver cache.

Attach each run to its feature issue using these fields (use `NOT RUN: reason` for missing measurements):

```text
scenario/version, source revision, cart or fixture, build profile/toolchain
OS, CPU/power policy, GPU/backend/driver, hardware profile, resolution/MSAA
camera/tick/seed, warmups/samples, control, oracle/tolerance, observed result
CPU submission and GPU duration p50/p95/p99 (units; raw sample attachment)
live/peak/transient bytes (accounting source), pipeline cold/warm and cache state
```

The historical captures in [PR #122](https://github.com/nethercore-systems/nethercore-ax/pull/122) are archived in the [captures folder at 6bb59b6f](https://github.com/nethercore-systems/nethercore-ax/tree/6bb59b6f06fe6d57b6a50a0158759788103d767c/fixtures/material-inspector/captures). They show a two-draw override and reset in the internal inspector. They establish no numerical BRDF accuracy, speed or visual sign-off for the current Console. Report new measurements on the issue for each workload.

Use #3 for host calibration and the named #40 profiles for published hardware performance comparisons. Repeat on available integrated, discrete and handheld-class hardware. Absent profiles, live/peak/transient accounting, cold-cache control or device timestamps are gaps, not passing results. An optimization needs a matched image and before/after distributions on the same profile. No budget or optimization is proposed by this fixture.
