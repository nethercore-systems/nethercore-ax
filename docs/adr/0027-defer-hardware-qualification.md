# ADR 0027: Build at the working targets; qualify hardware before claiming support

**Accepted.** [Owner decision on #40](https://github.com/nethercore-systems/nethercore-ax/issues/40#issuecomment-7414591846).

Build and test features at 120 simulation ticks per second with 4 MiB of mutable simulation RAM. The finished compressed ROM cap remains 16 MiB. Do not wait for a low-end machine to test a cartridge reader, input encoding, collision queries or the scheduler. Waiting would delay the playable workload we need to qualify in the first place.

Use available machines and CI for what they can demonstrate. Record the build, inputs and machine; an untested device remains untested. Keep real implementation prerequisites, correctness, containment and owner design review. When a feature is independently testable, track unavailable device or community checks on the qualification issue rather than blocking that feature. A local run is not a hardware support claim or a substitute for a human playtest.

Revisit #40 when representative Windows/Linux machines or reproducible community runs are available. The hardware matrix (#35), rollback timings (#37), containment (#36) and owner-approved compatibility decision (#38) still gate their respective claims. Only the owner can change the targets.
