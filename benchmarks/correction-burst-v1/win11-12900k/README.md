# Full pickup-duel corrections on Windows / i9-12900K

At 120 Hz / 4 MiB, a 100 ms correction replayed **12 ticks** and reached the same confirmed state as an uninterrupted run. Across both runs and both player counts, p95 was **7.971–8.870 ms**, against an 8.333 ms tick deadline. The 150 ms case requested 18 replayed ticks; the current input window stalled after 17, so it has **no 18-tick timing**. These measurements do not qualify a lower-end machine or change the target in #40.

[Per-run percentiles, deadline misses and peak checkpoint bytes](summary.csv) · [raw run 1](run-1.csv) · [raw run 2](run-2.csv). Each run covers 60 and 120 Hz, 1/2/4/8/16 MiB, 2 and 16 logical players, and 0/100/150 ms of delayed input. Of 60 configurations, 40 produced 100 measured samples each after four warm-ups. Twelve 1 MiB cases could not initialize the half-arena payload; eight admitted 120 Hz cases hit the prediction limit at 150 ms. Unsupported cells are not zeros. Percentiles use nearest rank; a miss means elapsed time exceeded one tick at the stated rate.

## What is timed

One receiver with two in-process endpoints, not 16 network peers. Two slots run the reference pickup duel; 16 slots run eight copies with distinct ordered inputs in one VM. Seed 2; each pair’s left player alternates wait and move right, staggered by pair; the right player moves left every tick. The confirmed trace must contain both a scored pickup and a return to spawn for every pair. The arena includes a half-capacity buffer with one deterministic write per update. Timing starts before `InputSession::step` processes the delivered batch. It includes restore, replacement snapshots, all replayed ticks, the advance through present, GC and state observation. The forward control executes the same code without withholding messages. The sender, preparation of local inputs, oracle comparison and CSV output are outside the timer. Hz determines simulated delay depth and deadline; this is a burst benchmark, not wall-clock network playback. The current transport runs at its existing fixed configuration.

Each measured burst checks its restore count, number of ticks actually replayed, and the confirmed trace against a fresh straight-running VM. Peak history counts concurrently live full-arena images **including the replacement before the old cell is dropped**; it excludes VM working memory, harness traces, allocator metadata and transport queues. Observed 4 MiB peak: 80 MiB. The images never leave their original VM.

## Repeat

Build `cargo build --locked --release --example rollback`. In PowerShell, set `(Get-Process -Id $PID).ProcessorAffinity = 4` in a fresh shell and run `& .\target\release\examples\rollback.exe bursts | Out-File -Encoding ascii run-1.csv`; check `$LASTEXITCODE`, then repeat in a new process for `run-2.csv`. For the short correctness check: `cargo test --locked --example rollback bursts::qualifies_actual_depth -- --nocapture`.

Both recorded runs used the same release executable (`SHA-256: e4d815bab3cd0c01319e4eaf1a7807ed24f98f6a63e6c0174255d5aae8844176`), Windows 11 build 26200, i9-12900K, Balanced power plan, logical CPU 2, normal priority, rustc 1.94.1 for x86_64-pc-windows-msvc. Runs were sequential; clock frequency and background OS work were not locked. See also the [individual checkpoint measurements](../../luau-snapshot-v1/win11-12900k/README.md).
