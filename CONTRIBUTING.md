# Engineering

Follow the [issue and review workflow](AGENTS.md). Implementation work lives in the organization Project, not in this file.

Unless you state otherwise, contributions you submit for inclusion are licensed under the same [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) terms, at the recipient’s choice.

## Contributing from outside the project

For a bug, open an issue with the commit, platform, minimal reproduction and expected versus actual behavior. Report suspected vulnerabilities [privately](SECURITY.md). For a change, search the existing issues first; describe the game or workflow it would help. Discuss public APIs, machine limits, rollback semantics or compatibility **before** implementing them. A small, agreed fix can go straight to a linked PR. Run the checks below and say what you tested.

## Source map

The root `ax-core` package builds AX Core (`src/`, imported as `ax_core`) and both applications. `crates/ax-graphics` owns rendering. Start at [Console](apps/console/main.rs) or [DevKit](apps/devkit/main.rs). The CLI and [Workshop](apps/devkit/workshop/main.luau) use the same [authoring operations](apps/devkit/devkit.rs). `apps/shared/` owns desktop launch, surfaces, row painting and [Luau widgets](apps/shared/widgets.luau).

After editing widgets, copy `apps/shared/widgets.luau` to `examples/menu/widgets.luau` and run `cargo test --locked --test console menu_widgets_match_shared_source`. This vendored module keeps the editable Game self-contained; neither application loads it from the example.

