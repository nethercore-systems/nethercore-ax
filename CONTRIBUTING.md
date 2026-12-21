# Contributing to Nethercore AX

Unless you state otherwise, contributions you submit for inclusion are licensed under the same [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) terms, at the recipient’s choice.

Report bugs with the revision, platform, minimal reproduction and expected versus actual behavior. Report vulnerabilities [privately](SECURITY.md). Search existing issues before proposing a change. Discuss public APIs, machine limits, rollback or compatibility first. For a small agreed fix, link the issue in your PR and describe what you tested. See the [project workflow](AGENTS.md).

## Fresh checkout

Install Git, rustup, Python 3.14+ with standard-library Zstd for the independent ROM checks, CMake 3.16+ and C/C++ build tools (MSVC Build Tools on Windows or GCC and Make on Linux). Linux builds also need pkg-config and [ALSA development headers](https://docs.rs/crate/cpal/0.18.2) (`libasound2-dev` on Ubuntu). Offline tests need no sound device. Use Bash from the repository root. Rust, rustfmt and Clippy are pinned. Cargo builds Luau, Zstd and libopus from locked sources. Opus uses Ninja if available. The tracker player builds from the [pinned libxmp-lite archive](crates/ax-tracker/build.rs) in this checkout.

For local checkpoints, compile affected code, run focused regression and failure checks, inspect staged changes and respect hooks. Use `./tools/check.sh check` for formatting and Clippy or `./tools/check.sh test` for Rust and Python. Before pushing the exact candidate:

```sh
./tools/check.sh fmt
./tools/check.sh ci
```

Prefer a single package until a real boundary requires another. Commit the lockfile, keep CI permissions read-only, pin action revisions, and justify every new dependency, unsafe block, resource limit or nondeterministic API. Test rejection and recovery at trust boundaries. Put actual failures and reproduction commands in the ticket; do not commit build outputs, private traces or credentials.

## Publication and main CI

If no runner or step starts, inspect annotations, record run, SHA and external blocker. Do not change code, bypass or retry until recovery. Retry the current candidate once after recovery.

Before pushing, complete preflight and independent review on the pinned local head and base. Repeat both after repairs or drift. Publish one final PR per coherent batch with the reviewed base, head, tree, evidence and issue references. Only the coordinator records the required `AX local qualification` commit status on that exact head after verifying the remote head and unchanged base, passing fmt and ci logs and independent acceptance. Link the evidence and verify the status, issuer and SHA. It attests local qualification, not hosted success.

Require a PR, squash-only merging, strict up-to-date checks, resolved threads and applicable human approvals. Keep deletion and force-push protection with no bypasses. Recheck the base and head immediately before merge; requalify on drift. Verify the landed tree and parent.

Every push to `main` and manual dispatch runs full Windows and Ubuntu checks, including distribution and cross-host trace comparison. PRs do not trigger them. Track each landed SHA and start the next local batch while checks run. Block the next ordinary merge until both hosts and `compare-traces` pass on the prior main SHA. Missing, cancelled or failed checks are not green. Prioritize regressions; only a locally qualified repair may land against a known regression. Preserve unrelated work. Require green exact-revision checks for milestones, releases and any criterion requiring hosted proof.

## Targeted checks

Use only the relevant [change evidence](docs/design-philosophy.md#change-specific-evidence), [distribution and widget checks](docs/console.md#check-the-distribution), [VM controls](docs/core-vm.md#check-game-lifecycle-and-isolation), [replay checks](docs/core-vm.md#replay-pickup-on-both-hosts) or [benchmarks](docs/core-vm.md#benchmarks-and-regressions).
