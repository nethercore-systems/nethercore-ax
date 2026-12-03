# ADR 0001: The console owns rollback

**Status:** Accepted design constraint from the project brief; implementation not yet verified.

**Decision.** Only the fixed-tick Luau simulation and authoritative host data may affect the next tick. The host must restore both without game-authored save/load code. Validated assets and scene data are immutable; rendering, audio and local device state stay outside the checkpoint.

[ADR 0006](0006-gameplay-lifecycle-and-multiplayer.md) places `init()` before the initial checkpoint, replays `update()` but not `draw()`, and applies tick confirmation to optional match results. Restoring a checkpoint is not a fresh session or a second external publication.

**Why.** If every cartridge serializes itself, each game can omit hidden VM state. If presentation is authoritative, two peers can diverge just by drawing at different rates. Snapshot bytes from one VM are not a cross-peer state comparison. [ADR 0007](0007-deterministic-collision.md) clarifies that mutable collider transforms and physics state are Luau data: restore them through the VM, never by checkpointing a native physics world or a derived collision index.

**Evidence and limits.** The [#7 reference fixture](../../examples/rollback/main.rs) restores a fixed-address Luau heap and checks continued evolution against a separate straight run. This proves the boundary for its bundled fixture, not arbitrary cartridges. [#12](https://github.com/nethercore-systems/nethercore-ax/issues/12) still owns the full correction-burst measurement. Full-copy versus incremental capture and the supported VM surface remain open. Revisit the boundary with the owner if complete restore cannot fit the qualified profile.
