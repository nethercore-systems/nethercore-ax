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

Only `sphere-v1` runs now. Other rows are **NOT RUN** until their feature and fixture exist. For future image comparisons, pin resolution, mask, numeric tolerance and a discriminating negative control with the fixture *before* collecting results; don't fit pixels or tolerances to a driver capture. Record a human visual verdict separately.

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
