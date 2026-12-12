# Rendering measurements

Use the [material inspector](../fixtures/material-inspector), Light Room (#53), arena (#33) and Budget Bay (#59). These are test workloads, not new cartridge APIs or machine limits. Freeze the workload and the oracle before taking numbers. A camera, asset, shader, sample count or oracle change gets a new scenario version; don't compare it as the old workload.

| Scenario | Fixed input and matched control | Expected result |
| --- | --- | --- |
| `sphere-v1` (implemented subset) | Inspector's baked unit sphere at the origin, 128×128 linear RGBA16F, 1 sample, no UI. Eye (0,0,4), 38° vertical FOV, light toward (−0.4,0.6,0.7). White metal; change only roughness 0 → 0.05. Then draw unlit with linear RGB (0.25,0.5,1) and turn the light around. | All HDR channels finite. Repeated identical draws match byte-for-byte on one device; roughness change affects at least one RGB channel. Center texel of the unlit sphere equals the supplied color and alpha 1 exactly (binary16-representable); reversing the light changes no unlit texel. Not a cross-driver golden or a test of the whole BRDF. |
| Light Room / PBR and textures | Two sphere instances, fixed camera, one override; marked cubemap, low-poly textured mesh with sRGB and linear swatches. | Reference instance unchanged. Match independent numerical BRDF samples in linear HDR, marked cube face and expected swatch decoding; verify rough reflection broadens and unlit ignores lighting. |
| Light Room / sparse and dense lights | Same fixed geometry and light list; run unculled forward control against clustered forward, including a transparent triangle spanning clusters. | No missing or duplicate light contribution at any sampled pixel; image agrees with unculled control before comparing cost. |
| Light Room / transparency and shadows | Overlap two known colors at ordered depths, then swap order. Mark a cutout and a displaced caster; vary only shadows. | Sample interiors against ordered alpha composition; test shadow mask against projected coverage. Swapping blend order or omitting deformation in the shadow pass must fail. |
| Arena / water and programmable materials | Fixed tick, camera, view and seed; compare known analytic vertex displacement and a constant Surface hook to its standard equivalent. | Markers move to the projected positions; standard-equivalent hook preserves color. Rewinding to the same tick restores the same pose without changing confirmed gameplay. |
| Arena / sprites and cart-driven particles | Scripted tick and spawn count, a clipped quad crossing a marked viewport, one untouched HUD swatch. | Coverage stays inside clip; known interior colors match the blend oracle. Replay restores count and positions, no double spawn; HUD unaffected by scene exposure. |
| Budget Bay / shader limits | Same scene and host-declared test allowance; use valid at-limit and one-over variants, then load the known good variant again. | At-limit admitted, one-over rejected for the named limit, last good scene remains usable; record memory before load, peak and after teardown. No guest-defined ceiling. |

Other rows beyond `sphere-v1` are **NOT RUN** until their feature and fixture exist. For future image comparisons, pin resolution, mask, numeric tolerance and a discriminating negative control with the fixture *before* collecting results; don't fit pixels or tolerances to a driver capture. Record a human visual verdict separately.

## pickup-unlit-v1: ordinary Player (#215)

From the checkout with a visible desktop and a fresh evidence directory outside the checkout:

```sh
cargo test --locked --release --lib game::draw_tests -- --nocapture --test-threads=1
cargo test --locked --release --bin ax-player presentation::retained_installation -- --ignored --exact --nocapture
cargo test --locked --release --bin ax-player draw_receipt_reserves_both_vectors -- --exact --nocapture
cargo test --locked --release --bin ax-player presentation::surface_admission -- --ignored --exact --nocapture  # Windows desktop
cargo build --locked --release --bin ax-export --bin ax-player
python tools/mesh_check.py "$TMPDIR/pickup-unlit-v1"
cd "$TMPDIR/pickup-unlit-v1/base"
```

Set `TMPDIR` to an existing private scratch directory first. For an interactive view, run the built `ax-player window game.axrom --session session.json --ticks 1 --neutral --out view` from `base` using the executable's absolute path. Resize and close the window to finish the receipt. This presents the final confirmed mesh recording, not a live arena. `run` still skips drawing and `draw` still reports only rectangles. No native HUD, physical input, GGX qualification or general tick-selection/capture interface here.

The [regression](../tools/mesh_check.py) exports the ordinary pickup, moves only the ROM, removes the source copy and starts fresh Player processes. Seed 2, local slots 1 and 2, both press then hold. `check-texture` and `check-window` replay the last two completed local recordings (one for a single update) at 640×256 then 768×320, one sample. The latter copies the actual acquired surface before presenting and requires a matching OS size event before the second pair. Both use the same indexed pass, Depth24Plus less/write, linear RGBA16F and tone-mapped sRGB blit. Read `report.json` for adapter, format, frame identity, charges, CPU queue submission and optional GPU encoder timestamps in ns (null = not measured). No warmup; these are individual observations, not performance thresholds. Raw, tightly packed top-down `frame-N.raw` bytes follow the reported BGRA/RGBA order. Compare with `expected-N.rgba`, not a captured golden.

Oracle: two equal side-by-side views, eye (0,0,4) toward −Z, orthographic vertical extent 2 m, depth distances 0–8. At each pixel centre use `abs(x-cx)/0.5 + abs(y)/0.75 < 1`. At tick 0 the first instance (cx = −0.25, z = 1; cyan for slot 1, green for slot 2) covers the later red instance (cx = 0.25, z = 0) throughout the overlap: the mesh relief is only 0.25 m. At tick 1 contact removes only the first instance. Expect 1–0 on tick 1 throughout. Use linear clear (0.024, 0.031, 0.044), binary16 rounding, `c/(1+c)` and sRGB transfer. Allow one byte code per RGB channel for conversion, exact opaque alpha, no excluded pixels. Moving the first instance to z = −1 must reverse occlusion; lowering the top vertex to 0.375 must change upper coverage. Each must fail the unchanged reference and pass its own on both sinks and sizes.

`ax.mesh(x,y,z,rgb)` copies finite binary32 translations in metres and a linear RGB24 factor for the sole validated static mesh, only in `draw`. This development host bounds each view at 32 mesh commands independently of 32 rectangles; it reserves the recording payload before drawing. It reuses the ROM's graphics charge for the original 12-byte positions and 4-byte indices, holding upload staging through the first drain. One frame in flight, one submission per frame. Each nonempty view uses one instanced indexed draw and one group bind; every view has a separate blit bind. The same scratch color/depth pair is cleared per view. The ledger estimates 12 bytes per view pixel, one 4-byte output per target pixel, uniforms, instances and optional timestamp resolve, separately from temporary copies and mapping. These are logical payloads, not driver allocations, swapchain depth or peak VRAM. To bound hostile overdraw before submission the host refuses more than 2³⁰ triangle × view-pixels per frame, assuming full coverage. This conservative development guard is not a machine limit or GPU deadline. No display is opened in ordinary CI.

The CPU `draw` receipt retains the temporary charge for both command vectors until the views are dropped, even though only rectangles are serialized. The Player admits the whole frame before configuring or acquiring a surface. Its output stays charged between redraws; a resize reserves the replacement alongside the old output until configuration, while same-size reconfiguration reuses the charge. The Windows pressure test leaves one byte too little, then retries at capacity using only the two small sizes above.

## Reproduce and compare

From the repository root on a graphics host:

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

For the existing inspector's two-draw override and reset controls, see the [matched captures and reproduction in PR #122](https://github.com/nethercore-systems/nethercore-ax/pull/122). Those captures do not establish numerical BRDF accuracy, speed or visual sign-off. Attach later results to their fixture owners' issues; the matrix itself isn't a renderer release gate.

Use #3 for host calibration and the named #40 profiles for published hardware performance comparisons. Repeat on available integrated, discrete and handheld-class hardware. Absent profiles, live/peak/transient accounting, cold-cache control or device timestamps are gaps, not passing results. An optimization needs a matched image and before/after distributions on the same profile. No budget or optimization is proposed by this fixture.
