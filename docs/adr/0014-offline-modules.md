# ADR 0014: Resolve vendored Luau modules offline

**Status:** Accepted in [the owner’s verdict on #106](https://github.com/nethercore-systems/nethercore-ax/issues/106#issuecomment-7396205936) on [this proposal](https://github.com/nethercore-systems/nethercore-ax/issues/106#issuecomment-7396060546). This is a build contract, not a shipped module loader.

Give each bundled module one project-relative ID and one source. Resolve fixed imports at build time from the project, not the working directory, a package cache or a registry. Before running initializers, reject missing or ambiguous IDs, cycles and incompatible API revisions, and report the import chain. Evaluate in stable order; module state belongs to one VM instance.

The workstation keeps editable source, tool-only dependencies and compiler identity. The Game ROM contains the entry point, reachable compiled Game modules and admission/version metadata, all charged to the [ROM limit](0004-cartridge-budget-and-export.md). An Editor-only dependency in a Game bundle is a build error. Compile through the trusted pipeline; an import does not admit arbitrary bytecode. [The host selects capabilities](0008-luau-first-applications.md): an import cannot grant a service, and a compatible API revision is not consent to activate an extension.

Vendoring duplicates some source and makes upgrades manual. An external dependency graph and lockfile could coordinate upgrades, but would require version, conflict and cache rules before there is a demonstrated need. Revisit when two real projects encounter the same upgrade problem. No registry, automatic upgrade or public import syntax is selected.

In the proposal’s two-VM probe, the same Luau UI helper produced the same label in both VMs; only the Editor-like VM had a clock. An incompatible revision skipped activation in the probe. An AX resolver, cross-platform package identity, ROM size and real extension activation remain untested. The existing fixture, admission and exporter issues keep their own scope.
