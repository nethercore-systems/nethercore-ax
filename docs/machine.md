# Machine specification

Read the [AX design philosophy](design-philosophy.md) for the boundary between console mechanisms and game policy. Accepted design, measured support and unresolved API questions are distinct.

[ADR 0029](adr/0029-production-applications.md) defines the two production applications: Nethercore AX Console (`ax-console`) and Nethercore AX DevKit (`ax-devkit`). AX Core is their shared internal runtime library. This is the distribution target, not a claim that migration is complete.

## Cartridge capacity (hard limit)

The complete, optimized, packaged and losslessly compressed ROM is limited to **16 MiB (16,777,216 bytes)**, including code, shaders, assets, metadata, game data and container overhead. Source project size is unrestricted. Aim for **1–8 MiB** for ordinary arcade games; that is guidance, not a minimum or maximum. The [export contract](adr/0004-cartridge-budget-and-export.md) defines automatic conversion, size reporting and rejection. This distribution ceiling does not change any runtime pool.

For development, use a short AX header and a separately versioned, length-delimited bitcode manifest. [ADR 0004](adr/0004-cartridge-budget-and-export.md#development-cartridge-framing) gives the proposed script-only bytes and admission order. Check actual file length first. Exactly 16 MiB passes size only: reject malformed input even within budget, bound counts and lengths before decoding records, and reserve resources before allocation or expansion. Framing grants neither code trust nor host services.

For [structural checks without Luau](adr/0004-cartridge-budget-and-export.md#structural-checks-without-luau), call `ax_core::cartridge::check_structure` and read `ax_core::cartridge::LIMITS` from the same AX revision. The report includes planned output costs and counts deferred Texture jobs. Play still requires full admission.

[ADR 0015](adr/0015-generated-assets.md) treats checked-in generated assets as ordinary export inputs. Release builds verify freshness without running project scripts.

## Asset Generator Budget

Generation, native setup, linked Game modules and `init` share **25,096,000 work units per cartridge load**. Generation pays for planning, compiler setup, VM startup, execution and output transfer. A shared job costs the same on a cache hit as on first use. [Check the whole load](console.md#load-cost) with the intended roster and starting saves.

Generation has **64 MiB peak temporary memory**, including up to **32 MiB for the generator VM**. The isolated compiler keeps its own process safeguard. AX charges declared output pixels to resident memory. Buffer headers and guest scratch count against the VM limit. Reserve space in resident memory for one extra copy of the largest distinct job during transfer. Planned graphics counts each distinct output once. The [launch allowance](https://github.com/nethercore-systems/nethercore-ax/issues/354#issuecomment-8179517337) includes any host scratch still live during generation. Ordinary Console scratch stays at 32 MiB. Offline baking uses its own host safeguards.

## Provisional machine targets

The [development profile](https://github.com/nethercore-systems/nethercore-ax/issues/639) includes the [21 December work and frame rate targets](https://github.com/nethercore-systems/nethercore-ax/issues/40#issuecomment-7905504697). Representative hardware measurements and the compatibility freeze remain open.

| Resource | Target |
|---|---|
| Mutable Game memory | 8 MiB per Luau VM |
| Generation, native setup, linked Game modules and `init` | 25,096,000 work units in total |
| Observation | 10,000 work units |
| Update | 25,000 work units per tick, including each resimulated tick |
| Draw | 40,000 work units per view |
| Collision scratch | 1 MiB of reusable native storage. Result tables use the Game heap. |
| Decoded immutable assets | 512 MiB |
| Game graphics | 512 MiB |
| Simulation | Fixed 120 Hz. Repeat only updates during correction. |
| Presentation target | Prefer 120 FPS and cap at 120. Sustain at least 60 FPS. Allow brief drops toward 30 FPS under exceptional pressure or recovery. |
| Prediction | 100–150 ms |
| Players | 1–16 |
| Resolution | Variable |
| Platforms | Windows and Linux first; macOS later |

Cartridges choose how to spend each pool. Prefer direct accounting over object quotas. Document the reason for each host or format limit. Measure retained assets separately from peak decode and upload memory. Rollback history belongs to the host. The approved graphics profile excludes screen output, depth, HDR, swapchain and other resolution-dependent host costs. Device limits and safe allocation still apply. Preserve the scene and layout at equal aspect from 720p to 4K.

After a successful GPU upload and drain, release CPU copies of texture pixels, vertices and indices. Retain compact bounds for ordering and shadow projections. A screen-space work estimate must never reject a game or lower its rendering resolution. Prepare inline rig storage before Game startup. If a rig cannot be separated within available memory, keep its original allocation charged and visible in the [Console report](console.md). Resize, draw and rollback use the installed assets. A new graphics installation needs the exact cartridge again.

## Accepted architectural constraints

These constraints come from the product brief. [ADR 0001](adr/0001-rollback-boundary.md) records why rollback belongs to the host; it does not select a snapshot algorithm.

- **One authority: Rust-hosted Luau simulation.** At a tick boundary feed ordered, quantized player inputs, deterministic APIs and immutable cartridge data into the simulation. `init()` initializes authoritative state once; thereafter only the fixed `update()` tick may change it. `draw()` cannot. No wall time, render delta, local player identity, device order or network arrival order as gameplay inputs. Deterministic primitives and spatial queries, not a general physics engine.
- **Rollback is a host responsibility.** Checkpoint the complete supported VM state *and* authoritative host state (including RNG and allocator state as needed, **not** a collision world: mutable gameplay and physics state belongs to Luau; dynamic collision indices are disposable, as specified in [ADR 0007](adr/0007-deterministic-collision.md)). On correction, restore before the first wrong input and replay to the present. No developer save/load functions. A same-instance snapshot can be pointer-bearing: it is not a wire format or a cross-machine equality oracle. Compare canonical logical state at matching confirmed ticks.
- **Three distinct domains.** Simulation owns mutable state. Read-only IDs refer into validated assets and compiled scenes; no GPU handles or mutable asset caches in snapshots. Presentation reads simulation outputs, can interpolate at any frame rate, and owns GPU/audio/UI state. Do not feed it back into gameplay; reconcile predicted effects so rewinds do not double-play sounds or spawn duplicates. Test with rendering disabled, throttled and uncapped.
- **Narrow console API.** Rust/wgpu owns the GPU and the ordinary no-code path for meshes, unlit and standard GGX materials, lights, sprites and text. Sprites and text support optional [Canvas vertex and fragment hooks](canvas-shaders.md). Optional [Screen shaders](screen-shaders.md) process each resolved HDR scene before bloom and each tone-mapped view with its Game HUD before host overlays. Optional [Surface and direct-light hooks](surface-shaders.md) edit evaluated imported finishes and their response to individual lights, with host-managed visibility, clustering and accumulation. [Load-time textures](texture-generation.md) have a runnable development probe. The current kit supports imported images and built-in rendering. [ADR 0003](adr/0003-rendering-and-shader-contract.md) defines the rendering contract, trust boundary and provisional details. Skeletal animation and [optional intact model poses](adr/0020-skeletal-playback.md) remain presentation-side. The game controls timing, local overrides and visibility. Keyboard, mouse and gamepad map to tick inputs; audio is presentation. Initial release requires QOA sample voices, streamed Opus and libxmp-lite module playback through one 48 kHz stereo mixer; [ADR 0005](adr/0005-audio-architecture.md) defines formats, export, rollback and qualification. P2P and eventual player-hosted/dedicated relays carry inputs, not authoritative state. A relay is not anti-cheat.

[ADR 0022](adr/0022-shader-starter-looks.md) shows the water, matcap and stepped-lighting targets for three separate shader lessons.
- **Game is one host-selected profile.** [ADR 0008](adr/0008-luau-first-applications.md) defines Game, Editor and System applications on one native host. The cartridge constraints above apply to Game. Neither a script nor a manifest grants host privileges. The [Console launcher](../README.md#open-nethercore-ax-console-on-windows) runs bundled System code, not cartridge code. Starting or resetting a game creates a separate Game instance.
- **The AX DevKit editor is a Luau application under the Editor profile.** Workshop uses AX rendering and the shared Luau UI for its hierarchy, viewport, inspector and asset list. Use the same validated glTF import, baking and compilation services from tools without a GUI. Preview a separately admitted Game instance; diagnostics never grant mutable gameplay access. Bake authoring hierarchy/transforms and typed properties to immutable queryable records. Minimal built-in node/shape types only; no mandatory runtime scene graph, ECS, entity framework, visual scripting or material graph. External IDEs edit ordinary Luau source.
- **Trust neither cartridge nor peer.** Reject invalid versions, lengths, offsets and references before allocation or decode; bound decompression, VM work, host calls, queues and GPU submissions. Deny ambient host capabilities. Do not feed arbitrary third-party bytecode to Luau; the [upstream sandbox guidance](https://luau.org/sandbox/) assumes compiler-produced bytecode. Authenticate the compiler output or compile bounded source locally. A wall-clock watchdog protects the machine; it must not decide gameplay outcomes.

[ADR 0010](adr/0010-application-lifecycle.md) defines who starts an app, which services it receives and how Editor events and teardown are ordered. [ADR 0013](adr/0013-playtest-isolation.md) runs playtests in a separate Console process, in its own window first. A later editor panel may display that same Game instance; there is no in-process fallback.

[ADR 0021](adr/0021-workshop-layout.md) describes the target layout for Workshop, the editor in DevKit. [Workshop (#58)](https://github.com/nethercore-systems/nethercore-ax/issues/58) also names the example project used to verify that an edited scene plays as saved.

[ADR 0011](adr/0011-document-transactions.md) makes one authoring edit atomic within one project document. Rust validates the candidate and its revision; undo restores document data, not UI state. Saving is a separate operation.

[ADR 0019](adr/0019-editor-jobs.md) makes the Editor host own import jobs. Closing a panel detaches its observer; cancellation and publication are serialized.

[ADR 0025](adr/0025-editor-tool-consent.md) limits project-tool discovery to data and binds execution consent to an exact tool and its operations.

[ADR 0012](adr/0012-shared-luau-ui.md) gives Game menus and Editor controls the same Luau layout and navigation model. The application owns values and selection; the UI retains focus and pointer capture. Painting never activates a control.

[ADR 0014](adr/0014-offline-modules.md) resolves vendored Luau modules offline. Imports do not grant capabilities; Game packages contain only reachable Game modules, their entry point and admission metadata.

## Gameplay and multiplayer interoperability

Cartridges implement exactly `init()`, `update()` and `draw()`. The host schedules them and handles rollback; games own their menus, entities and rules. [ADR 0006](adr/0006-gameplay-lifecycle-and-multiplayer.md) defines the versioned manifest, immutable session context and optional match result. Results leave the host only after the originating tick is confirmed. Open-ended games and offline sessions need no platform service.

[ADR 0023](adr/0023-player-save-slots.md) admits up to 64 KiB of game-versioned progress per player before initialization, up to 1 MiB for 16 players. The [Windows launcher](console.md#local-progress-on-windows) binds profiles to local seats for the exact cartridge. [Private rooms](peer-input.md#how-the-room-connects) share full starting saves and agree on the same ordered values before Game starts. Only the local owner writes confirmed requests from [update](luau-reference.md#save-progress-in-update).

[ADR 0028](adr/0028-cpu-player.md) selects one CPU-only command on Nethercore AX Console and a bounded, versioned receipt for same-build reproduction. See [current commands](console.md) for the implemented subset. Recording, replay inspection and media capture are not implied.

### Deterministic Luau

Use the [Game profile](luau-profiles.md), [author guide](luau-reference.md) and [lifecycle checks](core-vm.md#check-game-lifecycle-and-isolation). The [cross-host Pickup runs](core-vm.md#replay-pickup-on-both-hosts) compare confirmed, ordered observations from exported cartridges. A watch accepts an exact signed 32-bit integer and treats both zeros alike. A watch failure identifies the first affected field and tick.

## Player input (working design)

[ADR 0024](adr/0024-logical-canvas.md) defines sprite coordinates, painter order, logical scaling and inverse pointer mapping. Play renders at the resizable window or fullscreen target size. A declared logical canvas controls HUD layout independently of scene resolution.

[ADR 0002](adr/0002-player-input.md) defines the standard controller, native keyboard/mouse bindings and the action sample consumed by gameplay. [ADR 0009](adr/0009-input-prediction.md) selects GGRS for bounded prediction and correction: wait at the limit rather than confirming a guess. Packet widths and limits remain subject to qualification.

## Questions to settle with evidence

| Decision still open | Evidence that decides it |
|---|---|
| Luau embedding/revision, numeric and iteration rules, coroutine/GC/native binding support | Independent Linux/Windows replays, negative controls, defined error semantics and a pinned compiler/VM pair; capture, execution and diagnosis must all agree. |
| Full-copy arena vs incremental snapshots, contents and history retention | Working restore including allocator, aliases, upvalues, RNG and host state; measure dirty workloads, capture, restore, replay tails and peak history before optimizing. |
| Release cartridge encoding, authentication of compiler output, process isolation and quotas | Malformed and oversized fixture rejection, bounded host work, quiescent teardown, identical pack output and resource ledger. |
| Input layout/prediction, excess lateness, relay authentication and disconnect policy | Cross-peer traces and bandwidth under loss/jitter/reordering, measured with 2 and 16 peers; no hidden authoritative relay. |
| Collision numerics/ties, rendering minimums, presentation event policy, scene schema | Reference game traces and real device tests; no API surface without a cartridge use case. |
| Machine limits, performance thresholds and supported hardware floor | Reproducible reference-cart matrix on named hardware; owner accepts, revises or defers each target. |

## Early qualification: M2.5

[ADR 0026](adr/0026-reference-checkpoint-reuse.md) adopts one recycled checkpoint buffer in the reference benchmark. [ADR 0027](adr/0027-defer-hardware-qualification.md) deferred hardware qualification at the original 4 MiB baseline. Compare the current 8 MiB profile against it at 120 Hz. The compressed ROM cap stays at 16 MiB.

Use the [VM snapshot matrix](https://github.com/nethercore-systems/nethercore-ax/issues/8) and [full correction bursts](https://github.com/nethercore-systems/nethercore-ax/issues/12) for development measurements. When representative Windows/Linux machines or reproducible community runs are available, [#40](https://github.com/nethercore-systems/nethercore-ax/issues/40) measures headroom and the working profile for owner review. It blocks supported-hardware claims and the final compatibility decision, not independent implementation.

The early headless duel supplies the workload for this gate; it does not depend on the later playable arena. Repeat qualification with both cartridges on the proposed hardware floor at M8. Asset/GPU budgets remain estimates until decode and rendering measurements exist.

[ADR 0016](adr/0016-text-layout.md) separates bitmap HUD text from scalable labels. [`ax.text_size` and `ax.text`](luau-reference.md#draw-a-bitmap-font-or-inline-icons) share advances, line breaks and fallback glyphs across built-in and authored bitmap fonts. Editor text entry stays separate from Game input.

A match has up to 16 seats. [Each Console](https://github.com/nethercore-systems/nethercore-ax/issues/872#issuecomment-8084812149) supports four gamepads and an optional fifth player on keyboard and mouse if the game allows it. Authors can [cap local players](console.md#players-on-one-console-and-in-the-whole-match) per game or mode. Each mode’s largest declared layout sets its total. All layouts still require the exact count and team arrangement. Qualify four-way split play. Additional views in explicit diagnostic previews do not grant additional devices.

[ADR 0018](adr/0018-camera-views.md) gives the game read-only local slot membership during drawing. It chooses one shared screen or individual local cameras and HUDs. Spectators have no local slots. During draw, [`ax.project`](luau-reference.md#follow-a-world-point-with-a-label) maps a world point to this view’s pixels and returns two nils outside the frustum. Camera projection is separate from the shape used for drawing and hit testing.

## Skeletal rendering baseline

[ADR 0017](adr/0017-spatial-conventions.md) defines world units, axes and transform order for assets, cameras and collision. It adds no deterministic Game math.

Use conventional GPU skeletal skinning with **up to four bone influences per vertex**, including rigid skinning. [ADR 0020](adr/0020-skeletal-playback.md) keeps ordinary clip playback simple; games own time or tick clocks and opt into pose edits, IK or blending. The sampled pose is presentation-only.

## Measurement plan

Test **60 and 120 Hz × 1/2/4/8/16 MiB**, measuring ordinary forward ticks, capture, restore and complete correction bursts. A 100–150 ms late input spans 6–9 ticks at 60 Hz and 12–18 at 120 Hz. Include each endpoint, no-correction control, more than one correction, and allocations/GC. Compare resulting confirmed state with the straight-through trace. Record p50/p95/p99 with sufficient samples, total burst time, peak memory and dirty bytes; measure the scheduler impact, not just the sum of medians. Report host, runner load, build flags, cart/input hashes, player count and seed. Use a moving/colliding arena and a contrasting workload; do not extrapolate from a hot copy. **~0.25 ms per representative simulation tick and ~0.2 ms per snapshot are hypotheses, not measured AX performance.**

## Prior art, not dependencies

Internal Luau rollback research distinguished restoring an arena in the same VM from comparing logical state across peers. Test both: a successful local restore does not establish cross-host determinism. The prototype covered trusted cartridges on Windows with two players, not AX’s qualification matrix.

[Nethercore ZX](https://github.com/nethercore-systems/nethercore/tree/b39531611831d3f7eee08b591daa48cf90fd98bc) is public prior art for separating cartridge tools from the runtime and validating physical controllers. Its WASM ABI and renderer are not AX compatibility targets.
