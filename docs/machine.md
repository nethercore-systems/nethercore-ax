# Machine specification

Read the [AX design philosophy](design-philosophy.md) for the boundary between console mechanisms and game policy. Accepted design, measured support and unresolved API questions are distinct.

[ADR 0029](adr/0029-production-applications.md) defines the two production applications: Nethercore AX Console (`ax-console`) and Nethercore AX DevKit (`ax-devkit`). AX Core is their shared internal runtime library. This is the distribution target, not a claim that migration is complete.

## Cartridge capacity (hard limit)

The complete, optimized, packaged and losslessly compressed ROM is limited to **16 MiB (16,777,216 bytes)**, including code, shaders, assets, metadata, game data and container overhead. Source project size is unrestricted. Aim for **1–8 MiB** for ordinary arcade games; that is guidance, not a minimum or maximum. The [export contract](adr/0004-cartridge-budget-and-export.md) defines automatic conversion, size reporting and rejection. This distribution ceiling does not change any runtime pool.

For development, use a short AX header and a separately versioned, length-delimited bitcode manifest. [ADR 0004](adr/0004-cartridge-budget-and-export.md#development-cartridge-framing) gives the proposed script-only bytes and admission order. Check actual file length first. Exactly 16 MiB passes size only: reject malformed input even within budget, bound counts and lengths before decoding records, and reserve resources before allocation or expansion. Framing grants neither code trust nor host services.

[ADR 0015](adr/0015-generated-assets.md) treats checked-in generated assets as ordinary export inputs. Release builds verify freshness without running project scripts.

## Provisional machine targets

The [19 December working profile](https://github.com/nethercore-systems/nethercore-ax/issues/639) sets development budgets. Representative hardware measurements and the compatibility freeze remain open.

| Resource | Target |
|---|---|
| Mutable Game memory | 8 MiB per Luau VM |
| Load, init and observation | 10,000 work units each |
| Update | 15,000 work units per tick, including each resimulated tick |
| Draw | 25,000 work units per view |
| Collision scratch | 1 MiB of reusable native storage. Result tables use the Game heap. |
| Decoded immutable assets | 256 MiB |
| Game graphics | 256 MiB |
| Simulation | Fixed 120 Hz; rendering independent, uncapped by simulation |
| Prediction | 100–150 ms |
| Players | 1–16 |
| Resolution | Variable |
| Platforms | Windows and Linux first; macOS later |

Cartridges choose how to spend each pool. Prefer direct accounting over object quotas. Document the reason for each host or format limit. Measure retained assets separately from peak decode and upload memory. Rollback history belongs to the host. The approved graphics profile excludes screen output, depth, HDR, swapchain and other resolution-dependent host costs. Device limits and safe allocation still apply. Preserve the scene and layout at equal aspect from 720p to 4K.

After a successful GPU upload and drain, release CPU copies of texture pixels and GPU-only vertex attributes. Retain indexed positions and skin weights for exact coverage checks. Prepare inline rig storage before Game startup. If a rig cannot be separated within available memory, keep its original allocation charged and visible in the [Console report](console.md). Resize, draw and rollback use the installed assets. A new graphics installation needs the exact cartridge again.

## Accepted architectural constraints

These constraints come from the product brief. [ADR 0001](adr/0001-rollback-boundary.md) records why rollback belongs to the host; it does not select a snapshot algorithm.

- **One authority: Rust-hosted Luau simulation.** At a tick boundary feed ordered, quantized player inputs, deterministic APIs and immutable cartridge data into the simulation. `init()` initializes authoritative state once; thereafter only the fixed `update()` tick may change it. `draw()` cannot. No wall time, render delta, local player identity, device order or network arrival order as gameplay inputs. Deterministic primitives and spatial queries, not a general physics engine.
- **Rollback is a host responsibility.** Checkpoint the complete supported VM state *and* authoritative host state (including RNG and allocator state as needed, **not** a collision world: mutable gameplay and physics state belongs to Luau; dynamic collision indices are disposable, as specified in [ADR 0007](adr/0007-deterministic-collision.md)). On correction, restore before the first wrong input and replay to the present. No developer save/load functions. A same-instance snapshot can be pointer-bearing: it is not a wire format or a cross-machine equality oracle. Compare canonical logical state at matching confirmed ticks.
- **Three distinct domains.** Simulation owns mutable state. Read-only IDs refer into validated assets and compiled scenes; no GPU handles or mutable asset caches in snapshots. Presentation reads simulation outputs, can interpolate at any frame rate, and owns GPU/audio/UI state. Do not feed it back into gameplay; reconcile predicted effects so rewinds do not double-play sounds or spawn duplicates. Test with rendering disabled, throttled and uncapped.
- **Narrow console API.** Rust/wgpu owns the GPU and the ordinary no-code path for meshes, unlit and standard GGX materials, lights, sprites and text. Cartridges may supply restricted, versioned Surface, Canvas and later Screen hooks—not raw GPU programs or bindings. [ADR 0003](adr/0003-rendering-and-shader-contract.md) defines the rendering contract, trust boundary and provisional details. Skeletal animation and [optional intact model poses](adr/0020-skeletal-playback.md) remain presentation-side. The game controls timing, local overrides and visibility. Keyboard, mouse and gamepad map to tick inputs; audio is presentation. Initial release requires QOA sample voices, streamed Opus and libxmp-lite module playback through one 48 kHz stereo mixer; [ADR 0005](adr/0005-audio-architecture.md) defines formats, export, rollback and qualification. P2P and eventual player-hosted/dedicated relays carry inputs, not authoritative state. A relay is not anti-cheat.

[ADR 0022](adr/0022-shader-starter-looks.md) shows the water, matcap and stepped-lighting targets for three separate shader lessons.
- **Game is one host-selected profile.** [ADR 0008](adr/0008-luau-first-applications.md) defines Game, Editor and System applications on one native host. The cartridge constraints above apply to Game. Neither a script nor a manifest grants host privileges. The [Console launcher](../README.md#open-nethercore-ax-console-on-windows) runs bundled System code, not cartridge code. Starting or resetting a game creates a separate Game instance.
- **The AX DevKit editor is a Luau application under the Editor profile.** AX rendering and shared Luau UI support the planned hierarchy, viewport, gizmos, inspector and asset browser. Use the same validated glTF import, baking and compilation services from tools without a GUI. Preview a separately admitted Game instance; diagnostics never grant mutable gameplay access. Bake authoring hierarchy/transforms and typed properties to immutable queryable records. Minimal built-in node/shape types only; no mandatory runtime scene graph, ECS, entity framework, visual scripting or material graph. External IDEs edit ordinary Luau source.
- **Trust neither cartridge nor peer.** Reject invalid versions, lengths, offsets and references before allocation or decode; bound decompression, VM work, host calls, queues and GPU submissions. Deny ambient host capabilities. Do not feed arbitrary third-party bytecode to Luau; the [upstream sandbox guidance](https://luau.org/sandbox/) assumes compiler-produced bytecode. Authenticate the compiler output or compile bounded source locally. A wall-clock watchdog protects the machine; it must not decide gameplay outcomes.

[ADR 0010](adr/0010-application-lifecycle.md) defines who starts an app, which services it receives and how Editor events and teardown are ordered. [ADR 0013](adr/0013-playtest-isolation.md) runs playtests in a separate Console process, in its own window first. A later editor panel may display that same Game instance; there is no in-process fallback.

[ADR 0021](adr/0021-workshop-layout.md) shows the planned DevKit editor layout under its former name, Workshop: a persistent inspector, asset document tabs and a separate Game playtest. [Workshop (#58)](https://github.com/nethercore-systems/nethercore-ax/issues/58) remains the name of the validation cart.

[ADR 0011](adr/0011-document-transactions.md) makes one authoring edit atomic within one project document. Rust validates the candidate and its revision; undo restores document data, not UI state. Saving is a separate operation.

[ADR 0019](adr/0019-editor-jobs.md) makes the Editor host own import jobs. Closing a panel detaches its observer; cancellation and publication are serialized.

[ADR 0025](adr/0025-editor-tool-consent.md) limits project-tool discovery to data and binds execution consent to an exact tool and its operations.

[ADR 0012](adr/0012-shared-luau-ui.md) gives Game menus and Editor controls the same Luau layout and navigation model. The application owns values and selection; the UI retains focus and pointer capture. Painting never activates a control.

[ADR 0014](adr/0014-offline-modules.md) resolves vendored Luau modules offline. Imports do not grant capabilities; Game packages contain only reachable Game modules, their entry point and admission metadata.

## Gameplay and multiplayer interoperability

Cartridges implement exactly `init()`, `update()` and `draw()`. The host schedules them and handles rollback; games own their menus, entities and rules. [ADR 0006](adr/0006-gameplay-lifecycle-and-multiplayer.md) defines the versioned manifest, immutable session context and optional match result. Results leave the host only after the originating tick is confirmed. Open-ended games and offline sessions need no platform service.

[ADR 0023](adr/0023-player-save-slots.md) maps cart-scoped saves to session slots before initialization; only the local owner writes confirmed changes.

[ADR 0028](adr/0028-cpu-player.md) selects one CPU-only command on Nethercore AX Console and a bounded, versioned receipt for same-build reproduction. See [current commands](console.md) for the implemented subset. Recording, replay inspection and media capture are not implied.

### Deterministic Luau: trusted pickup-duel profile

This is the source subset exercised by the headless fixture, not a frozen AX language or an untrusted-cartridge loader. A cart may keep ordinary local tables and closures. Use `local match = fixture_session` at module load or in any callback.

| As a cart author | Host rule |
|---|---|
| Match setup | Before loading the single module, bind a read-only record: `player_count = 2`, `mode = 'pickup-duel'`, ordered `slots = {1,2}`, `teams = {1,2}` indexed by slot, a `u16` seed and `params.spawn_distance = 2`. All tables and the global binding are read-only, including through aliases. No local identity or transport data. |
| Numbers | Decimal Luau numbers and basic binary64 arithmetic in the pinned interpreter; no power, remainder, transcendental library or native code. An observed field must be an exact signed 32-bit integer (both zeros encode as zero). Fractional, nonfinite, out-of-range and nonnumeric observations stop the run; no truncation or numeric-string coercion. This is not VM-wide float-state serialization. |
| Tables | Read named fields or indices. Traverse by numeric `for` with explicit bounds; generic `for … in`, `pairs`, `next` and `#` are unavailable. Allocation order, sparse-table length and address formatting are not inputs. |
| Randomness | The host seeds the pinned Luau generator once, before module load. `random_u16()` draws an integer in `[0, 65535]`; the guest cannot reseed it. The duel uses its first draw to choose the pickup location. |
| Code and host APIs | Compile one trusted text chunk with optimizations disabled, then resolve all three callbacks before `init()`. No module discovery/order, `require`, dynamic code, clock, I/O or host entropy. Only `assert`, `error`, `select`, `random_u16`, `fixture_session` and the fixture's input/observation table are in the guest environment. |
| GC and identity | No GC counters/controls, weak tables, metatables, coroutines, debug/reflection or object-to-string formatting. Plain quoted strings and line comments are supported; escapes, long strings/comments, interpolation and compiler directives are rejected before evaluation. |

The [replay check](core-vm.md#replay-the-headless-pickup-duel) compares these game fields, not the VM heap. Each module load, `init()` and `update()` has its own deterministic allowance of interpreter interrupt points (calls, returns and loop edges in the pinned VM, not individual instructions or native CPU time). The instance shares one cap on live VM allocator bytes across all calls; collection runs at successful call boundaries. Either limit stops the instance. A separate elapsed-time watchdog aborts the host run without publishing a tick or match result. It cannot preempt a native call. These are [trusted-fixture limits](core-vm.md#run-one-trusted-luau-tick), not a sandbox, permanent budgets or rollback qualification.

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

[ADR 0016](adr/0016-text-layout.md) separates bitmap HUD text from scalable labels. Measure and draw from one layout; Editor text entry is not Game input.

[ADR 0018](adr/0018-camera-views.md) gives the game read-only local slot membership during drawing. It chooses one shared screen or individual local cameras and HUDs. Spectators have no local slots. During draw, [`ax.project`](luau-reference.md#follow-a-world-point-with-a-label) maps a world point to this view’s pixels and returns two nils outside the frustum. Camera projection is separate from the shape used for drawing and hit testing.

## Skeletal rendering baseline

[ADR 0017](adr/0017-spatial-conventions.md) defines world units, axes and transform order for assets, cameras and collision. It adds no deterministic Game math.

Use conventional GPU skeletal skinning with **up to four bone influences per vertex**, including rigid skinning. [ADR 0020](adr/0020-skeletal-playback.md) keeps ordinary clip playback simple; games own time or tick clocks and opt into pose edits, IK or blending. The sampled pose is presentation-only.

## Measurement plan

Test **60 and 120 Hz × 1/2/4/8/16 MiB**, measuring ordinary forward ticks, capture, restore and complete correction bursts. A 100–150 ms late input spans 6–9 ticks at 60 Hz and 12–18 at 120 Hz. Include each endpoint, no-correction control, more than one correction, and allocations/GC. Compare resulting confirmed state with the straight-through trace. Record p50/p95/p99 with sufficient samples, total burst time, peak memory and dirty bytes; measure the scheduler impact, not just the sum of medians. Report host, runner load, build flags, cart/input hashes, player count and seed. Use a moving/colliding arena and a contrasting workload; do not extrapolate from a hot copy. **~0.25 ms per representative simulation tick and ~0.2 ms per snapshot are hypotheses, not measured AX performance.**

## Prior art, not dependencies

Internal Luau rollback research distinguished restoring an arena in the same VM from comparing logical state across peers. Test both: a successful local restore does not establish cross-host determinism. The prototype covered trusted cartridges on Windows with two players, not AX’s qualification matrix.

[Nethercore ZX](https://github.com/nethercore-systems/nethercore/tree/b39531611831d3f7eee08b591daa48cf90fd98bc) is public prior art for separating cartridge tools from the runtime and validating physical controllers. Its WASM ABI and renderer are not AX compatibility targets.
