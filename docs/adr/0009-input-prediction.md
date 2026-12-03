# ADR 0009: Predict, correct, then wait

**Status:** Owner-approved for the first playable ([#9](https://github.com/nethercore-systems/nethercore-ax/issues/9)). GGRS owns input history and correction scheduling. AX owns the ordered action samples, Luau checkpoints, replay and confirmed external effects. GGRS save/load/advance requests must be applied in order. A stalled call is not a gameplay tick.

From the last sample, carry held buttons and axes; clear press/release edges and relative motion. Before any actual input, predict neutral. A differing actual input rolls back to the first wrong tick. At the prediction limit, **wait**; neither elapsed time nor a missing packet confirms a guess. Apply corrections before publishing a confirmed result. Session loss is a separate failure, never permission to invent a winner.

Local samples are immutable once submitted for the current tick; retry the same sample while stalled. Reject a conflicting retry, wrong slot count or past/future local tick. Reordered and repeated messages from a valid peer go through GGRS, not a second AX input ring. Untrusted wire admission and conflicting peer payloads belong to #29/#30; the in-memory fixture is not a network endpoint.

Run `cargo test --locked --test input_history` for the socket-free 1/2/16-slot fixture. On x86_64 Windows (Rust 1.94.1), the sample is 8 bytes and a GGRS 0.13.0 frame-tagged ring entry is 12 bytes. The [128-entry queue per slot](https://github.com/gschup/ggrs/blob/d8e2cf1e16abe5c761ee6b01bab2888084c5e74c/src/input_queue.rs#L6-L63) therefore stores 12/24/192 bytes per retained tick at 1/2/16 slots (1,536/3,072/24,576 bytes of ring payload). This excludes queue metadata, the pending local sample, transport, and VM snapshots; it is not process memory or a wire budget.

The alternative—continue on an irrevocable predicted input—needs a protocol that makes every peer, replay and result consumer agree on which input counted. A local timer cannot do that. Revisit only if stalls prove unacceptable in playtests. The fixture window and sample layout are not machine limits.
