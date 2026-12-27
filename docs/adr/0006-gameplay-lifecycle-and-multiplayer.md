# ADR 0006: Three gameplay callbacks and a portable match contract

**Status:** Owner-approved design; runtime support is not yet verified. This extends [the host rollback boundary](0001-rollback-boundary.md). It does not freeze the machine profile or require an online service.

## The only mandatory gameplay callbacks

| Luau callback | Who calls it, and when | What it may do |
| --- | --- | --- |
| `init()` | The host, once per fresh session instance, after validating the cart and agreed session context and before the first update. | Initialize authoritative state, including game-owned tables, entities and menus. The initial checkpoint is **after** initialization; restoring it is not another call to `init()`. |
| `update()` | The host, once per fixed simulation tick in a forward run; it calls the same function again for ticks it must resimulate. | Read the agreed context and that tick's ordered slot inputs, then advance authoritative state by one tick. No frame delta, wall clock or local peer identity. |
| `draw()` | The host at presentation cadence, zero or more times between updates; it may skip it headlessly and throughout resimulation. | Render the current or interpolated read-only sample. Presentation-only work is allowed; writes to gameplay tables, upvalues, RNG, host simulation state or match results must not affect authority. |

All three names must resolve to functions, even for a headless cart (`function draw() end` is sufficient). Missing or non-callable entries are load errors naming the callback. Private helpers are ordinary Luau functions, not entry points. AX owns scheduling, snapshots, input correction and resimulation. Games never implement rollback checkpoints or callbacks for menus, entity lifetimes, match start or match end. [Persistent progress](0023-player-save-slots.md) is a separate game decision. It chooses its own data structures and rules; compiled scene records do not imply a runtime graph or ECS. Read-only draw is an *enforced effect boundary*, not a promise that authors will avoid writes. The VM isolation mechanism is internal.

## What travels between a cart and any host

Use a small, versioned AX contract for three things. Its meaning must not depend on a Shuffle SDK, an account, a relay, the editor or which peer hosts the session. A local launcher and a replay can supply the same context as an online launcher.

1. **Manifest — what the game supports.** Declare supported player counts, stable game-mode IDs and legal team configurations per mode (including unteamed/free-for-all play). An optional expected match duration is informational, not a timer, end condition or launch requirement. Validate the declarations together: do not admit a legal player count paired with an impossible team layout. Encode the contract version in the cartridge and report unsupported versions before running guest code.
2. **Session context — what this run uses.** Before `init()`, resolve and validate the actual player count, selected mode, ordered stable player slots, team assignments (or no team), session seed and agreed match parameters. The host exposes these as read-only Luau values, including nested data. Use bounded deterministic types for parameters; no opaque platform payloads. A seed is input, not permission to ask for local entropy. Canonicalize the agreed values so declaration order does not change identity. Bind the context and its version to the cart/rules identity in the handshake, replay header and checkpoint admission. Match before running `init()`; refuse unsupported versions or disagreement rather than silently substituting local defaults. Bindings, account IDs, local controller ownership and packet arrival order are not context fields.
3. **Completion — what the game decided, if anything.** An optional Luau call from `update()` reports a bounded outcome using player slots or team IDs: winners, scores, match-local rankings (ties allowed) or a draw. These are match facts, not service leaderboard updates. Validate references and consistent outcome forms; copy the value at the call so later table mutation cannot change it. A game may never report a result. Closing, disconnecting, reaching the duration estimate or returning from `update()` is not an implicit win, loss or draw.

Keep the three callbacks. Read `ax.session()` for settings and starting progress. Report an optional result with `ax.finish_match({ winners = {slot} })`. The game may request saves and clears during update independently of reporting a result. No registration framework or per-field callback is needed.

### Ordinary play and competitive starts

Omitting `[modes]` exports a normal one-seat, unteamed `solo` layout. A game can ignore `ax.session()` entirely. Play starts with the smallest locally playable layout, falling back to the smallest online match. Ties use canonical cartridge order. A [local player limit](../console.md#players-on-one-console-and-in-the-whole-match) applies to each Console before admission. A mode’s largest layout gives the maximum total. Both checks leave draw-time views and replay grouping independent. Local players can choose another supported layout and assign controllers before Play. A host selects connected seats before sharing a room. Guests receive the same settings. A different roster requires a fresh start.

Connected slots stay fixed. The game can let a connected player sit out a race. Use normal synchronized inputs in `update()` for the garage, ready screen and votes. Filter a stable list of tracks by active players and use the agreed random stream to break ties. Keep display names and controller assignments out of this choice. A future competitive host can lock a validated preset before launch and skip only the menus it settles. No second simulation path is needed.

## When an outcome may leave the simulation

A result reported during a predicted `update()` is only a candidate. Tag it with its session and originating tick; restore, discard or replace it with that tick's work on correction. The host publishes the first valid terminal result **only when its tick is confirmed by the same finality rule as input history**. Repeated updates, confirmations, seeks or retries must not generate another logical result for that match. A live host may expose an idempotent result record; offline replay/debugging observes it locally and never republishes it to a live consumer. Publication cannot influence a subsequent tick. The cart may draw a results screen, reset an internal round, or keep playing; nothing here imposes a menu or stops the VM.

For example: a predicted pickup awards A; before confirmation a late input awards B instead. The host emits nothing for A and one result for B, matching the straight run. If the corrected tick ends no match, it emits nothing. If the contradictory input arrives **after** finalization, neither the result nor the confirmed history changes.

## Console boundary and evidence

AX provides capability discovery, a validated session and a confirmed match outcome. Matchmaking, persistent rankings, parties, lobbies, progression, rewards and game rotation belong to the external online platform. A cart may implement its own in-game menus and scoring without a platform. No platform integration or additional networking service is required to implement this decision.

Verify with the existing headless duel and playable arena: compare straight and corrected runs, local and direct peers, draw disabled/irregular/frequent, mismatched contexts, and a game with no ending. A write attempted from `draw()` through an alias or host API must not alter the next tick. Check the actual host publication count, not just the final score. Revisit representation and version compatibility in qualification, not the three-callback boundary without a new owner decision.
