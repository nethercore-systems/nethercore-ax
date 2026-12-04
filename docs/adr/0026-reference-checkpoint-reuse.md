# ADR 0026: Reuse one released checkpoint buffer in the reference benchmark

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/40#issuecomment-7402972148) · [Owner approval record](https://github.com/nethercore-systems/nethercore-ax/issues/40#issuecomment-7407774129)

Keep full snapshots in the headless Luau reference benchmark. A live snapshot owns independent storage and restores only into its original VM. When a snapshot is dropped, its arena can retain its allocation as a single spare. The next capture copies into that spare; no live image is overwritten. This changes neither checkpoint contents nor the prediction window, and sets no runtime checkpoint policy.

Fresh allocations on every capture kept ownership simple but missed the 8.333 ms tick deadline. Incremental snapshots would add tracking and restore complexity, with no evidence they are needed here. Reuse the released allocation instead; revisit if the playable cart or representative hardware still misses, or if history size becomes the limit.

The [paired runs and stage profile](../../benchmarks/correction-reuse-v1/win11-12900k/README.md) on the same i9 at 120 Hz / 4 MiB cut 12-tick correction p95 from 9.077–9.155 ms to 2.067–2.155 ms and deadline misses from 103/200 to 0/200. Confirmed observations matched the independent straight run. Observed checkpoint peak was 80 MiB in both variants; a spare may remain after history drains. The 18-tick request still stalls after 17 ticks and has no 18-tick timing.

This approves the reference benchmark optimization only. It does not qualify a Windows/Linux hardware floor or change the 120 Hz / 4 MiB target or the separate 16 MiB compressed ROM cap. The later [scheduling decision](0027-defer-hardware-qualification.md) keeps #40 open for hardware qualification without gating implementation.
