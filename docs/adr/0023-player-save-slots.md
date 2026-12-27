# ADR 0023: Map a bounded cartridge save to each player slot

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/88#issuecomment-7396699284) · [Owner approval](https://github.com/nethercore-systems/nethercore-ax/issues/88#issuecomment-7401188855)

Use cart-versioned opaque bytes, not a host inventory schema. Before `init()`, map each participating local player's cart-scoped store to the agreed session slot. Admit bounded bytes or an explicit empty value, replicate identical starting slots to all peers, and include them in the replay. Local seats have separate stores even on one machine. A slot ID is not an account, path or access grant. Host controls and settings stay local.

Every peer simulates identical staged changes. Rollback discards speculative changes; coalesce writes to one slot at one tick. Only the local owner may publish that slot after confirmation, once even if confirmation repeats. Replay never writes. Preserve the last good store on failed replacement; surface disk errors in the host, not in the simulation. Reset is user-controlled. No ambient file, cross-cart access, cloud sync or fixed four-slot limit.

[Owner decision](https://github.com/nethercore-systems/nethercore-ax/issues/225#issuecomment-8091697011) · Allow 64 KiB per player, up to 1 MiB at 16 players. An absent slot differs from a present, zero-byte string. AX versions its envelope and the game versions its contents. Save and clear requests are explicit during update. There is no automatic save at match end or exit.

The Windows launcher binds a numbered local profile to the exact ROM digest. Carrying progress to another build requires the player to select and confirm the copy. Each replacement checks the displayed or loaded revision under a lock, including clears. A failed write leaves the previous record intact. The game never observes storage status.

[Local setup and recovery](../console.md#local-progress-on-windows) cover #225. [Scripted sessions and recordings](../console.md#testing-with-saves) carry the full ordered starting bytes and never access local profiles.

[Owner clarification on #163](https://github.com/nethercore-systems/nethercore-ax/issues/163#issuecomment-8114064362) calls for sharing each player's entire save for the current cartridge with the room. AX has no character picker or inventory schema. In [private rooms](../peer-input.md#how-the-room-connects), each Console assigns its local profile order to its own seats in ascending order. The peers agree on the ordered save digests before initialization. A Console can persist only its own confirmed changes. A choice to keep the ROM in the library is independent of progress.
