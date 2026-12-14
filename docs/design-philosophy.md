# What Nethercore AX is for

AX is a virtual console for shipping small, polished multiplayer games. Be opinionated about the environment a cartridge runs in and deliberately unopinionated about how its author constructs a game.

Players open cartridges in **Nethercore AX Console** (`ax-console`). Authors add **Nethercore AX DevKit** (`ax-devkit`) for editing, importing, baking, exporting and playtesting. [Both applications](adr/0029-production-applications.md) use AX Core, the same internal runtime library. The [workflow](cpu-player.md#planned-devkit-workflow) keeps the visual editor optional. `Game`, `Editor` and `System` are host-selected execution profiles, not products.

## Draw the line at the cartridge boundary

- **Provide mechanisms, not policies.** A collision sweep tells the cart what it hit; the cart decides whether to stop, slide or bounce. Luau owns entities, movement, menus, collision response, rules and internal organization. A scene asset is data, not an obligation to use a scene graph, ECS or engine-owned character controller.
- **Make determinism a property of the platform.** The host schedules fixed ticks, snapshots, restores and resimulates. A game author should not have to implement a second save/load version of their game just to play online. Keep rendering and audio on the presentation side: a different draw rate, unheard sound or unavailable GPU must not change a confirmed tick.
- **Put incidental complexity in the host and tools.** Authors should be able to draw a mesh with a standard material or export a sprite, rig or song from an ordinary source file. AX owns lighting infrastructure, rollback, asset conversion, compression and packing. Expose advanced controls only where authors can express something meaningfully different.

## Choose a constraint or a feature for a reason

**Luau first, Rust where justified.** Rust implements AX’s capabilities. Luau implements applications using those capabilities. AX should be its own first and most demanding customer: build the editor, first-party authoring tools, extensions and future system interfaces primarily in Luau. Use the documented services available to other authors, not private shortcuts. If a tool needs a new feature, try an ordinary Luau library before expanding the native API. Justify native code by performance, resource ownership, determinism, security, platform integration or a mature library—not by a Rust line-count target. Share the host and backends, not privileges; see [the application architecture](adr/0008-luau-first-applications.md).

- **Constrain the game, not the author’s working folder.** A 16 MiB finished cartridge is a meaningful distribution constraint. Requiring an artist to hand-pack source textures, or charging a shared asset twice, is not. Keep storage, mutable simulation RAM and decoded/GPU memory separate.
- **Start with simple defaults and leave room for mastery.** A sprite and a bitmap label need no shader or widget framework. Programmable materials can extend the same rendering path. If a helper can live in Luau, prefer that to making its gameplay policy mandatory for every cart.
- **Reuse standards and mature implementations.** Try established interchange formats, libraries and relevant ZX code before inventing replacements. Reuse the technique where it fits; do not inherit an old ABI, arbitrary limit or compatibility burden by accident.
- **Optimize from evidence.** Start with the conventional implementation. Compare alternatives under the same game workload and image, audio or gameplay expectations. Name the hardware, tail cost and memory tradeoff. A fast microbenchmark is not proof that a whole rollback correction meets its deadline.
- **Prioritize shipping games.** Ask which game gets easier to make, what it can now do, or which measured bottleneck this removes. If the answer is unclear, keep the question in the backlog rather than the feature in the runtime.

## Build tools that other authors could build

First-party DevKit tools must use the same documented services as authorized Luau project tools. Rust enforces validation, resource limits and platform access and handles justified heavy work such as mesh conversion. Opening a project runs no extensions. [Explicit consent](adr/0025-editor-tool-consent.md) covers an exact tool and scoped operations; neither editor code nor extra privileges travel in the cartridge.

Test that boundary with a [shape command](https://github.com/nethercore-systems/nethercore-ax/issues/47), an independently authored [frame-data editor](https://github.com/nethercore-systems/nethercore-ax/issues/117) and a [seeded generator](https://github.com/nethercore-systems/nethercore-ax/issues/118). These are tools, not native game rules.

Use external applications today. Integrated mesh, UV, texture, material and shader, animation and audio creation by first-party or community tools is **deferred, not rejected**. Let [real editing needs](https://github.com/nethercore-systems/nethercore-ax/issues/249) drive new public capabilities before deciding [how to share extensions](https://github.com/nethercore-systems/nethercore-ax/issues/250). This is not support for arbitrary plugins.

## How to read a design decision

The [machine specification](machine.md) and owner-reviewed ADRs describe accepted architectural direction. That is not proof of implementation, a measured performance claim or a compatibility freeze. A provisional target is an experiment input: compare [VM snapshots](https://github.com/nethercore-systems/nethercore-ax/issues/8) and [full correction bursts](https://github.com/nethercore-systems/nethercore-ax/issues/12) before the owner selects a [reversible working profile](https://github.com/nethercore-systems/nethercore-ax/issues/40). Only the [final qualification decision](https://github.com/nethercore-systems/nethercore-ax/issues/38) makes a supported hardware, budget or compatibility promise.

An unresolved design issue records the alternatives, owner questions, evidence and non-goals. It closes when the owner reviews and documents the decision; **defer** or **no native feature** can be correct answers. Keep those issues separate from implementation acceptance. If a question is not a native blocker for a selected issue, it is not a reason to stop building the console.

Open-question starting points (decisions and status live in the issues): [2D and UI](https://github.com/nethercore-systems/nethercore-ax/issues/83) · [Text and fonts](https://github.com/nethercore-systems/nethercore-ax/issues/84) · [Cameras and viewports](https://github.com/nethercore-systems/nethercore-ax/issues/85) · [Skeletal playback](https://github.com/nethercore-systems/nethercore-ax/issues/86) · [Math conventions](https://github.com/nethercore-systems/nethercore-ax/issues/87) · [Persistent storage](https://github.com/nethercore-systems/nethercore-ax/issues/88).

[Particle behavior stays in game code](https://github.com/nethercore-systems/nethercore-ax/issues/89#issuecomment-7376920082); AX does not prescribe a native emitter.
