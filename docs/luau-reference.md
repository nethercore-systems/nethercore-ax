# Luau author reference

AX has three host-selected profiles. Start with the profile that runs your code. **Contract** below means accepted behavior; **fixture** means callable in the named example, not a public cartridge or extension API. Commands were checked against `c3fc64a` from the repository root.

## Game

Return a table containing these three functions. The [headless runner](../tools/trusted_tick.rs) looks them all up before calling any; a missing or non-function entry is a load error naming the callback. None takes a frame delta or returns a score to the host.

| Contract | When it runs | What it does |
| --- | --- | --- |
| `init()` | Once for a fresh session, after context is available | Set up game-owned data. Restoring the initial checkpoint does not call it again. |
| `update()` | Once per simulation tick, including ticks replayed after a correction | Read the tick’s ordered input and update game state. Do not read wall time or tell an external service about a predicted outcome. |
| `draw()` | At presentation cadence; zero calls are valid | Present the current sample without changing authoritative state. The headless runner requires the function but never calls it; it does not demonstrate draw isolation. |

**Try it:** `cargo run --locked --quiet --bin trusted-tick` prints `7`: `init()` sets the score to the player count (2); `update()` adds the supplied input (5). See the [pickup duel](../fixtures/duel/duel.luau) for a two-slot game with ordinary Luau tables and closures, or follow the [pickup-duel walkthrough](first-duel.md) for an optional hands-on example.

**Trusted Game fixture only:** `fixture_session` is read-only, including its nested `slots`, `teams` and `params` tables; it also exposes `player_count`, `mode` and `seed`. `fixture.input` is replaced before each update (a number in the one-tick example, two ordered moves in the duel). The game writes its observations to `fixture`; this is not an AX results API. `random_u16()` advances the seeded RNG and returns an integer from 0 through 65535. The other exposed global functions are `assert`, `error` and `select`; unrestricted `math`, a clock and module loading are not available. Guest errors propagate to the host. Work or heap exhaustion stops the fixture; the separate fatal host timeout is never a game result. See the [environment](../tools/duel_surface.rs) and [supported Luau subset](machine.md#deterministic-luau-trusted-pickup-duel-profile).

[ADR 0006](adr/0006-gameplay-lifecycle-and-multiplayer.md) specifies read-only session data and an optional confirmation-gated outcome. Its sample accessor and result-call names are illustrative, not callable here. The [checkpoint example](../examples/rollback/main.rs) is a separate host test, not a guest save/load API.

## Editor and authoring

**Headless Editor fixture:** return one function `function(event, held)`; it takes a string and a boolean, and has no result to return. The host dispatches one event at a time. `press` sets held, `release` clears it, `blur` clears it before dispatch and `redraw` preserves it. An error stops the instance; later dispatch fails. Alongside `assert` and `error`, `editor_clock()` is available only if requested and granted at launch. It returns elapsed seconds for that instance, not simulation time. With no request the name is absent; a denied request fails startup. A captured clock cannot outlive the instance.

**Try it:** `cargo run --locked --quiet --bin trusted-tick -- editor` prints `editor: press, blur, redraw, stopped`. Compare the [Luau handler](../fixtures/editor-clock.luau), [Rust dispatch and grant tests](../src/host.rs), and [lifecycle contract](adr/0010-application-lifecycle.md). The grant test also checks that Game and System cannot request this Editor clock.

The [material inspector](../README.md#run-the-material-inspector) is a separate trusted authoring example. Its local `input`, `state` and `paint` functions are not shared Editor callbacks. The accepted [UI model](adr/0012-shared-luau-ui.md) and [document transactions](adr/0011-document-transactions.md) do not make a public widget, file or undo API available. For shaders, start with the [domain contract, #60](https://github.com/nethercore-systems/nethercore-ax/issues/60) and [implemented authoring examples tracked in #73](https://github.com/nethercore-systems/nethercore-ax/issues/73); the material sliders are not a shader compiler.

## System

There is no public System entry point, launcher callback or settings function in these fixtures. A script cannot select this profile or give itself Editor capabilities. [ADR 0008](adr/0008-luau-first-applications.md) describes the intended profile boundary; the first launcher is tracked separately in [#119](https://github.com/nethercore-systems/nethercore-ax/issues/119).
