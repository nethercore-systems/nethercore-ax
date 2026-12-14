# ADR 0008: Rust provides capabilities; Luau implements applications

**Status:** Owner-approved architecture ([#99](https://github.com/nethercore-systems/nethercore-ax/issues/99)); not an implementation or compatibility claim. This replaces the native egui editor plan, not the cartridge machine, rendering, audio, collision or multiplayer decisions.

[Distribution decision](0029-production-applications.md): Two applications share AX Core; Game, System and Editor are authority profiles, not executable boundaries. Export is a DevKit operation.

## One host, three execution profiles

The trusted host chooses a profile and registers only the services granted to that instance. A cart manifest, module import or project file cannot select a more privileged profile. Share Luau embedding, renderer, resource accounting, audio, math, input acquisition, asset representations/loading and diagnostics. Keep policy at service registration and scheduling boundaries, not scattered through renderer or application code.

| Profile | Contract |
| --- | --- |
| **Game** | The existing cartridge. Preserve [the three callbacks and multiplayer contract](0006-gameplay-lifecycle-and-multiplayer.md), fixed deterministic ticks, host-managed rollback and read-only presentation. Preserve the separate memory/resource budgets and **16 MiB finished ROM** limit. No ambient filesystem, network, clock or OS access. Host transport is not a guest socket API. |
| **Editor** | A non-deterministic Luau application for authoring, not a cart. The host may grant project-scoped files/import/export, document edits, UI events, variable-time updates, jobs/progress, window/clipboard, diagnostics and preview control. Cartridge ROM/RAM/tick constraints do not apply; grants, allocation/work limits, cancellation, owned resources and failure recovery still do. |
| **System** | Future console-owned Luau interfaces, such as a local launcher, controller settings, player profiles, lobbies or diagnostics. The host starts/stops these apps and grants only the system operations each needs. Neither Game nor project tools inherit those grants. This does not commission accounts, matchmaking or a dashboard. |

Rust owns VM lifecycle and limits, deterministic scheduling/snapshots, transport, GPU resources/wgpu and shader compilation, audio decoding/mixing, native collision queries, platform integration, admission and validation, expensive conversion, cancellable native work, bootstrap and fatal recovery. Luau owns behavior: game rules, application state, menus, layout, inspector presentation, gizmos, commands, undo semantics, import/export orchestration, extensions and reusable high-level libraries. A baker can display progress in Luau while native code does the numerical work. Last-good files, granted access and resource limits are enforced natively, not by a well-behaved widget.

## What runs where

**The editor is itself an AX app.** Its first useful slice opens a project/scene and shows a hierarchy and navigable 3D viewport with selection. Add typed inspection and transforms, an asset browser, save/reopen, compilation, local playtest and diagnostics. Keep source editing in external IDEs. An authoring hierarchy bakes to immutable records; editor document abstractions do not impose a scene graph, ECS, components or engine-owned entities on games.

**Preview runs in a separate Console process.** Compile the working copy through the ordinary DevKit export operation; admit it through the production loader, budgets, scheduler and rollback path. [ADR 0013](0013-playtest-isolation.md) rules out an in-process fallback. The editor requests lifecycle operations and reads bounded tick observations, not mutable references. The host owns the preview target and its lifetime, directs input only to the focused consumer, releases held input on focus loss, and arbitrates audio output. On stop or failure it stops delivery, cancels outstanding work, releases Game VM/GPU/audio resources, reaps the child and returns focus and diagnostics to a usable editor with its document intact.

**UI grows from two actual consumers.** Layer native drawing/input/platform mechanisms → shared Luau layout and widgets → application-specific interaction → complete applications. Share text measurement/glyph rendering, shapes and images, clipping, transforms, DPI and window geometry. Use authorized platform services for pointer/keyboard, scrolling, focus, text composition and clipboard. Reuse mature native shaping, rasterization, accessibility and OS integration where justified. Buttons, trees, panels, inspectors and timelines belong in Luau; docking can wait. In Game, canonical input changes authoritative menu state at `update()`; `draw()` may render zero or many times without changing that state. An editor widget handling arbitrary text, IME or clipboard does not make those gameplay APIs. No mandatory native widgets or commitment to immediate, retained or hybrid UI.

**Extensions are project tools, not system apps.** Favor composable Luau modules and the same documented authoring operations first-party tools use. Start with developer-owned schemas and structured data; add commands, panels, inspectors, overlays/gizmos, import/export and generators as real tools need them. Discovery must not execute code: opening a project does not activate its tools. Explicit activation, least-privilege project grants, native validation of mutations and bounded execution are required. Unload/failure must revoke access, cancel jobs and release registrations without losing valid work. Define the isolation and compatibility model before accepting third-party modules. No native plugin ABI, unrestricted native extension, marketplace or registry.

**Authoring does not require the editor.** GUI, CLI, CI and explicitly invoked Luau automation use the same validated project, asset, bake and compile operations and machine-readable diagnostics. The headless Game player remains independent of authoring. Ordinary export and replay must not require an editor, GPU or extension loader. Only explicitly declared generation steps may participate in release builds; pin inputs, tool versions, seed and configuration. Generated assets pass ordinary validation, optimization and packaging. Include only declared game payloads; editor scripts, extensions and authoring metadata are not included just because they are in the project.

## Why this direction

A native editor with scriptable panels would leave first-party workflows using a different UI and service surface from tool authors. Three separate engines would duplicate rendering, loading and diagnostics. Conversely, moving validation, mixing or heavy geometry work into Luau to reduce Rust line count sacrifices the properties the host is there to guarantee. Building the editor against the same documented services makes missing SDK capabilities visible without charging every cart for desktop features.

## Sequence and decisions still open

Prepare the architecture and backlog (A); prove a small non-deterministic app, shared widgets and headless authoring (B); deliver the minimal editor (C); generalize proven tools into extensions (D); reuse them in System apps only as product needs arise (E). These are dependencies of the authoring work, not new board statuses or gates for headless simulation, rollback, networking, the exporter or first playable games. Validate extensions later with a developer-defined fighting-game frame/hitbox editor and a seeded procedural generator, not native genre features.

These workstreams have their own decisions and evidence. This list does not freeze API names, directory layout or package format:

- [Application lifecycle, events and grants](https://github.com/nethercore-systems/nethercore-ax/issues/100); [shared Luau UI model](https://github.com/nethercore-systems/nethercore-ax/issues/101).
- [Documents, custom schemas, transactions and undo](https://github.com/nethercore-systems/nethercore-ax/issues/102); [extension permissions, registration and lifecycle](https://github.com/nethercore-systems/nethercore-ax/issues/103).
- [Job ownership, progress and cancellation](https://github.com/nethercore-systems/nethercore-ax/issues/104); [separate-process preview and resource ownership](0013-playtest-isolation.md).
- [Module packaging and API compatibility](https://github.com/nethercore-systems/nethercore-ax/issues/106); [reproducible scripted generation](https://github.com/nethercore-systems/nethercore-ax/issues/107).

Revisit a native/guest boundary when an actual application shows a missing capability, unsafe ownership, unacceptable cost or platform requirement. Prefer an ordinary Luau library first; justify new native surface with evidence. Do not spend the first games’ qualification budget building a general desktop platform.
