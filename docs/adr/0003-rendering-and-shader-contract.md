# ADR 0003: A host-owned forward renderer with programmable materials

**Status:** Owner-specified architecture for [#60](https://github.com/nethercore-systems/nethercore-ax/issues/60). Design direction, not shipping support, measured limits or the M8 compatibility freeze. This supersedes the fixed-only shader policy, not the rollback boundary in [ADR 0001](0001-rollback-boundary.md).

AX is a programmable fantasy console, not a hardware emulator or a general-purpose graphics API. A cart submits immutable meshes and materials by value for the current frame. It can change one material property without writing a pipeline. The Rust host owns wgpu, WGSL modules, transforms, passes, resources, submission and presentation. Bindings, buffer layouts, light lists and backend capabilities are not cartridge handles.

## Standard frame

Shade opaque, masked and transparent geometry forward in a linear HDR scene. Bin point and spot lights into 3D view-space clusters on the CPU; directionals can be global. Use the relevant lists for transparent fragments as well as opaque ones. A large triangle must not acquire a whole object's lights. A plain forward implementation is a useful timing/image control, not a second shipping architecture. No deferred G-buffer. GPU binning or a depth prepass needs profiling evidence.

Support unlit and one metallic–roughness PBR model, flat and smooth shading, opaque, masked, alpha-blended and additive draws. Define depth writes, sorting and shadow cast/receive by mode. Coverage tests and vertex deformation must agree across applicable color/depth/shadow passes. Keep native MSAA off/2×/4× as target capabilities: qualify attachment combinations and report actual mode/fallback. Preserve radiance above 1 through scene lighting, resolve as needed, optionally bloom, then tone map for display. Internal HDR is required; an HDR monitor is not. HUD/text stay out of scene exposure and bloom. TAA is not required.

## Standard material

Use Trowbridge–Reitz GGX, height-correlated Smith GGX visibility, Schlick Fresnel and Lambert diffuse with the non-metallic diffuse share. Square perceptual roughness for the microfacet parameter. Dielectric `F0 = 0.04 × specular`; interpolate from that value to linear base RGB by metallic. Stabilize specular with a roughness floor and normal-variance filtering; the exact filter and numerical floor need testing. Roughness-filtered environment maps supply reflections; indirect diffuse supplies ambient illumination. Bake-time capture/prefilter for an immutable sky stays in scope. No competing Blinn–Phong or alternate standard PBR workflow.

| Optional slot | Interpretation | When omitted |
| --- | --- | --- |
| Base color RGBA | Decode RGB from sRGB; A is linear opacity. Multiply in linear space by base RGB and opacity factors and, when enabled, vertex RGB and A. | White RGB and alpha 1; missing/disabled vertex color is also white. |
| Material ORME | Linear R = AO, G = perceptual roughness, B = metallic, A = emission mask. Each multiplies its factor. | Multiplicative identity in each channel; no physical white texture need be allocated. |
| Normal | Linear tangent-space direction. Transform using the handed tangent basis; never sRGB-decode. | Use the geometric/interpolated surface normal; a flat tangent normal points along local +Z. |

Constant defaults: white base, opacity 1, AO 1, roughness 0.8, metallic 0, dielectric specular intensity 1, emission strength 0. A metal map with a zero factor remains nonmetallic; use a factor of 1 for an unscaled authored channel. Standard emission is evaluated linear base RGB × mask × strength. Surface code may instead return arbitrary HDR RGB. Baked AO modulates indirect diffuse, not direct light or emission; any indirect-specular approximation must be separately justified. No specular map, clearcoat, anisotropy, subsurface scattering or transmission in the launch material.

glTF is interchange, not the AX payload. Preserve conventional ORM ordering. Combine AO with roughness/metallic only when UVs, transforms and sampling agree or when explicitly baked. An independent multicolor emissive image cannot generally be encoded by an albedo-colored mask. Preserve it by a faithful conversion or a supported programmable material; otherwise give a source-specific diagnostic. Never silently tint it, discard it or use opacity for it.

## Permanent shader domains

Hook names below explain roles; they are not frozen signatures or file syntax. All hooks are optional where a standard draw exists. Defaults require no custom code.

| Domain | Cartridge describes | Host retains |
| --- | --- | --- |
| Surface | `vertex`: object-space position, normal/tangent, UV, color, custom varyings; `surface`: start from the fully evaluated standard material (`default_surface`) and edit albedo, normal, roughness, metallic, specular, occlusion, HDR emission or alpha. | Skinning/transform ordering, projection, culling, lighting, shadows and draws. Require conservative displacement bounds or a documented conservative fallback; pass the same deformation and cutout evaluation to shadows. |
| Canvas | Optional `vertex` and `fragment` for sprites, tilemaps, UI, text, particles and procedural 2D shapes. Supply position, UV, color, declared textures, time and typed parameters. | Submission, clipping, projection, batching, blend state and composition. A sprite with no hooks follows the existing bounded 2D path. |
| Screen (later) | `screen` reads a completed viewport color plus declared inputs. Expose screen UV, pixel position, dimensions, time and parameters. | Explicit stage ordering, HDR vs display color, resolves, targets, synchronization and compositing. No user render graph. |

Define a read-only, stage-specific interface table before publishing each domain: UV and pixel origin, local/world position, normal/tangent basis, view direction, screen UV, time, material vs instance values, varyings and legal derivatives. Surface outputs need an explicit normal space; the helper and custom code must agree. Later `light` may customize a single direct-light contribution. AX selects and accumulates lights; its contract must say who applies attenuation and visibility **once**, and keep indirect light and emission outside the per-light loop.

Reserve scene sampling by explicit declaration only. The starting candidate for transparency is a completed opaque+masked snapshot before transparent draws; it is not the live framebuffer. A screen pass's ordinary previous-stage color does not require this separate capability. Define availability by stage, snapshots per viewport, depth range/direction, UV origin, HDR/display encoding, MSAA color/depth resolve and missing-input behavior. Verify no extra copy/resolve for an undeclared input and no attachment feedback or gameplay readback. Exact compositing stages are still open.

## Shader assets and trust boundary

Reusable shader assets declare their domain, public interface version, typed defaults, optional editor metadata and auxiliary textures. Share declarations/reflection across domains. Support scalar, vector, color, integer, boolean and texture parameters; scopes include shared material and per-instance overrides. The host resolves handles and owns packing, alignment, binds and uploads. An editor must generate controls from the same schema the runtime validates. No guest bindings, descriptor sets or push constants.

Compile restricted WGSL at build time where possible and validate again on untrusted load. Use wgpu/Naga for WGSL; AX generates entry points and checks permitted structure/IR by stage. Math/noise, declared samples, branches, provably bounded loops, helpers, supported derivatives and interpolants are candidates for admission. Reject guest resource bindings, arbitrary buffers, storage writes, atomics, compute entry points, unbounded control flow and arbitrary render targets. Diagnose the original source location and recover without corrupting the last usable state or the next load. A cache is not a trust boundary.

Account for nested loop products, transitive helper calls, samples, parameters, textures, interpolants and worst-case per-light work. At runtime also bound compilation/variant churn, queued draws, fragment workload and memory. Test refusal and recovery. Portable static validation cannot guarantee bounded GPU wall time; publish residual driver/workload risk. No proprietary compiler or requirement for a shader graph editor.

## Determinism and compatibility

Only fixed-tick Luau and authoritative host state determine gameplay. Presentation may derive time from the corrected simulation tick; a separate cosmetic clock must never reach gameplay. Runtime material updates are one-way from allowed host/VM values. On rollback discard or reconstruct invalid predicted draws/effects/parameter values from corrected samples; reuse validated immutable assets where safe. Unload invalidates cart-owned handles, jobs and caches. GPU state never enters VM snapshots; displaced vertices never implicitly move collision shapes. Compare confirmed state with draw disabled/throttled/uncapped; GPU pixels may differ within documented tolerances.

Version AX **source-level domain contracts** independently of wgpu/Naga, generated WGSL, cluster layout, cache binaries and internal passes. A cart targets the supported contract for its domain, not a driver. Within a supported version preserve hook semantics, defaults, spaces and parameter interpretation; incompatible semantics need a new version, not silent reinterpretation. Recompile source or regenerate trusted internals without changing the cart contract. Diagnose unsupported versions/capabilities at build/load before submitting GPU work. Qualify on named Windows/Linux backends; do not promise bit-identical GPU output or untested platforms. The supported version window and hardware floor belong to the owner's evidence-backed release decision, not this ADR.

## Alternatives, evidence and revisit points

The old fixed-only rule kept carts simple but ruled out water deformation, palettes and other material effects. Keep its no-code path; do not expose raw vertex/fragment entry points, arbitrary compute, buffer access or render graphs. Clustered forward serves transparent draws without a deferred G-buffer. Do not expand this decision into ray tracing, dynamic GI, SSR, TAA or GPU-driven gameplay. Retro techniques should use the existing hooks first; propose a narrow versioned extension only for a demonstrated gap.

Open until measured: cluster grid and light/overflow budgets; shadow lights/atlas; resource, sampler, parameter, loop, operation and varying limits; environment formats/resolutions; exact AA filter, tone mapper, bloom, depth prepass and GPU binning; exact hook/asset syntax, gameplay names, internal layouts/binding strategies and detailed screen stages. Use [the rendering suite](https://github.com/nethercore-systems/nethercore-ax/issues/72) and named hardware from [early qualification](https://github.com/nethercore-systems/nethercore-ax/issues/40); [the compatibility decision](https://github.com/nethercore-systems/nethercore-ax/issues/38) alone freezes supported claims. Lack of measurements is not an architecture change or a passing result.
