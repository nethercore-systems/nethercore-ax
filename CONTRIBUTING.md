# Engineering

Follow the [issue and review workflow](AGENTS.md). Implementation work lives in the organization Project, not in this file.

Unless you state otherwise, contributions you submit for inclusion are licensed under the same [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) terms, at the recipient’s choice.

## Contributing from outside the project

For a bug, open an issue with the commit, platform, minimal reproduction and expected versus actual behavior. Report suspected vulnerabilities [privately](SECURITY.md). For a change, search the existing issues first; describe the game or workflow it would help. Discuss public APIs, machine limits, rollback semantics or compatibility **before** implementing them. A small, agreed fix can go straight to a linked PR. Run the checks below and say what you tested.

## Fresh checkout

Install Git, rustup and a C++ compiler (MSVC Build Tools on Windows, for example `g++` on Linux). The repository pins Rust and the fmt/clippy components. Cargo builds Luau from the locked source; no separate Luau installation is needed.

Use `check` while iterating on formatting and Clippy, or `test` while iterating on the Rust and Python tests. Before pushing, run `fmt` to apply formatting, then `ci` to run the complete preflight on the exact changes you intend to push. `ci` includes both `check` and `test`, matching hosted CI; rerun it after any subsequent edits.

```sh
./tools/check.sh fmt    # apply formatting before preflight
./tools/check.sh check  # focused formatting check and Clippy
./tools/check.sh test   # focused Rust and Python tests
./tools/check.sh ci     # complete preflight: check + test, as in hosted CI
cargo run --locked --release --bin copy-floor
```

Only PRs proven to change the regular file `benchmarks/correction-reuse-v1/win11-12900k/README.md` alone may skip the expensive steps. All three required jobs still report their decision. This historical report is linked by ADR 0026 but is not consumed by builds, tests, fixtures, packaging or workflow inputs. Remove it from the allowlist if a machine reader is added. Other Markdown, adjacent CSVs, classifier or workflow changes, uncertain classifications, main pushes and manual runs take the full path. The full path runs on Windows and Linux. Both host checks and the cross-host trace comparison must pass before merge. Only newer revisions of the same PR cancel older work. Keep optional extended benchmarks or additional hosts manual; do not move the two-host determinism check out of PR CI. Both test the same little-endian calibration fixture against fixed golden bytes. This catches wire-order mistakes in the harness; it is **not** a test of Luau gameplay determinism. Cross-host trace comparison is separate from the one-tick check below. Do not bless a new golden just to make CI pass.

## Run one trusted Luau tick

`cargo run --locked --bin trusted-tick` prints `7`: a fresh VM initializes the score from the agreed player count (`2`), then adds the host's tick input (`5`). `cargo test --locked --bin trusted-tick` also checks a changed input, rejected fixtures and a fresh run after each error.

