# ADR 0023: Map a bounded cartridge save to each player slot

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/88#issuecomment-7396699284) · [Owner approval](https://github.com/nethercore-systems/nethercore-ax/issues/88#issuecomment-7401188855)

Use cart-versioned opaque bytes, not a host inventory schema. Before `init()`, map each participating local player's cart-scoped store to the agreed session slot. Admit bounded bytes or an explicit empty value, replicate identical starting slots to all peers, and include them in the replay. Local seats have separate stores even on one machine. A slot ID is not an account, path or access grant. Host controls and settings stay local.

Every peer simulates identical staged changes. Rollback discards speculative changes; coalesce writes to one slot at one tick. Only the local owner may publish that slot after confirmation, once even if confirmation repeats. Replay never writes. Preserve the last good store on failed replacement; surface disk errors in the host, not in the simulation. Reset is user-controlled. No ambient file, cross-cart access, cloud sync or fixed four-slot limit.

The linked three-seat model demonstrated wrong-prediction recovery, coalescing, owner-only confirmation and diskless replay. It did not qualify AX network admission, quota, migration, concurrent writers or disk-failure handling. Pin those before a public save API. This does not block #13 or #29, or change #51.
