# Working on Nethercore AX

[GitHub Issues](https://github.com/nethercore-systems/nethercore-ax/issues) own scope, native blockers and acceptance criteria. The [organization Project](https://github.com/orgs/nethercore-systems/projects/1/views/1) owns priority and status. Don’t keep a second task list.

- **Backlog → Todo:** the owner selects work. Start only a Todo issue assigned to you by the owner or explicitly authorized by the owner. Read the issue, its native **Blocked by** links, the [machine specification](docs/machine.md), and relevant ADRs. Confirm each prerequisite was accepted; an empty assignee field or green CI is not authorization.
- **Todo → In Progress:** move the issue when you start. One focused issue per PR; no unrelated refactors. For out-of-scope defects, missing functionality or debt, find or open a linked follow-up in Backlog. Don’t assign or promote it.
- **In Progress → Review:** run [formatting, linting, relevant tests and benchmarks](CONTRIBUTING.md). Never weaken a test, replace a golden or relax a performance requirement just to pass CI. Open a PR linked to the issue; report reproduction commands, inputs, results against its criteria, limitations and outstanding concerns. Move to Review when ready for review.
- **Review → Done:** move back to In Progress if changes are needed. Close the issue and mark Done only after its criteria are satisfied and the change is accepted and merged (or the owner accepts a non-code deliverable). A merge alone is not acceptance evidence.

Make ordinary implementation choices yourself. For a consequential decision, write a short `docs/adr/NNNN-name.md`: status, decision, alternatives, rationale/evidence and when to revisit. Link the issue and update the spec; proposals are not policy. Get explicit owner approval **before** changing product scope, fundamental architecture, compatibility guarantees or permanent machine limits.
