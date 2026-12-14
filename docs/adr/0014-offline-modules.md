# ADR 0014: Resolve vendored Luau modules offline

**Status:** Accepted in [the owner’s verdict on #106](https://github.com/nethercore-systems/nethercore-ax/issues/106#issuecomment-7396205936) on [this proposal](https://github.com/nethercore-systems/nethercore-ax/issues/106#issuecomment-7396060546). This is a build contract, not a shipped module loader.

Give each bundled module one project-relative ID and one source. Resolve fixed imports at build time from the project, not the working directory, a package cache or a registry. Before running initializers, reject missing or ambiguous IDs, cycles and incompatible API revisions, and report the import chain. Evaluate in stable order; module state belongs to one VM instance.

The workstation keeps editable source, tool-only dependencies and compiler identity. Under the [development decision in #217](https://github.com/nethercore-systems/nethercore-ax/issues/217), compile reachable Game modules for validation but ship them linked into one UTF-8 Luau entry, not as bytecode. Charge that entry and admission/version metadata to the [ROM limit](0004-cartridge-budget-and-export.md). Player compiles locally under its existing limits. Release encoding remains open. An Editor-only dependency in a Game bundle is a build error. [The host selects capabilities](0008-luau-first-applications.md): an import cannot grant a service, and a compatible API revision is not consent to activate an extension.

Vendoring duplicates some source and makes upgrades manual. An external dependency graph and lockfile could coordinate upgrades, but would require version, conflict and cache rules before there is a demonstrated need. Revisit when two real projects encounter the same upgrade problem. No registry, automatic upgrade or public import syntax is selected.

## Development example, not public syntax

In `main.luau`, a line `--@import points scoring` binds `points` to the first return value of the regular project-root file `scoring.luau`. Start that file with `--@module game 1` (role and module API revision), then e.g. `return function() return 4 end`. Use mode IDs for file stems, excluding device names; use Luau identifiers in that same subset without hyphens for bindings. Use each name and ID once per file. No `require` or path search.

The [linker](../../src/cartridge/export/modules.rs) follows declarations depth-first in source order, evaluating dependencies once per Game at load, never on export. It bounds traversal to 32 files deep for stack and diagnostic space and checks the complete linked entry against the current Player compiler input allowance. Neither is a permanent machine limit. `original` sums unique reachable source files; `stored` counts the joint compressed entry including linkage. Run `cargo test --locked --release --test cpu_player modules::linked_game_modules -- --exact --nocapture` for the moved pickup and refusal controls. This does not qualify cross-platform identity or extension activation.