The fixture returns a table of functions. Rust resolves `init`, `update` and `draw` before calling `init()` and `update()` once each, with no arguments. `draw()` is required but never called headlessly. The read-only `fixture_session` table, `fixture.input` and the observed `fixture.score` are test conventions, not a public cartridge format. See the [fixture feature matrix](docs/machine.md#deterministic-luau-trusted-pickup-duel-profile) and [gameplay contract](docs/adr/0006-gameplay-lifecycle-and-multiplayer.md).

`mlua` with the `luau` feature provides protected calls and builds the interpreter and compiler together. See `Cargo.lock` for the exact `mlua` and `luau0-src` versions. Upstream handles source compilation, callback lookup and guest errors; this slice needs neither a VM fork nor a custom FFI bridge. Run only the bundled trusted source: this is not an untrusted-cartridge sandbox or a determinism guarantee.

The fixture uses 10,000 interrupt points per call, a 2 MiB aggregate VM heap and a separate five-second fatal watchdog. The heap includes the initialized VM, not Rust/compiler storage or process RSS. No new guest APIs are exposed. To reproduce the deadline-to-return measurement, run `cargo test --locked --release -p ax-bench --lib host::tests::stop_latency -- --exact --nocapture`. It reports the maximum of 16 runs each for a guest loop and a test-only 8 ms native call across a 2 ms deadline; this is observed latency, not a hard upper bound.

Run `cargo run --locked --bin trusted-tick -- editor` for the headless Editor fixture. The launcher grants its requested elapsed-time clock before loading the bundled app, then delivers press, focus loss and redraw in order. Game and System cannot request that clock. The Editor owns its VM, callback, input state and clock; cancelling between callbacks or returning an error drops the instance. No project files, GUI, cartridge manifest parser or public event API are involved.

## Replay the headless pickup duel

Run `cargo test --locked --bin trusted-tick duel::pickup_duel -- --exact`. The [Luau cart](fixtures/duel/duel.luau) puts two players on opposite sides of one pickup. Both arrive together in the first recording: slot 1 wins the tie. In the second, slot 1 waits one tick and slot 2 scores instead. The next tick returns both to spawn without clearing the point. The [recordings and expected positions and scores](fixtures/duel/replay.rs) run twice each in fresh VMs; no devices, renderer or networking are involved.

Compare straight replay (`trace`), wall-clock-paced replay (`trace-paced`), and paced replay with a draw callback (`trace-paced-draw`). Use the same recording and seed for all three runs. From the repository root, capture stdout and compare each paced trace against the straight trace.

```sh
trace_dir=$(mktemp -d)
cargo run --locked --release --bin trusted-tick -- trace both 2 > "$trace_dir/straight.trace"
cargo run --locked --release --bin trusted-tick -- trace-paced both 2 > "$trace_dir/paced.trace"
cargo run --locked --release --bin trusted-tick -- trace-paced-draw both 2 > "$trace_dir/paced-draw.trace"
python tools/tick_trace.py "$trace_dir/straight.trace" "$trace_dir/paced.trace"
python tools/tick_trace.py "$trace_dir/straight.trace" "$trace_dir/paced-draw.trace"
```

Each trace begins with the seed and packed inputs, followed by four post-update rows encoding the pickup position, both player positions and both scores as little-endian `i32`s. The comparator reports a seed/input mismatch separately from the first differing tick. Substitute `wait 2` in all three runs for the other winner or `both 1` for the shifted pickup. CI runs each recording twice in separate processes per OS, then compares Linux and Windows artifacts with `python tools/tick_trace.py LEFT.trace RIGHT.trace`.

In a Linux x86-64 run of the block above with `both 2`, the straight vs. paced comparison printed `Matched 4 ticks.` The straight vs. paced-with-draw comparison also printed `Matched 4 ticks.`

On success, only the paced modes emit a fixture summary to stderr with the tick count, dispatch count, catch-up dispatch count and maximum burst duration. The pacing diagnostics can vary between runs. Cargo also writes build and launch messages to stderr. Keep stderr separate so the comparator receives only trace rows and their header.

| Command | Fixture stderr from the same run |
| --- | --- |
| `trace both 2` | Empty |
| `trace-paced both 2` | `paced: 4 ticks, 819505 dispatches, 0 catch-up dispatches, max burst 45.7µs` |
| `trace-paced-draw both 2` | `paced: 4 ticks, 5010 dispatches, 0 catch-up dispatches, max burst 26.239µs` |

This trusted draw-recording fixture runs `draw()` in a separate VM with a read-only sample of player positions. Draw records a presentation marker there. `update()` advances the authoritative gameplay state. The comparison checks only the observed post-update fields for the chosen recording and seed. Production ROM playback and GPU qualification are outside the scope of this fixture.

## Restore a live Luau tick boundary

`cargo run --locked --release --example rollback` compares the [fixed cart](examples/rollback/cart.luau) with a separate uninterrupted VM, then reports full-image capture and restore times for 101 samples. One image holds 2,097,152 heap bytes, plus host metadata; retaining N images takes N times that payload. Capture includes allocating the copy. These are same-instance reference timings, not a full correction burst or a machine budget.

The immovable arena includes the VM stack, globals, closure cells, tables (including the cyclic transform graph), engine RNG, allocator headers and GC state. The host seed and a retained instance identity must match before bytes are copied back. Capture happens with an empty host-call stack, first after `init`; restore does not call the cart. There is no separate mutable host simulation state in this fixture. It only compiles the bundled source: no borrowed `mlua` handles, host userdata, JIT, jobs, presentation, collision index or external resources are restored. The pointer-bearing image is neither a file nor a network format. The normal metered Game/Editor host is unchanged.

## Benchmarks and regressions

For GPU fixtures use the [rendering scenario matrix and measurement protocol](docs/render-measurements.md).

The `hot-copy-v1` scenario warms each buffer, then times 101 individual copies of 1/2/4/8/16 MiB with Rust's monotonic timer. Allocation/fixture creation and validation are outside the timed region. A hot copy omits VM traversal, history rotation and replay. Never present it as a snapshot benchmark. CI retains per-commit CSVs plus host/toolchain details in `copy-floor-*` artifacts for 60 days and writes the table in each job summary.

To compare runs, download two artifacts for **the same scenario, OS, CPU class, toolchain and build profile**, then use Python 3:

```sh
python tools/compare.py baseline/copy.csv candidate/copy.csv
```

Positive deltas mean slower. Hosted runner times are advisory; repeat a sustained increase on controlled hardware before gating a PR. When the workload changes, version the scenario instead of comparing unlike measurements. See the [controlled Windows baseline and five raw runs](benchmarks/hot-copy-v1/win11-12900k/README.md); a replay-based regression threshold is separate. For the matrix and tail metrics see the [measurement plan](docs/machine.md#measurement-plan).

Prefer a single package until a real boundary requires another. Commit the lockfile, keep CI permissions read-only, pin action revisions, and justify every new dependency, unsafe block, resource limit or nondeterministic API. Test rejection and recovery at trust boundaries. Put actual failures and reproduction commands in the ticket; do not commit build outputs, private traces or credentials.