`tests/` holds integration tests, `tests/support/` their Rust helpers and `tests/fixtures/` test inputs, including the [media kit](tests/fixtures/media-kit/README.md). `tools/` holds internal checks and utilities. The trusted duel and Editor clock (#494) and material inspector (#495) remain under `fixtures/` for the checks below; #493 tracks retirement.

## Fresh checkout

Install Git, rustup, CMake 3.16 or newer and C/C++ build tools (MSVC Build Tools on Windows, for example GCC and Make on Linux). The repository pins Rust and the fmt/clippy components. Cargo builds Luau and libopus from locked sources; no separate codec, converter or Luau installation is needed. If Ninja is on PATH the Opus build selects it automatically.

Use `check` while iterating on formatting and Clippy, or `test` while iterating on the Rust and Python tests. Before pushing, run `fmt` to apply formatting, then `ci` to run the complete preflight on the exact changes you intend to push. `ci` includes both `check` and `test`, matching hosted CI; rerun it after any subsequent edits.

```sh
./tools/check.sh fmt    # apply formatting before preflight
./tools/check.sh check  # focused formatting check and Clippy
./tools/check.sh test   # focused Rust and Python tests
./tools/check.sh ci     # complete preflight: check + test, as in hosted CI
cargo run --locked --release --bin copy-floor
```

### Publication and main CI

Before pushing, complete preflight and independent review on the pinned local head and base. Repeat both after repairs or drift. Publish one final PR per coherent batch with the reviewed base, head, tree, evidence and issue references. Only the coordinator records the required `AX local qualification` commit status on that exact head after verifying the remote head and unchanged base, passing fmt and ci logs and independent acceptance. Link the evidence and verify the status, issuer and SHA. It attests local qualification, not hosted success.

Require a PR, squash-only merging, strict up-to-date checks, resolved threads and applicable human approvals. Keep deletion and force-push protection with no bypasses. Recheck the base and head immediately before merge; requalify on drift. Verify the landed tree and parent.

Every push to `main` and manual dispatch runs full Windows and Ubuntu checks, including distribution and cross-host trace comparison. PRs do not trigger them. Track each landed SHA and start the next local batch while checks run. Block the next ordinary merge until both hosts and `compare-traces` pass on the prior main SHA. Missing, cancelled or failed checks are not green. Prioritize regressions; only a locally qualified repair may land against a known regression. Preserve unrelated work. Require green exact-revision checks for milestones, releases and any criterion requiring hosted proof.

Both hosts test the same little-endian calibration fixture against fixed golden bytes. This catches wire-order mistakes in the harness; it is **not** a test of Luau gameplay determinism. Cross-host trace comparison is separate from the one-tick check below. Do not bless a new golden just to make CI pass.

## Check the distribution

Only Nethercore AX Console and Nethercore AX DevKit ship ([ADR 0029](docs/adr/0029-production-applications.md)). From a fresh native target directory run `./tools/check.sh ci` first. It checks the workspace inventory and negative controls and provides the deliberately mismatched debug Console. It must not prebuild release dependencies: [CI](.github/workflows/check.yml) records cold query compilation, verifies the pair's SHA-256 after release tests and reuses those binaries. To run just the release handoff after preflight, outside a cold measurement:

```sh
cargo build --locked --release -p ax-core --bin ax-console --bin ax-devkit
python tools/console_check.py "${CARGO_TARGET_DIR:-target}/release"
```

Use a system temporary directory outside the checkout. The check creates and removes a private installation containing only `ax-console` and `ax-devkit` (`.exe` on Windows), runs embedded projects with an empty PATH and prints revision, application and ROM hashes, exits and scores. Additional process controls deliberately put a decoy Console on PATH. CI retains `apps.sha256` and `distribution.log`, not the executables. This does not qualify Explorer, graphics, physical controls or a human playtest.

Reviewed internal Cargo binaries, never distribution contents:

- `copy-floor` and `tools/compare.py` measure raw byte copies independently of gameplay.
- `trusted-tick` feeds cross-host traces, pacing, `tools/test_tick_trace.py`, duel and Editor clock checks. Move overlapping work to ordinary projects, #335 and scoped validators only with comparable restore, fault, timing and cross-OS evidence.
- `fixtures/material-inspector` retains the sphere reference, roughness test and #171/#176 checks until an ordinary material project (#206/#27) reproduces those observations. It isn't a shipped editor.

When coverage transfers, remove redundant fixture targets, scripts, selectors and instructions together. Keep independent oracles. These migrations do not block distribution checks.

## Run one trusted Luau tick

`cargo run --locked --bin trusted-tick` prints `7`: a fresh VM initializes the score from the agreed player count (`2`), then adds the host's tick input (`5`). `cargo test --locked --bin trusted-tick` also checks a changed input, rejected fixtures and a fresh run after each error.

The fixture returns a table of functions. Rust resolves `init`, `update` and `draw` before calling `init()` and `update()` once each, with no arguments. `draw()` is required but never called headlessly. The read-only `fixture_session` table, `fixture.input` and the observed `fixture.score` are test conventions, not a public cartridge format. See the [fixture feature matrix](docs/machine.md#deterministic-luau-trusted-pickup-duel-profile) and [gameplay contract](docs/adr/0006-gameplay-lifecycle-and-multiplayer.md).

`mlua` with the `luau` feature provides protected calls and builds the interpreter and compiler together. See `Cargo.lock` for the exact `mlua` and `luau0-src` versions. Upstream handles source compilation, callback lookup and guest errors; this slice needs neither a VM fork nor a custom FFI bridge. Run only the bundled trusted source: this is not an untrusted-cartridge sandbox or a determinism guarantee.

The fixture uses 10,000 interrupt points per call, a 2 MiB aggregate VM heap and a separate five-second fatal watchdog. The heap includes the initialized VM, not Rust/compiler storage or process RSS. No new guest APIs are exposed. To reproduce the deadline-to-return measurement, run `cargo test --locked --release -p ax-core --lib host::tests::stop_latency -- --exact --nocapture`. It reports the maximum of 16 runs each for a guest loop and a test-only 8 ms native call across a 2 ms deadline; this is observed latency, not a hard upper bound.

Run `cargo run --locked --bin trusted-tick -- editor` for the headless Editor fixture. The launcher grants its requested elapsed-time clock before loading the bundled app, then delivers press, focus loss and redraw in order. Game and System cannot request that clock. The Editor owns its VM, callback, input state and clock; cancelling between callbacks or returning an error drops the instance. No project files, GUI, cartridge manifest parser or public event API are involved.

## Reproduce the linked Luau inventory (#334)

Run `cargo test --locked -p ax-core --lib game::vm::baseline -- --nocapture` on the native host. The test generates schema 1 twice in fresh states, compares bytes and writes `target/luau-baseline.json`. Keep it out of Git. The build record uses offline Cargo metadata, lock checksums and the matched crate sources. Registration checks cover the pinned `luaL_Reg` arrays plus separate globals, constants and conditional branches. Review source gates, compiler settings and the sorted path-to-kind SHA-256 before updating the pin; a different target need not produce identical build metadata.

`build.flags` checks candidate names against the test executable's NUL-terminated `FValue` names. Values are the pinned `Common.h` defaults: AX sets none and mlua JIT is disabled. A string alone isn't proof of registration. Before revising the membership digest, compare the test and Console's `FFlag`, `DFFlag`, `FInt` and `DFInt` names with `llvm-pdbutil dump -publics` on Windows or `nm -C` on unstripped Linux binaries. Don't reference the C++ list heads from the probe: doing so pulls in otherwise unlinked objects.

`observations` records raw upstream libraries, the pickup Game's `init` environment, Editor handlers (clock off, allowed but unrequested, on; refusal has no instance), and document Read/Edit/EditAndSave grants. `$` is the root; `ancestor` is a zero-based cycle edge. `@meta` records primitive routes, `@runtime` the results of trusted operator, method and type examples, not extra globals. Strings are byte arrays and numbers are decimal strings (`nan`, `inf`, `-inf`, `-0`). A document call with an invalid name can return `denied` before `scope` even when the binding exists.

`policy` classifies each path for each active variant. Supported and modified describe the current scoped contract, not a compatibility promise. Pending is neither authorization nor a finding of absence: document `next` and string methods retain their observed scope. `feature_off` isn't a denial. System (#119) is inactive.

## Check installed Luau access (#340)

An existing `luau-baseline.json` (`luau-baseline-release.json` without debug assertions) must match both fresh generations. On mismatch, preserve it for comparison and rerun with a fresh target directory before reviewing the change.

Run the inventory command above and `cargo test --locked -p ax-core --test console profile_access -- --exact --nocapture`. The inventory pins AX names independently of registration, walks actual callback environments and nested metatables, and checks native closure identity in each state. Document strings use a protected table of reviewed functions shared with method lookup, not the trusted namespace. The drift controls print JSON differences; the inventory compares its saved output with a fresh run in the same build.

The generated pickup export checks direct and captured lookups in update. The separate DevKit → moved ROM → Console control expects scores 2 and 3 at tick 1 and a rectangle; input during init, an API write, a string method and a math builtin each stop at init. These are guest faults, not source refusals. Runtime import names and `class` are refused before execution. Editor handlers and document scripts exercise normal optimized compilation, including dotted imports and builtin call forms. This checks results, not which interpreter fast path ran. A missing parent prevents child lookup; primitive routes without guest constructors are host observations only. The refused clock has no handler. No guest reflection, exhaustive signatures or new library qualification.

The same inventory test compares both fresh generations with the tracked [profile reference](docs/luau-profiles.md) and [name filter](docs/luau-filter.json). After reviewing a policy change, run `cargo test --locked -p ax-core --lib game::vm::baseline::reference::regenerate -- --ignored --exact` to update both, inspect the diff, then run the inventory test. Regeneration alone is not validation. The filter is an exact-name allowlist for suggestions, not a type checker or a way to remove builtins from one.

## Check Game source admission (#337)

Run `cargo test --locked --release --lib game::source::` for separate parser, unfiltered compiler, admission and execution expectations. The cases use the locked 0.748 grammar and [parser tests](https://github.com/luau-lang/luau/blob/0.748/tests/Parser.test.cpp), [literals](https://github.com/luau-lang/luau/blob/0.748/tests/conformance/literals.luau) and [conditional expressions](https://github.com/luau-lang/luau/blob/0.748/tests/conformance/ifelseexpr.luau) as references. Review parser, lexer and AST digest changes alongside the flag inventory before updating the corpus. Run `cargo test --locked --release --test console --test script_export` for moved pickup scores, module locations, rejected ROMs and last-good exports.

The compiler accepts implicit iteration, length, interpolation and arithmetic without consulting globals. [Compiler.cpp](https://github.com/luau-lang/luau/blob/0.748/Compiler/src/Compiler.cpp#L6134-L6171) can override optimization even at level zero. The [visitor](src/game/source.cpp) uses the same linked parser; its lexer preserves binding names, attribute tokens, simple backticks and actual comment positions that an AST walk alone loses. `cc` builds only this bridge; offline Cargo metadata locates the matched headers. Untrusted parsing runs after the worker installs its input, memory, CPU and deadline limits. Local authoring still compiles in process and can export a standalone source larger than the Console allowance; a successful export is not launch qualification. No change to grants, type checking, bytecode trust or the [trusted duel subset](docs/machine.md#deterministic-luau-trusted-pickup-duel-profile).

## Check Core registration (#429)

The inventory command above also checks installed grants against the independent classifications and compares native values with `lua_rawequal` in each state. Substituting `error` for `assert` in one document must fail identity even though the name and kind still match. Compared with #334, only the document `string` table and its alias `@meta.string.__index` become read-only. The globals remain writable. `Bindings` in `src/host.rs` installs upstream values directly; trusted libraries are not guest grants. The host adds the requested and allowed clock, scoped project operations or Game authority before dispatch.

Game needs its fixed-address arena: restoring a checkpoint copies pointer-bearing VM state, including the seeded RNG. Editor and document VMs instead hold revocable references to live host resources. Rewinding those resources could revive an expired grant. `restore_replays_game_rng_not_document_state` checks that replay repeats the draws without rewinding a document global or its lease. Run `cargo test --locked -p ax-core --test console document::records_document_round_trip -- --nocapture` for edit, save, export and ordinary Console evidence, and `cargo test --locked -p ax-core --lib host::tests` for clock cancellation and limits.

## Check Core preview parity (#427)

Run `cargo test --locked -p ax-core --test console queries::moved_rom_and_deep_correction -- --exact --nocapture`. The ordinary Console runs one moved export without drawing and with a final draw. The host test admits the same file through `CartridgeSlot::read_rom` and `Game::from_rom` (`apps/console/main.rs`), then drives `Game::dispatch` with real input histories. Compare every on-time draw with the Console history, the wrong prediction with its independent control, and the corrected history and single confirmed publication with the Console. An Edit-only document changes between prediction and restore. Its dirty revision, denied save and undo history must survive Game teardown; releasing its own grant ends access.

`Game::from_rom` checks the mode and source before `Vm::new` installs Game bindings. Raw `lua_cpcall` protects even initial allocation; a dispatch fault drops the VM and `lua_close` runs before arena release. `Editor::start` and `Project::grant` use `HostVm` with mlua's heap limit and protected calls instead. Both paths use `Meter` and `Stop`, but Game reports phase-specific faults and the Editor cancels its handler on failure. Document operations check weak project and grant references on each call. The host test exercises isolated states, not an in-process playtest option. ADR 0013 still requires a separate Console process and window for interactive Run/Stop (#222); this does not qualify focus, devices or crash recovery.

## Check Core VM invariants (#336)

See [work, state and terminal faults](docs/core-vm.md) for the implementation boundaries and controls. Run `cargo test --locked --release -p ax-core --lib -- game::vm:: host::tests:: game::draw_tests::` and `cargo test --locked --release -p ax-core --test game_host --test console -- guest_fault_stops collected_updates_or_terminal_fault callbacks_and_failed_tick queries:: modules::linked_game_modules`. The Console cases export and move ordinary ROMs. A passing callback example is not approval of a whole library.

## Compare exported Game traces (#335)

After cold query qualification, CI sets `AX_ROM_TRACE=production-rom.trace` on the existing locked release tests. To reproduce separately, run `AX_ROM_TRACE=production-rom.trace cargo test --locked --release -p ax-core --test console rom_trace::production_rom -- --exact --nocapture`, then `python tools/rom_trace.py production-rom.trace`. Pass a second host's file as the next argument for comparison. Keep traces out of Git.

The [alternate pickup entry](tests/fixtures/trace.luau) uses the ordinary pickup manifest and mesh. DevKit exports it; fresh Console processes run the moved ROM without drawing and with final rectangle receipts. Independent Core instances read that same ROM. The test supplies explicit GGRS requests to repeat a checkpoint twice, not a transport simulation. At seed 7 the ordered held bits give 3 → 32 → 320 → 3203. Retract speculative 33 at tick 1, retain the pending tick-2 score (320, 149480) through save/load, publish once and check the next branch. Releasing both buttons instead faults on a nested session write. A separately identified export retains extra tables with unchanged inputs.

Compare seat-one commands after each confirmed tick, never during replay. Mesh floats use binary32 bits; text uses UTF-8 bytes including NUL. Rectangle tags 1–11 distinguish nil, false, true, string `1`, number 1, positive/negative zero, positive/negative infinity, NaN (not its payload) and one half. Build hashes are diagnostic only. This tests observable behavior, not arbitrary VM equivalence, rendered pixels, hardware limits or a replay format. Keep the independent pacing, peer and query checks.

## Replay the headless pickup duel

For gameplay use the [editable Pickup walkthrough](docs/console.md#reproduce-a-late-pickup-release). After `./tools/check.sh ci`, run the distribution check above. Both required hosts run the same staged `ax-devkit test` suite, detached failure reproduction and recovery. The tests below retain separate trusted timing, redraw and cross-host coverage; they do not validate the public recording format.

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

Each trace begins with the seed, packed inputs and `saves` in slot order. Each slot is `-` for no save or the lowercase SHA-256 of the little-endian `u32` save version followed by the bundled save bytes. `loadout 2` and `loadout-swapped 2` use the inputs of `both 2` with the save in slot 1 or 2. The comparator checks seed and inputs, then starting saves, before reporting the first differing tick. Regenerate older traces: their headers cannot distinguish an empty start from a saved one.

The four post-update rows encode the pickup position, both player positions and both scores as little-endian `i32`s. Substitute `wait 2` in all three runs for the other winner or `both 1` for the shifted pickup. CI compares both paced modes with the straight trace on each host, then compares the Linux and Windows straight traces.

The paced modes report tick count, scheduler dispatches, actual draw frames, catch-up dispatches and maximum elapsed update burst to stderr. Keep stderr separate so the comparator receives only the trace. For the fake-clock pause and slow-redraw metrics, run `cargo test --locked --release --bin trusted-tick duel::paced_duel_matches_straight_replay -- --exact --nocapture`. CI records those metrics and the uncapped CLI metrics in the check summary.

This trusted fixture runs `draw()` in a separate VM with the agreed context and a read-only sample of the pickup, both positions and both scores. It records seat-specific presentation output and compares the five gameplay fields after each update, including after restoring and replaying a late input. Its timing covers the bundled duel on the measured host.

## Check match confirmation and correction

`cargo run --locked --release --example rollback -- correction` runs the [two-seat duel](examples/duel/main.luau) through production Game with local inputs. Expect one confirmed slot 1 result at tick 1 across six ticks. This is the straight control, not a late delivery.

`cargo test --locked --release -p ax-core --lib game::draw_tests::correction -- --nocapture` delays the [pickup duel](fixtures/duel/duel.luau) inputs on an in-memory GGRS link. Compare each confirmed prefix against a separate straight Game. Delays of 6, 9, 12 and 18 ticks replay 6, 9, 12 and 17 updates: the last request stalls once before resuming. The tests also check a retracted finish, an unchanged prediction and offline results. For two Console processes use the [private loopback check](docs/peer-input.md#two-consoles-on-private-loopback-223).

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
