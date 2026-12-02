# Engineering

The owner chooses tickets and assignees. Initial issues are unassigned Backlog; **Todo** means owner-selected, **In Progress** means active work, **Review** means an open reviewable change, **Done** requires accepted evidence. No automatic promotion from a dependency or benchmark. One issue, one bounded outcome, one focused PR. Link the issue, identify dependencies, list what was tested and what was not, and attach the relevant trace or benchmark. Keep architectural decisions with their alternatives, rationale, evidence and revisit condition in `docs/machine.md` until that stops being readable. Never turn an experiment into a compatibility promise without owner approval.

Unless you state otherwise, contributions you submit for inclusion are licensed under the same [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) terms, at the recipient’s choice.

## Fresh checkout

Install Git and rustup; Windows needs the MSVC linker/build tools, Linux a system C linker. The repository pins Rust and the fmt/clippy components. No runtime SDK or third-party crate is needed at bootstrap.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
python -m unittest discover -s tools
cargo run --locked --release --bin copy-floor
```

CI runs these on Windows and Linux. Both test the same little-endian calibration fixture against fixed golden bytes. This catches wire-order mistakes in the harness; it is **not** a test of Luau gameplay determinism. When simulation exists, compare canonical per-tick bytes from the same cart/input trace across both hosts, including a changed-input negative control. Do not bless a new golden just to make CI pass.

## Benchmarks and regressions

The `hot-copy-v1` scenario warms each buffer, then times 101 individual copies of 1/2/4/8/16 MiB with Rust's monotonic timer. Allocation/fixture creation and validation are outside the timed region. A hot copy omits VM traversal, history rotation and replay. Never present it as a snapshot benchmark. CI retains per-commit CSVs plus host/toolchain details in `copy-floor-*` artifacts for 60 days and writes the table in each job summary.

To compare runs, download two artifacts for **the same scenario, OS, CPU class, toolchain and build profile**, then use Python 3:

```sh
python tools/compare.py baseline/copy.csv candidate/copy.csv
```

Positive deltas mean slower. Hosted runner times are advisory; repeat a sustained increase on controlled hardware before gating a PR. When the workload changes, version the scenario instead of comparing unlike measurements. The first controlled baseline and a replay-based regression threshold are separate tickets. For the matrix and tail metrics see the [measurement plan](docs/machine.md#measurement-plan).

Prefer a single package until a real boundary requires another. Commit the lockfile, keep CI permissions read-only, pin action revisions, and justify every new dependency, unsafe block, resource limit or nondeterministic API. Test rejection and recovery at trust boundaries. Put actual failures and reproduction commands in the ticket; do not commit build outputs, private traces or credentials.
