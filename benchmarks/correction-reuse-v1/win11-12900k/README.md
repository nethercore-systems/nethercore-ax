# Correction burst: reuse one released checkpoint buffer

**Experiment for #40, not hardware qualification.** Keep full, same-VM copies. The previous version allocated and freed a full image for each save. The candidate retains one released box per arena and copies into it at the next capture. Live snapshots retain independent storage; no new unsafe operations, dirty tracking, or changed prediction. A spare can retain one image after history drains; the observed burst peak remains 80 MiB of checkpoint buffers (19 history cells plus one replacement or spare, excluding VM and harness).

## 120 Hz / 4 MiB, 100 ms (12 replayed ticks)

| Run | Slots | p50 ms | p95 ms | p99 ms | Misses / 100 |
|---|---:|---:|---:|---:|---:|
| [original-full](original-full.csv) | 2 | 8.333 | 9.155 | 9.381 | 50 |
| [original-full](original-full.csv) | 16 | 8.382 | 9.077 | 9.418 | 53 |
| [reuse-full](reuse-full.csv) | 2 | 1.949 | 2.067 | 2.114 | 0 |
| [reuse-full](reuse-full.csv) | 16 | 2.027 | 2.155 | 2.223 | 0 |
| [original-1](original-1.csv) | 2 | 8.179 | 8.939 | 9.107 | 34 |
| [original-1](original-1.csv) | 16 | 8.066 | 8.674 | 8.850 | 23 |
| [reuse-1](reuse-1.csv) | 2 | 1.980 | 2.154 | 2.247 | 0 |
| [reuse-1](reuse-1.csv) | 16 | 1.910 | 2.114 | 2.165 | 0 |
| [reuse-2](reuse-2.csv) | 2 | 1.815 | 2.022 | 2.115 | 0 |
| [reuse-2](reuse-2.csv) | 16 | 2.041 | 2.240 | 2.296 | 0 |
| [original-2](original-2.csv) | 2 | 7.814 | 8.544 | 8.674 | 13 |
| [original-2](original-2.csv) | 16 | 7.919 | 8.529 | 8.723 | 14 |

Two counterbalanced focused runs per binary (original, reuse, reuse, original), then unmodified full grid in both builds. Deadline 8.333 ms; nearest-rank percentiles. In the full grid the 150 ms / 18-tick case still stopped at 17; that is not a timing result. All six rollback tests passed including a reused allocation and a simultaneously retained image restored correctly. In both full grids each admitted measured burst checks its confirmed observations against an independent straight run. The grids each contain 4,000 measured rows, 12 unsupported-at-init cells and 8 prediction-stall cells.

A separate [instrumented baseline](stages.csv) bracketed receiver dispatch, capture, GGRS cell publication, restore, and update plus observation; full collection is a subset of update. Median summed stages for the 100 ms case: capture 6.10–6.12 ms, publish/release 1.32–1.33 ms, restore 0.29 ms, update 0.10–0.17 ms (collection 0.06–0.07 ms), dispatch 0.05–0.06 ms. Timer overhead and other work are included only in total; do not add stage percentiles. The candidate attacks buffer allocation and release, not serialization, transport, GC policy or the window stall.

## Repeat

Build `cargo build --locked --release --example rollback` on baseline `c019b646c81312471fa431dedb365bd119fc5871` and at this change. From a fresh PowerShell with `(Get-Process -Id $PID).ProcessorAffinity = 4`, run `& .\target\release\examples\rollback.exe bursts | Out-File -Encoding ascii run.csv`; check `$LASTEXITCODE` and repeat in a new process. For the focused comparison only, restrict the `bursts` loop to `hz=120`, `mib=4`, keeping both slot counts, all three delays and sample counts. CPU i9-12900K, logical CPU 2, 64 GiB, Windows 11 build 26200, Balanced, rustc 1.94.1/MSVC; RTX 3080 driver 32.0.16.1742, unused by headless benchmark. Exact release SHA-256 below; the profile is not a supported hardware floor. Repeat on the playable cart and representative Windows/Linux hardware before qualification.

- full baseline: `241f4fa51403bf4bc9681cd804fb10ad80642ca8a7a0a089710c27290e42b4fd`
- full candidate: `b2721362803a6a2027067756d2e64b5d2b1f793a0f19f2af5518588cd7865625`
- profile: `81d6cb5dc42ce67a3ddcd9cd0cc0f8ec4dd6c6e46df6a71b4398712da4ff14c8`
- focused baseline: `8bfc1f9cc6455beab97184638b4c8be41e0a807f1b357d69b40031326d45cebb`
- focused candidate: `c693cfa380ed1cbff482698fb0aac9d4cb8a4143257c0c5d267dd1625312369b`

<!-- Temporary CI qualification; do not merge. -->
